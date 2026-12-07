# P1：会话启动延迟、Dock 交互与注销修复

2026-12-07。用户在真实 Yimi Compositor 会话报告应用启动慢、Dock 点击无效、无法注销。本轮在用户已回到 niri 后读取现场日志，在隔离嵌套会话复现并验证修复；未切换或注销当前 niri 会话。

## 现场证据与修复

### 会话服务的显示环境与 portal 选择

最近一次日志从 2026-12-05 22:41:09 开始。会话包装器先建立私有 D-Bus，再启动合成器；合成器只给直接启动的子进程设置了 `WAYLAND_DISPLAY`，没有更新总线激活环境。因此 GTK portal 被 D-Bus 拉起时无法连接显示器，反复出现 `cannot open display`。同时 Yimi 的 portal 配置优先选择依赖 Mutter 的 GNOME 后端，并尝试激活没有在该私有总线上就绪的 Secret 服务；日志存在 25 秒级的激活超时和反复的 `NoReply`。

修复：

- DRM 会话在客户端启动前向当前 D-Bus 发布真实 Wayland socket、清空 DISPLAY、设置 Wayland GTK 后端及桌面标识。显式设置的 XDG 配置/数据/状态路径也一起传递。
- 更新操作有 5 秒超时，只更新当前总线，不导入 systemd 用户管理器，避免覆盖另一会话的环境。
- Yimi portal 默认选择 GTK；在兼容 keyring 尚未接入前，明确禁用 Secret portal，避免阻塞式激活。Secret portal 本轮仍不提供。

### Panel / Dock / 浮层帧回调遗漏

此前渲染代码只给普通窗口发送 frame callbacks，Panel、Dock、菜单和输入法 popup 没有收到。GTK layer-shell 表面在初帧之后可能停在等待帧时钟状态，影响按钮重绘及交互。

修复：Winit 和 DRM 共用帧完成通知路径，覆盖普通窗口、layer surfaces、对应 popup 和输入法 popup；即使画面无损伤，也释放客户端已申请的回调。DRM 等待 vblank 时仍保留原有延后渲染逻辑。

### 注销没有合成器自身退出路径

旧代码调用 logind，并按进程名终止所有 fcitx5 / yimi-compositor；这无法可靠表达“只退出当前会话”，也无法保证 Shell 看护循环及其后代退出。

修复：

- IPC 添加 `quit`，Shell 的 Smithay 注销动作在后台调用当前 socket 的退出接口，不再终止 logind 或按进程名杀服务。
- IPC 在投递退出请求前确认接收，避免主循环退出时丢失响应。
- 每个 `--command` 启动独立进程组，退出时对这些会话子进程组发送 TERM，再有界清理，防止 Shell 看护循环或应用后代残留。
- 新会话包装器以前台方式运行 fcitx5 / mako，使其生命周期随会话管理，不让输入法自行 daemonize 脱离进程组。

## 验证结果

- 两个 workspace 的格式、clippy、66 项单元测试、release 构建通过。vendored Smithay 的既有依赖警告仍存在。
- 默认隔离冒烟：总线显示环境、GTK layer-shell 连续 5 次 frame clock tick、窗口与工作区、Search / Launchpad、IPC 注销和会话子进程回收通过。
- 专项执行：

```bash
YIMI_SMOKE_PORTALS=1 YIMI_SMOKE_ACCESSIBILITY=1 python3 scripts/smoke-nested.py
```

- 真实 GTK portal 的 Settings / FileChooser 接口约 0.16 秒就绪，未激活 GNOME portal、keyring 或宿主输入法。
- 在独立 AT-SPI 总线上激活真实 Dock “终端”按钮，成功启动终端，并在终端执行命令生成标记文件。
- 激活系统菜单 “Yimi” → “注销”按钮，真实 Shell 的 PowerAction → SmithayClient → IPC → 合成器退出路径通过，合成器退出码 0，会话测试子进程消失。
- 完整结果目录：`compositor/.run/p0-9qfdywgc/`，`result.json` 无失败；不纳入版本控制。
- 测试前后宿主 fcitx5 profile SHA-256 一致，测试进程清理后原 niri Shell 与宿主输入法继续运行。

AT-SPI 验证的是 GTK 按钮动作及其处理函数，不替代真实鼠标命中测试；真实 DRM/vblank、鼠标点击、多种应用的冷启动及返回 SDDM 仍需现场复验。

## 安装与生效

修复涉及合成器、Shell、会话脚本及 portal 配置，不能只换合成器二进制。在仓库根目录执行：

```bash
sudo bash scripts/install-local.sh
```

脚本备份 `/usr/local/bin` 下对应旧文件和系统 Yimi portal 配置，安装新文件并比较校验。当前会话不重启，下一次选择 Yimi Compositor 登录生效。

本轮 agent 环境仍设置 `NoNewPrivs=1`，sudo 返回明确错误，因此尚未替换系统文件。`scripts/yimi-compositor-session`、`scripts/yimi-portals.conf` 是本次修复后的安装源；相邻 Yimi-Desktop 的旧 session 安装器可能覆盖这些文件，后续需统一安装入口。
