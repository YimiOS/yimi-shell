//! yimi-launchpad —— 原生启动台。
//!
//! 全屏（预留 36px 顶栏、68px Dock）的 layer-shell Overlay，7×4 分页网格。
//! 只显示 `Applications/` 里的应用包（`.mapp`/`.iapp`），不列 XDG `.desktop`；
//! 布局读写 `$XDG_DATA_HOME/yimi/launchpad/layout.toml`，与 Tauri 版同格式。
//!
//! 单实例：再次启动只会 activate 已有进程，隐藏/显示同一块 Overlay。

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use gtk::glib;
use gtk::prelude::*;
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};

use yimi_shell_core::apps::{self, AppEntry};
use yimi_shell_core::launchpad::{self, Layout, PAGE_SIZE};
use yimi_shell_core::{compositor_from_env, log_info, log_warn, CompositorClient};

const APP_ID: &str = "dev.yimi.Launchpad";
const LAUNCHPAD_ID: &str = "mapp:org.yimi.Launchpad";
/// 文件夹视图暂时关闭（排期在拖拽之后）；`layout.toml` 里的 folders 数据保留。
const FOLDERS_ENABLED: bool = false;
const COLUMNS: i32 = 7;
const ICON_SIZE: i32 = 56;

struct State {
    layout: Layout,
    catalog: Vec<AppEntry>,
    page: usize,
    folder: Option<String>,
    search: String,
    renaming: bool,
    running: Vec<String>,
}

struct Launchpad {
    window: gtk::Window,
    back: gtk::Button,
    title: gtk::Label,
    rename_button: gtk::Button,
    rename_entry: gtk::Entry,
    rename_ok: gtk::Button,
    search: gtk::Entry,
    grid: gtk::Grid,
    tiles: RefCell<Vec<gtk::Button>>,
    dots: gtk::Box,
    state: RefCell<State>,
    client: Arc<dyn CompositorClient>,
    dots_by_app: RefCell<Vec<(gtk::Box, String)>>,
    catalog_signature: RefCell<Vec<apps::IconVersion>>,
}

fn main() -> glib::ExitCode {
    let started = std::time::Instant::now();
    let app = gtk::Application::builder().application_id(APP_ID).build();

    let built = Rc::new(RefCell::new(Option::<Rc<Launchpad>>::None));
    app.connect_activate(move |app| {
        if let Some(launchpad) = built.borrow().as_ref() {
            log_info!("launchpad: 第二次 activate，切换显示");
            launchpad.toggle();
            return;
        }
        install_css();
        let launchpad = Launchpad::build(app);
        launchpad.start_running_poll();
        launchpad.window.connect_map(move |_| {
            log_info!("launchpad: mapped in {} ms", started.elapsed().as_millis());
        });
        launchpad.show();
        // 先出第一帧，再扫应用目录/加载图标，避免冷启动被目录扫描拖住。
        let this = Rc::clone(&launchpad);
        glib::idle_add_local_once(move || {
            this.reload_catalog();
            this.render();
            this.search.grab_focus();
        });
        *built.borrow_mut() = Some(launchpad);
    });

    app.run()
}

impl Launchpad {
    fn build(app: &gtk::Application) -> Rc<Self> {
        let window = gtk::Window::builder()
            .application(app)
            .title("Yimi Launchpad")
            .build();
        window.add_css_class("launchpad-window");

        window.init_layer_shell();
        if let Some(monitor) = primary_monitor() {
            window.set_monitor(Some(&monitor));
        }
        window.set_namespace(Some("yimi-launchpad"));
        window.set_layer(Layer::Overlay);
        for edge in [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right] {
            window.set_anchor(edge, true);
        }
        // 预留顶栏 36 与 Dock 68；exclusive -1 避免被合成器再排一次。
        window.set_margin(Edge::Top, 36);
        window.set_margin(Edge::Bottom, 68);
        window.set_exclusive_zone(-1);
        window.set_keyboard_mode(KeyboardMode::Exclusive);

        let root = gtk::Box::new(gtk::Orientation::Vertical, 10);
        root.add_css_class("launchpad");
        root.set_hexpand(true);
        root.set_vexpand(true);

        let header = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        header.add_css_class("lp-header");
        header.set_halign(gtk::Align::Center);

        let back = gtk::Button::with_label("←");
        back.add_css_class("lp-back");
        back.set_visible(false);
        header.append(&back);

        let title = gtk::Label::new(None);
        title.add_css_class("lp-title");
        header.append(&title);

        let rename_button = gtk::Button::with_label("重命名");
        rename_button.add_css_class("lp-back");
        rename_button.set_visible(false);
        header.append(&rename_button);

        let rename_entry = gtk::Entry::new();
        rename_entry.add_css_class("lp-search");
        rename_entry.set_visible(false);
        rename_entry.set_width_chars(14);
        header.append(&rename_entry);

        let rename_ok = gtk::Button::with_label("确定");
        rename_ok.add_css_class("lp-back");
        rename_ok.set_visible(false);
        header.append(&rename_ok);

        let search = gtk::Entry::new();
        search.add_css_class("lp-search");
        search.set_placeholder_text(Some("搜索应用"));
        search.set_width_chars(18);
        search.set_visible(false);
        header.append(&search);
        root.append(&header);

        let grid = gtk::Grid::new();
        grid.add_css_class("lp-grid");
        grid.set_column_homogeneous(true);
        grid.set_row_homogeneous(true);
        grid.set_column_spacing(6);
        grid.set_row_spacing(6);
        grid.set_halign(gtk::Align::Center);
        grid.set_valign(gtk::Align::Center);

        let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
        content.set_vexpand(true);
        content.set_hexpand(true);
        content.set_halign(gtk::Align::Center);
        content.set_valign(gtk::Align::Center);
        content.append(&grid);
        root.append(&content);

        let dots = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        dots.add_css_class("lp-dots");
        dots.set_halign(gtk::Align::Center);
        dots.set_margin_bottom(10);
        root.append(&dots);

        window.set_child(Some(&root));
        window.set_visible(false);

        let client: Arc<dyn CompositorClient> = compositor_from_env();
        let state = State {
            layout: Layout::default(),
            catalog: Vec::new(),
            page: 0,
            folder: None,
            search: String::new(),
            renaming: false,
            running: Vec::new(),
        };

        let launchpad = Rc::new(Self {
            window: window.clone(),
            back: back.clone(),
            title: title.clone(),
            rename_button: rename_button.clone(),
            rename_entry: rename_entry.clone(),
            rename_ok: rename_ok.clone(),
            search: search.clone(),
            grid,
            tiles: RefCell::new(Vec::new()),
            dots,
            state: RefCell::new(state),
            client,
            dots_by_app: RefCell::new(Vec::new()),
            catalog_signature: RefCell::new(Vec::new()),
        });

        {
            let this = Rc::clone(&launchpad);
            back.connect_clicked(move |_| this.close_folder());
        }
        {
            let this = Rc::clone(&launchpad);
            rename_button.connect_clicked(move |_| this.start_rename());
        }
        {
            let this = Rc::clone(&launchpad);
            rename_entry.connect_activate(move |_| this.commit_rename());
        }
        {
            let this = Rc::clone(&launchpad);
            rename_ok.connect_clicked(move |_| this.commit_rename());
        }
        {
            let this = Rc::clone(&launchpad);
            search.connect_changed(move |entry| {
                let text = entry.text().to_string();
                this.state.borrow_mut().search = text;
                this.state.borrow_mut().folder = None;
                this.render();
            });
        }
        {
            // 搜索框里按 Enter 直接打开第一个结果。
            let this = Rc::clone(&launchpad);
            search.connect_activate(move |_| this.activate_first());
        }

        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let this = Rc::clone(&launchpad);
        keys.connect_key_pressed(move |_, key, _, _| match key {
            gtk::gdk::Key::Escape => {
                if this.state.borrow().renaming {
                    this.cancel_rename();
                } else if this.state.borrow().folder.is_some() {
                    this.close_folder();
                } else if !this.state.borrow().search.is_empty() {
                    this.search.set_text("");
                } else {
                    this.hide();
                }
                glib::Propagation::Stop
            }
            gtk::gdk::Key::Down => {
                this.move_focus(0, 1);
                glib::Propagation::Stop
            }
            gtk::gdk::Key::Up => {
                this.move_focus(0, -1);
                glib::Propagation::Stop
            }
            gtk::gdk::Key::Right => {
                // 搜索框里 Right 是移动光标；只有格子聚焦时才换焦点。
                if this.search.has_focus() {
                    glib::Propagation::Proceed
                } else {
                    this.move_focus(1, 0);
                    glib::Propagation::Stop
                }
            }
            gtk::gdk::Key::Left => {
                if this.search.has_focus() {
                    glib::Propagation::Proceed
                } else {
                    this.move_focus(-1, 0);
                    glib::Propagation::Stop
                }
            }
            gtk::gdk::Key::Page_Down => {
                this.turn_page(1);
                glib::Propagation::Stop
            }
            gtk::gdk::Key::Page_Up => {
                this.turn_page(-1);
                glib::Propagation::Stop
            }
            _ => glib::Propagation::Proceed,
        });
        window.add_controller(keys);

        launchpad
    }

    fn reload_catalog(&self) {
        let catalog = apps::list_bundles();
        *self.catalog_signature.borrow_mut() = apps::icon_versions(&catalog);
        let ids: Vec<String> = catalog
            .iter()
            .map(|app| app.id.clone())
            .filter(|id| id != LAUNCHPAD_ID)
            .collect();
        let (layout, changed) = match launchpad::load() {
            Ok(layout) => layout.reconcile(&ids),
            Err(err) => {
                log_warn!("launchpad: 读取布局失败: {err}");
                (Layout::from_apps(ids), true)
            }
        };
        if changed {
            if let Err(err) =
                launchpad::layout_path().and_then(|path| launchpad::save_at(&path, &layout))
            {
                log_warn!("launchpad: 保存布局失败: {err}");
            }
        }
        // 页数可能因卸载/新增变化，夹住当前页。
        let page = self
            .state
            .borrow()
            .page
            .min(layout.pages.len().saturating_sub(1));
        let mut state = self.state.borrow_mut();
        state.catalog = catalog;
        state.layout = layout;
        state.page = page;
    }

    fn render(self: &Rc<Self>) {
        while let Some(child) = self.grid.first_child() {
            self.grid.remove(&child);
        }
        self.dots_by_app.borrow_mut().clear();
        self.tiles.borrow_mut().clear();

        let folder = self.state.borrow().folder.clone();
        let query = self.state.borrow().search.trim().to_lowercase();
        let (items, title) = if folder.is_none() && !query.is_empty() {
            let state = self.state.borrow();
            let mut items: Vec<String> = state
                .catalog
                .iter()
                .filter(|app| app.id != LAUNCHPAD_ID)
                .filter(|app| {
                    app.name.to_lowercase().contains(&query)
                        || app.id.to_lowercase().contains(&query)
                        || app.comment.to_lowercase().contains(&query)
                })
                .map(|app| app.id.clone())
                .collect();
            items.truncate(PAGE_SIZE);
            drop(state);
            (items, "搜索结果".to_string())
        } else {
            match &folder {
                Some(id) => {
                    let state = self.state.borrow();
                    let folder = state.layout.folder(id).cloned();
                    let apps = folder
                        .as_ref()
                        .map(|folder| folder.apps.clone())
                        .unwrap_or_default();
                    let title = folder
                        .map(|folder| folder.name)
                        .unwrap_or_else(|| "文件夹".to_string());
                    drop(state);
                    (apps, title)
                }
                None => {
                    let state = self.state.borrow();
                    let page = state
                        .layout
                        .pages
                        .get(state.page)
                        .cloned()
                        .unwrap_or_default();
                    let title = if page.is_empty() {
                        "没有应用".to_string()
                    } else {
                        String::new()
                    };
                    drop(state);
                    (page, title)
                }
            }
        };

        let renaming = self.state.borrow().renaming;
        self.title.set_text(&title);
        self.title.set_visible(!title.is_empty() && !renaming);
        self.back.set_visible(folder.is_some());
        self.rename_button
            .set_visible(folder.is_some() && !renaming);
        self.rename_entry.set_visible(renaming);
        self.rename_ok.set_visible(renaming);
        self.search.set_visible(folder.is_none() && !renaming);

        let mut index = 0;
        for id in &items {
            if index >= PAGE_SIZE {
                break;
            }
            if !FOLDERS_ENABLED && id.starts_with("folder:") {
                continue;
            }
            let column = index as i32 % COLUMNS;
            let row = index as i32 / COLUMNS;
            if let Some(tile) = self.tile_for(id) {
                self.grid.attach(&tile, column, row, 1, 1);
                self.tiles.borrow_mut().push(tile);
                index += 1;
            }
        }
        let _ = folder;

        self.render_dots();
        self.update_running_dots();
    }

    /// 一个格子：应用包或文件夹（`folder:<id>`）。
    fn tile_for(self: &Rc<Self>, id: &str) -> Option<gtk::Button> {
        if let Some(folder_id) = id.strip_prefix("folder:") {
            let folder = self.state.borrow().layout.folder(folder_id).cloned()?;
            let button = gtk::Button::new();
            button.add_css_class("lp-tile");
            button.add_css_class("lp-folder");
            button.set_tooltip_text(Some(&folder.name));

            let column = gtk::Box::new(gtk::Orientation::Vertical, 4);
            column.set_valign(gtk::Align::Center);
            let preview = gtk::Grid::new();
            preview.set_column_homogeneous(true);
            preview.set_row_homogeneous(true);
            preview.set_column_spacing(2);
            preview.set_row_spacing(2);
            preview.set_halign(gtk::Align::Center);
            let catalog = self.state.borrow().catalog.clone();
            for (slot, app_id) in folder.apps.iter().take(4).enumerate() {
                let entry = catalog.iter().find(|entry| entry.id == *app_id);
                let image = match entry {
                    Some(entry) => app_image(&entry.icon, 22),
                    None => themed_image("application-x-executable-symbolic", 22),
                };
                preview.attach(&image, slot as i32 % 2, slot as i32 / 2, 1, 1);
            }
            column.append(&preview);
            let label = gtk::Label::new(Some(&folder.name));
            label.add_css_class("lp-label");
            column.append(&label);
            button.set_child(Some(&column));

            let this = Rc::clone(self);
            let folder_id = folder_id.to_string();
            button.connect_clicked(move |_| {
                this.state.borrow_mut().folder = Some(folder_id.clone());
                this.render();
            });
            Some(button)
        } else {
            let entry = self
                .state
                .borrow()
                .catalog
                .iter()
                .find(|entry| entry.id == id)
                .cloned()?;
            let button = app_tile(&entry, &self.dots_by_app);
            let this = Rc::clone(self);
            let target = entry.id.clone();
            button.connect_clicked(move |_| {
                log_info!("launchpad: 启动 {}", target);
                let token = this.client.activation_token().ok().flatten();
                if let Err(err) = apps::launch_id_with_token(&target, token.as_deref()) {
                    log_warn!("launchpad: 启动 {target} 失败: {err}");
                }
                this.hide();
            });
            Some(button)
        }
    }

    /// 在格子之间移动焦点；`dy` 到第一行时回到搜索框。
    fn move_focus(self: &Rc<Self>, dx: i32, dy: i32) {
        let tiles = self.tiles.borrow().clone();
        if tiles.is_empty() {
            return;
        }
        let current = tiles.iter().position(|tile| tile.has_focus());
        let Some(current) = current else {
            tiles[0].grab_focus();
            return;
        };
        let len = tiles.len() as i32;
        let next = if dx != 0 {
            current as i32 + dx
        } else {
            current as i32 + dy * COLUMNS
        };
        if next < 0 {
            // 从第一行往上 = 回到搜索框。
            self.search.grab_focus();
            return;
        }
        let next = next.min(len - 1) as usize;
        tiles[next].grab_focus();
    }

    fn activate_first(self: &Rc<Self>) {
        let first = self.tiles.borrow().first().cloned();
        if let Some(tile) = first {
            tile.emit_clicked();
        }
    }

    fn render_dots(&self) {
        while let Some(child) = self.dots.first_child() {
            self.dots.remove(&child);
        }
        let state = self.state.borrow();
        if state.folder.is_some() || !state.search.trim().is_empty() {
            return;
        }
        for index in 0..state.layout.pages.len() {
            let dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            dot.add_css_class("lp-dot");
            if index == state.page {
                dot.add_css_class("active");
            }
            self.dots.append(&dot);
        }
    }

    fn turn_page(self: &Rc<Self>, delta: i32) {
        if self.state.borrow().folder.is_some() {
            return;
        }
        let count = self.state.borrow().layout.pages.len() as i32;
        if count <= 1 {
            return;
        }
        let current = self.state.borrow().page as i32;
        let next = (current + delta).rem_euclid(count) as usize;
        self.state.borrow_mut().page = next;
        self.render();
    }

    fn start_rename(self: &Rc<Self>) {
        if !FOLDERS_ENABLED {
            return;
        }
        let Some(folder_id) = self.state.borrow().folder.clone() else {
            return;
        };
        let current = self
            .state
            .borrow()
            .layout
            .folder(&folder_id)
            .map(|folder| folder.name.clone())
            .unwrap_or_default();
        self.state.borrow_mut().renaming = true;
        self.rename_entry.set_text(&current);
        self.render();
        self.rename_entry.grab_focus();
        self.rename_entry.select_region(0, -1);
    }

    fn commit_rename(self: &Rc<Self>) {
        if !self.state.borrow().renaming {
            return;
        }
        let Some(folder_id) = self.state.borrow().folder.clone() else {
            self.cancel_rename();
            return;
        };
        let name = self
            .rename_entry
            .text()
            .trim()
            .chars()
            .take(64)
            .collect::<String>();
        if name.is_empty() {
            self.cancel_rename();
            return;
        }
        {
            let mut state = self.state.borrow_mut();
            if let Some(folder) = state
                .layout
                .folders
                .iter_mut()
                .find(|folder| folder.id == folder_id)
            {
                folder.name = name;
            }
            state.renaming = false;
        }
        self.save_layout();
        self.render();
        self.rename_button.grab_focus();
    }

    fn cancel_rename(self: &Rc<Self>) {
        self.state.borrow_mut().renaming = false;
        self.rename_entry.set_text("");
        self.render();
    }

    fn save_layout(&self) {
        let layout = self.state.borrow().layout.clone();
        if let Err(err) =
            launchpad::layout_path().and_then(|path| launchpad::save_at(&path, &layout))
        {
            log_warn!("launchpad: 保存布局失败: {err}");
        }
    }

    fn close_folder(self: &Rc<Self>) {
        self.state.borrow_mut().folder = None;
        self.render();
    }

    fn update_running_dots(&self) {
        let running = self.state.borrow().running.clone();
        for (dot, app_id) in self.dots_by_app.borrow().iter() {
            let state = self.state.borrow();
            dot.set_visible(running.iter().any(|id| {
                apps::find_in(&state.catalog, id).is_some_and(|entry| entry.id == *app_id)
            }));
        }
    }

    fn start_running_poll(self: &Rc<Self>) {
        let this = Rc::downgrade(self);
        glib::timeout_add_seconds_local(2, move || {
            let Some(launchpad) = this.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if launchpad.window.is_visible() {
                let catalog = apps::list_bundles();
                if catalog != launchpad.state.borrow().catalog
                    || apps::icon_versions(&catalog) != *launchpad.catalog_signature.borrow()
                {
                    launchpad.reload_catalog();
                    launchpad.render();
                }
            }
            let running = match launchpad.client.windows() {
                Ok(windows) => windows
                    .into_iter()
                    .map(|window| window.app_id)
                    .collect::<Vec<_>>(),
                Err(_) => Vec::new(),
            };
            launchpad.state.borrow_mut().running = running;
            launchpad.update_running_dots();
            glib::ControlFlow::Continue
        });
    }

    fn toggle(self: &Rc<Self>) {
        if self.window.is_visible() {
            self.hide();
        } else {
            self.reload_catalog();
            self.render();
            self.show();
        }
    }

    fn show(self: &Rc<Self>) {
        log_info!("launchpad: show");
        self.window.set_keyboard_mode(KeyboardMode::Exclusive);
        self.window.set_visible(true);
        self.window.present();
        self.search.grab_focus();
    }

    fn hide(self: &Rc<Self>) {
        log_info!("launchpad: hide");
        self.window.set_keyboard_mode(KeyboardMode::None);
        self.window.set_visible(false);
    }
}

fn app_tile(entry: &AppEntry, dots: &RefCell<Vec<(gtk::Box, String)>>) -> gtk::Button {
    let button = gtk::Button::new();
    button.add_css_class("lp-tile");
    button.set_tooltip_text(Some(&entry.name));

    let column = gtk::Box::new(gtk::Orientation::Vertical, 6);
    column.set_valign(gtk::Align::Center);

    let overlay = gtk::Overlay::new();
    let image = app_image(&entry.icon, ICON_SIZE);
    image.set_halign(gtk::Align::Center);
    overlay.set_child(Some(&image));

    let dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    dot.add_css_class("lp-running-dot");
    dot.set_halign(gtk::Align::Center);
    dot.set_valign(gtk::Align::End);
    dot.set_margin_bottom(1);
    dot.set_visible(false);
    overlay.add_overlay(&dot);
    dots.borrow_mut().push((dot, entry.id.clone()));

    column.append(&overlay);
    let label = gtk::Label::new(Some(&entry.name));
    label.add_css_class("lp-label");
    label.set_lines(2);
    label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    label.set_max_width_chars(10);
    label.set_justify(gtk::Justification::Center);
    column.append(&label);
    button.set_child(Some(&column));
    button
}

fn app_image(icon: &str, size: i32) -> gtk::Image {
    apps::icon::image(icon, size)
}

fn themed_image(icon: &str, size: i32) -> gtk::Image {
    let image = gtk::Image::from_icon_name(icon);
    image.set_pixel_size(size);
    image
}

fn primary_monitor() -> Option<gtk::gdk::Monitor> {
    let display = gtk::gdk::Display::default()?;
    display.monitors().item(0)?.downcast().ok()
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
