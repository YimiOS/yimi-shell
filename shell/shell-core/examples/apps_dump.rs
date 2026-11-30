//! 调试用：打印应用目录里每个条目的 id/name/icon。
use yimi_shell_core::apps;

fn main() {
    for app in apps::list_apps() {
        println!("{}\t{}\t{}", app.id, app.name, app.icon);
    }
}
