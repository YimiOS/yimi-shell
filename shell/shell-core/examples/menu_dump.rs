//! 调试用：打印某个 StatusNotifierItem 的 dbusmenu 树。
//!
//! 用法：`menu_dump <service> <menu-object-path> [--click <label>]`。

use yimi_shell_core::menu;

fn print(node: &menu::MenuNode, depth: usize) {
    let indent = "  ".repeat(depth);
    if node.separator {
        println!("{indent}---");
    } else {
        let check = if node.toggle_state == 1 { "✓ " } else { "" };
        println!("{indent}#{} {check}{}", node.id, node.label);
    }
    for child in &node.children {
        print(child, depth + 1);
    }
}

fn find<'a>(node: &'a menu::MenuNode, label: &str) -> Option<&'a menu::MenuNode> {
    if !node.separator && node.label == label {
        return Some(node);
    }
    node.children.iter().find_map(|child| find(child, label))
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (Some(service), Some(path)) = (args.first(), args.get(1)) else {
        eprintln!("usage: menu_dump <service> <menu-object-path>");
        std::process::exit(2);
    };
    match menu::fetch(service, path) {
        Ok(root) if args.get(2).map(String::as_str) == Some("--click") => {
            let Some(label) = args.get(3) else {
                eprintln!("missing label");
                std::process::exit(2);
            };
            let Some(node) = find(&root, label) else {
                eprintln!("label not found: {label}");
                std::process::exit(1);
            };
            match menu::clicked(service, path, node.id) {
                Ok(()) => println!("clicked #{} {label}", node.id),
                Err(err) => {
                    eprintln!("click failed: {err}");
                    std::process::exit(1);
                }
            }
        }
        Ok(root) => print(&root, 0),
        Err(err) => {
            eprintln!("fetch failed: {err}");
            std::process::exit(1);
        }
    }
}
