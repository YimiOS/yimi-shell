//! One GTK4 loader for Files, Dock and Launchpad; invalid assets always fall back.
use gtk4::{gdk, prelude::*, IconTheme, Image};

pub fn set_image(image: &Image, icon: &str, size: i32) {
    // Reset recycled cells before trying a different resource.
    image.clear();
    image.set_pixel_size(size);
    if std::path::Path::new(icon).is_absolute() {
        if let Ok(texture) = gdk::Texture::from_file(&gtk4::gio::File::for_path(icon)) {
            image.set_paintable(Some(&texture));
            return;
        }
    } else if !icon.is_empty() && IconTheme::for_display(&image.display()).has_icon(icon) {
        image.set_icon_name(Some(icon));
        return;
    }
    image.set_icon_name(Some("application-x-executable-symbolic"));
}

pub fn image(icon: &str, size: i32) -> Image {
    let image = Image::new();
    set_image(&image, icon, size);
    image
}
