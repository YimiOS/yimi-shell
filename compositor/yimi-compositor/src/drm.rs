//! DRM/KMS session backend: one GPU, one output, libseat + libinput.
//!
//! This is the first real session backend next to the winit nesting backend.
//! It deliberately stays small: pick the first connected connector on the first
//! primary DRM node, modeset exactly one CRTC and feed libinput through the same
//! input path the nested backend uses. Hotplug, multi-GPU and multi-output are
//! later slices; they should not need to change protocol or layout code.

use std::{error::Error, io, os::fd::OwnedFd, path::Path};

use drm_fourcc::DrmFourcc;
use rustix::fs::OFlags;
use smithay::{
    backend::{
        allocator::gbm::{GbmAllocator, GbmBufferFlags, GbmDevice},
        drm::{
            compositor::FrameFlags,
            exporter::gbm::GbmFramebufferExporter,
            output::{DrmOutput, DrmOutputManager, DrmOutputRenderElements},
            DrmDevice, DrmDeviceFd, DrmDeviceNotifier, DrmNode, NodeType,
        },
        egl::{EGLContext, EGLDisplay},
        libinput::LibinputInputBackend,
        renderer::{element::surface::WaylandSurfaceRenderElement, gles::GlesRenderer, ImportDma},
        session::{
            libseat::{LibSeatSession, LibSeatSessionNotifier},
            AsErrno, Session,
        },
        udev::UdevBackend,
    },
    output::{Mode, Output, PhysicalProperties, Subpixel},
    reexports::{
        drm::control::{
            connector::{self, SubPixel as DrmSubPixel},
            crtc, Device as ControlDevice, Mode as DrmMode, ModeTypeFlags,
        },
        input::{self, Libinput},
    },
    utils::{DeviceFd, Transform},
};

/// GBM allocator used by the DRM output manager.
pub type DrmAllocator = GbmAllocator<DrmDeviceFd>;
/// GBM framebuffer exporter used by the DRM output manager.
pub type DrmExporter = GbmFramebufferExporter<DrmDeviceFd>;
/// The single output this backend drives today.
pub type YimiDrmOutput = DrmOutput<DrmAllocator, DrmExporter, (), DrmDeviceFd>;
/// Output manager keeps device-wide commits (and the device) alive.
pub type YimiDrmOutputManager = DrmOutputManager<DrmAllocator, DrmExporter, (), DrmDeviceFd>;

const COLOR_FORMATS: [DrmFourcc; 2] = [DrmFourcc::Argb8888, DrmFourcc::Xrgb8888];

/// Renderer + scanout state for the DRM backend. Lives inside
/// [`crate::state::BackendData::Drm`] so protocol state stays backend agnostic.
pub struct DrmData {
    pub manager: YimiDrmOutputManager,
    pub output: YimiDrmOutput,
    pub renderer: GlesRenderer,
    pub crtc: crtc::Handle,
    pub mode: DrmMode,
    /// Cleared while the VT is switched away; rendering is skipped until the
    /// session is activated again and the device state has been reset.
    pub active: bool,
    /// A frame is queued and waiting for its vblank. Rendering again before
    /// `frame_submitted` would exhaust the swapchain.
    pub frame_pending: bool,
}

impl DrmData {
    pub fn render_frame_flags() -> FrameFlags {
        // Compose everything into the primary plane for now. Direct scan-out
        // can put windows/layer surfaces on overlay planes above a composited
        // software cursor; keeping the order explicit makes the cursor stay on
        // top. Hardware-plane optimization can return once cursor planes are
        // handled separately.
        FrameFlags::empty()
    }
}

/// Everything main needs to wire the backend into the event loop.
pub struct DrmBackend {
    pub output: Output,
    pub data: DrmData,
    pub device_notifier: DrmDeviceNotifier,
    pub session_notifier: LibSeatSessionNotifier,
    pub libinput: LibinputInputBackend,
}

/// A connector/crtc/mode triple selected for the initial modeset.
struct ScannedOutput {
    connector: connector::Handle,
    crtc: crtc::Handle,
    mode: DrmMode,
    name: String,
    physical_size: (i32, i32),
    subpixel: Subpixel,
}

/// Initialize the first primary DRM node on this seat and modeset one output.
pub fn init() -> Result<DrmBackend, Box<dyn Error>> {
    let (mut session, session_notifier) = LibSeatSession::new()
        .map_err(|err| io::Error::other(format!("libseat session failed: {err:?}")))?;
    let seat = session.seat();
    tracing::info!(seat = %seat, "opened libseat session");

    let udev = UdevBackend::new(&seat)?;
    let mut candidates = udev
        .device_list()
        .filter_map(|(dev_id, path)| {
            let node = DrmNode::from_dev_id(dev_id).ok()?;
            (node.ty() == NodeType::Primary).then(|| (node, path.to_path_buf()))
        })
        .collect::<Vec<_>>();
    candidates.sort_by(|a, b| a.1.cmp(&b.1));
    if candidates.is_empty() {
        return Err(io::Error::other("no primary DRM node found on this seat").into());
    }

    let mut opened = None;
    for (node, path) in candidates {
        match session.open(&path, OFlags::RDWR | OFlags::CLOEXEC) {
            Ok(fd) => {
                tracing::info!(path = %path.display(), "opened DRM primary node");
                opened = Some((node, fd));
                break;
            }
            Err(err) => tracing::warn!(
                path = %path.display(),
                ?err,
                "failed to open DRM primary node"
            ),
        }
    }
    let Some((node, fd)) = opened else {
        return Err(io::Error::other(
            "could not open any DRM primary node; another compositor may still own this seat (run yimi-compositor --drm from a free VT)",
        )
        .into());
    };

    let drm_fd = DrmDeviceFd::new(DeviceFd::from(fd));
    let (device, device_notifier) = DrmDevice::new(drm_fd.clone(), false)
        .map_err(|err| io::Error::other(format!("failed to initialize DRM device: {err:?}")))?;

    let scanned = scan_output(&device)
        .ok_or_else(|| io::Error::other("no connected DRM connector with a usable encoder/crtc"))?;
    tracing::info!(
        connector = %scanned.name,
        crtc = ?scanned.crtc,
        mode = %scanned.mode.name().to_string_lossy(),
        size = ?scanned.mode.size(),
        refresh = scanned.mode.vrefresh(),
        "selected DRM output"
    );

    let output = Output::new(
        scanned.name.clone(),
        PhysicalProperties {
            size: scanned.physical_size.into(),
            subpixel: scanned.subpixel,
            make: "Yimi".into(),
            model: scanned.name.clone(),
        },
    );
    let refresh = i32::try_from(scanned.mode.vrefresh().max(1) * 1000).unwrap_or(60_000);
    let mode = Mode {
        size: (
            i32::from(scanned.mode.size().0),
            i32::from(scanned.mode.size().1),
        )
            .into(),
        refresh,
    };
    output.change_current_state(
        Some(mode),
        Some(Transform::Normal),
        None,
        Some((0, 0).into()),
    );
    output.set_preferred(mode);

    let gbm = GbmDevice::new(drm_fd)?;
    let egl_display = unsafe { EGLDisplay::new(gbm.clone())? };
    let egl_context = EGLContext::new(&egl_display)?;
    let mut renderer = unsafe { GlesRenderer::new(egl_context)? };
    let renderer_formats = renderer
        .dmabuf_formats()
        .iter()
        .copied()
        .collect::<Vec<_>>();
    if renderer_formats.is_empty() {
        return Err(io::Error::other("GLES renderer reported no dmabuf formats").into());
    }

    let allocator = GbmAllocator::new(
        gbm.clone(),
        GbmBufferFlags::RENDERING | GbmBufferFlags::SCANOUT,
    );
    let exporter = GbmFramebufferExporter::new(gbm.clone(), Some(node));
    let mut manager = DrmOutputManager::new(
        device,
        allocator,
        exporter,
        Some(gbm),
        COLOR_FORMATS,
        renderer_formats.clone(),
    );

    // Only used when the manager has to lower bandwidth for already active
    // CRTCs. With one output an empty set is enough.
    let elements =
        DrmOutputRenderElements::<GlesRenderer, WaylandSurfaceRenderElement<GlesRenderer>>::new();
    let drm_output = manager
        .initialize_output(
            scanned.crtc,
            scanned.mode,
            &[scanned.connector],
            &output,
            None,
            &mut renderer,
            &elements,
        )
        .map_err(|err| io::Error::other(format!("failed to initialize DRM output: {err:?}")))?;

    let libinput = libinput_backend(&session)?;

    Ok(DrmBackend {
        output,
        data: DrmData {
            manager,
            output: drm_output,
            renderer,
            crtc: scanned.crtc,
            mode: scanned.mode,
            active: true,
            frame_pending: false,
        },
        device_notifier,
        session_notifier,
        libinput,
    })
}

fn scan_output(device: &DrmDevice) -> Option<ScannedOutput> {
    let resources = device.resource_handles().ok()?;
    for &handle in resources.connectors() {
        let Ok(info) = device.get_connector(handle, true) else {
            continue;
        };
        if info.state() != connector::State::Connected {
            continue;
        }
        let Some(mode) = choose_mode(&info) else {
            tracing::warn!(connector = %info, "connected connector has no modes");
            continue;
        };
        let Some(crtc) = choose_crtc(device, &resources, &info) else {
            tracing::warn!(connector = %info, "no free crtc for connector");
            continue;
        };
        return Some(ScannedOutput {
            connector: handle,
            crtc,
            mode,
            name: info.to_string(),
            physical_size: info
                .size()
                .map(|(w, h)| (i32::try_from(w).unwrap_or(0), i32::try_from(h).unwrap_or(0)))
                .unwrap_or((0, 0)),
            subpixel: map_subpixel(info.subpixel()),
        });
    }
    None
}

fn choose_mode(info: &connector::Info) -> Option<DrmMode> {
    info.modes()
        .iter()
        .copied()
        .find(|mode| mode.mode_type().contains(ModeTypeFlags::PREFERRED))
        .or_else(|| {
            info.modes().iter().copied().max_by_key(|mode| {
                let (w, h) = mode.size();
                u32::from(w) * u32::from(h)
            })
        })
}

fn choose_crtc(
    device: &DrmDevice,
    resources: &smithay::reexports::drm::control::ResourceHandles,
    info: &connector::Info,
) -> Option<crtc::Handle> {
    // Prefer the encoder the firmware already attached, then any encoder that
    // advertises this connector, then this connector's possible encoders.
    let mut encoders = Vec::new();
    if let Some(current) = info.current_encoder() {
        encoders.push(current);
    }
    for &handle in info.encoders() {
        if !encoders.contains(&handle) {
            encoders.push(handle);
        }
    }
    for handle in encoders {
        let Ok(encoder) = device.get_encoder(handle) else {
            continue;
        };
        if let Some(crtc) = resources
            .filter_crtcs(encoder.possible_crtcs())
            .into_iter()
            .next()
        {
            return Some(crtc);
        }
    }
    None
}

fn map_subpixel(subpixel: DrmSubPixel) -> Subpixel {
    match subpixel {
        DrmSubPixel::HorizontalRgb => Subpixel::HorizontalRgb,
        DrmSubPixel::HorizontalBgr => Subpixel::HorizontalBgr,
        DrmSubPixel::VerticalRgb => Subpixel::VerticalRgb,
        DrmSubPixel::VerticalBgr => Subpixel::VerticalBgr,
        DrmSubPixel::None => Subpixel::None,
        DrmSubPixel::Unknown | DrmSubPixel::NotImplemented => Subpixel::Unknown,
        _ => Subpixel::Unknown,
    }
}

struct SessionInputInterface(LibSeatSession);

impl input::LibinputInterface for SessionInputInterface {
    fn open_restricted(&mut self, path: &Path, flags: i32) -> Result<OwnedFd, i32> {
        self.0
            .open(path, OFlags::from_bits_truncate(flags as u32))
            .map_err(|err| err.as_errno().unwrap_or(5))
    }

    fn close_restricted(&mut self, fd: OwnedFd) {
        if let Err(err) = self.0.close(fd) {
            tracing::warn!(?err, "failed to close libinput device through libseat");
        }
    }
}

fn libinput_backend(session: &LibSeatSession) -> Result<LibinputInputBackend, Box<dyn Error>> {
    let mut context =
        Libinput::new_with_udev::<SessionInputInterface>(SessionInputInterface(session.clone()));
    context
        .udev_assign_seat(&session.seat())
        .map_err(|_| io::Error::other("failed to assign libinput seat"))?;
    Ok(LibinputInputBackend::new(context))
}
