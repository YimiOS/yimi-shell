# Shell 方向：参考 Noctalia 行为，视觉用 TDesign 风格

> 2026-11-30 决定。**Noctalia Shell 只作为行为参考，不作为运行时依赖**；
> Noctalia 包仍保持删除。`yimi-shell` 继续是 Yimi 自己的 GTK4 原生 Shell。

## 参考范围

参考 Noctalia Shell 的产品行为，而不是复制其代码：

- 顶栏：工作区/窗口标题/托盘/系统状态/时钟/控制中心入口。
- Dock：固定应用、运行指示、回收站/启动台。
- Launcher：应用搜索、启动、键盘导航。
- 控制中心：音量/输入法/网络/通知/设置入口。
- 通知、锁屏、会话菜单按 Yimi 自己的节奏补。

不引入 Noctalia 运行时、配置或 QML/Quickshell 依赖。

## 视觉：TDesign 风格

Shell 是 GTK4，不直接使用 `tdesign-react`；采用 **TDesign 的视觉 token**：

- 主色：TDesign 品牌蓝；成功/警告/错误用对应 token。
- 中性色：分层背景、边框、文字/次要文字/禁用文字。
- 圆角：小组件 6–8px，卡片/浮层 10–12px，Dock 16px 以内。
- 间距：4 的倍数；面板 36px 高，Dock 56px 高。
- 字体：系统 sans；13px 正文、12px 次要、600 字重强调。
- 阴影/动效：先保证可读性，再做淡入/位移；不做过度模糊。
- 所有颜色/圆角/间距集中到 `shell/yimi-shell/src/style.css` 的 token 注释段，避免散落硬编码。

Tauri 应用继续使用 TDesign React；GTK 应用继续 `yimi-appkit`。两者共享同一套颜色/圆角语义即可，不共享组件实现。

## 先可用，再好看

### 可用（当前优先级）

1. Panel + Dock + Launcher + 控制中心 + 设置入口能稳定启动。
2. 应用启动/聚焦/关闭、工作区切换、托盘、输入法、音量/网络/通知状态可用。
3. 会话：niri + yimi-shell 稳定；合成器 stacking 具备浮动、移动、缩放、焦点、layer-shell、Shell IPC。
4. 不出现 overlay 自动弹出、supervisor 重启循环等基础回归。

### 好用（之后）

- 边缘/角落吸附、窗口动画、概览、通知中心。
- 模糊/阴影/圆角细节、TDesign token 全面统一。
- 多显示器、HiDPI、锁屏、会话恢复。

## 当前状态

- Shell 已修复第二个实例误弹系统菜单/控制中心的问题。
- Supervisor 单实例锁改用 `flock -o` 外层持锁，锁 fd 不再被 Shell/Launcher/Search 继承，避免旧 supervisor 退出后新 supervisor 起不来。
- 交互控件已加 TDesign 风格的 120ms 背景/文字过渡。
- TDesign 深色 token 第一版已落到 `shell/yimi-shell/src/style.css`，并同步到 `yimi-launchpad`、`yimi-search`、`yimi-installer` 的样式：品牌蓝、分层中性色、圆角 6/8/12、间距与字号统一。
- Dock/Search 的窗口聚焦/关闭已改走 `CompositorClient`（niri 与 Smithay 共用）；
  Smithay 会话里的注销改用 `loginctl terminate-session`，不再硬编码 `niri msg`。
- 当前仍是 niri + yimi-shell；合成器在 `Yimi-shell/compositor/yimi-compositor` 按 Umbriel stacking 推进。
- 仍需逐项验收：托盘/菜单/控制中心/Launcher 的视觉一致性和对比度。

## 后续登录界面参考（2026-12-08）

自研 greeter 参考 Noctalia 家族 greeter 的产品行为与体验；当前仅列低优先级计划，待合成器核心功能和日常稳定性完善后再开发。参考来源不写入 README，具体范围见 [开发路线 P5](development-roadmap.md)。
