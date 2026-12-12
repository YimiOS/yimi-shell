//! TDesign-inspired card tabs built on GTK's native notebook semantics.
use gtk::prelude::*;

/// Card-style tabs and their content. Close and add actions are requests only:
/// the application decides whether to create/remove pages or ask for confirmation.
#[derive(Clone)]
pub struct CardTabs {
    notebook: gtk::Notebook,
    add: gtk::Button,
}

/// Stable page handle. Keep this instead of a page index, which changes on reorder.
#[derive(Clone)]
pub struct CardTab {
    pub child: gtk::Widget,
    pub title: gtk::Label,
    pub close: gtk::Button,
}

impl Default for CardTabs {
    fn default() -> Self {
        Self::new()
    }
}

impl CardTabs {
    pub fn new() -> Self {
        let notebook = gtk::Notebook::new();
        notebook.add_css_class("yimi-card-tabs");
        notebook.set_scrollable(true);
        notebook.set_show_border(true);
        notebook.set_hexpand(true);
        notebook.set_vexpand(true);
        let add = crate::icon_button("list-add-symbolic", "新增标签", "新增标签");
        add.add_css_class("yimi-card-tabs-add");
        notebook.set_action_widget(&add, gtk::PackType::End);
        add.set_visible(true);
        Self { notebook, add }
    }

    pub fn widget(&self) -> &gtk::Notebook {
        &self.notebook
    }
    pub fn add_button(&self) -> &gtk::Button {
        &self.add
    }

    /// Add a page without changing an existing selection. Content must be unparented.
    pub fn append(&self, title: &str, child: &impl IsA<gtk::Widget>, closable: bool) -> CardTab {
        let text = gtk::Label::new(Some(title));
        text.set_ellipsize(gtk::pango::EllipsizeMode::End);
        text.set_max_width_chars(24);
        text.set_width_chars(16);
        let close = crate::icon_button("window-close-symbolic", "关闭标签", "关闭标签");
        close.add_css_class("yimi-card-tabs-close");
        close.set_visible(closable);
        let heading = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        heading.append(&text);
        heading.append(&close);
        self.notebook.append_page(child, Some(&heading));
        self.notebook.set_tab_reorderable(child, true);
        self.notebook.page(child).set_tab_expand(false);
        self.notebook.page(child).set_tab_fill(true);
        CardTab {
            child: child.as_ref().clone(),
            title: text,
            close,
        }
    }

    pub fn select(&self, tab: &CardTab) {
        if let Some(index) = self.notebook.page_num(&tab.child) {
            self.notebook.set_current_page(Some(index));
        }
    }

    /// Returns false for a stale/already removed page; never removes another tab.
    pub fn remove(&self, tab: &CardTab) -> bool {
        if let Some(index) = self.notebook.page_num(&tab.child) {
            self.notebook.remove_page(Some(index));
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires a desktop display"]
    fn card_tab_requests_and_stable_handles() {
        gtk::init().unwrap();
        let tabs = CardTabs::new();
        let a = tabs.append("色 组 态 与", &gtk::Label::new(Some("A")), true);
        let b = tabs.append("第二页", &gtk::Label::new(Some("B")), false);
        let c = tabs.append("第三页", &gtk::Label::new(Some("C")), true);
        let close_requests = std::rc::Rc::new(std::cell::Cell::new(0));
        let requests = close_requests.clone();
        a.close
            .connect_clicked(move |_| requests.set(requests.get() + 1));
        a.close.emit_clicked();
        assert_eq!(close_requests.get(), 1);
        assert_eq!(
            tabs.widget().n_pages(),
            3,
            "close is a request, not automatic removal"
        );
        assert!(!b.close.is_visible());
        tabs.select(&c);
        tabs.widget().reorder_child(&a.child, Some(2));
        assert!(tabs.remove(&a));
        assert!(
            !tabs.remove(&a),
            "stale handles cannot remove a different page"
        );
        assert_eq!(tabs.widget().n_pages(), 2);
        assert_eq!(
            tabs.widget().nth_page(tabs.widget().current_page()),
            Some(c.child)
        );
        b.title.set_text("已重命名");
        assert_eq!(b.title.text(), "已重命名");
        let adds = std::rc::Rc::new(std::cell::Cell::new(0));
        let calls = adds.clone();
        tabs.add_button()
            .connect_clicked(move |_| calls.set(calls.get() + 1));
        tabs.add_button().emit_clicked();
        assert_eq!(adds.get(), 1);
        assert_eq!(tabs.widget().n_pages(), 2);
    }
}
