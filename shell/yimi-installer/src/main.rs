//! yimi-installer —— AppImage 安装器（类 macOS dmg）。
//!
//! 双击 `.AppImage` 由 MIME 处理程序拉起本程序；窗口显示应用名/来源，
//! 点“安装”或把 `.AppImage` 拖到窗口上，就解包安装到 `~/Applications/<id>.iapp`。
//! 默认不再就地运行 AppImage（文件管理器里“作为程序运行”仍然可用）。

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gtk::gio;
use gtk::glib;
use gtk::prelude::*;

use yimi_app_import::ImportedApp;

const APP_ID: &str = "dev.yimi.Installer";

fn main() -> glib::ExitCode {
    let app = gtk::Application::builder()
        .application_id(APP_ID)
        .flags(gio::ApplicationFlags::HANDLES_OPEN)
        .build();

    app.connect_startup(|_| {
        if let Some(display) = gtk::gdk::Display::default() {
            yimi_gtk::ThemeProvider::new(&display, yimi_gtk::Theme::Dark);
        }
        install_css();
    });
    app.connect_activate(|app| {
        open_window(app, None);
    });
    app.connect_open(|app, files, _| {
        for file in files {
            let path = file.path();
            if let Some(path) = path {
                open_window(app, Some(path));
            }
        }
    });

    app.run()
}

struct Installer {
    window: gtk::Window,
    source: RefCell<Option<PathBuf>>,
    name: gtk::Label,
    detail: gtk::Label,
    install_button: gtk::Button,
    open_launchpad: gtk::Button,
    status: gtk::Label,
    spinner: gtk::Spinner,
    busy: std::cell::Cell<bool>,
}

fn open_window(app: &gtk::Application, source: Option<PathBuf>) {
    let window = gtk::Window::builder()
        .application(app)
        .title("Yimi 安装器")
        .default_width(460)
        .default_height(300)
        .build();
    window.add_css_class("yimi-window");

    let root = gtk::Box::new(gtk::Orientation::Vertical, 10);
    root.add_css_class("installer-card");
    root.set_margin_top(18);
    root.set_margin_bottom(18);
    root.set_margin_start(18);
    root.set_margin_end(18);

    let header = gtk::Box::new(gtk::Orientation::Horizontal, 14);
    let icon = gtk::Image::from_icon_name("application-x-executable-symbolic");
    icon.set_pixel_size(56);
    icon.set_valign(gtk::Align::Start);
    header.append(&icon);

    let texts = gtk::Box::new(gtk::Orientation::Vertical, 3);
    let name = gtk::Label::new(None);
    name.add_css_class("installer-name");
    name.set_halign(gtk::Align::Start);
    name.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
    let detail = gtk::Label::new(None);
    detail.add_css_class("installer-detail");
    detail.set_halign(gtk::Align::Start);
    detail.set_wrap(true);
    texts.append(&name);
    texts.append(&detail);
    header.append(&texts);
    root.append(&header);

    let hint = gtk::Label::new(Some(
        "安装到 ~/Applications，之后可在启动台打开。也可以把 .AppImage 拖到这个窗口。",
    ));
    hint.add_css_class("installer-hint");
    hint.set_halign(gtk::Align::Start);
    hint.set_wrap(true);
    hint.set_xalign(0.0);
    root.append(&hint);

    let status = gtk::Label::new(None);
    status.add_css_class("installer-status");
    status.set_halign(gtk::Align::Start);
    status.set_xalign(0.0);
    status.set_wrap(true);
    root.append(&status);

    let spinner = gtk::Spinner::new();
    spinner.set_visible(false);
    spinner.set_halign(gtk::Align::Start);
    root.append(&spinner);

    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    buttons.set_halign(gtk::Align::End);
    buttons.set_valign(gtk::Align::End);
    buttons.set_vexpand(true);

    let open_launchpad = yimi_gtk::button("打开启动台", yimi_gtk::ButtonVariant::Secondary);
    open_launchpad.set_visible(false);
    buttons.append(&open_launchpad);

    let run_once = yimi_gtk::button("直接运行", yimi_gtk::ButtonVariant::Secondary);
    buttons.append(&run_once);

    let cancel = yimi_gtk::button("取消", yimi_gtk::ButtonVariant::Secondary);
    buttons.append(&cancel);

    let install_button = yimi_gtk::button("安装", yimi_gtk::ButtonVariant::Primary);
    buttons.append(&install_button);
    root.append(&buttons);

    window.set_child(Some(&root));

    let installer = Rc::new(Installer {
        window: window.clone(),
        source: RefCell::new(source),
        name,
        detail,
        install_button: install_button.clone(),
        open_launchpad: open_launchpad.clone(),
        status,
        spinner,
        busy: std::cell::Cell::new(false),
    });

    installer.render();

    {
        let this = Rc::clone(&installer);
        install_button.connect_clicked(move |_| this.install());
    }
    {
        let this = Rc::clone(&installer);
        open_launchpad.connect_clicked(move |_| {
            if let Err(err) = yimi_shell_launch("yimi-launchpad") {
                this.set_status(&format!("启动启动台失败: {err}"));
            }
            this.window.close();
        });
    }
    {
        let this = Rc::clone(&installer);
        run_once.connect_clicked(move |_| this.run_source());
    }
    {
        let this = Rc::clone(&installer);
        cancel.connect_clicked(move |_| this.window.close());
    }

    // 拖入 .AppImage 也能安装（dmg 式“拖一下”）。
    let drop_target = gtk::DropTarget::new(
        gtk::gdk::FileList::static_type(),
        gtk::gdk::DragAction::COPY,
    );
    let this = Rc::clone(&installer);
    drop_target.connect_drop(move |_, value, _, _| {
        let Ok(files) = value.get::<gtk::gdk::FileList>() else {
            return false;
        };
        let listed = files.files();
        let Some(file) = listed.first() else {
            return false;
        };
        let Some(path) = file.path() else {
            return false;
        };
        *this.source.borrow_mut() = Some(path);
        this.render();
        true
    });
    window.add_controller(drop_target);

    window.present();
}

impl Installer {
    fn render(&self) {
        let source = self.source.borrow().clone();
        match source {
            Some(path) => {
                let file_name = path
                    .file_name()
                    .map(|name| name.to_string_lossy().to_string())
                    .unwrap_or_else(|| path.display().to_string());
                self.name.set_text(&file_name);
                self.detail.set_text(&format!("来源：{}", path.display()));
                self.install_button.set_sensitive(true);
                self.set_status("");
            }
            None => {
                self.name.set_text("拖入 AppImage 安装");
                self.detail
                    .set_text("把 .AppImage 拖到这个窗口，或从文件管理器双击打开。");
                self.install_button.set_sensitive(false);
                self.set_status("");
            }
        }
        self.open_launchpad.set_visible(false);
    }

    fn install(self: &Rc<Self>) {
        if self.busy.get() {
            return;
        }
        let Some(source) = self.source.borrow().clone() else {
            return;
        };
        self.busy.set(true);
        self.install_button.set_sensitive(false);
        self.spinner.set_visible(true);
        self.spinner.start();
        self.set_status("正在解包安装…");

        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let result = yimi_app_import::import_appimage(&source, false);
            let _ = tx.send_blocking(result);
        });

        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            let result = rx.recv().await;
            this.busy.set(false);
            this.spinner.stop();
            this.spinner.set_visible(false);
            match result {
                Ok(Ok(app)) => this.on_installed(&app),
                Ok(Err(err)) => {
                    this.install_button.set_sensitive(true);
                    this.set_status(&format!("安装失败：{err}"));
                }
                Err(_) => {
                    this.install_button.set_sensitive(true);
                    this.set_status("安装失败：任务被中断");
                }
            }
        });
    }

    fn on_installed(&self, app: &ImportedApp) {
        let name = app
            .path
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_else(|| app.id.clone());
        self.set_status(&format!("已安装 {name}\n{}", app.path.display()));
        self.install_button.set_visible(false);
        self.open_launchpad.set_visible(true);
    }

    /// 手动“直接运行”：临时补执行位 -> 启动 -> 恢复权限（双击默认仍是安装）。
    fn run_source(self: &Rc<Self>) {
        let Some(source) = self.source.borrow().clone() else {
            return;
        };
        if let Err(err) = run_executable(&source) {
            self.set_status(&format!("启动失败：{err}"));
        } else {
            self.window.close();
        }
    }

    fn set_status(&self, text: &str) {
        self.status.set_text(text);
    }
}

fn run_executable(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::metadata(path)
        .map_err(|err| err.to_string())?
        .permissions()
        .mode();
    if mode & 0o111 == 0 {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode | 0o100))
            .map_err(|err| err.to_string())?;
    }
    let spawned = std::process::Command::new(path).spawn().map(|mut child| {
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    });
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode));
    spawned.map(|_| ()).map_err(|err| err.to_string())
}

fn yimi_shell_launch(program: &str) -> Result<(), String> {
    std::process::Command::new(program)
        .spawn()
        .map(|mut child| {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        })
        .map_err(|err| err.to_string())
}

fn install_css() {
    if let Some(settings) = gtk::Settings::default() {
        settings.set_gtk_application_prefer_dark_theme(true);
    }
    let provider = gtk::CssProvider::new();
    provider.load_from_string(include_str!("style.css"));
    if let Some(display) = gtk::gdk::Display::default() {
        gtk::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }
}

#[allow(dead_code)]
fn is_appimage(path: &Path) -> bool {
    path.file_name()
        .map(|name| {
            let name = name.to_string_lossy().to_lowercase();
            name.ends_with(".appimage")
        })
        .unwrap_or(false)
}
