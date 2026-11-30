# Yimi-shell（冻结归档）

Yimi 自研 Shell 与 Smithay 合成器的归档。**2026-11-29 已冻结**：不再开发、
不再随桌面会话启动；当前桌面使用 **Noctalia Shell + Umbriel**。

2026-11-30 从 [`Yimi-Desktop`](https://github.com/YimiOS/Yimi-Desktop) 拆出。

## 内容

```text
shell/
  shell-core/     CompositorClient / niri / Smithay adapter、系统指示器、托盘
  yimi-shell/     旧 Panel + Dock 常驻进程
  yimi-launchpad/ 旧 GTK4 启动台
  yimi-search/    旧搜索（已退役）
  yimi-installer/ AppImage 安装器
compositor/
  yimi-compositor/     Smithay M0-M2 原型
  yimi-compositor-ipc/ NDJSON IPC 协议
crates/           冻结时需要的共享 crate 快照（desktop-index/calc/fsearch/appimport 等）
docs/             shell/compositor 历史设计记录
scripts/          bench-shell、yimi-shell-supervisor
```

## 构建

```bash
cd shell
cargo test --workspace

cd ../compositor
cargo test --workspace
```

> 只作为历史归档验证；不要把这些二进制接回当前 Noctalia + Umbriel 会话。
> 当前会话配置在 `Yimi-Desktop/session/`。

## 冻结信息

- tag（Yimi-Desktop）：`freeze/shell-compositor-2026-11-29`
- 当前桌面：`Noctalia Shell + Umbriel`
- VM 回退：`niri + Noctalia`（VMware/vmwgfx 不支持 Umbriel 的 fx renderer）
