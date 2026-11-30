# Yimi compositor：DRM/TTY session 计划

> 当前状态（2026-11-30）：DRM/KMS 单 GPU、单输出后端代码已落地（`--drm`），
> libinput/libseat/session pause 已接入；尚未在真实 TTY 上验收。完成验收前，
> SDDM/默认 session 继续用 **niri + yimi-shell**。实现记录见
> [`compositor-m3-drm.md`](compositor-m3-drm.md)。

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

1. **preflight**：`compositor/scripts/check-drm-session.sh`，确认设备/库/seat。✅
2. **后端抽象**：`BackendData::{Winit,Drm}`，winit 路径保持可回退。✅
   - `dmabuf_state` 在 `State`，输入路径暴露 `handle_input`；渲染按后端分支，
     元素组装（Space + 焦点边框 + drop-zone 预览）共用。
3. **DRM 最小路径**：✅（代码）
   - `LibSeatSession`
   - `UdevBackend` + 第一块 primary GPU
   - 自带的 connector/encoder/crtc 扫描（不引入 `smithay-drm-extras`）
   - `GbmDevice` + `DrmOutputManager` + `DrmCompositor`
   - 单 output 渲染 `Space`
4. **输入**：`LibinputInputBackend` → 现有 `InputEvent` 处理；键盘/绝对/相对指针。✅
5. **session**：`SessionEvent::PauseSession/ActivateSession`，VT 切换暂停/恢复。✅
6. **session 入口**：TTY 下先手动 `yimi-compositor --drm`；验证后再加
   `session/yimi-compositor.desktop`，并保留 niri 回退。⬜
7. **失败回退**：DRM 初始化失败时打印原因并退出，不自动改 SDDM。✅

## 验收

操作步骤见 [`compositor-tty-acceptance.md`](compositor-tty-acceptance.md)。

- TTY 启动后能显示 yimi-shell Panel/Dock。
- 打开终端/文件/浏览器，鼠标、键盘、输入法可用。
- VT 切回/切回恢复。
- 失败时能回到 niri；SDDM 默认不变。
- 再补标题栏/SSD、多输出、XWayland。

## 当前阻塞

- **真实 TTY 验收未做**：本机当前 niri 会话占用 seat/DRM master，`--drm` 打开
  `/dev/dri/card0` 会返回 `EAGAIN`；必须在空闲 VT 上手动验证 modeset、输入、VT 切换。
- **指针光标未绘制**：键盘/点击/拖动已接入，但 DRM 后端还没有硬件或软件 cursor
  plane，TTY 上鼠标不可见。这是下一个可用性阻塞项。
- **多输出/热插拔/多 GPU 未做**：当前只取第一块 primary GPU 的第一个 connected
  connector；`UdevBackend` 只用于初始枚举，未做热插拔。
- **XWayland/输入法/SSD** 仍未接入。
- 仅靠 stacking/视觉功能不能达到“日常会话可用”；先完成 TTY 验收 + cursor。
