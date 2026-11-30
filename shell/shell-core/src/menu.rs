//! Minimal `com.canonical.dbusmenu` client.
//!
//! StatusNotifierItem 应用（AppIndicator/libayatana，以及 Clash Verge、CC
//! Switch 等）通常不实现 `Activate`/`ContextMenu`，它们把菜单放在
//! `com.canonical.dbusmenu` 里，等宿主自己取 `GetLayout` 渲染、点击时回调
//! `Event`。这里只做取布局与发点击，渲染在 `yimi-shell` 的 tray menu。

use std::collections::HashMap;

use zbus::zvariant::{OwnedValue, Value};

use crate::{Error, Result};

pub const MENU_INTERFACE: &str = "com.canonical.dbusmenu";

/// dbusmenu 的一个节点。`children` 为空表示叶子。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MenuNode {
    pub id: i32,
    pub label: String,
    pub enabled: bool,
    pub visible: bool,
    pub separator: bool,
    pub toggle_type: String,
    pub toggle_state: i32,
    pub children: Vec<MenuNode>,
}

impl MenuNode {
    pub fn has_submenu(&self) -> bool {
        self.children
            .iter()
            .any(|child| child.visible && !child.separator)
    }

    /// 过滤掉 `visible=false` 的项和连续/首尾分隔线。
    pub fn visible_children(&self) -> Vec<MenuNode> {
        let mut out: Vec<MenuNode> = Vec::new();
        for child in &self.children {
            if !child.visible {
                continue;
            }
            if child.separator && (out.is_empty() || out.last().is_some_and(|c| c.separator)) {
                continue;
            }
            out.push(child.clone());
        }
        while out.last().is_some_and(|child| child.separator) {
            out.pop();
        }
        out
    }
}

/// `(id, properties, children)`；children 暂存为 `OwnedValue`，递归时再转换。
/// 直接写成递归结构体会让 `Type` 的 SIGNATURE 常量自引用（E0391）。
type RawNode = (i32, HashMap<String, OwnedValue>, Vec<OwnedValue>);

fn string_prop(props: &HashMap<String, OwnedValue>, key: &str) -> Option<String> {
    let value = props.get(key)?.try_clone().ok()?;
    String::try_from(value).ok()
}

fn bool_prop(props: &HashMap<String, OwnedValue>, key: &str) -> Option<bool> {
    let value = props.get(key)?.try_clone().ok()?;
    bool::try_from(value).ok()
}

fn i32_prop(props: &HashMap<String, OwnedValue>, key: &str) -> Option<i32> {
    let value = props.get(key)?.try_clone().ok()?;
    i32::try_from(value).ok()
}

fn convert(raw: RawNode) -> MenuNode {
    let (id, props, children) = raw;
    let kind = string_prop(&props, "type").unwrap_or_default();
    MenuNode {
        id,
        // dbusmenu 用 `_` 标快捷键；GTK 不做 mnemonic 解析，直接去掉。
        label: string_prop(&props, "label")
            .unwrap_or_default()
            .replace('_', ""),
        enabled: bool_prop(&props, "enabled").unwrap_or(true),
        visible: bool_prop(&props, "visible").unwrap_or(true),
        separator: kind == "separator",
        toggle_type: string_prop(&props, "toggle-type").unwrap_or_default(),
        toggle_state: i32_prop(&props, "toggle-state").unwrap_or(-1),
        children: children
            .into_iter()
            .filter_map(|child| RawNode::try_from(child).ok())
            .map(convert)
            .collect(),
    }
}

fn connect() -> Result<zbus::blocking::Connection> {
    zbus::blocking::Connection::session()
        .map_err(|err| Error::Unavailable(format!("会话总线不可用: {err}")))
}

/// 读取整个菜单树。`service` 是 SNI 的 bus name，`path` 是 `Menu` 属性。
pub fn fetch(service: &str, path: &str) -> Result<MenuNode> {
    let conn = connect()?;
    let proxy = zbus::blocking::Proxy::new(&conn, service, path, MENU_INTERFACE)
        .map_err(|err| Error::Other(format!("dbusmenu proxy: {err}")))?;

    // 有些应用在 AboutToShow 里刷新动态条目的 label（Clash 的延迟数字）。
    let _: std::result::Result<(), _> = proxy.call("AboutToShow", &(0i32,));

    let (_, root): (u32, RawNode) = proxy
        .call("GetLayout", &(0i32, -1i32, Vec::<String>::new()))
        .map_err(|err| Error::Other(format!("GetLayout({service} {path}): {err}")))?;

    Ok(convert(root))
}

/// 通知应用菜单项被点击。`Event(id, "clicked", <int32 0>, timestamp)`。
pub fn clicked(service: &str, path: &str, id: i32) -> Result<()> {
    let conn = connect()?;
    let proxy = zbus::blocking::Proxy::new(&conn, service, path, MENU_INTERFACE)
        .map_err(|err| Error::Other(format!("dbusmenu proxy: {err}")))?;
    let variant = Value::from(0i32);
    proxy
        .call::<_, _, ()>("Event", &(id, "clicked", variant, 0u32))
        .map_err(|err| Error::Other(format!("Event({service} {path} #{id}): {err}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(id: i32, label: &str) -> MenuNode {
        MenuNode {
            id,
            label: label.to_string(),
            enabled: true,
            visible: true,
            ..MenuNode::default()
        }
    }

    fn separator() -> MenuNode {
        MenuNode {
            visible: true,
            separator: true,
            ..MenuNode::default()
        }
    }

    #[test]
    fn has_submenu_ignores_separators() {
        let mut parent = node(1, "parent");
        parent.children = vec![separator()];
        assert!(!parent.has_submenu());

        parent.children = vec![node(2, "child")];
        assert!(parent.has_submenu());
    }

    #[test]
    fn visible_children_drops_hidden_and_stray_separators() {
        let mut parent = node(1, "parent");
        let mut hidden = node(2, "hidden");
        hidden.visible = false;
        parent.children = vec![
            separator(),
            node(3, "a"),
            separator(),
            separator(),
            hidden,
            separator(),
        ];

        let visible: Vec<String> = parent
            .visible_children()
            .into_iter()
            .map(|child| {
                if child.separator {
                    "-".to_string()
                } else {
                    child.label
                }
            })
            .collect();
        assert_eq!(visible, vec!["a"]);
    }

    #[test]
    fn visible_children_keeps_inner_separator() {
        let mut parent = node(1, "parent");
        parent.children = vec![node(2, "a"), separator(), node(3, "b")];
        assert_eq!(parent.visible_children().len(), 3);
    }
}
