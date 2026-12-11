# 合成器开发：只参考 Umbriel 的 stacking 布局

> 当前状态与新会话接手请先读 [合成器交接](compositor-handoff.md)（2026-12-11）。本文保留早期计划/验收步骤，“当前使用 niri”等描述属于制定时背景。

> 2026-11-30 决定。当前桌面仍是 **niri + yimi-shell**；合成器先开发、后接回会话。
> 不再参考 labwc；`compositor/labwc/` 已删除。

## 参考范围

只参考 [Umbriel Stacking](https://docs.noctalia.dev/umbriel/layout-stacking/) 这一种布局：

- 所有普通窗口默认 **浮动**，使用客户端首选尺寸。
- 新窗口从输出中心出现；如果会完全盖住另一个“左上角可见”的窗口，就沿对角线偏移。
- 偏移至少 32 逻辑像素，避开标题栏区域；到输出边界后换一条对角线。
- 过大的窗口按比例缩到可用区域。
- 对话框相对父窗口居中。
- 窗口可自由移动、缩放、重叠；支持贴边拖动吸附（左右半屏、顶部最大化）；键盘保留四分之一屏布局。
- 方向焦点按窗口几何位置判断。
- 只有 stacking，不实现 scrolling / dwindle / master，也不做布局切换。
- 标题栏可选；没有标题栏时仍可用 Mod+拖动和快捷键移动/关闭。

实现只参考**行为**，不复制 Umbriel 源码；当前 `compositor/yimi-compositor` 继续使用 MIT。

## 当前基础

`compositor/yimi-compositor/` 已有 Smithay 嵌套合成器：

- xdg-shell / layer-shell / seat / output / dmabuf
- 浮动窗口、焦点栈、4 个工作区、最大化/还原、最小化
- 客户端 move 请求、Alt+Tab、IPC

本次先把它从“固定 32px 级联”改成 Umbriel stacking 的**碰撞感知放置**：

- 无遮挡时窗口在中心；
- 完全盖住已有可见窗口时才偏移；
- 偏移后仍被输出边界夹紧。
- 已接 xdg-shell `resize_request`：拖动窗口边缘/角落可实时 configure 新尺寸，尊重客户端已提交 min/max，未声明最小值时回退 64x64。
- 拖动释放吸附更新为 8 个逻辑像素贴边触发：左/右半屏、顶部最大化；取消底部和四角拖动吸附。目标区域使用 layer-shell 的 usable area。
- 已接 **Super+左键拖动移动**、**Super+右键拖动缩放**；不依赖客户端 CSD，也不会把按键转发给客户端。
- 已接 xdg-shell `parent()` 对话框居中；父窗口不存在时退回 stacking 放置。
- 已接键盘吸附：`Super+Ctrl+←/→/↑/↓` 半屏，`Super+Ctrl+1..4` 四个角。
- 已接全屏：xdg-shell `fullscreen_request`/`unfullscreen_request` 与 `Super+F`；退出全屏恢复原位置/尺寸。
- 拖动时显示左右半屏/顶部最大化的 TDesign 蓝色半透明预览，释放后吸附。
- 焦点窗口绘制 2px TDesign 蓝色边框；全屏/最小化时隐藏。
- `Super+Shift+←/→` 把焦点窗口移到上一个/下一个工作区（循环）。

## 下一步（真正可用）

- DRM/udev/libseat/libinput 后端与 session 入口：见
  [compositor-drm-session-plan.md](compositor-drm-session-plan.md)。
- 预检：`compositor/scripts/check-drm-session.sh`。

## 后续

1. ~~边缘拖动吸附~~（左右半屏、顶部最大化）；四分之一屏保留键盘快捷键。
2. ~~无边框拖动（Super+拖动）~~；协商式标题栏/装饰已有首版，见 [紧凑标题栏记录](p1-compact-titlebar-2026-12-07.md)。
3. ~~交互式 resize~~；~~对话框相对父窗口居中~~。
4. ~~方向焦点按几何位置排序~~：`Super+Alt+←/→/↑/↓`，2026-12-08 实现，见 [方向焦点记录](p2-directional-focus-2026-12-08.md)。
5. 接 `yimi-shell` 的 `CompositorClient`，再做 DRM/TTY 与独立 session。

## 约束

- 不直接改当前 `session/niri.kdl` 切合成器。
- 不删除 niri、Plasma 或现有回退会话。
- 不再引入 labwc 源码/配置。
