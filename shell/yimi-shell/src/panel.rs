//! 顶部 Panel：36px、Top layer、exclusive zone 36。
//!
//! 左侧 Yimi 菜单 + 工作区，中间焦点窗口标题，右侧托盘 + 系统状态 +
//! 控制中心入口 + 时钟。系统菜单/控制中心是独立的 overlay（见 `overlay.rs`），
//! 不塞进这条 36px 的 surface。

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gtk::prelude::*;
use gtk::{glib, Orientation};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};

use yimi_shell_core::indicators::{self, Indicators, Network, NetworkKind, Volume};
use yimi_shell_core::tray::{TrayClick, TrayEvent, TrayHost, TrayItem};
use yimi_shell_core::Window as CompositorWindow;
use yimi_shell_core::{log_info, log_warn, CompositorClient, Event, IconPixmap, Workspace};

use crate::overlay::Overlays;
use crate::status_bus::StatusBus;
use crate::tray_menu::TrayMenu;

const PANEL_HEIGHT: i32 = 36;
const ICON_SIZE: i32 = 16;

pub fn build(
    app: &gtk::Application,
    client: Arc<dyn CompositorClient>,
    overlays: Rc<Overlays>,
    tray_menu: Rc<TrayMenu>,
    bus: StatusBus,
) -> gtk::Window {
    let window = gtk::Window::builder()
        .application(app)
        .title("Yimi Panel")
        .build();
    window.add_css_class("panel-window");

    // layer-shell 必须在窗口 realize 之前初始化。
    window.init_layer_shell();
    if let Some(monitor) = crate::monitors::primary() {
        window.set_monitor(Some(&monitor));
    }
    window.set_namespace(Some("yimi-shell-panel"));
    window.set_layer(Layer::Top);
    for edge in [Edge::Top, Edge::Left, Edge::Right] {
        window.set_anchor(edge, true);
    }
    window.set_exclusive_zone(PANEL_HEIGHT);
    // 顶栏没有输入框，不抢键盘焦点，niri 的快捷键仍然直达应用。
    window.set_keyboard_mode(KeyboardMode::None);
    window.set_size_request(-1, PANEL_HEIGHT);

    let root = gtk::CenterBox::new();
    root.add_css_class("panel");

    // ── 左：Yimi 菜单 + 工作区 ────────────────────────────────────────
    let start = gtk::Box::new(Orientation::Horizontal, 6);
    start.add_css_class("panel-start");

    let menu_button = gtk::Button::with_label("Yimi");
    menu_button.add_css_class("menu-button");
    menu_button.set_tooltip_text(Some("系统菜单"));
    {
        let overlays = overlays.clone();
        menu_button.connect_clicked(move |_| overlays.toggle_system_menu());
    }
    start.append(&menu_button);

    let workspaces = gtk::Box::new(Orientation::Horizontal, 4);
    workspaces.add_css_class("workspaces");
    start.append(&workspaces);
    root.set_start_widget(Some(&start));

    // ── 中：焦点窗口标题 ─────────────────────────────────────────────
    let title = gtk::Label::new(None);
    title.add_css_class("window-title");
    title.set_ellipsize(gtk::pango::EllipsizeMode::End);
    title.set_max_width_chars(64);
    root.set_center_widget(Some(&title));

    // ── 右：托盘 + 系统状态 + 控制中心 + 时钟 ────────────────────────
    let end = gtk::Box::new(Orientation::Horizontal, 6);
    end.add_css_class("panel-end");

    let tray = gtk::Box::new(Orientation::Horizontal, 2);
    tray.add_css_class("tray");
    end.append(&tray);

    let status = IndicatorsUi::build(bus.clone());
    end.append(status.container());

    let control = gtk::Button::new();
    control.add_css_class("panel-icon-button");
    control.set_tooltip_text(Some("控制中心"));
    control.set_child(Some(&themed_icon(
        &["emblem-system-symbolic", "preferences-system-symbolic"],
        ICON_SIZE,
    )));
    {
        let overlays = overlays.clone();
        control.connect_clicked(move |_| overlays.toggle_control_center());
    }
    end.append(&control);

    let clock = gtk::Label::new(None);
    clock.add_css_class("panel-clock");
    end.append(&clock);

    root.set_end_widget(Some(&end));
    window.set_child(Some(&root));

    update_clock(&clock);
    glib::timeout_add_seconds_local(1, move || {
        update_clock(&clock);
        glib::ControlFlow::Continue
    });

    // 订阅一次，工作区/窗口标题都从同一条事件流更新。
    let rx = match client.subscribe() {
        Ok(rx) => Some(rx),
        Err(err) => {
            log_warn!("panel: 订阅合成器事件失败: {err}");
            None
        }
    };

    if let Some(rx) = rx {
        let workspaces_box = workspaces.clone();
        let last: Rc<RefCell<Vec<Workspace>>> = Rc::new(RefCell::new(Vec::new()));
        let windows: Rc<RefCell<Vec<CompositorWindow>>> = Rc::new(RefCell::new(Vec::new()));
        let title = title.clone();
        let client = client.clone();
        // 只在收到事件时唤醒主线程：没有轮询，也没有固定频率的空转。
        glib::spawn_future_local(async move {
            while let Ok(event) = rx.recv().await {
                match event {
                    Event::WorkspacesChanged(list) => {
                        apply_workspaces(&workspaces_box, &last, list, &client);
                    }
                    Event::WorkspaceActivated { id, focused } => {
                        let mut list = last.borrow().clone();
                        if list.is_empty() {
                            continue;
                        }
                        for workspace in &mut list {
                            workspace.is_focused = workspace.id == id && focused;
                        }
                        apply_workspaces(&workspaces_box, &last, list, &client);
                    }
                    Event::WindowsChanged(list) => {
                        let focused = list.iter().find(|w| w.is_focused).map(|w| w.id);
                        *windows.borrow_mut() = list;
                        update_title(&title, &windows, focused);
                    }
                    Event::WindowFocusChanged(id) => {
                        update_title(&title, &windows, id);
                    }
                    Event::WindowOpenedOrChanged | Event::WindowClosed(_) => {}
                    Event::OutputsChanged => {}
                }
            }
        });
    }

    // 托盘与系统状态都要连 D-Bus / 跑子进程，等 Panel 首帧之后再做，
    // 否则会把 surface 的可见时间拖后 200ms 以上。
    let started = Rc::new(std::cell::Cell::new(false));
    let tray_box = tray.clone();
    let status_ui = status.clone();
    let panel_window = window.clone();
    let tray_menu = tray_menu.clone();
    window.connect_map(move |_| {
        if started.replace(true) {
            return;
        }
        let tray_box = tray_box.clone();
        let status_ui = status_ui.clone();
        let panel_window = panel_window.clone();
        let tray_menu = tray_menu.clone();
        glib::idle_add_local_once(move || {
            start_tray(tray_box, panel_window, tray_menu);
            status_ui.start();
        });
    });

    window
}

fn update_clock(label: &gtk::Label) {
    let text = match glib::DateTime::now_local() {
        Ok(now) => match now.format("%H:%M") {
            Ok(formatted) => formatted.to_string(),
            Err(_) => "--:--".to_string(),
        },
        Err(_) => "--:--".to_string(),
    };
    // 每秒都 set_text 会白白触发一次 1920px 宽 surface 的重绘；
    // 文本没变（同一分钟内）就什么都不做。
    if label.text() != text {
        label.set_text(&text);
    }
}

fn update_title(
    label: &gtk::Label,
    windows: &Rc<RefCell<Vec<CompositorWindow>>>,
    focused: Option<u64>,
) {
    let text = focused
        .and_then(|id| {
            windows
                .borrow()
                .iter()
                .find(|window| window.id == id)
                .map(|window| window.title.clone())
        })
        .unwrap_or_default();
    if label.text() == text.as_str() {
        return;
    }
    label.set_visible(!text.is_empty());
    label.set_text(&text);
    label.set_tooltip_text((!text.is_empty()).then_some(text.as_str()));
}

// ── 工作区 ──────────────────────────────────────────────────────────

fn apply_workspaces(
    container: &gtk::Box,
    last: &Rc<RefCell<Vec<Workspace>>>,
    workspaces: Vec<Workspace>,
    client: &Arc<dyn CompositorClient>,
) {
    if *last.borrow() == workspaces {
        return;
    }
    *last.borrow_mut() = workspaces.clone();
    render_workspaces(container, last, &workspaces, client);
}

fn render_workspaces(
    container: &gtk::Box,
    last: &Rc<RefCell<Vec<Workspace>>>,
    workspaces: &[Workspace],
    client: &Arc<dyn CompositorClient>,
) {
    while let Some(child) = container.first_child() {
        container.remove(&child);
    }

    for workspace in workspaces {
        let button = gtk::Button::with_label(&workspace.idx.to_string());
        button.add_css_class("workspace");
        button.set_tooltip_text(Some(&format!("工作区 {}", workspace.idx)));
        if workspace.is_focused {
            button.add_css_class("focused");
        }

        let idx = workspace.idx;
        let button_container = container.clone();
        let last = last.clone();
        let client = client.clone();
        button.connect_clicked(move |clicked| {
            // 先本地切换高亮，再异步让合成器切工作区：
            // 点击反馈不需要等回包，也不会阻塞主循环。
            optimistic_focus(&button_container, &last, clicked, idx);
            if let Err(err) = client.focus_workspace(idx) {
                log_warn!("panel: 切换工作区失败: {err}");
            }
        });
        container.append(&button);
    }
}

/// 点击当下就把高亮移到被点的工作区，事件流随后会确认或纠正。
fn optimistic_focus(
    container: &gtk::Box,
    last: &Rc<RefCell<Vec<Workspace>>>,
    clicked: &gtk::Button,
    idx: u8,
) {
    let mut child = container.first_child();
    while let Some(widget) = child {
        let next = widget.next_sibling();
        if let Some(button) = widget.downcast_ref::<gtk::Button>() {
            if button == clicked {
                button.add_css_class("focused");
            } else {
                button.remove_css_class("focused");
            }
        }
        child = next;
    }

    for workspace in last.borrow_mut().iter_mut() {
        workspace.is_focused = workspace.idx == idx;
    }
}

// ── 托盘 ────────────────────────────────────────────────────────────

fn start_tray(container: gtk::Box, window: gtk::Window, tray_menu: Rc<TrayMenu>) {
    let host = match TrayHost::start() {
        Ok(host) => Rc::new(host),
        Err(err) => {
            log_warn!("panel: 托盘启动失败: {err}");
            return;
        }
    };
    log_info!("panel: 托盘 host 已就绪");
    render_tray(&container, &host, &window, &tray_menu);

    let events = host.events();
    glib::spawn_future_local(async move {
        while let Ok(event) = events.recv().await {
            match event {
                TrayEvent::Registered(service) => log_info!("panel: 托盘注册 {service}"),
                TrayEvent::Unregistered(service) => log_info!("panel: 托盘注销 {service}"),
                TrayEvent::Changed => {}
            }
            render_tray(&container, &host, &window, &tray_menu);
        }
    });
}

fn render_tray(
    container: &gtk::Box,
    host: &Rc<TrayHost>,
    window: &gtk::Window,
    tray_menu: &Rc<TrayMenu>,
) {
    while let Some(child) = container.first_child() {
        container.remove(&child);
    }

    let items = host.items();
    for item in &items {
        // Fcitx 自己也注册 StatusNotifierItem；Panel 已有输入法指示器，
        // 再画一个就是“两个输入法”。
        if is_ime_item(item) {
            continue;
        }
        let button = gtk::Button::new();
        button.add_css_class("tray-button");
        let label = if item.title.is_empty() {
            &item.id
        } else {
            &item.title
        };
        button.set_tooltip_text(Some(label));
        button.set_child(Some(&tray_image(item)));

        // 左键必须先走 Activate；仅 ItemIsMenu 项直接显示菜单。
        // D-Bus 调用放到工作线程，避免未响应的应用卡住整个 Panel。
        let click_host = host.as_ref().clone();
        let click_item = item.clone();
        let click_menu = tray_menu.clone();
        let panel = window.clone();
        button.connect_clicked(move |button| {
            let (x, y) = pointer_point(button, &panel);
            dispatch_tray_click(
                &click_host,
                &click_item,
                &click_menu,
                TrayClick::Primary,
                x,
                y,
            );
        });

        for (mouse_button, click) in [
            (gtk::gdk::BUTTON_SECONDARY, TrayClick::Context),
            (gtk::gdk::BUTTON_MIDDLE, TrayClick::Secondary),
        ] {
            let gesture = gtk::GestureClick::new();
            gesture.set_button(mouse_button);
            gesture.set_propagation_phase(gtk::PropagationPhase::Capture);
            let host = host.as_ref().clone();
            let item = item.clone();
            let menu = tray_menu.clone();
            let panel = window.clone();
            gesture.connect_pressed(move |gesture, _, x, y| {
                // 消费非左键序列，避免同一次点击又触发 Button::clicked。
                gesture.set_state(gtk::EventSequenceState::Claimed);
                let (x, y) = gesture
                    .widget()
                    .map(|widget| point_in_window(&widget, &panel, x, y))
                    .unwrap_or((0, 0));
                dispatch_tray_click(&host, &item, &menu, click, x, y);
            });
            button.add_controller(gesture);
        }

        container.append(&button);
    }
}

/// 把阻塞的 SNI 调用与 GTK 菜单显示分开；失败的 Activate 可以回退菜单。
fn dispatch_tray_click(
    host: &TrayHost,
    item: &TrayItem,
    menu: &Rc<TrayMenu>,
    click: TrayClick,
    x: i32,
    y: i32,
) {
    let host = host.clone();
    let item = item.clone();
    let service = item.service.clone();
    let menu = menu.clone();
    let (tx, rx) = async_channel::bounded(1);
    std::thread::spawn(move || {
        let _ = tx.send_blocking(host.click(&item, click, x, y));
    });
    glib::spawn_future_local(async move {
        match rx.recv().await {
            Ok(Ok(Some(path))) => menu.open(&service, &path, x as f64),
            Ok(Ok(None)) => {}
            Ok(Err(err)) => log_warn!("panel: 托盘操作失败: {err}"),
            Err(_) => log_warn!("panel: 托盘操作线程退出"),
        }
    });
}

/// Fcitx 的 StatusNotifierItem：Panel 自带输入法指示器，不重复显示。
fn is_ime_item(item: &TrayItem) -> bool {
    let id = item.id.to_lowercase();
    let service = item.service.to_lowercase();
    let icon = item.icon_name.to_lowercase();
    id == "fcitx"
        || service.contains("fcitx")
        || icon.starts_with("fcitx")
        || icon.contains("input-method")
}

/// 托盘图标：优先 IconName（可能是绝对路径），其次 IconPixmap，最后回退主题图标。
fn tray_image(item: &TrayItem) -> gtk::Image {
    let name = item.icon_name.as_str();
    if !name.is_empty() {
        if name.starts_with('/') {
            if let Ok(texture) = gtk::gdk::Texture::from_filename(name) {
                return image_from_texture(&texture);
            }
        } else {
            let theme = gtk::IconTheme::for_display(&gtk::gdk::Display::default().unwrap());
            if theme.has_icon(name) {
                let image = gtk::Image::from_icon_name(name);
                image.set_pixel_size(ICON_SIZE);
                return image;
            }
        }
    }

    if let Some(pixmap) = item.icon_pixmap.as_ref() {
        if let Some(texture) = argb_texture(pixmap) {
            return image_from_texture(&texture);
        }
    }

    themed_icon(
        &[
            "application-x-executable-symbolic",
            "application-x-executable",
        ],
        ICON_SIZE,
    )
}

/// StatusNotifier 的 IconPixmap 是 ARGB32（网络字节序），GdkTexture 要 RGBA。
fn argb_texture(pixmap: &IconPixmap) -> Option<gtk::gdk::Texture> {
    let width = pixmap.width as i32;
    let height = pixmap.height as i32;
    if width <= 0 || height <= 0 {
        return None;
    }
    let pixels = (width * height) as usize;
    let expected = pixels * 4;
    if pixmap.data.len() < expected {
        return None;
    }

    let mut rgba = Vec::with_capacity(expected);
    let (chunks, _) = pixmap.data.as_chunks::<4>();
    for pixel in chunks.iter().take(pixels) {
        rgba.extend_from_slice(&[pixel[1], pixel[2], pixel[3], pixel[0]]);
    }
    let bytes = glib::Bytes::from(&rgba[..]);
    let texture = gtk::gdk::MemoryTexture::new(
        width,
        height,
        gtk::gdk::MemoryFormat::R8g8b8a8,
        &bytes,
        (width * 4) as usize,
    );
    Some(texture.upcast())
}

fn image_from_texture(texture: &gtk::gdk::Texture) -> gtk::Image {
    let image = gtk::Image::from_paintable(Some(texture));
    image.set_pixel_size(ICON_SIZE);
    image
}

/// 把按钮中心换算成 Panel surface 坐标（Panel 贴屏幕左上角，等价于屏幕坐标）。
fn pointer_point(button: &gtk::Button, window: &gtk::Window) -> (i32, i32) {
    let center =
        gtk::graphene::Point::new(button.width() as f32 / 2.0, button.height() as f32 / 2.0);
    point_in_window(
        button.upcast_ref(),
        window,
        center.x() as f64,
        center.y() as f64,
    )
}

fn point_in_window(widget: &gtk::Widget, window: &gtk::Window, x: f64, y: f64) -> (i32, i32) {
    widget
        .compute_point(window, &gtk::graphene::Point::new(x as f32, y as f32))
        .map(|point| (point.x() as i32, point.y() as i32))
        .unwrap_or((0, 0))
}

// ── 系统状态 ────────────────────────────────────────────────────────

struct IndicatorsUi {
    container: gtk::Box,
    ime: gtk::Button,
    ime_label: gtk::Label,
    volume: gtk::Button,
    volume_icon: gtk::Image,
    network: gtk::Button,
    network_icon: gtk::Image,
    battery: gtk::Button,
    battery_icon: gtk::Image,
    battery_label: gtk::Label,
    notifications: gtk::Button,
    notifications_label: gtk::Label,
    state: Rc<RefCell<Indicators>>,
    /// 音量/输入法改动后，面板和控制中心一起重读。
    bus: StatusBus,
    /// start() 把接收端搬进读取线程；只能取一次。
    nudge_rx: Rc<RefCell<Option<std::sync::mpsc::Receiver<()>>>>,
}

impl Clone for IndicatorsUi {
    fn clone(&self) -> Self {
        Self {
            container: self.container.clone(),
            ime: self.ime.clone(),
            ime_label: self.ime_label.clone(),
            volume: self.volume.clone(),
            volume_icon: self.volume_icon.clone(),
            network: self.network.clone(),
            network_icon: self.network_icon.clone(),
            battery: self.battery.clone(),
            battery_icon: self.battery_icon.clone(),
            battery_label: self.battery_label.clone(),
            notifications: self.notifications.clone(),
            notifications_label: self.notifications_label.clone(),
            state: self.state.clone(),
            bus: self.bus.clone(),
            nudge_rx: self.nudge_rx.clone(),
        }
    }
}

impl IndicatorsUi {
    fn build(bus: StatusBus) -> Self {
        let container = gtk::Box::new(Orientation::Horizontal, 2);
        container.add_css_class("indicators");

        let (ime, ime_label) = text_button("indicator-button");
        ime.set_tooltip_text(Some("输入法"));
        container.append(&ime);

        let (volume, volume_icon) = icon_button("audio-volume-high-symbolic");
        volume.set_tooltip_text(Some("音量"));
        container.append(&volume);

        let (network, network_icon) = icon_button("network-wired-symbolic");
        network.set_tooltip_text(Some("网络"));
        container.append(&network);

        let (battery, battery_icon, battery_label) = icon_text_button(&["battery-good-symbolic"]);
        battery.set_visible(false);
        container.append(&battery);

        let (notifications, _notifications_icon, notifications_label) = icon_text_button(&[
            "device-notifier-symbolic",
            "preferences-system-notifications-symbolic",
            "dialog-information",
        ]);
        notifications.set_tooltip_text(Some("通知"));
        container.append(&notifications);

        let (nudge, nudge_rx) = std::sync::mpsc::channel();
        bus.register(nudge);
        let ui = Self {
            container,
            ime,
            ime_label,
            volume,
            volume_icon,
            network,
            network_icon,
            battery,
            battery_icon,
            battery_label,
            notifications,
            notifications_label,
            state: Rc::new(RefCell::new(Indicators::default())),
            bus,
            nudge_rx: Rc::new(RefCell::new(Some(nudge_rx))),
        };
        ui.connect_actions();
        ui
    }

    fn container(&self) -> &gtk::Box {
        &self.container
    }

    fn connect_actions(&self) {
        // 输入法：切换一次，稍后再读一遍反映真实状态。
        let ui = self.clone();
        self.ime.connect_clicked(move |_| {
            if let Err(err) = indicators::toggle_ime() {
                log_warn!("panel: 切换输入法失败: {err}");
            }
            ui.refresh_later();
        });

        // 音量：静音/取消静音。用显式 0/1，不用 wpctl 的 toggle。
        // 先乐观翻转图标，别让用户等一轮 wpctl/nmcli。
        let ui = self.clone();
        self.volume.connect_clicked(move |_| {
            let current = ui.state.borrow().volume.clone();
            if let Some(mut volume) = current {
                volume.muted = !volume.muted;
                ui.state.borrow_mut().volume = Some(volume.clone());
                ui.apply_volume(&volume);
                if let Err(err) = indicators::set_mute(volume.muted) {
                    log_warn!("panel: 设置静音失败: {err}");
                }
            }
            ui.refresh_later();
        });
    }

    /// 动作之后立刻补一次读数：轮询是 3s，点击后不该等那么久。
    /// 走 `StatusBus`，让控制中心也一起刷新。
    fn refresh_later(&self) {
        self.bus.nudge();
    }

    fn start(&self) {
        let (tx, rx) = async_channel::unbounded::<Indicators>();
        // 读取线程：每 3s 读一轮；收到 nudge 就提前读。
        // 读操作要 fork 3–4 个子进程（wpctl/nmcli/fcitx5-remote/makoctl），
        // 绝不能放主线程。
        let Some(nudge_rx) = self.nudge_rx.borrow_mut().take() else {
            return;
        };
        std::thread::spawn(move || loop {
            if tx.send_blocking(indicators::read()).is_err() {
                break;
            }
            match nudge_rx.recv_timeout(Duration::from_secs(3)) {
                // 点击后立刻读会和 `wpctl set-mute` 抢跑，读到旧值再把图标改回去，
                // 看起来就是“闪一下、过一会儿才变”。等一个短间隔再读。
                Ok(()) => std::thread::sleep(Duration::from_millis(150)),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            }
        });

        let ui = self.clone();
        glib::spawn_future_local(async move {
            while let Ok(snapshot) = rx.recv().await {
                ui.apply(&snapshot);
            }
        });
    }

    fn apply_volume(&self, volume: &Volume) {
        self.volume.set_visible(true);
        self.volume_icon.set_icon_name(Some(volume_icon(volume)));
        self.volume.set_tooltip_text(Some(&volume_tooltip(volume)));
    }

    fn apply(&self, snapshot: &Indicators) {
        *self.state.borrow_mut() = snapshot.clone();

        // 输入法：中文输入法显示“拼”，英文键盘显示“EN”，其他取前两个字。
        if let Some(ime) = &snapshot.ime {
            self.ime.set_visible(true);
            self.ime_label.set_text(&ime_short(&ime.name));
            self.ime
                .set_tooltip_text(Some(&format!("输入法：{}", ime.name)));
        } else {
            self.ime.set_visible(false);
        }

        if let Some(volume) = &snapshot.volume {
            self.apply_volume(volume);
        } else {
            self.volume.set_visible(false);
        }

        if let Some(network) = &snapshot.network {
            self.network.set_visible(true);
            self.network_icon.set_icon_name(Some(network_icon(network)));
            self.network
                .set_tooltip_text(Some(&network_tooltip(network)));
        } else {
            self.network.set_visible(false);
        }

        if let Some(battery) = &snapshot.battery {
            self.battery.set_visible(true);
            self.battery_icon.set_icon_name(Some(battery_icon(battery)));
            self.battery_label
                .set_text(&format!("{}%", battery.percent));
            self.battery.set_tooltip_text(Some(if battery.charging {
                "电池：充电中"
            } else {
                "电池"
            }));
        } else {
            self.battery.set_visible(false);
        }

        match snapshot.notifications {
            Some(count) if count > 0 => {
                self.notifications.set_visible(true);
                self.notifications_label.set_text(&count.to_string());
                self.notifications
                    .set_tooltip_text(Some(&format!("{count} 条通知")));
            }
            Some(_) => {
                self.notifications.set_visible(true);
                self.notifications_label.set_text("");
                self.notifications.set_tooltip_text(Some("通知"));
            }
            None => self.notifications.set_visible(false),
        }
    }
}

fn text_button(css: &str) -> (gtk::Button, gtk::Label) {
    let button = gtk::Button::new();
    button.add_css_class(css);
    let label = gtk::Label::new(None);
    label.add_css_class("indicator-text");
    button.set_child(Some(&label));
    (button, label)
}

fn icon_button(name: &str) -> (gtk::Button, gtk::Image) {
    let button = gtk::Button::new();
    button.add_css_class("indicator-button");
    let image = icon(name, ICON_SIZE);
    button.set_child(Some(&image));
    (button, image)
}

fn icon_text_button(candidates: &[&str]) -> (gtk::Button, gtk::Image, gtk::Label) {
    let button = gtk::Button::new();
    button.add_css_class("indicator-button");
    let row = gtk::Box::new(Orientation::Horizontal, 3);
    let image = themed_icon(candidates, ICON_SIZE);
    let label = gtk::Label::new(None);
    label.add_css_class("indicator-text");
    row.append(&image);
    row.append(&label);
    button.set_child(Some(&row));
    (button, image, label)
}

fn icon(name: &str, size: i32) -> gtk::Image {
    let image = gtk::Image::from_icon_name(name);
    image.set_pixel_size(size);
    image
}

/// 当前主题（Breeze）缺不少 Adwaita 的 symbolic 名字，逐个探测再回退，
/// 否则 GTK 会画 `image-missing`（Breeze 下是红圈斜杠）。
fn themed_icon(candidates: &[&str], size: i32) -> gtk::Image {
    let theme = gtk::gdk::Display::default().map(|display| gtk::IconTheme::for_display(&display));
    for name in candidates {
        if theme.as_ref().is_some_and(|theme| theme.has_icon(name)) {
            return icon(name, size);
        }
    }
    icon("image-missing", size)
}

fn ime_short(name: &str) -> String {
    if name.contains("pinyin") {
        "拼".to_string()
    } else if name.contains("keyboard") || name.contains("us") {
        "EN".to_string()
    } else {
        name.chars().take(2).collect()
    }
}

fn volume_icon(volume: &Volume) -> &'static str {
    if volume.muted || volume.percent == 0 {
        "audio-volume-muted-symbolic"
    } else if volume.percent < 34 {
        "audio-volume-low-symbolic"
    } else if volume.percent < 67 {
        "audio-volume-medium-symbolic"
    } else {
        "audio-volume-high-symbolic"
    }
}

fn volume_tooltip(volume: &Volume) -> String {
    if volume.muted {
        "音量：已静音".to_string()
    } else {
        format!("音量：{}%", volume.percent)
    }
}

fn network_icon(network: &Network) -> &'static str {
    if !network.connected {
        return "network-offline-symbolic";
    }
    match network.kind {
        NetworkKind::Wifi => "network-wireless-symbolic",
        NetworkKind::Ethernet => "network-wired-symbolic",
        NetworkKind::Other(_) => "network-wired-symbolic",
    }
}

fn network_tooltip(network: &Network) -> String {
    match &network.connection {
        Some(name) if network.connected => format!("网络：{name}"),
        _ => "网络：未连接".to_string(),
    }
}

fn battery_icon(battery: &yimi_shell_core::indicators::Battery) -> &'static str {
    if battery.charging {
        "battery-good-charging-symbolic"
    } else if battery.percent < 20 {
        "battery-caution-symbolic"
    } else if battery.percent < 60 {
        "battery-low-symbolic"
    } else {
        "battery-good-symbolic"
    }
}
