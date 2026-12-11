//! yimi-shell —— Yimi 桌面原生 Shell。
//!
//! 一个常驻进程承载这些 layer-shell 表面：
//! - Panel：顶部 36px，菜单/工作区/标题/托盘/系统状态/时钟；
//! - Dock：底部居中 56px，固定项 + 运行项 + 回收站；
//! - 系统菜单与控制中心：两个独立的全屏透明 overlay。
//!
//! 与合成器、系统状态、托盘有关的逻辑都在 `yimi-shell-core`；
//! 这里只做 GTK 组装，不直接调用 `niri msg`/`wpctl` 之类的子进程。

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use gtk::glib;
use gtk::prelude::*;

use yimi_shell_core::{compositor_from_env, log_info, CompositorClient};

mod dock;
mod dock_menu;
mod monitors;
mod overlay;
mod panel;
mod status_bus;
mod tray_menu;
mod wallpaper;

use crate::overlay::Overlays;
use crate::status_bus::StatusBus;
use crate::tray_menu::TrayMenu;

const APP_ID: &str = "dev.yimi.Shell";

fn main() -> glib::ExitCode {
    if std::env::args().any(|arg| arg == "--wallpaper-only") {
        return wallpaper::run_only();
    }
    let started = Instant::now();

    // 默认（唯一）模式：第二次启动只会激活已有实例，
    // 不会在同一个会话里叠出第二块 Panel/Dock。
    let app = gtk::Application::builder().application_id(APP_ID).build();

    // 第二个实例只会触发 activate；只重新 present Panel/Dock，
    // 绝不能遍历 app.windows()，否则会把两个 overlay 和菜单窗口一起弹出来。
    let built = Rc::new(Cell::new(false));
    let surfaces: Rc<RefCell<Option<(gtk::Window, gtk::Window)>>> = Rc::new(RefCell::new(None));

    app.connect_activate(move |app| {
        if built.replace(true) {
            if let Some((panel, dock)) = surfaces.borrow().as_ref() {
                panel.present();
                dock.present();
            }
            return;
        }

        install_css();
        wallpaper::build(app).present();

        let client: Arc<dyn CompositorClient> = compositor_from_env();
        let bus = StatusBus::new();
        let overlays = Overlays::build(app, Arc::clone(&client), bus.clone());
        let tray_menu = TrayMenu::build();
        let dock = dock::build(app, Arc::clone(&client));
        let panel = panel::build(app, client, overlays, tray_menu, bus);
        surfaces.replace(Some((panel.clone(), dock.clone())));

        // 两个常驻 surface 都 map 之后才算启动完成；指标直接打到 stdout，便于录制。
        let mapped = Rc::new(Cell::new(0u32));
        for (name, window) in [("panel", &panel), ("dock", &dock)] {
            let mapped = mapped.clone();
            window.connect_map(move |_| {
                let ms = started.elapsed().as_secs_f64() * 1000.0;
                let count = mapped.get() + 1;
                mapped.set(count);
                println!("[yimi-shell] {name} mapped in {ms:.0} ms");
                if count == 2 {
                    println!("[yimi-shell] startup complete in {ms:.0} ms");
                }
            });
        }

        panel.present();
        dock.present();

        // 托盘与系统状态由 Panel 在首帧后自己启动（见 panel.rs 的 connect_map），
        // 这里只留一条总览日志。
        glib::idle_add_local_once(|| log_info!("shell surfaces ready"));
    });

    app.run()
}

fn install_css() {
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
