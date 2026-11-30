//! 调试用：按规范 ID 启动应用（走 desktop-index 的 launch 路径）。
use yimi_shell_core::apps;

fn main() {
    let id = std::env::args().nth(1).unwrap_or_default();
    match apps::launch_id(&id) {
        Ok(()) => println!("launched: {id}"),
        Err(err) => println!("failed: {err}"),
    }
}
