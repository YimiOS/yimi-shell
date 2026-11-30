# Yimi-shell

Yimi 自研 Shell 与 Smithay 合成器。2026-11-30 从
[`Yimi-Desktop`](https://github.com/YimiOS/Yimi-Desktop) 拆出。

> **2026-11-30 解冻，恢复开发。**
> 2026-11-29 曾冻结；`freeze/shell-compositor-2026-11-29` tag 只标记当时的冻结点，
> 不代表当前状态。当前桌面会话仍使用 **Noctalia Shell + Umbriel**（VM 用 niri +
> Noctalia 回退）；`Yimi-shell` 是否/何时接回会话另定。

## 内容

```text
shell/
  shell-core/     CompositorClient / niri / Smithay adapter、系统指示器、托盘
  yimi-shell/     Panel + Dock 常驻进程
  yimi-launchpad/ GTK4 启动台
  yimi-search/    搜索（当前全局搜索仍由 Noctalia launcher 提供）
  yimi-installer/ AppImage 安装器
compositor/
  yimi-compositor/     Smithay M0-M2 原型
  yimi-compositor-ipc/ NDJSON IPC 协议
crates/           构建所需共享 crate 快照（desktop-index/calc/fsearch/appimport 等）
docs/             shell/compositor 设计记录
scripts/          bench-shell、yimi-shell-supervisor
```

## 构建

```bash
cd shell
cargo test --workspace

cd ../compositor
cargo test --workspace
```

## 状态

- 当前桌面：`Noctalia Shell + Umbriel`；VM 回退：`niri + Noctalia`。
- 本仓库恢复开发；接回会话前仍以 `Yimi-Desktop/session/` 的实际配置为准。
- `crates/` 是拆分时的快照；共享 crate 的权威版本在 `Yimi-apps/crates/`。
- 历史 tag：`freeze/shell-compositor-2026-11-29`；解冻 tag：`unfreeze/shell-2026-11-30`。
