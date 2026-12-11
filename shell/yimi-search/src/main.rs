//! yimi-search —— 原生搜索/Spotlight。
//!
//! 居中 Overlay、键盘独占；provider：应用（含 `.desktop` 兼容）、窗口、文件、
//! 命令（`> `）、计算器（`= `）、网页（`? `）。纯逻辑在 `yimi-shell-core::search`。

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use gtk::glib;
use gtk::prelude::*;
use gtk4_layer_shell::{KeyboardMode, Layer, LayerShell};

use yimi_shell_core::apps::{self, AppEntry};
use yimi_shell_core::power::PowerAction;
use yimi_shell_core::search::{self, format_number};
use yimi_shell_core::{compositor_from_env, log_info, log_warn, CompositorClient};

const APP_ID: &str = "dev.yimi.Search";
const WINDOW_WIDTH: i32 = 680;
const WINDOW_HEIGHT: i32 = 440;
const MAX_ROWS: usize = 12;

#[derive(Clone, Debug)]
enum Action {
    Launch(String),
    FocusWindow(u64),
    OpenPath(PathBuf),
    Copy(String),
    OpenUrl(String),
    RunProgram(&'static str),
    Power(PowerAction),
    None,
}

#[derive(Clone, Debug)]
struct Hit {
    icon: HitIcon,
    title: String,
    subtitle: String,
    action: Action,
}

#[derive(Clone, Debug)]
enum HitIcon {
    /// 应用目录里的图标名或绝对路径。
    App(String),
    /// 主题图标候选（Breeze 经常缺少 Adwaita 的名字，逐个探测）。
    Themed(&'static [&'static str]),
}

struct State {
    apps: Vec<AppEntry>,
    usage: HashMap<String, usize>,
    recent: Vec<String>,
    hits: Vec<Hit>,
    query: String,
    files: Vec<PathBuf>,
}

struct Search {
    window: gtk::Window,
    entry: gtk::Entry,
    list: gtk::ListBox,
    state: RefCell<State>,
    client: Arc<dyn CompositorClient>,
    generation: Rc<Cell<u64>>,
}

fn main() -> glib::ExitCode {
    let started = std::time::Instant::now();
    let app = gtk::Application::builder().application_id(APP_ID).build();
    let built = Rc::new(RefCell::new(Option::<Rc<Search>>::None));
    app.connect_activate(move |app| {
        if let Some(search) = built.borrow().as_ref() {
            search.toggle();
            return;
        }
        install_css();
        let search = Search::build(app);
        search.window.connect_map(move |_| {
            log_info!("search: mapped in {} ms", started.elapsed().as_millis());
        });
        search.show();
        // 先出第一帧，再扫应用目录。
        let this = Rc::clone(&search);
        glib::idle_add_local_once(move || {
            this.reload_apps();
            let query = this.entry.text().to_string();
            this.on_query(query);
        });
        *built.borrow_mut() = Some(search);
    });
    app.run()
}

impl Search {
    fn build(app: &gtk::Application) -> Rc<Self> {
        let window = gtk::Window::builder()
            .application(app)
            .title("Yimi Search")
            .build();
        window.add_css_class("search-window");

        window.init_layer_shell();
        if let Some(monitor) = primary_monitor() {
            window.set_monitor(Some(&monitor));
        }
        window.set_namespace(Some("yimi-search"));
        window.set_layer(Layer::Overlay);
        // 不锚定 = 由合成器居中；窄窗口不需要铺满。
        window.set_exclusive_zone(0);
        window.set_keyboard_mode(KeyboardMode::Exclusive);
        window.set_default_size(WINDOW_WIDTH, WINDOW_HEIGHT);
        window.set_size_request(WINDOW_WIDTH, WINDOW_HEIGHT);

        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.add_css_class("search-card");

        let entry = gtk::Entry::new();
        entry.add_css_class("search-entry");
        entry.set_placeholder_text(Some(
            "搜索应用、文件、窗口，或输入 > 命令 / = 计算 / ? 网页",
        ));
        entry.set_margin_top(6);
        entry.set_margin_bottom(6);
        entry.set_margin_start(10);
        entry.set_margin_end(10);
        root.append(&entry);

        let list = gtk::ListBox::new();
        list.add_css_class("search-list");
        list.set_selection_mode(gtk::SelectionMode::Single);
        list.set_activate_on_single_click(true);

        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vscrollbar_policy(gtk::PolicyType::Automatic)
            .vexpand(true)
            .child(&list)
            .build();
        root.append(&scroller);
        window.set_child(Some(&root));
        window.set_visible(false);

        let client: Arc<dyn CompositorClient> = compositor_from_env();
        let search = Rc::new(Self {
            window: window.clone(),
            entry: entry.clone(),
            list: list.clone(),
            state: RefCell::new(State {
                apps: Vec::new(),
                usage: HashMap::new(),
                recent: Vec::new(),
                hits: Vec::new(),
                query: String::new(),
                files: Vec::new(),
            }),
            client,
            generation: Rc::new(Cell::new(0)),
        });

        {
            let this = Rc::clone(&search);
            entry.connect_changed(move |entry| {
                this.on_query(entry.text().to_string());
            });
        }
        {
            let this = Rc::clone(&search);
            entry.connect_activate(move |_| this.run_selected());
        }
        {
            let this = Rc::clone(&search);
            list.connect_row_activated(move |_, row| {
                let index = row.index() as usize;
                this.run_hit(index);
            });
        }

        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let this = Rc::clone(&search);
        keys.connect_key_pressed(move |_, key, _, _| match key {
            gtk::gdk::Key::Escape => {
                this.hide();
                glib::Propagation::Stop
            }
            gtk::gdk::Key::Down => {
                this.move_selection(1);
                glib::Propagation::Stop
            }
            gtk::gdk::Key::Up => {
                this.move_selection(-1);
                glib::Propagation::Stop
            }
            _ => glib::Propagation::Proceed,
        });
        window.add_controller(keys);

        search
    }

    fn reload_apps(&self) {
        // `.desktop` 兼容：Search 用完整目录，不只看 Applications 应用包。
        let catalog = apps::list_apps();
        let records = apps::list_app_usage();
        let usage: HashMap<String, usize> = records
            .iter()
            .enumerate()
            .map(|(rank, record)| (record.id.clone(), rank))
            .collect();
        let recent: Vec<String> = records
            .into_iter()
            .take(8)
            .map(|record| record.id)
            .collect();
        let mut state = self.state.borrow_mut();
        state.apps = catalog;
        state.usage = usage;
        state.recent = recent;
    }

    fn on_query(self: &Rc<Self>, text: String) {
        let query = text.trim().to_string();
        self.state.borrow_mut().query = query.clone();
        self.state.borrow_mut().files.clear();

        let hits = self.local_hits(&query);
        let generation = self.generation.get() + 1;
        self.generation.set(generation);

        let wants_files = !query.is_empty()
            && !query.starts_with('>')
            && !query.starts_with('=')
            && !query.starts_with('?');
        if wants_files {
            let this = Rc::downgrade(self);
            let task_query = query.clone();
            let (tx, rx) = async_channel::bounded(1);
            std::thread::spawn(move || {
                let files = search::search_files(&task_query, 6);
                let _ = tx.send_blocking(files);
            });
            let base_hits = hits.clone();
            glib::spawn_future_local(async move {
                let Ok(files) = rx.recv().await else { return };
                let Some(search) = this.upgrade() else { return };
                let current = search.state.borrow().query.clone();
                if search.generation.get() != generation || current != query {
                    return;
                }
                search.state.borrow_mut().files = files;
                let mut merged = base_hits;
                merged.extend(search.file_hits(&current));
                search.set_hits(merged);
            });
        }

        self.set_hits(hits);
    }

    fn local_hits(&self, query: &str) -> Vec<Hit> {
        if query.is_empty() {
            return self.recent_hits();
        }
        if let Some(expression) = query.strip_prefix("= ") {
            return self.calc_hit(expression);
        }
        if let Some(command) = query.strip_prefix("> ") {
            return command_hits(command);
        }
        if let Some(term) = query.strip_prefix("? ") {
            let term = term.trim();
            if term.is_empty() {
                return Vec::new();
            }
            return vec![Hit {
                icon: HitIcon::Themed(&WEB_ICONS),
                title: format!("用 DuckDuckGo 搜索“{term}”"),
                subtitle: "Enter 打开浏览器".to_string(),
                action: Action::OpenUrl(format!("https://duckduckgo.com/?q={}", urlencode(term))),
            }];
        }

        let ranked: Vec<AppEntry> = {
            let state = self.state.borrow();
            search::rank_apps_with_usage(&state.apps, query, &state.usage, 6)
                .into_iter()
                .cloned()
                .collect()
        };
        let mut hits: Vec<Hit> = ranked
            .iter()
            .map(|app| Hit {
                icon: HitIcon::App(app.icon.clone()),
                title: app.name.clone(),
                subtitle: format!("应用 · {}", app.id),
                action: Action::Launch(app.id.clone()),
            })
            .collect();

        if let Ok(windows) = self.client.windows() {
            for window in windows {
                if hits.len() >= MAX_ROWS {
                    break;
                }
                let text = format!("{} {}", window.title, window.app_id).to_lowercase();
                if text.contains(&query.to_lowercase()) {
                    hits.push(Hit {
                        icon: HitIcon::Themed(&WINDOW_ICONS),
                        title: window.title.clone(),
                        subtitle: format!("窗口 · {}", window.app_id),
                        action: Action::FocusWindow(window.id),
                    });
                }
            }
        }
        hits
    }

    /// 空查询时列出最近使用的应用（最多 6 个）。
    fn recent_hits(&self) -> Vec<Hit> {
        let state = self.state.borrow();
        state
            .recent
            .iter()
            .filter_map(|id| state.apps.iter().find(|app| &app.id == id))
            .take(6)
            .map(|app| Hit {
                icon: HitIcon::App(app.icon.clone()),
                title: app.name.clone(),
                subtitle: "最近使用".to_string(),
                action: Action::Launch(app.id.clone()),
            })
            .collect()
    }

    fn file_hits(&self, _query: &str) -> Vec<Hit> {
        let files = self.state.borrow().files.clone();
        files
            .into_iter()
            .map(|path| {
                let name = path
                    .file_name()
                    .map(|name| name.to_string_lossy().to_string())
                    .unwrap_or_else(|| path.display().to_string());
                Hit {
                    icon: HitIcon::Themed(&FILE_ICONS),
                    title: name,
                    subtitle: format!("文件 · {}", path.display()),
                    action: Action::OpenPath(path),
                }
            })
            .collect()
    }

    fn calc_hit(&self, expression: &str) -> Vec<Hit> {
        let expression = expression.trim();
        if expression.is_empty() {
            return Vec::new();
        }
        match search::evaluate(expression) {
            Some(value) => {
                let text = format_number(value);
                vec![Hit {
                    icon: HitIcon::Themed(&CALC_ICONS),
                    title: text.clone(),
                    subtitle: "Enter 复制结果".to_string(),
                    action: Action::Copy(text),
                }]
            }
            None => vec![Hit {
                icon: HitIcon::Themed(&ERROR_ICONS),
                title: "无法计算".to_string(),
                subtitle: expression.to_string(),
                action: Action::None,
            }],
        }
    }

    fn set_hits(self: &Rc<Self>, hits: Vec<Hit>) {
        let hits: Vec<Hit> = hits.into_iter().take(MAX_ROWS).collect();
        self.state.borrow_mut().hits = hits.clone();

        while let Some(child) = self.list.first_child() {
            self.list.remove(&child);
        }
        if hits.is_empty() {
            let row = gtk::ListBoxRow::new();
            row.set_activatable(false);
            row.set_selectable(false);
            let empty = self.state.borrow().query.is_empty();
            let label = gtk::Label::new(Some(if empty {
                "输入以搜索应用、文件、窗口，或 > 命令 / = 计算 / ? 网页"
            } else {
                "没有匹配项"
            }));
            label.add_css_class("search-empty");
            label.set_margin_top(12);
            label.set_margin_bottom(12);
            row.set_child(Some(&label));
            self.list.append(&row);
            return;
        }
        for hit in &hits {
            self.list.append(&result_row(hit));
        }
        if let Some(row) = self.list.row_at_index(0) {
            self.list.select_row(Some(&row));
        }
    }

    fn move_selection(&self, delta: i32) {
        let count = self.state.borrow().hits.len() as i32;
        if count == 0 {
            return;
        }
        let current = self.list.selected_row().map(|row| row.index()).unwrap_or(0);
        let next = (current + delta).clamp(0, count - 1);
        if let Some(row) = self.list.row_at_index(next) {
            self.list.select_row(Some(&row));
        }
    }

    fn run_selected(self: &Rc<Self>) {
        let index = self
            .list
            .selected_row()
            .map(|row| row.index() as usize)
            .unwrap_or(0);
        self.run_hit(index);
    }

    fn run_hit(self: &Rc<Self>, index: usize) {
        let Some(hit) = self.state.borrow().hits.get(index).cloned() else {
            return;
        };
        self.hide();
        self.entry.set_text("");
        log_info!("search: 执行 {}", hit.title);
        match hit.action {
            Action::Launch(id) => {
                let token = self.client.activation_token().ok().flatten();
                if let Err(err) = apps::launch_id_with_token(&id, token.as_deref()) {
                    log_warn!("search: 启动 {id} 失败: {err}");
                }
            }
            Action::FocusWindow(window_id) => {
                if let Err(err) = self.client.focus_window(window_id) {
                    log_warn!("search: 聚焦窗口 {window_id} 失败: {err}");
                }
            }
            Action::OpenPath(path) => {
                let text = path.display().to_string();
                let token = self.client.activation_token().ok().flatten();
                if let Err(err) = yimi_shell_core::spawn_process_with_token(
                    "xdg-open",
                    &[&text],
                    token.as_deref(),
                ) {
                    log_warn!("search: 打开 {text} 失败: {err}");
                }
            }
            Action::OpenUrl(url) => {
                let token = self.client.activation_token().ok().flatten();
                if let Err(err) =
                    yimi_shell_core::spawn_process_with_token("xdg-open", &[&url], token.as_deref())
                {
                    log_warn!("search: 打开 {url} 失败: {err}");
                }
            }
            Action::Copy(text) => {
                if !text.is_empty() {
                    if let Some(display) = gtk::gdk::Display::default() {
                        display.clipboard().set_text(&text);
                    }
                }
            }
            Action::RunProgram(program) => {
                let token = self.client.activation_token().ok().flatten();
                if let Err(err) =
                    yimi_shell_core::spawn_process_with_token(program, &[], token.as_deref())
                {
                    log_warn!("search: 启动 {program} 失败: {err}");
                }
            }
            Action::Power(action) => {
                if let Err(err) = action.run() {
                    log_warn!("search: 电源动作失败: {err}");
                }
            }
            Action::None => {}
        }
    }

    fn toggle(self: &Rc<Self>) {
        if self.window.is_visible() {
            self.hide();
        } else {
            self.reload_apps();
            self.show();
        }
    }

    fn show(self: &Rc<Self>) {
        self.window.set_keyboard_mode(KeyboardMode::Exclusive);
        self.window.set_visible(true);
        self.window.present();
        self.entry.grab_focus();
        let query = self.entry.text().to_string();
        self.on_query(query);
    }

    fn hide(self: &Rc<Self>) {
        self.window.set_keyboard_mode(KeyboardMode::None);
        self.window.set_visible(false);
    }
}

fn result_row(hit: &Hit) -> gtk::ListBoxRow {
    let row = gtk::ListBoxRow::new();
    row.add_css_class("search-row");
    let row_box = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    row_box.add_css_class("search-row-box");
    let image = match &hit.icon {
        HitIcon::App(icon) => app_image(icon, 22),
        HitIcon::Themed(candidates) => themed_candidates(candidates, 22),
    };
    image.set_valign(gtk::Align::Center);
    row_box.append(&image);

    let column = gtk::Box::new(gtk::Orientation::Vertical, 1);
    column.set_valign(gtk::Align::Center);
    let title = gtk::Label::new(Some(&hit.title));
    title.add_css_class("search-title");
    title.set_halign(gtk::Align::Start);
    let subtitle = gtk::Label::new(Some(&hit.subtitle));
    subtitle.add_css_class("search-subtitle");
    subtitle.set_halign(gtk::Align::Start);
    subtitle.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
    column.append(&title);
    column.append(&subtitle);
    row_box.append(&column);
    row.set_child(Some(&row_box));
    row
}

const WINDOW_ICONS: [&str; 4] = [
    "focus-windows-symbolic",
    "window-new-symbolic",
    "preferences-system-windows-symbolic",
    "applications-system-symbolic",
];
const FILE_ICONS: [&str; 5] = [
    "text-x-generic-symbolic",
    "text-plain-symbolic",
    "text-plain",
    "text-x-generic",
    "document-open-symbolic",
];
const CALC_ICONS: [&str; 4] = [
    "accessories-calculator-symbolic",
    "accessories-calculator",
    "calc-symbolic",
    "calc",
];
const ERROR_ICONS: [&str; 2] = ["dialog-error-symbolic", "dialog-warning-symbolic"];
const WEB_ICONS: [&str; 2] = ["system-search-symbolic", "edit-find-symbolic"];
const COMMAND_ICONS: [&str; 2] = ["utilities-terminal-symbolic", "terminal-symbolic"];

const COMMANDS: &[(&str, &str, CommandKind)] = &[
    ("设置", "settings", CommandKind::Program("yimi-settings")),
    (
        "启动台",
        "launchpad",
        CommandKind::Program("yimi-launchpad"),
    ),
    (
        "终端",
        "terminal",
        CommandKind::Program("/Applications/Terminal.mapp/bin/terminal"),
    ),
    ("文件", "files", CommandKind::Program("nautilus")),
    ("浏览器", "browser", CommandKind::Program("firefox")),
    ("注销", "logout", CommandKind::Power(PowerAction::Logout)),
];

#[derive(Clone, Copy)]
enum CommandKind {
    Program(&'static str),
    Power(PowerAction),
}

fn command_hits(query: &str) -> Vec<Hit> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return Vec::new();
    }
    COMMANDS
        .iter()
        .filter(|(zh, en, _)| zh.contains(&query) || en.contains(&query) || query.contains(en))
        .map(|(zh, en, kind)| Hit {
            icon: HitIcon::Themed(&COMMAND_ICONS),
            title: zh.to_string(),
            subtitle: format!("命令 · {en}"),
            action: match kind {
                CommandKind::Program(program) => Action::RunProgram(program),
                CommandKind::Power(action) => Action::Power(*action),
            },
        })
        .collect()
}

fn urlencode(text: &str) -> String {
    let mut encoded = String::new();
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                encoded.push(byte as char)
            }
            b' ' => encoded.push('+'),
            _ => encoded.push_str(&format!("%{byte:02X}")),
        }
    }
    encoded
}

fn app_image(icon: &str, size: i32) -> gtk::Image {
    if icon.starts_with('/') && std::path::Path::new(icon).is_file() {
        if let Ok(texture) = gtk::gdk::Texture::from_filename(icon) {
            let image = gtk::Image::from_paintable(Some(&texture));
            image.set_pixel_size(size);
            return image;
        }
    }
    if !icon.is_empty() {
        let display = gtk::gdk::Display::default();
        let has_icon = display
            .as_ref()
            .map(|display| gtk::IconTheme::for_display(display).has_icon(icon))
            .unwrap_or(false);
        if has_icon {
            let image = gtk::Image::from_icon_name(icon);
            image.set_pixel_size(size);
            return image;
        }
    }
    themed_image("application-x-executable-symbolic", size)
}

fn themed_image(icon: &str, size: i32) -> gtk::Image {
    let image = gtk::Image::from_icon_name(icon);
    image.set_pixel_size(size);
    image
}

fn themed_candidates(candidates: &[&str], size: i32) -> gtk::Image {
    if let Some(display) = gtk::gdk::Display::default() {
        let theme = gtk::IconTheme::for_display(&display);
        for name in candidates {
            if theme.has_icon(name) {
                return themed_image(name, size);
            }
        }
    }
    themed_image("application-x-executable-symbolic", size)
}

fn primary_monitor() -> Option<gtk::gdk::Monitor> {
    let display = gtk::gdk::Display::default()?;
    display.monitors().item(0)?.downcast().ok()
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
