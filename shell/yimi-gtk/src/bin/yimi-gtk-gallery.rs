//! Uninstalled component gallery: cargo run -p yimi-gtk --bin yimi-gtk-gallery
use gtk::prelude::*;
use yimi_gtk::{button, card, entry, label, page, ButtonVariant, Theme, ThemeProvider};

fn main() -> gtk::glib::ExitCode {
    // GTK 4.18 GPU text rendering clips the bottom strokes of CJK glyphs on
    // this desktop. Cairo renders the same Pango layouts correctly. Set before
    // GTK starts any threads; retain explicit renderer overrides for comparison.
    if std::env::var_os("GSK_RENDERER").is_none() {
        std::env::set_var("GSK_RENDERER", "cairo");
    }
    #[cfg(feature = "adwaita-preview")]
    libadwaita::init().expect("initialize Adwaita preview");
    let app = gtk::Application::builder()
        .application_id("dev.yimi.GtkGallery")
        .build();
    app.connect_activate(|app| {
        if let Some(window) = app.active_window() {
            window.present();
            return;
        }
        let display = gtk::gdk::Display::default().expect("GTK display");
        let theme = ThemeProvider::new(&display, Theme::Light);
        let window = gtk::ApplicationWindow::builder()
            .application(app)
            .title("Yimi GTK · 组件预览")
            .default_width(820)
            .default_height(820)
            .build();
        window.add_css_class("yimi-window");
        let content = page();
        let heading = gtk::Box::new(gtk::Orientation::Horizontal, 16);
        let title = label("Yimi GTK", "yimi-title");
        title.set_hexpand(true);
        heading.append(&title);
        let dark = gtk::CheckButton::with_label("深色主题");
        dark.add_css_class("yimi-theme-toggle");
        dark.set_valign(gtk::Align::Center);
        let theme_switch = theme.clone();
        dark.connect_toggled(move |toggle| {
            theme_switch.set_theme(if toggle.is_active() {
                Theme::Dark
            } else {
                Theme::Light
            });
        });
        heading.append(&dark);
        content.append(&heading);
        content.append(&label(
            "基于 TDesign 的原生组件 · 点击控件体验状态，按 Tab 检查键盘焦点。",
            "yimi-subtitle",
        ));

        #[cfg(feature = "adwaita-preview")]
        {
            use libadwaita::prelude::*;
            let preview = button("关闭确认弹窗", ButtonVariant::Secondary);
            let parent = window.downgrade();
            preview.connect_clicked(move |_| {
                let Some(parent) = parent.upgrade() else {
                    return;
                };
                let dialog = libadwaita::AlertDialog::new(
                    Some("终端仍在运行"),
                    Some("有 2 个标签仍在运行进程。关闭窗口会结束所有标签中的进程。确定关闭？"),
                );
                dialog.add_response("cancel", "取消");
                dialog.add_response("confirm", "关闭终端");
                dialog.set_response_appearance(
                    "confirm",
                    libadwaita::ResponseAppearance::Destructive,
                );
                dialog.set_default_response(Some("cancel"));
                dialog.set_close_response("cancel");
                yimi_gtk::style_confirmation_dialog(&dialog);
                dialog.present(Some(&parent));
                if let Some(path) = std::env::var_os("YIMI_GTK_DIALOG_CAPTURE") {
                    let path = std::path::PathBuf::from(path);
                    let dialog = dialog.clone();
                    let renderer = parent.renderer();
                    gtk::glib::timeout_add_local_once(
                        std::time::Duration::from_millis(500),
                        move || {
                            if let Some(contents) = dialog.first_child() {
                                let paintable = gtk::WidgetPaintable::new(Some(&contents));
                                let snapshot = gtk::Snapshot::new();
                                paintable.snapshot(
                                    &snapshot,
                                    contents.width() as f64,
                                    contents.height() as f64,
                                );
                                if let Some(node) = snapshot.to_node() {
                                    renderer
                                        .expect("gallery renderer")
                                        .render_texture(&node, None)
                                        .save_to_png(path)
                                        .unwrap();
                                }
                            }
                        },
                    );
                }
            });
            content.append(&preview);
        }

        let tabs_demo = section("卡片标签页 · TDesign Card Tabs");
        let tabs = yimi_gtk::CardTabs::new();
        tabs.widget().set_size_request(-1, 150);
        tabs.widget().set_vexpand(false);
        for title in ["原有选项卡1", "原有选项卡2"] {
            add_demo_tab(&tabs, title);
        }
        tabs.widget().set_current_page(Some(1));
        let tabs_state = std::rc::Rc::new(tabs.clone());
        let weak_tabs = std::rc::Rc::downgrade(&tabs_state);
        let counter = std::cell::Cell::new(2u32);
        tabs.add_button().connect_clicked(move |_| {
            if let Some(tabs) = weak_tabs.upgrade() {
                counter.set(counter.get() + 1);
                add_demo_tab(&tabs, &format!("新增选项卡{}", counter.get()));
                tabs.widget()
                    .set_current_page(Some(tabs.widget().n_pages() - 1));
            }
        });
        window.connect_destroy(move |_| {
            let _ = &tabs_state;
        });
        tabs_demo.append(tabs.widget());
        content.append(&tabs_demo);

        let terminal_controls = section("终端使用的组件 · 工具按钮、菜单与查找条");
        let actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let add = yimi_gtk::icon_button("list-add-symbolic", "新建标签", "新建标签");
        let menu = gtk::gio::Menu::new();
        menu.append(Some("查找"), Some("win.find"));
        let menu_button = yimi_gtk::menu_button(&menu, "菜单");
        actions.append(&add);
        actions.append(&menu_button);
        terminal_controls.append(&actions);
        let search = yimi_gtk::SearchToolbar::new("查找组件示例");
        search.bar.set_search_mode(true);
        let open_search = gtk::gio::SimpleAction::new("find", None);
        let bar = search.bar.clone();
        open_search.connect_activate(move |_, _| bar.set_search_mode(true));
        window.add_action(&open_search);
        let bar = search.bar.clone();
        add.connect_clicked(move |_| bar.set_search_mode(true));
        terminal_controls.append(&search.bar);
        terminal_controls.append(&label(
            "标签栏与关闭确认框沿用原生行为，样式已接入实际终端。",
            "yimi-muted",
        ));
        content.append(&terminal_controls);

        let typography = section("文字与语义颜色");
        typography.append(&label("标题 · 让原生应用保持一致", "yimi-title"));
        typography.append(&label(
            "说明文字 · 文件、终端与系统工具共享同一套视觉语言。",
            "yimi-subtitle",
        ));
        typography.append(&label("辅助文字 · 12 px", "yimi-muted"));
        let states = gtk::Box::new(gtk::Orientation::Horizontal, 24);
        for (text, class) in [
            ("操作成功", "yimi-success"),
            ("需要注意", "yimi-warning"),
            ("操作失败", "yimi-danger"),
        ] {
            states.append(&label(text, class));
        }
        typography.append(&states);
        content.append(&typography);

        let buttons = section("按钮");
        let feedback = label("点击任意按钮查看反馈。", "yimi-muted");
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        for (text, variant) in [
            ("主要操作", ButtonVariant::Primary),
            ("次要操作", ButtonVariant::Secondary),
            ("危险操作", ButtonVariant::Danger),
        ] {
            let control = button(text, variant);
            let feedback = feedback.clone();
            control.connect_clicked(move |_| feedback.set_text(&format!("已点击：{text}")));
            row.append(&control);
        }
        buttons.append(&row);
        let disabled = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        for (text, variant) in [
            ("主要操作", ButtonVariant::Primary),
            ("次要操作", ButtonVariant::Secondary),
            ("危险操作", ButtonVariant::Danger),
        ] {
            let control = button(text, variant);
            control.set_sensitive(false);
            disabled.append(&control);
        }
        buttons.append(&disabled);
        buttons.append(&feedback);
        content.append(&buttons);

        let inputs = section("输入框");
        inputs.append(&entry("请输入内容"));
        let filled = entry("");
        filled.set_text("已输入的内容 · Yimi GTK");
        inputs.append(&filled);
        let unavailable = entry("当前不可输入");
        unavailable.set_sensitive(false);
        inputs.append(&unavailable);
        content.append(&inputs);

        let surfaces = section("页面与卡片");
        surfaces.append(&label(
            "24 px 页面留白 / 16 px 卡片内边距 / 6 px 卡片圆角",
            "yimi-subtitle",
        ));
        content.append(&surfaces);

        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&content)
            .build();
        window.set_child(Some(&scroll));
        window.present();
        if let Some(directory) = std::env::var_os("YIMI_GTK_GALLERY_CAPTURE_DIR") {
            let directory = std::path::PathBuf::from(directory);
            std::fs::create_dir_all(&directory).expect("create capture directory");
            let capture_window = window.clone();
            let capture_theme_toggle = dark.clone();
            gtk::glib::timeout_add_local_once(std::time::Duration::from_millis(900), move || {
                capture(&capture_window, &directory.join("light.png"));
                capture_theme_toggle.set_active(true);
                let capture_theme_toggle = capture_theme_toggle.clone();
                gtk::glib::timeout_add_local_once(
                    std::time::Duration::from_millis(500),
                    move || {
                        capture(&capture_window, &directory.join("dark.png"));
                        capture_theme_toggle.set_active(false);
                    },
                );
            });
        }
    });
    app.run()
}

fn section(title: &str) -> gtk::Box {
    let section = card();
    let heading = label(title, "yimi-subtitle");
    section.append(&heading);
    section
}

// Developer preview export; captures this window only, without desktop contents.
fn capture(window: &gtk::ApplicationWindow, path: &std::path::Path) {
    let paintable = gtk::WidgetPaintable::new(Some(window));
    let snapshot = gtk::Snapshot::new();
    paintable.snapshot(&snapshot, window.width() as f64, window.height() as f64);
    let node = snapshot.to_node().expect("gallery render node");
    window
        .renderer()
        .expect("gallery renderer")
        .render_texture(&node, None)
        .save_to_png(path)
        .expect("save gallery preview");
}

fn add_demo_tab(tabs: &yimi_gtk::CardTabs, title: &str) {
    let content = label(&format!("{title}内容"), "yimi-subtitle");
    content.set_margin_top(24);
    content.set_margin_bottom(24);
    content.set_margin_start(24);
    content.set_margin_end(24);
    let tab = tabs.append(title, &content, true);
    let notebook = tabs.widget().downgrade();
    let child = tab.child.downgrade();
    tab.close.connect_clicked(move |_| {
        if let (Some(notebook), Some(child)) = (notebook.upgrade(), child.upgrade()) {
            if let Some(index) = notebook.page_num(&child) {
                notebook.remove_page(Some(index));
            }
        }
    });
}
