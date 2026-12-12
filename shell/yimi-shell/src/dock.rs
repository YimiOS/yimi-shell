//! 底部 Dock：左侧固定项、中间运行项、右侧回收站。
//!
//! 布局与冻结的 Tauri Dock 对齐：底部居中、56px 高、exclusive zone 68、
//! 宽度随内容在 340–900 之间变化。真实图标优先用应用目录里的图标
//! （`GdkTexture` / `GtkIconTheme` 直接加载，不做 base64），找不到才回退主题图标。
//!
//! 右键菜单不在 56px 表面里建 `GtkPopover`，而是交给 `dock_menu` 的独立 overlay。

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gtk::glib;
use gtk::prelude::*;
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use yimi_shell_core::apps::{self, AppEntry};
use yimi_shell_core::dock as store;
use yimi_shell_core::Window as CompositorWindow;
use yimi_shell_core::{log_info, log_warn, CompositorClient, Event};

use crate::dock_menu::{DockAction, DockMenu};

const DOCK_HEIGHT: i32 = 56;
const DOCK_MARGIN_BOTTOM: i32 = 12;
const DOCK_EXCLUSIVE_ZONE: i32 = 68;
const MIN_WIDTH: i32 = 340;
const MAX_WIDTH: i32 = 900;
const BUTTON_SIZE: i32 = 40;
const ICON_SIZE: i32 = 24;
const GAP: i32 = 6;
const PADDING: i32 = 24;

struct Builtin {
    label: &'static str,
    icon: &'static str,
    app_ids: &'static [&'static str],
    program: &'static str,
    /// 优先用这个应用包/desktop 条目的真实图标（与 Launchpad 保持一致）。
    preferred_id: Option<&'static str>,
}

static BUILTINS: &[Builtin] = &[
    Builtin {
        label: "启动台",
        icon: "view-app-grid-symbolic",
        app_ids: &["yimi-launchpad", "launchpad"],
        program: "yimi-launchpad",
        preferred_id: None,
    },
    Builtin {
        label: "搜索",
        icon: "system-search-symbolic",
        app_ids: &["yimi-search", "yimi-launcher"],
        program: "yimi-search",
        preferred_id: None,
    },
    Builtin {
        label: "终端",
        icon: "utilities-terminal-symbolic",
        app_ids: &["terminal", "yimi-terminal"],
        program: "/Applications/Terminal.mapp/bin/terminal",
        preferred_id: Some("mapp:org.yimi.Terminal"),
    },
    Builtin {
        label: "网页",
        icon: "web-browser-symbolic",
        app_ids: &["firefox", "firefox-esr", "org.mozilla.firefox"],
        program: "firefox",
        preferred_id: None,
    },
    Builtin {
        label: "文件",
        icon: "system-file-manager-symbolic",
        app_ids: &["files", "org.yimi.Files", "nautilus", "org.gnome.nautilus"],
        program: "/Applications/Files.mapp/bin/files",
        preferred_id: Some("mapp:org.yimi.Files"),
    },
    Builtin {
        label: "设置",
        icon: "preferences-system-symbolic",
        app_ids: &["yimi-settings"],
        program: "yimi-settings",
        preferred_id: Some("mapp:org.yimi.Settings"),
    },
];

#[derive(Clone, Debug)]
struct RunningApp {
    app_id: String,
    window_id: u64,
    focused: bool,
}

struct State {
    running: Vec<RunningApp>,
    pinned: Vec<String>,
}

/// 右键菜单要作用的条目。
#[derive(Clone)]
struct DockTarget {
    label: String,
    builtin: Option<&'static Builtin>,
    pinned_id: Option<String>,
    app_id: Option<String>,
}

struct Dock {
    window: gtk::Window,
    root: gtk::Box,
    client: Arc<dyn CompositorClient>,
    menu: Rc<DockMenu>,
    state: RefCell<State>,
    /// 应用目录快照：`list_apps()` 要扫一遍 `.desktop`，不能每次重画都扫。
    catalog: RefCell<Vec<AppEntry>>,
    app_monitor: gtk::gio::AppInfoMonitor,
    icon_versions: RefCell<Vec<IconVersion>>,
    /// 上一次渲染的结构签名；焦点变化只更新圆点，不重建按钮。
    signature: RefCell<String>,
    dots: RefCell<Vec<(gtk::Box, String)>>,
}

pub fn build(app: &gtk::Application, client: Arc<dyn CompositorClient>) -> gtk::Window {
    let window = gtk::Window::builder()
        .application(app)
        .title("Yimi Dock")
        .build();
    window.add_css_class("dock-window");

    window.init_layer_shell();
    if let Some(monitor) = crate::monitors::primary() {
        window.set_monitor(Some(&monitor));
    }
    window.set_namespace(Some("yimi-shell-dock"));
    window.set_layer(Layer::Top);
    window.set_anchor(Edge::Bottom, true);
    window.set_margin(Edge::Bottom, DOCK_MARGIN_BOTTOM);
    window.set_exclusive_zone(DOCK_EXCLUSIVE_ZONE);
    window.set_keyboard_mode(KeyboardMode::None);
    window.set_size_request(MIN_WIDTH, DOCK_HEIGHT);

    let root = gtk::Box::new(gtk::Orientation::Horizontal, GAP);
    root.add_css_class("dock");
    root.set_valign(gtk::Align::Center);
    window.set_child(Some(&root));

    let pinned = store::pinned().unwrap_or_else(|err| {
        log_warn!("dock: 读取固定项失败: {err}");
        Vec::new()
    });
    let running = collect_running(&client, &[]);

    let menu = DockMenu::build(Arc::clone(&client));
    let dock = Rc::new(Dock {
        window: window.clone(),
        root,
        client,
        menu,
        state: RefCell::new(State { running, pinned }),
        catalog: RefCell::new(apps::list_apps()),
        app_monitor: gtk::gio::AppInfoMonitor::get(),
        icon_versions: RefCell::new(Vec::new()),
        signature: RefCell::new(String::new()),
        dots: RefCell::new(Vec::new()),
    });

    dock.render();
    dock.subscribe();
    dock.sync_catalog();

    // .desktop 安装/更新后刷新目录及图标，不能等注销才丢弃启动时快照。
    // 结构签名不包含图标路径，需显式失效；同路径替换图标也应重建纹理。
    let weak = Rc::downgrade(&dock);
    dock.app_monitor.connect_changed(move |_| {
        if let Some(dock) = weak.upgrade() {
            dock.reload_pinned();
            dock.signature.borrow_mut().clear();
            dock.render();
        }
    });

    let weak = Rc::downgrade(&dock);
    dock.menu.set_refresh(Rc::new(move || {
        if let Some(dock) = weak.upgrade() {
            dock.reload_pinned();
            dock.render();
        }
    }));

    window
}

impl Dock {
    fn render(self: &Rc<Self>) {
        let running = self.state.borrow().running.clone();
        let pinned = self.state.borrow().pinned.clone();

        let signature = format!(
            "{pinned:?}|{:?}",
            running
                .iter()
                .map(|app| (app.app_id.clone(), app.window_id))
                .collect::<Vec<_>>()
        );
        if *self.signature.borrow() == signature {
            self.update_focus();
            return;
        }
        *self.signature.borrow_mut() = signature.clone();
        self.dots.borrow_mut().clear();

        while let Some(child) = self.root.first_child() {
            self.root.remove(&child);
        }

        let catalog = self.catalog.borrow().clone();
        let mut item_count = 0;

        for builtin in BUILTINS {
            let running_app = self.running_for(builtin.app_ids);
            // 优先显示真实应用图标（如 Yimi Terminal 的包图标），与 Launchpad 一致；
            // 找不到条目才退回 symbolic 主题图标。
            let image = match builtin_entry(&catalog, builtin) {
                Some(entry) => app_image(&entry.icon, ICON_SIZE),
                None => themed_image(builtin.icon, ICON_SIZE),
            };
            let (button, dot) = dock_button(&image, builtin.label, running_app.is_some());
            if running_app.is_some() {
                self.dots
                    .borrow_mut()
                    .push((dot, builtin.app_ids[0].to_string()));
            }

            let this = Rc::clone(self);
            let label = builtin.label;
            let program = builtin.program;
            let app_ids = builtin.app_ids;
            button.connect_clicked(move |_| {
                log_info!("dock: 点击 {label}");
                if let Some(app) = this.running_for(app_ids) {
                    if let Err(err) = this.client.focus_window(app.window_id) {
                        log_warn!("dock: 聚焦窗口 {} 失败: {err}", app.window_id);
                    }
                } else if program == "yimi-search" {
                    // 还没装原生 Search 时回退到 Tauri 版，避免按钮失效。
                    let token = this.client.activation_token().ok().flatten();
                    if let Err(err) =
                        yimi_shell_core::spawn_process_with_token(program, &[], token.as_deref())
                    {
                        log_warn!("dock: 启动 yimi-search 失败（{err}），回退 yimi-launcher");
                        if let Err(err) = yimi_shell_core::spawn_process_with_token(
                            "yimi-launcher",
                            &[],
                            token.as_deref(),
                        ) {
                            log_warn!("dock: 启动 yimi-launcher 失败: {err}");
                        }
                    }
                } else {
                    let token = this.client.activation_token().ok().flatten();
                    if let Err(err) =
                        yimi_shell_core::spawn_process_with_token(program, &[], token.as_deref())
                    {
                        log_warn!("dock: 启动 {program} 失败: {err}");
                    }
                }
            });
            let target = DockTarget {
                label: builtin.label.to_string(),
                builtin: Some(builtin),
                pinned_id: None,
                app_id: None,
            };
            self.attach_context_menu(&button, target, running_app);
            self.root.append(&button);
            item_count += 1;
        }

        for id in &pinned {
            let entry = catalog.iter().find(|entry| entry.id == *id).cloned();
            let (label, image, keys) = match &entry {
                Some(entry) => (
                    entry.name.clone(),
                    app_image(&entry.icon, ICON_SIZE),
                    entry_keys(entry),
                ),
                None => (
                    id.rsplit(':').next().unwrap_or(id).to_string(),
                    themed_image("application-x-executable-symbolic", ICON_SIZE),
                    vec![id.clone()],
                ),
            };
            let key_refs: Vec<&str> = keys.iter().map(String::as_str).collect();
            let running_app = self.running_for(&key_refs);

            let (button, dot) = dock_button(&image, &label, running_app.is_some());
            if running_app.is_some() {
                self.dots.borrow_mut().push((dot, keys[0].clone()));
            }
            let this = Rc::clone(self);
            let target_id = id.clone();
            let target_label = label.clone();
            let lookup_keys = keys.clone();
            button.connect_clicked(move |_| {
                log_info!("dock: 点击固定项 {target_label}");
                let keys: Vec<&str> = lookup_keys.iter().map(String::as_str).collect();
                if let Some(app) = this.running_for(&keys) {
                    if let Err(err) = this.client.focus_window(app.window_id) {
                        log_warn!("dock: 聚焦窗口 {} 失败: {err}", app.window_id);
                    }
                    return;
                }
                let token = this.client.activation_token().ok().flatten();
                if let Err(err) = apps::launch_id_with_token(&target_id, token.as_deref()) {
                    log_warn!("dock: 启动 {target_id} 失败: {err}");
                }
            });
            let target = DockTarget {
                label: label.clone(),
                builtin: None,
                pinned_id: Some(id.clone()),
                app_id: None,
            };
            self.attach_context_menu(&button, target, running_app);
            self.root.append(&button);
            item_count += 1;
        }

        // 固定项（内置 + 自定义）到此为止；未固定的运行应用单独成段。
        // 用目录条目的图标名/ID 尾段做匹配，避免 `desktop:Foo.desktop` 与
        // 窗口 app_id（clash-verge）对不上导致同一应用出现两次。
        let pinned_keys: Vec<String> = pinned
            .iter()
            .flat_map(|id| match catalog.iter().find(|entry| entry.id == *id) {
                Some(entry) => entry_keys(entry),
                None => vec![id.clone()],
            })
            .collect();
        let extras: Vec<&RunningApp> = running
            .iter()
            .filter(|app| {
                !BUILTINS
                    .iter()
                    .any(|builtin| builtin_matches(builtin, &app.app_id))
                    && !pinned_keys
                        .iter()
                        .any(|key| pinned_matches(key, &app.app_id))
            })
            .collect();
        if !extras.is_empty() {
            self.append_separator();
        }

        for app in extras {
            let focus_client = Arc::clone(&self.client);
            // 目录快照是 Shell 启动时扫的；新装应用可能还不在快照里，
            // 这里按 app_id 现扫一次，避免 Dock 显示通用图标。
            let entry = apps::find_in(&catalog, &app.app_id)
                .cloned()
                .or_else(|| apps::find_by_app_id(&app.app_id));
            let image = match &entry {
                Some(entry) => app_image(&entry.icon, ICON_SIZE),
                None => themed_image("application-x-executable-symbolic", ICON_SIZE),
            };
            let label = entry
                .as_ref()
                .map(|entry| entry.name.clone())
                .unwrap_or_else(|| app.app_id.clone());
            let (button, dot) = dock_button(&image, &label, true);
            self.dots.borrow_mut().push((dot, app.app_id.clone()));
            let window_id = app.window_id;
            let click_label = label.clone();
            button.connect_clicked(move |_| {
                log_info!("dock: 聚焦 {click_label}");
                if let Err(err) = focus_client.focus_window(window_id) {
                    log_warn!("dock: 聚焦窗口 {window_id} 失败: {err}");
                }
            });
            let target = DockTarget {
                label: label.clone(),
                builtin: None,
                pinned_id: None,
                app_id: Some(app.app_id.clone()),
            };
            self.attach_context_menu(&button, target, Some((*app).clone()));
            self.root.append(&button);
            item_count += 1;
        }

        self.append_separator();

        let trash = themed_image("user-trash-symbolic", ICON_SIZE);
        let (trash_button, _trash_dot) = dock_button(&trash, "回收站", false);
        let trash_client = Arc::clone(&self.client);
        trash_button.connect_clicked(move |_| {
            let token = trash_client.activation_token().ok().flatten();
            if let Err(err) = yimi_shell_core::spawn_process_with_token(
                "nautilus",
                &["trash://"],
                token.as_deref(),
            ) {
                log_warn!("dock: 打开回收站失败: {err}");
            }
        });
        self.root.append(&trash_button);
        item_count += 1;

        let width = dock_width(item_count);
        self.window.set_size_request(width, DOCK_HEIGHT);
        self.window.set_default_size(width, DOCK_HEIGHT);
        self.window.queue_resize();
        log_info!(
            "dock: 宽度 {width}（当前 {}，{item_count} 项）",
            self.window.width()
        );
        self.update_focus();
    }

    fn append_separator(&self) {
        let separator = gtk::Separator::new(gtk::Orientation::Vertical);
        separator.add_css_class("dock-separator");
        self.root.append(&separator);
    }

    /// 只切换运行圆点的聚焦色，不重建按钮（避免 AT-SPI 节点失效）。
    fn update_focus(&self) {
        let focused = self
            .state
            .borrow()
            .running
            .iter()
            .find(|app| app.focused)
            .map(|app| app.app_id.clone());
        for (dot, key) in self.dots.borrow().iter() {
            let is_focused = focused
                .as_ref()
                .map(|app_id| key.eq_ignore_ascii_case(app_id) || pinned_matches(key, app_id))
                .unwrap_or(false);
            if is_focused {
                dot.add_css_class("focused");
            } else {
                dot.remove_css_class("focused");
            }
        }
    }

    fn attach_context_menu(
        self: &Rc<Self>,
        button: &gtk::Button,
        target: DockTarget,
        running: Option<RunningApp>,
    ) {
        let gesture = gtk::GestureClick::new();
        gesture.set_button(3);
        let this = Rc::clone(self);
        // Avoid button -> controller -> closure -> button reference cycle.
        let target_button = button.downgrade();

        gesture.connect_pressed(move |gesture, _, _, _| {
            gesture.set_state(gtk::EventSequenceState::Claimed);
            let Some(target_button) = target_button.upgrade() else {
                return;
            };
            let Some(x) = this.menu_x(&target_button) else {
                return;
            };
            log_info!("dock: 右键菜单 {}", target.label);
            let entries = this.menu_entries(&target, running.clone());
            this.menu.open(x, entries);
        });
        button.add_controller(gesture);
    }

    fn menu_entries(
        &self,
        target: &DockTarget,
        running: Option<RunningApp>,
    ) -> Vec<(String, DockAction)> {
        let mut entries = Vec::new();
        let pin_id = if let Some(id) = &target.pinned_id {
            Some(id.clone())
        } else if let Some(builtin) = target.builtin {
            Some(builtin.program.to_string())
        } else if let Some(app_id) = target.app_id.as_deref() {
            // 运行项固定时用窗口 app_id 反查规范 ID；用显示名匹配会失败，
            // 导致固定后图标退回通用图标。
            apps::find_by_app_id(app_id).map(|entry| entry.id)
        } else {
            apps::find_in(&self.catalog.borrow(), &target.label).map(|entry| entry.id.clone())
        };

        if let Some(app) = &running {
            entries.push(("打开".to_string(), DockAction::Focus(app.window_id)));
        } else if let Some(builtin) = target.builtin {
            entries.push((
                "启动".to_string(),
                DockAction::LaunchProgram(builtin.program),
            ));
        } else if let Some(id) = &target.pinned_id {
            entries.push(("启动".to_string(), DockAction::LaunchId(id.clone())));
        }

        // Launch explicitly even when an app is running. Multi-window apps
        // create another window; single-instance apps decide how to activate.
        if running.is_some() {
            if let Some(builtin) = target.builtin {
                entries.push((
                    "新建窗口".into(),
                    DockAction::LaunchProgram(builtin.program),
                ));
            } else if let Some(id) = &target.pinned_id {
                entries.push(("新建窗口".into(), DockAction::LaunchId(id.clone())));
            } else if let Some(app_id) = target.app_id.as_deref() {
                if let Some(entry) = apps::find_by_app_id(app_id) {
                    entries.push(("新建窗口".into(), DockAction::LaunchId(entry.id)));
                }
            }
        }

        // 内置六项常驻，不提供固定/移除；只有自定义固定项和运行项参与。
        if target.builtin.is_none() {
            match &target.pinned_id {
                Some(id) => {
                    entries.push(("从 Dock 移除".to_string(), DockAction::Unpin(id.clone())))
                }
                None => {
                    if let Some(id) = pin_id {
                        entries.push(("固定到 Dock".to_string(), DockAction::Pin(id)));
                    }
                }
            }
        }

        if let Some(app) = &running {
            entries.push((
                "关闭窗口".to_string(),
                DockAction::CloseWindow(app.window_id),
            ));
        }
        entries
    }

    fn menu_x(&self, button: &gtk::Button) -> Option<f64> {
        let point = button.compute_point(
            &self.root,
            &gtk::graphene::Point::new(button.width() as f32 / 2.0, 0.0),
        )?;
        let screen_width = self
            .window
            .surface()
            .and_then(|surface| crate::monitors::for_surface(&surface))
            .map(|monitor| monitor.geometry().width() as f64)
            .or_else(|| screen_width().map(f64::from))?;
        let dock_width = self.window.width() as f64;
        // Dock 只锚定底部 = 水平居中，用屏幕宽反推窗口原点。
        Some((screen_width - dock_width) / 2.0 + point.x() as f64)
    }

    fn running_for(&self, app_ids: &[&str]) -> Option<RunningApp> {
        self.state
            .borrow()
            .running
            .iter()
            .find(|app| {
                app_ids
                    .iter()
                    .any(|candidate| pinned_matches(candidate, &app.app_id))
            })
            .cloned()
    }

    fn reload_pinned(&self) {
        *self.catalog.borrow_mut() = apps::list_apps();
        match store::pinned() {
            Ok(pinned) => self.state.borrow_mut().pinned = pinned,
            Err(err) => log_warn!("dock: 重新读取固定项失败: {err}"),
        }
    }

    /// GAppInfoMonitor 不监视 mapp/iapp 内部和 dock.json。低频后台扫描补齐
    /// 应用包安装/原位更新/卸载与外部固定项编辑；不在焦点事件中扫描磁盘。
    fn sync_catalog(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            loop {
                glib::timeout_future(Duration::from_secs(3)).await;
                if weak.upgrade().is_none() {
                    break;
                }
                let (tx, rx) = async_channel::bounded(1);
                std::thread::spawn(move || {
                    let catalog = apps::list_apps();
                    let versions = icon_versions(&catalog);
                    let _ = tx.send_blocking((catalog, versions, store::pinned()));
                });
                let Ok((catalog, versions, pinned)) = rx.recv().await else {
                    break;
                };
                let Some(dock) = weak.upgrade() else { break };
                let changed =
                    *dock.catalog.borrow() != catalog || *dock.icon_versions.borrow() != versions;
                let pinned_changed = if let Ok(pinned) = pinned {
                    let changed = dock.state.borrow().pinned != pinned;
                    dock.state.borrow_mut().pinned = pinned;
                    changed
                } else {
                    false
                };
                if changed || pinned_changed {
                    *dock.catalog.borrow_mut() = catalog;
                    *dock.icon_versions.borrow_mut() = versions;
                    dock.signature.borrow_mut().clear();
                    dock.render();
                }
            }
        });
    }

    fn subscribe(self: &Rc<Self>) {
        let this = Rc::downgrade(self);
        let client = Arc::clone(&self.client);
        glib::spawn_future_local(async move {
            let Ok(rx) = client.subscribe() else {
                log_warn!("dock: 订阅合成器事件失败");
                return;
            };
            while let Ok(event) = rx.recv().await {
                let Some(dock) = this.upgrade() else { break };
                let changed = matches!(
                    event,
                    Event::WindowsChanged(_)
                        | Event::WindowOpenedOrChanged
                        | Event::WindowClosed(_)
                        | Event::WorkspacesChanged(_)
                        | Event::WindowFocusChanged(_)
                );
                if changed {
                    let previous = dock.state.borrow().running.clone();
                    let running = collect_running(&dock.client, &previous);
                    dock.state.borrow_mut().running = running;
                    dock.render();
                }
            }
        });
    }
}

use apps::{icon_versions, IconVersion};

fn collect_running(client: &Arc<dyn CompositorClient>, previous: &[RunningApp]) -> Vec<RunningApp> {
    let Ok(windows) = client.windows() else {
        // 一次 IPC 失败不能把所有运行标记清空。
        return previous.to_vec();
    };
    group_running(&windows, previous)
}

/// Keep the app's last selected window when it loses focus or is minimized.
/// Reverting to the first catalog entry makes Dock restore an older window
/// instead of the one the user just minimized. A focused window always wins.
fn group_running(windows: &[CompositorWindow], previous: &[RunningApp]) -> Vec<RunningApp> {
    let mut result: Vec<RunningApp> = Vec::new();
    for window in windows {
        if window.app_id.is_empty() {
            continue;
        }
        if let Some(existing) = result
            .iter_mut()
            .find(|app| app.app_id.eq_ignore_ascii_case(&window.app_id))
        {
            let remembered = previous
                .iter()
                .find(|app| app.app_id.eq_ignore_ascii_case(&window.app_id))
                .is_some_and(|app| app.window_id == window.id);
            if window.is_focused || (!existing.focused && remembered) {
                existing.window_id = window.id;
                existing.focused = window.is_focused;
            }
            continue;
        }
        result.push(RunningApp {
            app_id: window.app_id.clone(),
            window_id: window.id,
            focused: window.is_focused,
        });
    }
    result
}

fn builtin_entry<'a>(catalog: &'a [AppEntry], builtin: &Builtin) -> Option<&'a AppEntry> {
    if let Some(id) = builtin.preferred_id {
        if let Some(entry) = catalog.iter().find(|entry| entry.id == id) {
            return Some(entry);
        }
    }
    builtin
        .app_ids
        .iter()
        .find_map(|app_id| apps::find_in(catalog, app_id))
}

fn builtin_matches(builtin: &Builtin, app_id: &str) -> bool {
    builtin
        .app_ids
        .iter()
        .any(|candidate| pinned_matches(candidate, app_id))
}

fn pinned_matches(id: &str, app_id: &str) -> bool {
    if id.eq_ignore_ascii_case(app_id) {
        return true;
    }
    let tail = id.rsplit(':').next().unwrap_or(id);
    let tail = tail.strip_suffix(".desktop").unwrap_or(tail);
    let key = normalize_ident(tail);
    let target = normalize_ident(app_id);
    !key.is_empty()
        && !target.is_empty()
        && (key == target
            || app_id
                .to_lowercase()
                .ends_with(&format!(".{}", tail.to_lowercase()))
            || tail
                .to_lowercase()
                .ends_with(&format!(".{}", app_id.to_lowercase())))
}

/// 去掉标点/大小写差异：`Clash Verge.desktop` → `clashverge`，`clash-verge` → `clashverge`。
fn normalize_ident(value: &str) -> String {
    value
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .map(|ch| ch.to_ascii_lowercase())
        .collect()
}

/// 固定项能用来匹配运行窗口的键：图标名、ID 尾段、去掉 `.desktop` 的尾段。
fn entry_keys(entry: &AppEntry) -> Vec<String> {
    let mut keys = entry.window_ids.clone();
    let icon = entry.icon.to_lowercase();
    if !icon.is_empty() && !icon.starts_with('/') {
        keys.push(icon);
    }
    if Path::new(&entry.icon).is_absolute() {
        if let Some(stem) = Path::new(&entry.icon)
            .file_stem()
            .and_then(|stem| stem.to_str())
        {
            // icon.png 是通用资源名，不能拿它把无关窗口归成同一个应用。
            if !matches!(stem, "icon" | "logo") {
                keys.push(stem.to_string());
            }
        }
    }
    keys.push(entry.name.clone());
    let tail = entry.id.rsplit(':').next().unwrap_or(&entry.id);
    keys.push(tail.to_string());
    if let Some(stripped) = tail.strip_suffix(".desktop") {
        keys.push(stripped.to_string());
    }
    keys
}

fn dock_width(items: i32) -> i32 {
    let items = items.max(1);
    let mut gap = GAP;
    let mut width = PADDING + items * BUTTON_SIZE + (items - 1) * gap;
    if width > MAX_WIDTH {
        gap = ((MAX_WIDTH - PADDING - items * BUTTON_SIZE) / (items - 1)).max(0);
        width = PADDING + items * BUTTON_SIZE + (items - 1) * gap;
    }
    width.clamp(MIN_WIDTH, MAX_WIDTH)
}

fn themed_image(icon: &str, size: i32) -> gtk::Image {
    let display = gtk::gdk::Display::default();
    let has_icon = display
        .as_ref()
        .map(|display| gtk::IconTheme::for_display(display).has_icon(icon))
        .unwrap_or(false);
    if has_icon {
        let image = gtk::Image::from_icon_name(icon);
        image.set_pixel_size(size);
        image
    } else {
        let image = gtk::Image::from_icon_name("application-x-executable-symbolic");
        image.set_pixel_size(size);
        image
    }
}

/// 应用目录里的图标：绝对路径直接读成 `GdkTexture`，否则走图标主题。
fn app_image(icon: &str, size: i32) -> gtk::Image {
    apps::icon::image(icon, size)
}

fn dock_button(image: &gtk::Image, tooltip: &str, running: bool) -> (gtk::Button, gtk::Box) {
    let button = gtk::Button::new();
    button.add_css_class("dock-button");
    button.set_tooltip_text(Some(tooltip));
    button.set_size_request(BUTTON_SIZE, BUTTON_SIZE);

    let overlay = gtk::Overlay::new();
    overlay.set_child(Some(image));

    let dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    dot.add_css_class("dock-dot");
    dot.set_halign(gtk::Align::Center);
    dot.set_valign(gtk::Align::End);
    dot.set_margin_bottom(1);
    dot.set_visible(running);
    overlay.add_overlay(&dot);

    button.set_child(Some(&overlay));
    (button, dot)
}

fn screen_width() -> Option<i32> {
    let display = gtk::gdk::Display::default()?;
    let monitor = display
        .monitors()
        .item(0)
        .and_downcast::<gtk::gdk::Monitor>()?;
    Some(monitor.geometry().width())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minimized_app_remembers_last_focused_window_instead_of_oldest() {
        let window = |id, focused| CompositorWindow {
            id,
            title: "Terminal".into(),
            app_id: "terminal".into(),
            pid: None,
            workspace_id: Some(1),
            is_focused: focused,
            is_floating: true,
            is_urgent: false,
        };
        let selected = group_running(&[window(1, false), window(2, true)], &[]);
        assert_eq!(selected[0].window_id, 2);
        let minimized = group_running(&[window(1, false), window(2, false)], &selected);
        assert_eq!(minimized[0].window_id, 2);
        let changed = group_running(&[window(1, true), window(2, false)], &minimized);
        assert_eq!(changed[0].window_id, 1);
        let closed = group_running(&[window(1, false)], &minimized);
        assert_eq!(closed[0].window_id, 1);
    }

    #[test]
    fn settings_uses_bundle_icon_and_groups_its_existing_window() {
        let settings = BUILTINS.iter().find(|item| item.label == "设置").unwrap();
        let entry = |id: &str, icon: &str| AppEntry {
            id: id.into(),
            kind: "mapp".into(),
            name: "设置".into(),
            comment: String::new(),
            icon: icon.into(),
            terminal: false,
            enhanced: false,
            window_ids: Vec::new(),
        };
        let catalog = vec![
            entry("desktop:yimi-settings.desktop", "preferences-system"),
            entry(
                "mapp:org.yimi.Settings",
                "/Applications/Settings.mapp/Resources/icon.png",
            ),
        ];
        let selected = builtin_entry(&catalog, settings).unwrap();
        assert_eq!(selected.id, "mapp:org.yimi.Settings");
        assert_eq!(
            selected.icon,
            "/Applications/Settings.mapp/Resources/icon.png"
        );
        assert!(builtin_matches(settings, "yimi-settings"));
    }

    #[test]
    fn matching_does_not_merge_unrelated_suffixes_and_covers_bundle_names() {
        assert!(!pinned_matches("terminal", "gnome-terminal"));
        assert!(!pinned_matches("code", "barcode"));
        assert!(pinned_matches("org.yimi.Settings", "settings"));
        assert!(pinned_matches("QQ Music", "qqmusic"));
        let files = BUILTINS.iter().find(|item| item.label == "文件").unwrap();
        assert!(builtin_matches(files, "files"));
    }

    #[test]
    fn unchanged_icon_path_detects_replacement_and_removal() {
        let path = std::env::temp_dir().join(format!("yimi-dock-icon-{}", std::process::id()));
        let entry = AppEntry {
            id: "mapp:probe".into(),
            kind: "mapp".into(),
            name: "Probe".into(),
            comment: String::new(),
            icon: path.to_string_lossy().into_owned(),
            terminal: false,
            enhanced: false,
            window_ids: Vec::new(),
        };
        let catalog = [entry];
        let missing = icon_versions(&catalog);
        std::fs::write(&path, b"first").unwrap();
        let first = icon_versions(&catalog);
        assert_ne!(missing, first);
        std::fs::write(&path, b"replacement image").unwrap();
        assert_ne!(first, icon_versions(&catalog));
        std::fs::remove_file(&path).unwrap();
        assert_eq!(missing, icon_versions(&catalog));
    }

    #[test]
    fn pinned_id_matches_running_app_id() {
        assert!(pinned_matches("desktop:Clash Verge.desktop", "clash-verge"));
        assert!(pinned_matches("clash-verge", "clash-verge"));
        assert!(pinned_matches(
            "desktop:org.gnome.Nautilus.desktop",
            "org.gnome.Nautilus"
        ));
        assert!(!pinned_matches(
            "desktop:Clash Verge.desktop",
            "firefox-esr"
        ));
    }

    #[test]
    fn entry_keys_cover_icon_and_id_tail() {
        let entry = AppEntry {
            id: "desktop:Clash Verge.desktop".to_string(),
            kind: "desktop".to_string(),
            name: "Clash Verge".to_string(),
            comment: String::new(),
            icon: "clash-verge".to_string(),
            terminal: false,
            enhanced: false,
            window_ids: Vec::new(),
        };
        let keys = entry_keys(&entry);
        assert!(keys.contains(&"clash-verge".to_string()));
        assert!(keys.contains(&"Clash Verge".to_string()));
        assert!(keys.contains(&"Clash Verge.desktop".to_string()));
    }
}
