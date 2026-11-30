//! 统一日志：所有 Shell 日志都带 `[yimi-shell]` 前缀，方便从会话日志里过滤。
//!
//! 不引入 `log`/`tracing` 依赖：Phase 1 只需要级别 + 可读前缀，
//! 多一层日志门面会让常驻进程的依赖树和启动时间都变大。

use std::fmt;

pub fn info(args: fmt::Arguments<'_>) {
    emit("INFO", args);
}

pub fn warn(args: fmt::Arguments<'_>) {
    emit("WARN", args);
}

pub fn error(args: fmt::Arguments<'_>) {
    emit("ERROR", args);
}

fn emit(level: &str, args: fmt::Arguments<'_>) {
    // 常驻进程的日志走 stderr：stdout 留给启动指标等可解析输出。
    eprintln!("[yimi-shell] {level} {args}");
}

#[macro_export]
macro_rules! log_info {
    ($($arg:tt)*) => {
        $crate::logging::info(format_args!($($arg)*))
    };
}

#[macro_export]
macro_rules! log_warn {
    ($($arg:tt)*) => {
        $crate::logging::warn(format_args!($($arg)*))
    };
}

#[macro_export]
macro_rules! log_error {
    ($($arg:tt)*) => {
        $crate::logging::error(format_args!($($arg)*))
    };
}
