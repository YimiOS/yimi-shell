//! 调试用：直接读写 Dock 固定项（与右键菜单走同一套函数）。
//!
//! 用法：`dock_ctl list | dock_ctl pin <id> | dock_ctl unpin <id>`

use yimi_shell_core::dock;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("pin") if args.len() == 2 => dock::pin(&args[1]),
        Some("unpin") if args.len() == 2 => dock::unpin(&args[1]),
        _ => dock::pinned(),
    };
    match result {
        Ok(pinned) => {
            for id in pinned {
                println!("{id}");
            }
        }
        Err(err) => {
            eprintln!("dock_ctl: {err}");
            std::process::exit(1);
        }
    }
}
