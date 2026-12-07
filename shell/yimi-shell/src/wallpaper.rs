//! Quiet built-in wallpaper, on the background layer with an empty input region.
//! The SVG is bundled into the binary, so installed sessions need no source path.
use gtk::prelude::*;
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};

pub fn build(app: &gtk::Application) -> gtk::Window {
    let window = gtk::Window::builder()
        .application(app)
        .title("Yimi Wallpaper")
        .decorated(false)
        .build();
    window.init_layer_shell();
    window.set_namespace(Some("yimi-shell-wallpaper"));
    window.set_layer(Layer::Background);
    window.set_keyboard_mode(KeyboardMode::None);
    // -1 covers the full output, including the area underneath Panel and Dock;
    // it neither reserves usable space nor participates in keyboard focus.
    window.set_exclusive_zone(-1);
    for edge in [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right] {
        window.set_anchor(edge, true);
    }
    if let Some(monitor) = crate::monitors::primary() {
        window.set_monitor(Some(&monitor));
    }
    let loader = gtk::gdk_pixbuf::PixbufLoader::with_type("svg")
        .expect("SVG wallpaper loader must be available");
    loader
        .write(include_bytes!("../assets/wallpapers/yimi-dusk.svg"))
        .expect("bundled wallpaper is valid SVG");
    loader.close().expect("bundled wallpaper loads");
    let texture = gtk::gdk::Texture::for_pixbuf(&loader.pixbuf().expect("wallpaper pixels"));
    let picture = gtk::Picture::for_paintable(&texture);
    picture.set_content_fit(gtk::ContentFit::Cover);
    picture.set_can_shrink(true);
    window.set_child(Some(&picture));
    // A desktop background must never swallow application/desktop pointer input.
    window.connect_realize(|window| {
        if let Some(surface) = window.surface() {
            surface.set_input_region(Some(&gtk::cairo::Region::create()));
        }
    });
    window
}

/// Apply the same background to a running session without restarting its Shell.
/// This helper has a separate application id; it cannot activate Panel/overlays.
pub fn run_only() -> gtk::glib::ExitCode {
    let app = gtk::Application::builder()
        .application_id("dev.yimi.Wallpaper")
        .build();
    app.connect_activate(|app| {
        if app.windows().is_empty() {
            build(app).present();
        }
    });
    app.run_with_args(&["yimi-wallpaper"])
}
