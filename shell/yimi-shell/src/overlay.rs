//! 系统菜单与控制中心：两个独立的全屏透明 layer-shell overlay。
//!
//! 卡片不能放进 36px Panel 的 surface（会被裁掉），也不能用 `GtkPopover`
//! （在 layer-shell 上会创建 xdg_popup）。这里用 `Layer::Overlay` 全屏表面，
//! 卡片作为 `GtkOverlay` 的 overlay child，用 margin 定位。
//!
//! 打开时 surface 独占键盘（Escape / Tab / Enter 可用），关闭时退回 `None`，
//! 否则 Shell 会一直扣着键盘焦点。

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gtk::glib;
use gtk::prelude::*;
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};

use crate::status_bus::StatusBus;
use yimi_shell_core::indicators::{self, Indicators};
use yimi_shell_core::{log_warn, CompositorClient, PowerAction, SystemInfo};

struct Overlay {
    window: gtk::Window,
    card: gtk::Box,
    /// 打开时刷新内容（控制中心用它拉一次系统状态）。
    refresh: Option<Rc<dyn Fn()>>,
}

impl Overlay {
    fn set_open(&self, open: bool) {
        if open {
            // 先给键盘再显示：让 surface 一出现就能收到 Escape。
            self.window.set_keyboard_mode(KeyboardMode::Exclusive);
            self.window.set_visible(true);
            focus_first_button(&self.card);
            if let Some(refresh) = &self.refresh {
                refresh();
            }
        } else {
            hide_window(&self.window);
        }
    }

    fn hide(&self) {
        hide_window(&self.window);
    }
}

/// 关闭时一定把键盘模式退回 `None`，否则焦点会一直锁在透明表面上。
pub(crate) fn hide_window(window: &gtk::Window) {
    window.set_keyboard_mode(KeyboardMode::None);
    window.set_visible(false);
}

/// 把焦点放到卡片里第一个按钮；Tab 顺序就从这里开始。
pub(crate) fn focus_first_button(card: &gtk::Box) {
    if let Some(button) = card_buttons(card).first() {
        button.grab_focus();
    }
}

/// 卡片里的按钮（含一行内嵌的小按钮）。Tab 只在这些按钮之间移动。
fn card_buttons(card: &gtk::Box) -> Vec<gtk::Button> {
    let mut buttons = Vec::new();
    let mut child = card.first_child();
    while let Some(widget) = child {
        if let Some(button) = widget.downcast_ref::<gtk::Button>() {
            buttons.push(button.clone());
        } else if let Some(row) = widget.downcast_ref::<gtk::Box>() {
            let mut inner = row.first_child();
            while let Some(item) = inner {
                if let Some(button) = item.downcast_ref::<gtk::Button>() {
                    buttons.push(button.clone());
                }
                inner = item.next_sibling();
            }
        }
        child = widget.next_sibling();
    }
    buttons
}

/// 显式处理 Tab/Shift+Tab，不依赖 GTK 的焦点链（layer surface 上不可靠）。
pub(crate) fn focus_step(card: &gtk::Box, backwards: bool) {
    let buttons = card_buttons(card);
    if buttons.is_empty() {
        return;
    }
    let current = buttons.iter().position(|button| button.has_focus());
    let next = match (current, backwards) {
        (Some(index), false) => (index + 1) % buttons.len(),
        (Some(index), true) => (index + buttons.len() - 1) % buttons.len(),
        (None, _) => 0,
    };
    buttons[next].grab_focus();
}

pub struct Overlays {
    menu: Overlay,
    control: Overlay,
}

impl Overlays {
    pub fn build(
        app: &gtk::Application,
        client: Arc<dyn CompositorClient>,
        bus: StatusBus,
    ) -> Rc<Self> {
        let compositor = client
            .version()
            .unwrap_or_else(|_| "niri（版本未知）".to_string());

        let menu = build_overlay(app, "yimi-system-menu", "system-menu-card", 260, false);
        fill_system_menu(&menu.card, &compositor);

        let mut control =
            build_overlay(app, "yimi-control-center", "control-center-card", 286, true);
        let refresh = fill_control_center(&control.card, bus, client);
        control.refresh = Some(refresh);

        Rc::new(Self { menu, control })
    }

    /// 同一个时间只开一个；再点同一个按钮就是关闭。
    pub fn toggle_system_menu(&self) {
        let open = self.menu.window.is_visible();
        self.hide_all();
        if !open {
            self.menu.set_open(true);
        }
    }

    pub fn toggle_control_center(&self) {
        let open = self.control.window.is_visible();
        self.hide_all();
        if !open {
            self.control.set_open(true);
        }
    }

    pub fn hide_all(&self) {
        self.menu.hide();
        self.control.hide();
    }
}

fn build_overlay(
    app: &gtk::Application,
    namespace: &str,
    card_css: &str,
    card_width: i32,
    anchor_end: bool,
) -> Overlay {
    let window = gtk::Window::builder()
        .application(app)
        .title(namespace)
        .build();
    window.add_css_class("overlay-window");
    window.init_layer_shell();
    window.set_namespace(Some(namespace));
    window.set_layer(Layer::Overlay);
    for edge in [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right] {
        window.set_anchor(edge, true);
    }
    // -1：忽略 Panel/Dock 的 exclusive zone，surface 覆盖整个输出。
    // 否则 niri 会把 Overlay 层排到 36px 顶栏下面，遮罩点不到顶栏。
    window.set_exclusive_zone(-1);
    window.set_keyboard_mode(KeyboardMode::None);

    // 透明的点击遮罩：占满整个屏幕，点空白处关闭。
    let catcher = gtk::Box::new(gtk::Orientation::Vertical, 0);
    catcher.add_css_class("overlay-catcher");
    catcher.set_hexpand(true);
    catcher.set_vexpand(true);
    catcher.set_can_focus(false);

    let card = gtk::Box::new(gtk::Orientation::Vertical, 6);
    card.add_css_class("overlay-card");
    card.add_css_class(card_css);
    card.set_valign(gtk::Align::Start);
    // 与 Tauri Shell 一致：卡片顶在 Panel 下方，不被 36px 顶栏盖住。
    card.set_margin_top(44);
    if anchor_end {
        card.set_halign(gtk::Align::End);
        card.set_margin_end(14);
    } else {
        card.set_halign(gtk::Align::Start);
        card.set_margin_start(14);
    }
    card.set_size_request(card_width, -1);

    let root = gtk::Overlay::new();
    root.set_child(Some(&catcher));
    root.add_overlay(&card);
    window.set_child(Some(&root));

    window.set_visible(false);

    let overlay = Overlay {
        window: window.clone(),
        card: card.clone(),
        refresh: None,
    };

    // 点击遮罩关闭卡片；卡片在 overlay child 层，点卡片不会落到遮罩上。
    let gesture = gtk::GestureClick::new();
    gesture.set_button(0);
    let target = overlay.window.clone();
    gesture.connect_released(move |_, _, _, _| hide_window(&target));
    catcher.add_controller(gesture);

    // Capture 阶段先拿键：Escape 关闭、Tab/Shift+Tab 在卡片按钮间移动。
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let target = overlay.window.clone();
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

    overlay
}

fn set_button_text(button: &gtk::Button, text: &str) {
    if let Some(label) = button.child().and_downcast::<gtk::Label>() {
        label.set_text(text);
    }
}

fn fill_system_menu(card: &gtk::Box, compositor: &str) {
    let info = SystemInfo::collect();

    let title = gtk::Label::new(Some("Yimi Desktop"));
    title.add_css_class("card-title");
    title.set_halign(gtk::Align::Start);
    card.append(&title);

    let subtitle = gtk::Label::new(Some(&info.os_name));
    subtitle.add_css_class("card-subtitle");
    subtitle.set_halign(gtk::Align::Start);
    card.append(&subtitle);

    for (key, value) in [
        ("内核", info.kernel.as_str()),
        ("会话", info.session.as_str()),
        ("合成器", compositor),
    ] {
        let row = kv_row(key, value);
        card.append(&row);
    }

    let separator = gtk::Separator::new(gtk::Orientation::Horizontal);
    separator.add_css_class("card-separator");
    card.append(&separator);

    // 系统信息已在上面，这里只放会改变会话的动作。
    let logout = power_button(PowerAction::Logout);
    let restart = power_button(PowerAction::Reboot);
    let shutdown = power_button(PowerAction::Shutdown);
    for button in [logout, restart, shutdown] {
        button.set_halign(gtk::Align::Fill);
        card.append(&button);
    }
}

type Refresh = Rc<dyn Fn()>;

struct QuickControls {
    volume_value: gtk::Label,
    volume_button: gtk::Button,
    ime_value: gtk::Label,
    ime_button: gtk::Button,
    network_value: gtk::Label,
    notifications_value: gtk::Label,
    muted: Rc<Cell<bool>>,
}

impl Clone for QuickControls {
    fn clone(&self) -> Self {
        Self {
            volume_value: self.volume_value.clone(),
            volume_button: self.volume_button.clone(),
            ime_value: self.ime_value.clone(),
            ime_button: self.ime_button.clone(),
            network_value: self.network_value.clone(),
            notifications_value: self.notifications_value.clone(),
            muted: self.muted.clone(),
        }
    }
}

impl QuickControls {
    fn apply(&self, snapshot: &Indicators) {
        match &snapshot.volume {
            Some(volume) => {
                self.muted.set(volume.muted);
                let text = if volume.muted {
                    format!("{}%（已静音）", volume.percent)
                } else {
                    format!("{}%", volume.percent)
                };
                self.volume_value.set_text(&text);
                self.volume_button.set_label(if volume.muted {
                    "取消静音"
                } else {
                    "静音"
                });
                self.volume_button.set_sensitive(true);
            }
            None => {
                self.volume_value.set_text("无音频设备");
                self.volume_button.set_sensitive(false);
            }
        }

        match &snapshot.ime {
            Some(ime) => {
                self.ime_value.set_text(&ime_display(&ime.name));
                self.ime_button.set_sensitive(true);
            }
            None => {
                self.ime_value.set_text("不可用");
                self.ime_button.set_sensitive(false);
            }
        }

        match &snapshot.network {
            Some(network) => {
                let fallback = match network.kind {
                    yimi_shell_core::indicators::NetworkKind::Wifi => "无线",
                    yimi_shell_core::indicators::NetworkKind::Ethernet => "有线",
                    yimi_shell_core::indicators::NetworkKind::Other(_) => "已连接",
                };
                let text = network.connection.as_deref().unwrap_or(fallback);
                self.network_value.set_text(text);
            }
            None => self.network_value.set_text("未连接"),
        }

        match snapshot.notifications {
            Some(count) => self.notifications_value.set_text(&format!("{count} 条")),
            None => self.notifications_value.set_text("不可用"),
        }
    }
}

fn ime_display(name: &str) -> String {
    match name {
        "pinyin" => "拼音".to_string(),
        "keyboard-us" | "keyboard" => "英文".to_string(),
        other => other.to_string(),
    }
}

fn value_label(text: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    label.add_css_class("card-value");
    label.set_halign(gtk::Align::Start);
    label.set_hexpand(true);
    label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    label.set_max_width_chars(18);
    label
}

fn action_button(text: &str) -> gtk::Button {
    let button = gtk::Button::with_label(text);
    button.add_css_class("card-action");
    button
}

fn kv_row_with(key: &str, value: &gtk::Label, action: Option<&gtk::Button>) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    row.add_css_class("card-kv");
    let key_label = gtk::Label::new(Some(key));
    key_label.add_css_class("card-key");
    key_label.set_halign(gtk::Align::Start);
    key_label.set_width_chars(6);
    row.append(&key_label);
    row.append(value);
    if let Some(button) = action {
        row.append(button);
    }
    row
}

/// 控制中心只放“现在就能用”的快捷控制与状态，电源动作统一在左上角系统菜单。
fn fill_control_center(
    card: &gtk::Box,
    bus: StatusBus,
    client: Arc<dyn CompositorClient>,
) -> Refresh {
    let title = gtk::Label::new(Some("控制中心"));
    title.add_css_class("card-title");
    title.set_halign(gtk::Align::Start);
    card.append(&title);

    let hint = gtk::Label::new(Some("设备"));
    hint.add_css_class("card-section");
    hint.set_halign(gtk::Align::Start);
    card.append(&hint);

    let volume_value = value_label("读取中…");
    let volume_button = action_button("静音");
    card.append(&kv_row_with("音量", &volume_value, Some(&volume_button)));

    let ime_value = value_label("读取中…");
    let ime_button = action_button("切换");
    card.append(&kv_row_with("输入法", &ime_value, Some(&ime_button)));

    let network_value = value_label("读取中…");
    card.append(&kv_row_with("网络", &network_value, None));

    let notifications_value = value_label("读取中…");
    card.append(&kv_row_with("通知", &notifications_value, None));

    let separator = gtk::Separator::new(gtk::Orientation::Horizontal);
    separator.add_css_class("card-separator");
    card.append(&separator);

    let settings = gtk::Button::with_label("打开设置");
    settings.add_css_class("card-button");
    settings.set_halign(gtk::Align::Fill);
    let settings_client = Arc::clone(&client);
    settings.connect_clicked(move |_| {
        let token = settings_client.activation_token().ok().flatten();
        if let Err(err) =
            yimi_shell_core::spawn_process_with_token("yimi-settings", &[], token.as_deref())
        {
            log_warn!("overlay: 打开设置失败: {err}");
        }
    });
    card.append(&settings);

    let controls = QuickControls {
        volume_value,
        volume_button: volume_button.clone(),
        ime_value,
        ime_button: ime_button.clone(),
        network_value,
        notifications_value,
        muted: Rc::new(Cell::new(false)),
    };

    // 读取线程常驻：打开控制中心时 nudge 一次，只在这里 fork 子进程。
    let (nudge_tx, nudge_rx) = std::sync::mpsc::channel::<()>();
    bus.register(nudge_tx.clone());
    let (snapshot_tx, snapshot_rx) = async_channel::unbounded::<Indicators>();
    std::thread::spawn(move || loop {
        if nudge_rx.recv().is_err() {
            break;
        }
        // 和 Panel 一样：等 `wpctl set-mute` 落地再读，否则会把状态改回旧值。
        std::thread::sleep(Duration::from_millis(150));
        if snapshot_tx.send_blocking(indicators::read()).is_err() {
            break;
        }
    });

    let controls_main = controls.clone();
    glib::spawn_future_local(async move {
        while let Ok(snapshot) = snapshot_rx.recv().await {
            controls_main.apply(&snapshot);
        }
    });

    let refresh: Refresh = Rc::new(move || {
        bus.nudge();
    });

    {
        let controls = controls.clone();
        let refresh = refresh.clone();
        volume_button.connect_clicked(move |_| {
            let muted = !controls.muted.get();
            controls.muted.set(muted);
            if let Err(err) = indicators::set_mute(muted) {
                log_warn!("overlay: 设置静音失败: {err}");
            }
            refresh();
        });
    }

    {
        let refresh = refresh.clone();
        ime_button.connect_clicked(move |_| {
            if let Err(err) = indicators::toggle_ime() {
                log_warn!("overlay: 切换输入法失败: {err}");
            }
            refresh();
        });
    }

    let initial = refresh.clone();
    initial();
    refresh
}

fn kv_row(key: &str, value: &str) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    row.add_css_class("card-kv");
    let key_label = gtk::Label::new(Some(key));
    key_label.add_css_class("card-key");
    key_label.set_halign(gtk::Align::Start);
    key_label.set_width_chars(6);
    let value_label = gtk::Label::new(Some(value));
    value_label.add_css_class("card-value");
    value_label.set_halign(gtk::Align::Start);
    value_label.set_hexpand(true);
    value_label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    value_label.set_max_width_chars(26);
    value_label.set_tooltip_text(Some(value));
    row.append(&key_label);
    row.append(&value_label);
    row
}

/// 重启/关机需要点两次：第一次把按钮变成“再点一次确认”，4 秒后自动复位。
fn power_button(action: PowerAction) -> gtk::Button {
    let button = gtk::Button::new();
    let label = gtk::Label::new(Some(action.label()));
    label.set_halign(gtk::Align::Start);
    label.set_xalign(0.0);
    button.set_child(Some(&label));
    button.add_css_class("card-button");
    if matches!(action, PowerAction::Reboot | PowerAction::Shutdown) {
        button.add_css_class("danger");
    }

    let needs_confirm = !matches!(action, PowerAction::Logout);
    let armed = Rc::new(Cell::new(false));
    let armed_next = armed.clone();
    button.connect_clicked(move |button| {
        if needs_confirm && !armed_next.replace(true) {
            set_button_text(button, &format!("再点一次确认{}", action.label()));
            button.add_css_class("armed");
            let button = button.clone();
            let armed = armed_next.clone();
            glib::timeout_add_seconds_local_once(4, move || {
                if armed.replace(false) {
                    set_button_text(&button, action.label());
                    button.remove_css_class("armed");
                }
            });
            return;
        }
        if let Err(err) = action.run() {
            log_warn!("overlay: {} 失败: {err}", action.label());
        }
    });

    button
}
