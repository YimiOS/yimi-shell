# Yimi compositor：DRM/TTY session 计划

> 当前状态：`yimi-compositor` 只有 winit 嵌套后端；本文是把它做成真正登录会话的
> 实施计划。完成前，SDDM/默认 session 继续用 **niri + yimi-shell**。

## 目标

在 TTY 上直接启动 `yimi-compositor`，由它接管 DRM/KMS、libinput 和 seat；
`yimi-shell` 通过现有 IPC/layer-shell 连接。验收通过后再新增
`session/yimi-compositor.desktop`，不直接改默认 session。

## 后端拆分

当前 `State` 与 `WinitGraphicsBackend` 绑在一起。先做后端抽象：

```text
State（协议/窗口/工作区）
  ├─ WinitData（现有嵌套后端）
  └─ DrmData（DrmDevice + DrmCompositor + libinput + libseat）
```

原则：

- 协议、布局、焦点、IPC 不动。
- `render` 按 backend 分支；`input` 复用现有 `on_input` 泛型路径。
- 先支持单 GPU、单输出；多 GPU/lease/syncobj 后置。

## 实施顺序

1. **preflight**：`compositor/scripts/check-drm-session.sh`，确认设备/库/seat。
2. **后端抽象**：`BackendData::{Winit,Drm}`，winit 路径保持可回退。
   - 已完成 `BackendData::Winit(WinitData)`，`dmabuf_state` 移到 `State`，输入路径暴露
     `handle_input`；`Drm` variant 和驱动代码是下一步。
3. **DRM 最小路径**：
   - `LibSeatSession`
   - `UdevBackend` + 第一块 GPU
   - `DrmScanner` 选 connector/mode
   - `GbmDevice` + `DrmOutputManager` + `DrmCompositor`
   - 单 output 渲染 `Space`
4. **输入**：`LibinputInputBackend` → 现有 `InputEvent` 处理；键盘/指针/触摸板。
5. **session**：`SessionEvent::PauseSession/ActivateSession`，VT 切换暂停/恢复。
6. **session 入口**：TTY 下先手动 `yimi-compositor --drm`；验证后再加
   `session/yimi-compositor.desktop`，并保留 niri 回退。
7. **失败回退**：DRM 初始化失败时打印原因并退出，不自动改 SDDM。

## 验收

- TTY 启动后能显示 yimi-shell Panel/Dock。
- 打开终端/文件/浏览器，鼠标、键盘、输入法可用。
- VT 切回/切回恢复。
- 失败时能回到 niri；SDDM 默认不变。
- 再补标题栏/SSD、多输出、XWayland。

## 当前阻塞

没有 DRM 后端代码；`yimi-compositor` 仍只能嵌套运行。仅靠 stacking/视觉功能
不能达到“日常会话可用”。
