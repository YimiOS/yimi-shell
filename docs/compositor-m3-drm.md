# Yimi compositor M3：DRM/KMS 单输出后端

> 2026-11-30。代码已落地，编译/测试/clippy 通过；**真实 TTY 验收仍待执行**。
> 当前会话仍是 niri + yimi-shell。2026-12-05 核实：可选 session 已在相邻 `Yimi-Desktop/session/` 实现并安装；真实 TTY 验收仍待完成，见 [P0 基线](p0-baseline-2026-12-05.md)。

## 范围

第一个真正的会话后端，目标不是功能齐全，而是把“只能嵌套运行”变成“能在空闲
TTY 上 modeset 并接收真实输入”：

- libseat 打开 seat 与会话、处理 pause/activate；
- udev 枚举第一块 primary GPU；
- 自带 connector/encoder/crtc/mode 扫描（不引入 `smithay-drm-extras`）；
- GBM + EGL/GLES 渲染器，`DrmOutputManager` + `DrmCompositor` 单输出扫描输出；
- libinput 键盘、绝对指针、**相对指针**（真实鼠标/触摸板）走现有输入路径；
- 已有 stacking/layout/layer-shell/IPC 完全复用，协议层不感知后端。

## 运行

```bash
cd compositor
cargo build --release -p yimi-compositor
# 在空闲 VT（不是当前 niri 会话）上：
./target/release/yimi-compositor --drm
# 或从 SDDM 会话菜单选择 Yimi Compositor（见 docs/compositor-tty-acceptance.md）
```

`--drm` 失败时只打印原因并退出，不会改 SDDM/默认 session，也不会自动启动
yimi-shell。嵌套开发路径保持默认：

```bash
cargo run -p yimi-compositor -- --width 1280 --height 800
```

## 关键实现

```text
yimi-compositor/src/
  drm.rs      LibSeatSession + UdevBackend + connector scan + Gbm/DrmOutputManager
              + LibinputInputBackend；DrmData 持 manager/output/renderer
  render.rs   render() 按 BackendData 分支；frame_parts() 共用 Space/边框/预览元素
  state.rs    BackendData::{Winit,Drm}；dmabuf 导入按后端选择 renderer
  input.rs    libinput 相对/绝对 motion → 同一 pointer_motion()；
              init_pointer() 把指针放在输出中心
  main.rs     --drm 选择后端；DRM 事件源：vblank、session、libinput
```

### 帧调度

- `DrmCompositor::render_frame` 之后 `queue_frame`；在下一次 vblank 前不再渲染。
- `RenderOutcome::Deferred` 保留 `redraw_needed`，避免 swapchain 被耗尽。
- vblank 到达后 `frame_submitted()` 释放缓冲，并清 `frame_pending`。
- VT 切走：`DrmDevice::pause()` + 停止渲染；切回：`activate(false)` +
  `reset_buffers()` + 重绘。

#### 输入法

- 已创建 `zwp_text_input_manager_v3`（GTK4/Qt 文本输入）、
  `zwp_input_method_manager_v2`（fcitx5）和 `zwp_virtual_keyboard_manager_v1`
  （测试/虚拟键盘）global；
- `InputMethodHandler` 收集 fcitx5 的 `zwp_input_popup_surface_v2`，按父窗口
  几何定位并渲染在应用窗口之上；
- SDDM 会话启动 `fcitx5 -d`，并在合成器启动的子进程里去掉 `DISPLAY`，
  让 fcitx 走 Wayland 前端而不是 X11。
- 已用嵌套会话 + `wtype` 实测：fcitx5 连接 IM v2，输入 `nihao` 可上屏“你好”。

## 已知缺口

- cursor 已接入**软件光标**：客户端 cursor surface 直接渲染；命名光标按
  `YIMI_CURSOR_*` → `XCURSOR_*` → GTK → KDE → `default`/Adwaita 的顺序
  解析系统 Xcursor 主题，找不到才用内置箭头，并把最终主题导出给子进程。
  光标按 front-to-back 顺序放在最前，并用纯合成帧保证不被 overlay plane
  盖住；硬件 cursor plane 仍是后续优化。
- 只支持单 GPU、单输出、初始枚举；热插拔、多输出、多 GPU 后置。
- libinput 的 suspend/resume 还没有显式调用；目前靠 `drm.active` 忽略暂停期间的输入。
- XWayland、DRM lease、syncobj 后置；SSD 紧凑标题栏已于 2026-12-07 实现首版，见 [实现记录](p1-compact-titlebar-2026-12-07.md)。输入法协议接入见上文，仍需真实 TTY 验收。

## 已验证

- `cargo check --workspace`、`cargo test --workspace`（16 tests）、
  `cargo clippy --workspace --all-targets -- -D warnings` 通过。
- winit 嵌套回归：在真实 niri 会话启动，输出 `Yimi compositor ready; 940x916`，
  客户端 window 正常创建，截图无异常。
- `--drm` 失败回退：当前 niri 占用 seat 时打开 `/dev/dri/card0` 返回 `EAGAIN`，
  进程打印原因后以 1 退出，不触碰当前会话。

## TTY 验收清单（待人工）

完整步骤、命令和失败排查见 [`compositor-tty-acceptance.md`](compositor-tty-acceptance.md)；
最简单的入口是 `compositor/run-drm.sh`。

1. 切到空闲 VT，运行 `yimi-compositor --drm`，确认日志选中 connector/mode，
   屏幕出现 0x14181c 背景。
2. 启动终端/文件/浏览器，确认键盘、鼠标移动、点击聚焦、拖动、Super+拖动/缩放。
3. 启动 `yimi-shell`，确认 Panel/Dock、layer-shell exclusive zone、IPC 正常。
4. VT 切走再切回，确认画面恢复、输入恢复、无 swapchain 错误。
5. 退出合成器后回到原 TTY，niri 会话仍可登录。
6. 可选 session 已由相邻 `Yimi-Desktop/session/` 提供；验收后再决定默认会话策略。
