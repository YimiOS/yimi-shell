//! Dock 右键菜单：全屏透明 Overlay 表面上的小卡片。
//!
//! 和托盘菜单同样的理由：不能在 56px Dock 表面里建 `GtkPopover`。
//! 卡片贴在 Dock 上沿，点空白或 Escape 关闭。

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use gtk::glib;
use gtk::prelude::*;
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};

use yimi_shell_core::{log_warn, CompositorClient};

use crate::overlay::{focus_first_button, focus_step, hide_window};

const CARD_WIDTH: i32 = 190;
const CARD_BOTTOM: i32 = 76;

/// Dock 菜单里的一项。
#[derive(Clone)]
pub enum DockAction {
    Focus(u64),
    LaunchProgram(&'static str),
    LaunchId(String),
    Pin(String),
    Unpin(String),
    CloseWindow(u64),
}

pub struct DockMenu {
    window: gtk::Window,
    card: gtk::Box,
    list: gtk::Box,
    refresh: RefCell<Option<Rc<dyn Fn()>>>,
    client: Arc<dyn CompositorClient>,
}

impl DockMenu {
    pub fn build(client: Arc<dyn CompositorClient>) -> Rc<Self> {
        let window = gtk::Window::new();
        window.add_css_class("overlay-window");
        window.init_layer_shell();
        window.set_namespace(Some("yimi-dock-menu"));
        window.set_title(Some("Yimi Dock Menu"));
        window.set_layer(Layer::Overlay);
        for edge in [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right] {
            window.set_anchor(edge, true);
        }
        window.set_exclusive_zone(-1);
        window.set_keyboard_mode(KeyboardMode::None);

        let catcher = gtk::Box::new(gtk::Orientation::Vertical, 0);
        catcher.add_css_class("overlay-catcher");
        catcher.set_hexpand(true);
        catcher.set_vexpand(true);
        catcher.set_can_focus(false);

        let card = gtk::Box::new(gtk::Orientation::Vertical, 1);
        card.add_css_class("overlay-card");
        card.add_css_class("dock-menu-card");
        card.set_halign(gtk::Align::Start);
        card.set_valign(gtk::Align::End);
        card.set_margin_bottom(CARD_BOTTOM);
        card.set_margin_start(14);
        card.set_size_request(CARD_WIDTH, -1);

        let list = gtk::Box::new(gtk::Orientation::Vertical, 1);
        card.append(&list);

        let root = gtk::Overlay::new();
        root.set_child(Some(&catcher));
        root.add_overlay(&card);
        window.set_child(Some(&root));
        window.set_visible(false);

        let menu = Rc::new(Self {
            window: window.clone(),
            card: card.clone(),
            list,
            refresh: RefCell::new(None),
            client,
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

    /// 固定项变化后通知 Dock 重画。
    pub fn set_refresh(&self, callback: Rc<dyn Fn()>) {
        *self.refresh.borrow_mut() = Some(callback);
    }

    /// 在屏幕坐标 `x` 处、Dock 上沿打开；`entries` 是 (文案, 动作)。
    pub fn open(self: &Rc<Self>, x: f64, entries: Vec<(String, DockAction)>) {
        while let Some(child) = self.list.first_child() {
            self.list.remove(&child);
        }

        let screen_width = gtk::gdk::Display::default()
            .and_then(|display| display.monitors().item(0))
            .and_downcast::<gtk::gdk::Monitor>()
            .map(|monitor| monitor.geometry().width())
            .unwrap_or(1920);
        let max_start = (screen_width - CARD_WIDTH - 8).max(8);
        let start = ((x - (CARD_WIDTH as f64) / 2.0).round() as i32).clamp(8, max_start);
        self.card.set_margin_start(start);

        for (label, action) in entries {
            let button = gtk::Button::new();
            button.add_css_class("tray-menu-item");
            button.set_halign(gtk::Align::Fill);
            let text = gtk::Label::new(Some(&label));
            text.set_halign(gtk::Align::Start);
            text.set_xalign(0.0);
            button.set_child(Some(&text));

            let this = Rc::downgrade(self);
            button.connect_clicked(move |_| {
                let Some(this) = this.upgrade() else { return };
                this.hide();
                this.run_action(&action);
                let refresh = this.refresh.borrow().clone();
                if let Some(refresh) = refresh {
                    refresh();
                }
            });
            self.list.append(&button);
        }

        self.window.set_keyboard_mode(KeyboardMode::Exclusive);
        self.window.set_visible(true);
        focus_first_button(&self.card);
    }

    fn hide(&self) {
        hide_window(&self.window);
    }
}

impl DockMenu {
    fn run_action(&self, action: &DockAction) {
        match action {
            DockAction::Focus(id) => {
                if let Err(err) = self.client.focus_window(*id) {
                    log_warn!("dock: 聚焦窗口 {id} 失败: {err}");
                }
            }
            DockAction::LaunchProgram(program) => {
                let token = self.client.activation_token().ok().flatten();
                if let Err(err) =
                    yimi_shell_core::spawn_process_with_token(program, &[], token.as_deref())
                {
                    log_warn!("dock: 启动 {program} 失败: {err}");
                }
            }
            DockAction::LaunchId(id) => {
                let token = self.client.activation_token().ok().flatten();
                if let Err(err) = yimi_shell_core::apps::launch_id_with_token(id, token.as_deref())
                {
                    log_warn!("dock: 启动 {id} 失败: {err}");
                }
            }
            DockAction::Pin(id) => {
                if let Err(err) = yimi_shell_core::dock::pin(id) {
                    log_warn!("dock: 固定 {id} 失败: {err}");
                }
            }
            DockAction::Unpin(id) => {
                if let Err(err) = yimi_shell_core::dock::unpin(id) {
                    log_warn!("dock: 移除 {id} 失败: {err}");
                }
            }
            DockAction::CloseWindow(id) => {
                if let Err(err) = self.client.close_window(*id) {
                    log_warn!("dock: 关闭窗口 {id} 失败: {err}");
                }
            }
        }
    }
}
