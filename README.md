# Yimi-shell

Yimi 自研 Shell 与合成器。2026-11-30 从
[`Yimi-Desktop`](https://github.com/YimiOS/Yimi-Desktop) 拆出。

> **2026-11-30 解冻，恢复开发。**
> 当前桌面是 **niri + yimi-shell**；Noctalia/Umbriel 已删除。
> Shell 行为参考 **Noctalia Shell**，视觉采用 **TDesign 风格**；合成器只参考 **Umbriel stacking**。当前会话仍用 niri；DRM/TTY session 计划见 `docs/compositor-drm-session-plan.md`。

## 内容

```text
shell/
  shell-core/     CompositorClient / niri / Smithay adapter、系统指示器、托盘
  yimi-shell/     Panel + Dock 常驻进程
  yimi-launchpad/ GTK4 启动台
  yimi-search/    搜索
  yimi-installer/ AppImage 安装器
compositor/
  yimi-compositor/     Smithay stacking（参考 Umbriel stacking）
  yimi-compositor-ipc/ NDJSON IPC 协议
crates/           构建所需共享 crate 快照（desktop-index/calc/fsearch/appimport 等）
docs/             shell/compositor 设计记录
scripts/          bench-shell、yimi-shell-supervisor
```

## AppImage 安装约定

- 2026-12-05 确定：AppImage 安装时默认关闭 Yimi 应用沙箱，安装后的应用默认直接运行。
- 此项为产品约定；安装器及共享库的实现需按此约定对齐，不代表现有代码已完成调整。

## 构建

```bash
cd shell
cargo test --workspace

cd ../compositor
cargo test --workspace
```

## 状态

- Shell 与合成器开发路线见 [development-roadmap.md](docs/development-roadmap.md)。
- 统一窗口标题栏首版：28px、右侧三圆点、居中标题，按应用装饰协商启用，见 [实现与验收](docs/p1-compact-titlebar-2026-12-07.md)。
- 2026-12-05 的构建、桌面实测与已知问题见 [P0 开发基线](docs/p0-baseline-2026-12-05.md)。
- 当前桌面：`niri + yimi-shell`；Noctalia/Umbriel 已删除。
- DRM/TTY 验收步骤见 `docs/compositor-tty-acceptance.md`，启动入口为 `compositor/run-drm.sh`。
- 本仓库恢复开发；合成器只参考 Umbriel stacking；接回会话前仍以 `Yimi-Desktop/session/` 的实际配置为准。
- Shell 的 Dock/Search 窗口聚焦/关闭与注销已改走 `CompositorClient`，Smithay 会话不再依赖 `niri msg`。
- `compositor/yimi-compositor` 已实现 Umbriel stacking 的碰撞感知放置、交互式 resize、drop zones、Super+拖动移动/缩放、对话框居中、键盘吸附、全屏、拖动 drop-zone 预览、焦点边框，以及 **DRM/KMS 单输出后端**（`--drm`：libseat + udev + GBM/EGL + libinput，含 VT pause/activate 与相对指针）；嵌套路径仍可回退。软件光标（Xcursor 主题 + 正确 z 序）、fcitx5 输入法（text-input-v3/input-method-v2）已接入，真实 TTY 验收、多输出/热插拔仍待做，当前会话继续用 niri。
- Shell 方向见 `docs/shell-noctalia-tdesign-plan.md`。
- `crates/` 是拆分时的快照；共享 crate 的权威版本在 `Yimi-apps/crates/`。
- 历史 tag：`freeze/shell-compositor-2026-11-29`；解冻 tag：`unfreeze/shell-2026-11-30`。
- 远端 `Initial commit` 已用 `--allow-unrelated-histories` 合并；LICENSE 采用远端 `YimiOS` 版权行。
