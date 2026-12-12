//! Presentation adapter for a native AdwAlertDialog, without an Adw dependency.
use gtk::prelude::*;

/// Apply after adding the native dialog's responses and before presenting it.
/// Does not replace modal handling, response IDs, default response or close policy.
pub fn style_confirmation_dialog(dialog: &impl IsA<gtk::Widget>) {
    let widget = dialog.as_ref();
    widget.add_css_class("yimi-confirmation-dialog");
    fn align_text(widget: &gtk::Widget) {
        if let Some(label) = widget.downcast_ref::<gtk::Label>() {
            if label.has_css_class("title-2")
                || label.has_css_class("title-4")
                || label.has_css_class("body")
            {
                label.set_xalign(0.0);
                label.set_justify(gtk::Justification::Left);
            }
        }
        let mut child = widget.first_child();
        while let Some(current) = child {
            align_text(&current);
            child = current.next_sibling();
        }
    }
    align_text(widget);
    // AdwDialog reparents its content into a separate floating window on desktop.
    // Put the styling scope on that content as well, so it survives reparenting.
    if let Some(contents) = widget.first_child() {
        contents.add_css_class("yimi-confirmation-dialog");
        contents.add_css_class("yimi-confirmation-surface");
    }
}
