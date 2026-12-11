//! Run with --features gtk4-icons --example audit-app-catalog in a desktop session.
#[cfg(feature = "gtk4-icons")]
fn main() {
    use yimi_desktop_index::{bundle_entry, find_window_app, icon, list_apps};
    gtk4::init().expect("需要可用的 GTK4 桌面会话");
    let catalog = list_apps();
    let mut checked = 0;
    for dir in [
        std::path::PathBuf::from("/Applications"),
        std::env::var_os("HOME")
            .map(std::path::PathBuf::from)
            .unwrap()
            .join("Applications"),
    ] {
        let Ok(items) = std::fs::read_dir(dir) else {
            continue;
        };
        for item in items.flatten() {
            let Some(entry) = bundle_entry(&item.path()) else {
                continue;
            };
            let indexed = catalog
                .iter()
                .find(|app| app.id == entry.id)
                .expect("应用包未进入索引");
            // A user bundle may intentionally shadow an installed system bundle.
            if indexed.icon != entry.icon {
                continue;
            }
            let decoded = !entry.icon.is_empty()
                && gtk4::gdk::Texture::from_file(&gtk4::gio::File::for_path(&entry.icon)).is_ok();
            let image = icon::image(&entry.icon, 48);
            if decoded {
                assert!(image.paintable().is_some());
            } else {
                assert_eq!(
                    image.icon_name().as_deref(),
                    Some("application-x-executable-symbolic")
                );
            }
            println!("{} | {} | decoded={decoded}", entry.id, entry.icon);
            checked += 1;
        }
    }
    // Exercise recycled cells: a broken resource must not retain the old icon.
    let image = icon::image("/missing/icon.png", 16);
    assert_eq!(
        image.icon_name().as_deref(),
        Some("application-x-executable-symbolic")
    );
    for name in ["terminal", "files", "screenshot", "settings", "archive"] {
        let expected = format!("mapp:org.yimi.{}{}", name[..1].to_uppercase(), &name[1..]);
        if catalog.iter().any(|app| app.id == expected) {
            assert_eq!(
                find_window_app(&catalog, name).map(|app| app.id.as_str()),
                Some(expected.as_str())
            );
        }
    }
    println!("checked {checked} bundles; native identities and GTK4 fallback verified");
}
#[cfg(not(feature = "gtk4-icons"))]
fn main() {
    panic!("请启用 --features gtk4-icons");
}
