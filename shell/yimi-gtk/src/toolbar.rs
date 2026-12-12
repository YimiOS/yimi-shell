//! Compact actions used by terminal toolbars and in-content search.
use gtk::prelude::*;

/// Icon-only action with an accessible name independent of its tooltip.
pub fn icon_button(icon: &str, name: &str, tooltip: &str) -> gtk::Button {
    let button = gtk::Button::builder()
        .icon_name(icon)
        .tooltip_text(tooltip)
        .build();
    button.add_css_class("yimi-icon-button");
    button.update_property(&[gtk::accessible::Property::Label(name)]);
    button
}

pub fn menu_button(model: &impl IsA<gtk::gio::MenuModel>, name: &str) -> gtk::MenuButton {
    let button = gtk::MenuButton::builder()
        .icon_name("open-menu-symbolic")
        .tooltip_text(name)
        .menu_model(model)
        .build();
    button.add_css_class("yimi-menu-button");
    button.update_property(&[gtk::accessible::Property::Label(name)]);
    button
}

/// Search presentation only. Applications own matching, regex and result counts.
#[derive(Clone)]
pub struct SearchToolbar {
    pub bar: gtk::SearchBar,
    pub entry: gtk::SearchEntry,
    pub previous: gtk::Button,
    pub next: gtk::Button,
    pub close: gtk::Button,
    status: gtk::Label,
}

impl SearchToolbar {
    pub fn new(placeholder: &str) -> Self {
        let entry = gtk::SearchEntry::new();
        entry.set_placeholder_text(Some(placeholder));
        entry.set_hexpand(true);
        entry.set_width_chars(24);
        entry.add_css_class("yimi-input");
        entry.update_property(&[gtk::accessible::Property::Label(placeholder)]);
        let previous = icon_button("go-up-symbolic", "上一处", "上一处 (Shift+Enter)");
        let next = icon_button("go-down-symbolic", "下一处", "下一处 (Enter)");
        let close = icon_button("window-close-symbolic", "关闭查找", "关闭查找 (Esc)");
        for (button, signal) in [(&previous, "previous-match"), (&next, "next-match")] {
            let weak_entry = entry.downgrade();
            button.connect_clicked(move |_| {
                if let Some(entry) = weak_entry.upgrade() {
                    entry.emit_by_name::<()>(signal, &[]);
                }
            });
        }
        let status = gtk::Label::new(None);
        status.set_wrap(true);
        status.add_css_class("yimi-muted");
        status.set_visible(false);
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        row.append(&entry);
        row.append(&previous);
        row.append(&next);
        row.append(&close);
        let content = gtk::Box::new(gtk::Orientation::Vertical, 6);
        content.append(&row);
        content.append(&status);
        let bar = gtk::SearchBar::builder().child(&content).build();
        bar.add_css_class("yimi-search-toolbar");
        bar.connect_entry(&entry);
        let weak_bar = bar.downgrade();
        close.connect_clicked(move |_| {
            if let Some(bar) = weak_bar.upgrade() {
                bar.set_search_mode(false);
            }
        });
        let weak_bar = bar.downgrade();
        entry.connect_stop_search(move |_| {
            if let Some(bar) = weak_bar.upgrade() {
                bar.set_search_mode(false);
            }
        });
        Self {
            bar,
            entry,
            previous,
            next,
            close,
            status,
        }
    }

    /// `None` clears feedback; invalid input also gets the native error class.
    pub fn set_feedback(&self, message: Option<&str>, error: bool) {
        self.status.set_text(message.unwrap_or(""));
        self.status.set_visible(message.is_some());
        if error {
            self.entry.add_css_class("error");
            self.status.add_css_class("yimi-danger");
        } else {
            self.entry.remove_css_class("error");
            self.status.remove_css_class("yimi-danger");
        }
    }
}
