//! 托盘右键菜单：把 `com.canonical.dbusmenu` 的菜单树渲染成 layer-shell 卡片。
//!
//! 不能在 36px Panel 表面里放 `GtkPopover`（会被 surface 裁掉，而且
//! layer-shell 上的 xdg_popup 不可靠），所以这里和系统菜单一样，用一块
//! 全屏透明 Overlay 表面，卡片按托盘图标的屏幕坐标定位。

use std::cell::RefCell;
use std::rc::Rc;

use gtk::glib;
use gtk::prelude::*;
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use yimi_shell_core::menu::{self, MenuNode};
use yimi_shell_core::{log_info, log_warn};

use crate::overlay::{focus_first_button, focus_step, hide_window};

const CARD_WIDTH: i32 = 260;
const CARD_TOP: i32 = 40;
const CARD_MAX_HEIGHT: i32 = 520;

pub struct TrayMenu {
    window: gtk::Window,
    card: gtk::Box,
    list: gtk::Box,
    service: Rc<RefCell<String>>,
    path: Rc<RefCell<String>>,
    stack: Rc<RefCell<Vec<MenuNode>>>,
}

impl TrayMenu {
    pub fn build() -> Rc<Self> {
        let window = gtk::Window::new();
        window.add_css_class("overlay-window");
        window.init_layer_shell();
        window.set_namespace(Some("yimi-tray-menu"));
        window.set_title(Some("Yimi Tray Menu"));
        window.set_layer(Layer::Overlay);
        for edge in [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right] {
            window.set_anchor(edge, true);
        }
        // 和系统菜单一样：-1 才能覆盖整个输出（含 Panel/Dock 的 exclusive zone）。
        window.set_exclusive_zone(-1);
        window.set_keyboard_mode(KeyboardMode::None);

        let catcher = gtk::Box::new(gtk::Orientation::Vertical, 0);
        catcher.add_css_class("overlay-catcher");
        catcher.set_hexpand(true);
        catcher.set_vexpand(true);
        catcher.set_can_focus(false);

        let card = gtk::Box::new(gtk::Orientation::Vertical, 4);
        card.add_css_class("overlay-card");
        card.add_css_class("tray-menu-card");
        card.set_halign(gtk::Align::Start);
        card.set_valign(gtk::Align::Start);
        card.set_margin_top(CARD_TOP);
        card.set_margin_start(14);
        card.set_size_request(CARD_WIDTH, -1);

        let list = gtk::Box::new(gtk::Orientation::Vertical, 1);
        list.add_css_class("tray-menu-list");

        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vscrollbar_policy(gtk::PolicyType::Automatic)
            .propagate_natural_height(true)
            .max_content_height(CARD_MAX_HEIGHT)
            .child(&list)
            .build();
        card.append(&scroller);

        let root = gtk::Overlay::new();
        root.set_child(Some(&catcher));
        root.add_overlay(&card);
        window.set_child(Some(&root));
        window.set_visible(false);

        let menu = Rc::new(Self {
            window: window.clone(),
            card: card.clone(),
            list,
            service: Rc::new(RefCell::new(String::new())),
            path: Rc::new(RefCell::new(String::new())),
            stack: Rc::new(RefCell::new(Vec::new())),
        });

        let gesture = gtk::GestureClick::new();
        gesture.set_button(0);
        let target = window.clone();
        gesture.connect_released(move |_, _, _, _| hide_window(&target));
        catcher.add_controller(gesture);

        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let target = window.clone();
        let card_keys = card.clone();
        keys.connect_key_pressed(move |_, key, _, _| match key {
            gtk::gdk::Key::Escape => {
                hide_window(&target);
                glib::Propagation::Stop
            }
            gtk::gdk::Key::Tab => {
                focus_step(&card_keys, false);
                glib::Propagation::Stop
            }
            gtk::gdk::Key::ISO_Left_Tab => {
                focus_step(&card_keys, true);
                glib::Propagation::Stop
            }
            _ => glib::Propagation::Proceed,
        });
        window.add_controller(keys);

        menu
    }

    /// 在托盘图标的屏幕坐标 `x` 处打开；菜单异步读取，失败只记日志。
    pub fn open(self: &Rc<Self>, service: &str, path: &str, x: f64) {
        log_info!("tray menu open: {service} {path} x={x:.0}");
        *self.service.borrow_mut() = service.to_string();
        *self.path.borrow_mut() = path.to_string();
        self.stack.borrow_mut().clear();
        self.rebuild();
        self.place(x);

        self.window.set_keyboard_mode(KeyboardMode::Exclusive);
        self.window.set_visible(true);

        let (tx, rx) = async_channel::bounded(1);
        let service = service.to_string();
        let path = path.to_string();
        std::thread::spawn(move || {
            let _ = tx.send_blocking(menu::fetch(&service, &path));
        });

        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            match rx.recv().await {
                Ok(Ok(root)) => {
                    let count = root.visible_children().len();
                    this.stack.borrow_mut().push(root);
                    this.rebuild();
                    log_info!("tray menu: {} 项", count);
                }
                Ok(Err(err)) => {
                    log_warn!("tray menu: 读取失败: {err}");
                    hide_window(&this.window);
                }
                Err(_) => hide_window(&this.window),
            }
        });
    }

    fn place(&self, x: f64) {
        let screen_width = gtk::gdk::Display::default()
            .and_then(|display| display.monitors().item(0))
            .and_downcast::<gtk::gdk::Monitor>()
            .map(|monitor| monitor.geometry().width())
            .unwrap_or(1920);
        let max_start = (screen_width - CARD_WIDTH - 8).max(8);
        let start = ((x - 12.0).round() as i32).clamp(8, max_start);
        self.card.set_margin_start(start);
    }

    fn hide(&self) {
        hide_window(&self.window);
    }

    fn rebuild(self: &Rc<Self>) {
        while let Some(child) = self.list.first_child() {
            self.list.remove(&child);
        }

        let current = self.stack.borrow().last().cloned();
        let Some(current) = current else { return };

        let depth = self.stack.borrow().len();
        if depth > 1 {
            let back = menu_button("← 返回", false);
            let this = Rc::downgrade(self);
            back.connect_clicked(move |_| {
                let Some(this) = this.upgrade() else { return };
                this.stack.borrow_mut().pop();
                this.rebuild();
            });
            self.list.append(&back);
        }

        for child in current.visible_children() {
            if child.separator {
                let line = gtk::Separator::new(gtk::Orientation::Horizontal);
                line.add_css_class("tray-menu-separator");
                self.list.append(&line);
                continue;
            }

            let check = child.toggle_state == 1;
            let label = if check {
                format!("✓ {}", child.label)
            } else if child.label.is_empty() {
                "（无标题）".to_string()
            } else {
                child.label.clone()
            };
            let submenu = child.has_submenu();
            let text = if submenu {
                format!("{label}   ▸")
            } else {
                label
            };

            let button = menu_button(&text, child.enabled);
            let this = Rc::downgrade(self);
            button.connect_clicked(move |_| {
                let Some(this) = this.upgrade() else { return };
                if submenu {
                    this.stack.borrow_mut().push(child.clone());
                    this.rebuild();
                    focus_first_button(&this.card);
                    return;
                }
                let service = this.service.borrow().clone();
                let path = this.path.borrow().clone();
                let id = child.id;
                std::thread::spawn(move || {
                    if let Err(err) = menu::clicked(&service, &path, id) {
                        log_warn!("tray menu: 点击失败: {err}");
                    }
                });
                this.hide();
            });
            self.list.append(&button);
        }

        focus_first_button(&self.card);
    }
}

fn menu_button(text: &str, enabled: bool) -> gtk::Button {
    let button = gtk::Button::new();
    button.add_css_class("tray-menu-item");
    let label = gtk::Label::new(Some(text));
    label.set_xalign(0.0);
    label.set_hexpand(true);
    label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    label.set_max_width_chars(30);
    button.set_child(Some(&label));
    button.set_sensitive(enabled);
    button
}
