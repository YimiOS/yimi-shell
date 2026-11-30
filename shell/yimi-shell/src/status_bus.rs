//! 系统状态的“该刷新了”广播。
//!
//! Panel 和控制中心各有一个后台读取线程（`wpctl`/`nmcli`/`fcitx5-remote`）。
//! 任何一边改了音量或输入法，都要让两边一起重读，否则状态栏要等到
//! 下一轮 3s 轮询才跟上。

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::mpsc::Sender;

#[derive(Clone, Default)]
pub struct StatusBus {
    senders: Rc<RefCell<Vec<Sender<()>>>>,
}

impl StatusBus {
    pub fn new() -> Self {
        Self::default()
    }

    /// 每个读取线程在启动时登记自己的唤醒通道。
    pub fn register(&self, sender: Sender<()>) {
        self.senders.borrow_mut().push(sender);
    }

    /// 通知所有读取线程立刻重读（它们会先等一小会儿，
    /// 免得在 `wpctl set-mute` 生效前就读到旧值）。
    pub fn nudge(&self) {
        for sender in self.senders.borrow().iter() {
            let _ = sender.send(());
        }
    }
}
