//! 显示器选择：Panel/Dock 固定在主输出，菜单宽度按所在输出的逻辑宽度算。
//!
//! 多显示器完整支持（每个输出一套 Panel/Dock）还没做；这里保证单套 Shell
//! 在第一个输出上，并使用该输出的逻辑尺寸做 clamp。

use gtk::gdk;
use gtk::prelude::*;

pub fn primary() -> Option<gdk::Monitor> {
    let display = gdk::Display::default()?;
    display.monitors().item(0)?.downcast().ok()
}

pub fn for_surface(surface: &gdk::Surface) -> Option<gdk::Monitor> {
    let display = gdk::Display::default()?;
    display.monitor_at_surface(surface)
}
