//! `org.freedesktop.Notifications` 桌面通知。
//!
//! 走用户会话总线；没有通知守护进程（比如只有 TTY）时返回错误，调用方
//! 应把通知当成“锦上添花”，不能因为发不出去就中断主流程。

use std::collections::HashMap;

use zbus::zvariant::Value;

use crate::error::Result;

/// 通知紧急程度，对应 `urgency` hint。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Urgency {
    Low = 0,
    Normal = 1,
    Critical = 2,
}

/// 一条桌面通知。
#[derive(Debug, Clone)]
pub struct Notification {
    pub app_name: String,
    pub summary: String,
    pub body: String,
    pub icon: String,
    pub urgency: Urgency,
    /// 毫秒；`-1` 表示由守护进程决定。
    pub timeout_ms: i32,
    /// `(action key, 显示文本)`；需要守护进程支持 actions。
    pub actions: Vec<(String, String)>,
}

impl Notification {
    pub fn new(summary: impl Into<String>) -> Self {
        Self {
            app_name: "Yimi".to_string(),
            summary: summary.into(),
            body: String::new(),
            icon: String::new(),
            urgency: Urgency::Normal,
            timeout_ms: 5000,
            actions: Vec::new(),
        }
    }

    pub fn body(mut self, body: impl Into<String>) -> Self {
        self.body = body.into();
        self
    }

    pub fn icon(mut self, icon: impl Into<String>) -> Self {
        self.icon = icon.into();
        self
    }

    pub fn urgency(mut self, urgency: Urgency) -> Self {
        self.urgency = urgency;
        self
    }

    pub fn timeout_ms(mut self, timeout_ms: i32) -> Self {
        self.timeout_ms = timeout_ms;
        self
    }

    pub fn action(mut self, key: impl Into<String>, label: impl Into<String>) -> Self {
        self.actions.push((key.into(), label.into()));
        self
    }
}

/// 发送通知，返回守护进程分配的 id。
pub fn send(notification: &Notification) -> Result<u32> {
    let connection = zbus::blocking::Connection::session()?;
    let proxy = zbus::blocking::Proxy::new(
        &connection,
        "org.freedesktop.Notifications",
        "/org/freedesktop/Notifications",
        "org.freedesktop.Notifications",
    )?;

    let app_name = if notification.app_name.is_empty() {
        "Yimi"
    } else {
        notification.app_name.as_str()
    };
    let actions: Vec<&str> = notification
        .actions
        .iter()
        .flat_map(|(key, label)| [key.as_str(), label.as_str()])
        .collect();
    let mut hints: HashMap<&str, Value<'static>> = HashMap::new();
    hints.insert("urgency", Value::U8(notification.urgency as u8));

    let id: u32 = proxy.call(
        "Notify",
        &(
            app_name,
            0u32,
            notification.icon.as_str(),
            notification.summary.as_str(),
            notification.body.as_str(),
            actions,
            hints,
            notification.timeout_ms,
        ),
    )?;
    Ok(id)
}

/// 关闭一条已发送的通知。
pub fn close(id: u32) -> Result<()> {
    let connection = zbus::blocking::Connection::session()?;
    let proxy = zbus::blocking::Proxy::new(
        &connection,
        "org.freedesktop.Notifications",
        "/org/freedesktop/Notifications",
        "org.freedesktop.Notifications",
    )?;
    proxy.call::<_, _, ()>("CloseNotification", &(id,))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builder_keeps_actions_in_pairs() {
        let notification = Notification::new("构建完成")
            .body("3 个任务")
            .urgency(Urgency::Critical)
            .action("open", "打开");
        assert_eq!(notification.urgency, Urgency::Critical);
        assert_eq!(
            notification.actions,
            vec![("open".to_string(), "打开".to_string())]
        );
        let flattened: Vec<&str> = notification
            .actions
            .iter()
            .flat_map(|(key, label)| [key.as_str(), label.as_str()])
            .collect();
        assert_eq!(flattened, vec!["open", "打开"]);
    }
}
