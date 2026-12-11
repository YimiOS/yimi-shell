# Yimi Compositor 开发交接

> 持续维护的合成器接手入口。最后核对：2026-12-11。以当前源码、运行进程和最近验收为准；按日期命名的文档保留当时的验证范围。

## 新会话先读

1. 读本文，再看 [总路线](development-roadmap.md) 和本文末尾的专题记录。
2. 在仓库根执行 `git status --short`、`git log -5 --oneline`，保留未提交工作；不要把未跟踪的协议实现和测试当作垃圾删除。
3. 核对运行版本与源码版本，确认用户当前是否已重新登录。安装文件已更新不代表正在运行的进程已更新。
4. 继续一个可独立验收的问题，先隔离嵌套验证，再安排现场验收。不要重启当前桌面或关闭用户应用来验证常规改动。

## 当前结论与版本边界

- 技术路线：Rust + Smithay 0.7.0，浮动 stacking 布局；仅参考 Umbriel stacking 行为，不复制源码。许可证 MIT；Shell 使用 GTK4 + layer-shell。参考项目仅记在开发文档，不写 README。
- 已有可使用的独立 Yimi Compositor 会话，保留 niri/其他会话作为回退；不是尚未落地的纯嵌套原型。
- 2026-12-11 只读核对：实际运行 `/usr/local/bin/yimi-compositor --drm`。运行进程 `/proc/<pid>/exe`、安装文件与 `compositor/target/release/yimi-compositor` SHA256 一致：`4e1f379ab308d76516df0c36af92c7c33cd248a67d11baa9a2bfa1818e7d5405`。这是本次快照，不是永久版本号，也不能证明之后的源码已重新构建。
- 当前 Git HEAD 为 `2409d10`（2026-12-08 前批修复已推送）。其后激活协议、legacy 装饰、终端菜单/截图支持及 Shell/应用目录联动等仍在未提交工作区；后续接手必须重新核对，不能只 checkout HEAD 认为拿到了全部成果。
- 用户 2026-12-09 对前批托盘/Dock、标题栏、缩放和方向切换反馈“基本没有问题”。这不等于新增激活链路、全部硬件场景均通过验收。
- 最新启动器令牌链路已有实现、构建和嵌套回归；真实应用使用令牌唤回已有窗口仍需专项验收。

## 能力与验收状态

| 范围 | 当前实现 | 验收边界 |
| --- | --- | --- |
| 后端 | Winit 嵌套；DRM/KMS + GBM/EGL + libseat/udev/libinput；单 GPU、单输出 | 用户已运行 DRM；多输出、热插拔、多 GPU 尚未实现 |
| 窗口 | 浮动重叠、碰撞感知放置、父子对话框居中、焦点栈、4 工作区 | 基本日常交互已由用户试用；异常销毁/工作区回归有协议测试 |
| 移动/缩放 | 客户端 CSD 请求、SSD 标题栏、Super 拖动；客户端提交的 min/max 尺寸约束 | 用户基本通过；不拒绝合法 implicit pointer grab 的 serial |
| 吸附/状态 | 左右半屏、顶部最大化；最大化/还原、全屏/退出、最小化/恢复 | 拖动触发范围 8 逻辑像素，使用 usable area；取消底部/四角拖动吸附，四角保留键盘 |
| 标题栏 | 28px SSD，右侧黄绿红圆点；xdg-decoration + GTK 所需 legacy KDE decoration 协商 | 明确 CSD 的应用保留客户端装饰，避免双标题栏；新版终端 SSD 有隔离实测，硬件专项不冒充全通过 |
| Shell 层 | layer-shell 分层、Panel/Dock 可用区域、独占 overlay 焦点与关闭恢复 | 真实 GTK 嵌套按钮、最小化恢复、菜单注销均回归；Shell 负责图标/目录，不由合成器扫描应用包 |
| 输入法/指针 | text-input-v3/input-method-v2、候选窗、LED 同步、软件光标 | 中文曾由用户确认可用；实体 LED/VT 恢复保持专项待验。GTK cursor offset 已修，不能再次忽略 buffer_delta |
| 弹窗 | xdg popup/grab；fcitx5 keyboard grab 不再使终端菜单立即 popup_done | 带独立 fcitx5 的嵌套真客户端输入/菜单验证；保留普通模态 grab 的 serial 检查 |
| 剪贴板/拖放 | wl_data_device、主选区、wlr/ext data-control；拖放图标/偏移/帧回调 | 跨独立 GTK 客户端复制粘贴和 URI 拖放、拒绝/断连清理测试；不由合成器直接操作文件 |
| 应用激活 | xdg-activation-v1；恢复最小化/切换目标工作区；Shell 入口传递令牌 | 协议测试与嵌套基线通过；Shell → 真实单实例应用 → 旧窗口唤回尚缺完整专项证据 |
| 截图 | 自研 IPC 离屏 PNG 捕获，支持 show_pointer；apps 截图工具接入 | 屏幕/区域截图有隔离实测；独立窗口捕获、通用 grim/screencopy 不可宣称支持 |
| X11 应用 | 目前靠启动器的 xwayland-satellite 兼容路径 | CC Switch/GitHub Desktop/QQ Music 曾隔离映射通过，QQ Music 实际主页面验证；合成器内建 XWM/完整 X11 激活桥接尚未实现 |
| 生命周期 | 会话启动环境发布、Shell 退出重启、IPC 注销及子进程回收 | 嵌套清理通过；反复 VT、挂起恢复、DRM 故障恢复和总注销耗时仍需现场量测 |

## 当前优先工作

1. **补激活链路专项验收与边界检查。** 分别覆盖 Dock、Launchpad、Search、设置入口，确认子进程拿到令牌、单实例转交、最小化恢复、跨工作区、overlay 关闭时序。现有冒烟通过不代表逐项验证了令牌最终消费。
2. **会话恢复闭环。** 隔离环境验证 Shell 异常退出重启、IPC 断线重连与状态补齐，再安排反复 VT 切换、输入/画面恢复及真实注销耗时。不能以已有重启循环代替所有消费者的重连验证。
3. **应用兼容与 X11 激活。** 分清启动环境问题、应用身份问题与 XWM 能力缺口；常用应用回归后再规划桥接。
4. 单屏稳定后再推进多输出/热插拔/缩放，之后多 GPU、锁屏/空闲/挂起/portal、性能优化。自研 greeter 已列 P5，低优先级，暂不开发。

已知需要继续审视的激活边界：

- `activation.rs` 的客户端协议令牌要求 seat/serial/来源所属客户端；消费后删除，令牌存活 10 秒，模态交互/独占层期间拒绝焦点抢占。
- 外部令牌 IPC 目前使用全局最近真实输入，5 秒内可申请，一次申请消耗该输入；**并未绑定特定 Shell 调用方**。不要将“有时间限制”等同于调用方身份校验，后续应评估输入归属和 IPC 授权。
- 启动入口获取令牌失败时仍正常启动应用；X11/Wine/未支持协议的客户端不能靠传环境变量自动解决。
- 控制中心打开设置时 overlay 焦点释放、Launchpad 启动后隐藏的竞态，以及经 `gio launch`/D-Bus 单实例转交后的令牌保留，应有端到端证据后再结项。
- 外置蓝色焦点边框默认关闭，`YIMI_FOCUS_BORDER=1` 为显式诊断选项；不能为新增功能重新打开异常蓝框。

## 代码导航

| 文件/目录 | 责任 |
| --- | --- |
| `compositor/yimi-compositor/src/main.rs` | 事件循环、后端选择、帧调度、会话环境、子进程退出清理 |
| `drm.rs` | 单输出 KMS/GBM、vblank、seat 暂停恢复；当前主平面合成以保证软件光标层级 |
| `state.rs` | 协议状态、窗口/工作区/焦点、IPC 分派、选择区与输入法处理 |
| `xdg.rs` / `input.rs` | xdg 窗口/弹窗/交互请求；共享物理输入、快捷键和拖动状态 |
| `layout.rs` | 放置、方向导航、吸附、缩放约束等纯几何逻辑 |
| `decoration.rs` / `legacy_decoration.rs` | SSD 绘制和命中；GTK legacy 装饰协商，复用同一装饰逻辑 |
| `activation.rs` | 客户端协议令牌、外部令牌签发、有效期、焦点保护 |
| `render.rs` / `cursor.rs` | 场景、拖放图标/候选窗/光标渲染、损伤、截图 |
| `ipc.rs` / `compositor/yimi-compositor-ipc` | Unix NDJSON IPC 服务及共享协议类型，当前协议版本 1 |
| `decoration_tests.rs` 及其子模块 | 真 Wayland 客户端交互测试；激活/拖放/弹窗/legacy 装饰回归 |
| `shell/shell-core/src/compositor/` | Smithay/niri 适配器；UI 通过 CompositorClient 操作合成器 |
| `shell/shell-core/src/apps.rs`、`lib.rs` | 带令牌的目录启动/子进程启动包装 |
| `scripts/yimi-compositor-session` | 安装会话入口，fcitx5/mako/Shell 启动与 Shell 重启循环 |
| `compositor/vendor/smithay/README.yimi.md` | layer-shell 销毁后 pre-commit 校验补丁原因；升级时必须回归 |

共享 `crates/desktop-index`、`appimport` 以相邻 `yimi-apps` 仓库为权威；修改前先 diff，保留另一会话的工作。安装前运行 `scripts/check-app-catalog.sh`，不要只改一份快照。

## 构建、验证和安装

以下在 `yimi-shell` 仓库根执行；不要把旧测试数当作本轮验证：

```sh
cargo fmt --all --manifest-path compositor/Cargo.toml -- --check
cargo test --workspace --manifest-path compositor/Cargo.toml
cargo clippy --workspace --all-targets --manifest-path compositor/Cargo.toml -- -D warnings
cargo build --release --workspace --manifest-path compositor/Cargo.toml

cargo test --workspace --manifest-path shell/Cargo.toml
cargo clippy --workspace --all-targets --manifest-path shell/Cargo.toml -- -D warnings
cargo build --release --workspace --manifest-path shell/Cargo.toml

YIMI_SMOKE_ACCESSIBILITY=1 python3 scripts/smoke-nested.py
bash scripts/check-app-catalog.sh
```

- 最近开发记录：合成器二进制 51 项 + IPC 3 项通过，1 项 EGL 默认忽略；Shell 6 项 + core 43 项通过，1 项隔离总线托盘测试默认忽略。2026-12-11 本轮只维护文档，未重跑这些测试。
- 可选 EGL：`cargo test --manifest-path compositor/Cargo.toml -- --ignored drag_icon_gles`。隔离托盘：`dbus-run-session -- cargo test --manifest-path shell/Cargo.toml -p yimi-shell-core tray_click_protocol -- --ignored`。
- 冒烟产物在 `compositor/.run/p0-*/`；测试隔离总线和 XDG 路径，不覆盖宿主配置。虚拟键盘不经过全部物理快捷键过滤，鼠标/DRM/输入法硬件验收需另测。
- 原 vendored Smithay 有 7 条既有编译警告，历史 clippy 通过不表示 vendored 源码完全无警告。
- 安装使用持久仓库入口，而不是依赖可能被重启清空的 `/tmp/yi-install`：

```sh
bash scripts/install-local.sh --check
sudo bash scripts/install-local.sh
```

安装脚本只部署预构建产物，有备份/回滚；不会自动构建，也不会重启桌面。保存工作后注销重登才能切换运行版本。应用包（终端、设置、截图等）的安装由 apps 仓库负责，不能误认为此脚本同步更新全部应用。

## 运行诊断与常用操作

- 会话日志：`~/.local/state/yimi/compositor/session.log`，轮转 `.1`；检查时间和运行 PID，勿混用旧日志。
- IPC 默认 `$XDG_RUNTIME_DIR/yimi-compositor.sock`，可由 `YIMI_COMPOSITOR_SOCKET` 指定；Shell 使用 `YIMI_COMPOSITOR=smithay`。
- `python3 scripts/inspect-desktop.py`：窗口身份、装饰、几何、最小化、抓取/独占层和截图；截图可能包含用户内容，不提交原始桌面截图。
- 主要 IPC：list_windows/list_outputs/list_workspaces、focus_window/close_window/focus_workspace、subscribe、quit、inspect_windows、screenshot、create_activation_token。实际参数以共享类型和 state.rs 为准。
- 运行版本核对：先 `ps` 找 PID，再比较 `sha256sum /proc/<pid>/exe /usr/local/bin/yimi-compositor compositor/target/release/yimi-compositor`；`git status` 和构建时间必须一起记录。
- `Super+左键` 移动，`Super+右键` 缩放；`Super+Alt+方向键` 几何焦点切换；`Alt+Tab` / `Super+Tab` 循环。
- `Super+↑/↓` 最大化/还原或最小化，`Super+H` 最小化，`Super+F` 全屏；`Super+1..4` 工作区，`Super+Shift+1..4` 移动到指定工作区，`Super+Shift+←/→` 相邻工作区。
- `Super+Ctrl+方向键` 半屏，`Super+Ctrl+1..4` 四角；`Alt+F4` / `Super+Q` 关闭；`Super+Shift+E` 退出会话。执行会话退出前先保存工作。
- 当前工具进程此前设置过 `NoNewPrivs=1`，无法 sudo；每个新会话重新核对 `/proc/self/status`，不能拿旧聊天里密码重复尝试或承诺已安装。无法提权时准备好可检查产物，交由用户本机终端运行安装命令。

## 重要经验与专题

- [方向焦点](p2-directional-focus-2026-12-08.md)、[验收反馈/光标热点](p2-acceptance-followups-2026-12-08.md)：输入法抓取不等于模态窗口；光标视觉位置与输入命中错位不能只改按钮范围。
- [终端菜单](p3-terminal-context-menu-2026-12-08.md)、[终端 SSD](p1-terminal-system-titlebar-2026-12-08.md)：legacy 协议名含 KDE 不表示依赖 KDE 桌面。
- [激活协议](p3-xdg-activation-2026-12-08.md)、[文件拖放](p3-file-drag-and-drop-2026-12-08.md)、[截图](p3-screenshot-yimi-backend-2026-12-08.md)。
- [剪贴板/LED](p1-clipboard-and-leds-2026-12-07.md)、[会话恢复](p1-session-recovery-2026-12-07.md)、[注销延迟](p1-logout-latency-2026-12-07.md)。
- [Dock 同步](p1-dock-sync-2026-12-08.md)、[托盘点击](p1-tray-click-2026-12-08.md)、[应用目录契约](application-catalog.md) 属于 Shell/应用联动，排查时分清责任层。
- [TTY 验收手册](compositor-tty-acceptance.md)、[stacking 计划](compositor-stacking-plan.md) 及 M0–M3 文档含早期历史描述；操作前按本交接核对当前会话，不再据此判断项目仍处于 niri 原型阶段。

## 如何维护这份交接

每批工作结束更新：日期与 Git/未提交边界、用户验收原话对应的范围、能力矩阵、下一步、验证命令/产物/限制、运行与安装版本是否一致。新专题链接到本文，本文只保留能帮助接手的结论；待验收不改写为已通过。不要记录密码，不将 /tmp 临时脚本当作永久入口，不擅自提交、推送、安装或切换默认会话。

## 2026-12-11 提交前核对

本次统一提交覆盖此前未提交的合成器、Shell、应用目录契约及交接文档。提交后的基线以 `git log -1` 为准，前述 `2409d10` 仅表示整理前的历史 HEAD。

本次重新执行：Shell 6 项 + core 45 项通过（1 项隔离托盘测试忽略）；应用目录跨仓库契约一致。合成器首次并行回归中无图标拖放测试在等待客户端提交处超时，50 项通过、1 项失败、1 项忽略；随后该单项复测通过，完整重跑 51 项 + IPC 3 项通过、1 项 EGL 忽略。暂未定位偶发超时原因，不能将重跑通过当作已修复；后续重点检查测试客户端时序与并行负载。本轮未重新安装或重启桌面。
