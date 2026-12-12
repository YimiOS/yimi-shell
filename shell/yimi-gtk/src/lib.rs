//! Shared GTK primitives. Applications own business logic and theme preference.
use gtk::prelude::*;

pub use gtk;

#[derive(Clone, Copy, Debug)]
pub enum Theme {
    Light,
    Dark,
}

/// Install once per display and retain the handle when appearance can change.
/// No global GTK settings are modified; only `yimi-*` classes are styled.
#[derive(Clone)]
pub struct ThemeProvider(gtk::CssProvider);

impl ThemeProvider {
    pub fn new(display: &gtk::gdk::Display, theme: Theme) -> Self {
        let provider = Self(gtk::CssProvider::new());
        provider.set_theme(theme);
        gtk::style_context_add_provider_for_display(
            display,
            &provider.0,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        provider
    }

    pub fn set_theme(&self, theme: Theme) {
        self.0.load_from_string(&stylesheet(theme));
    }
}

pub fn stylesheet(theme: Theme) -> String {
    let tokens = match theme {
        Theme::Light => include_str!("light.css"),
        Theme::Dark => include_str!("dark.css"),
    };
    format!("{tokens}\n{}", include_str!("components.css"))
}

#[derive(Clone, Copy, Debug)]
pub enum ButtonVariant {
    Primary,
    Secondary,
    Danger,
}

pub fn button(label: &str, variant: ButtonVariant) -> gtk::Button {
    let button = gtk::Button::with_label(label);
    button.add_css_class("yimi-button");
    button.add_css_class(match variant {
        ButtonVariant::Primary => "yimi-primary",
        ButtonVariant::Secondary => "yimi-secondary",
        ButtonVariant::Danger => "yimi-danger-button",
    });
    button
}

pub fn page() -> gtk::Box {
    let page = gtk::Box::new(gtk::Orientation::Vertical, 16);
    page.add_css_class("yimi-page");
    page
}

pub fn card() -> gtk::Box {
    let card = gtk::Box::new(gtk::Orientation::Vertical, 12);
    card.add_css_class("yimi-card");
    card
}

pub fn entry(placeholder: &str) -> gtk::Entry {
    let entry = gtk::Entry::new();
    entry.set_placeholder_text(Some(placeholder));
    entry.add_css_class("yimi-input");
    entry
}

/// Wrapping, left-aligned plain text; never interprets application text as markup.
pub fn label(text: &str, class: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    label.set_xalign(0.0);
    label.set_wrap(true);
    label.add_css_class(class);
    label
}

mod toolbar;
pub use toolbar::{icon_button, menu_button, SearchToolbar};

mod tabs;
pub use tabs::{CardTab, CardTabs};

mod dialog;
pub use dialog::style_confirmation_dialog;
