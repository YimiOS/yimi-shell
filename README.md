# Yimi-shell

Yimi 自研 Shell 与合成器。2026-11-30 从
[`Yimi-Desktop`](https://github.com/YimiOS/Yimi-Desktop) 拆出。

> **2026-11-30 解冻，恢复开发。**
> 当前桌面是 **niri + yimi-shell**；Noctalia/Umbriel 已删除。
> 合成器后续直接参考 **labwc** 开发；当前会话仍用 niri。

## 内容

```text
shell/
  shell-core/     CompositorClient / niri / Smithay adapter、系统指示器、托盘
  yimi-shell/     Panel + Dock 常驻进程
  yimi-launchpad/ GTK4 启动台
  yimi-search/    搜索（当前全局搜索仍由 Noctalia launcher 提供）
  yimi-installer/ AppImage 安装器
compositor/
  yimi-compositor/     现有 Smithay 原型（后续参考 labwc 重做）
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

- 当前桌面：`niri + yimi-shell`；Noctalia/Umbriel 已删除。
- 本仓库恢复开发；合成器参考 labwc；接回会话前仍以 `Yimi-Desktop/session/` 的实际配置为准。
- `crates/` 是拆分时的快照；共享 crate 的权威版本在 `Yimi-apps/crates/`。
- 历史 tag：`freeze/shell-compositor-2026-11-29`；解冻 tag：`unfreeze/shell-2026-11-30`。
- 远端 `Initial commit` 已用 `--allow-unrelated-histories` 合并；LICENSE 采用远端 `YimiOS` 版权行。
