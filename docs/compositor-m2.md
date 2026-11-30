# Smithay 合成器 M2 第一刀：IPC + Shell adapter

> 状态：IPC 与 `YIMI_COMPOSITOR=smithay` 的 Panel/Dock 已落地（2026-11-17）
> 前置：[compositor-m0.md](compositor-m0.md)、[compositor-m1.md](compositor-m1.md)

## 1. 做了什么

M1 已经能让 `yimi-shell` 的 Panel/Dock 通过 layer-shell 显示，但 Shell 的数据仍然来自
`niri msg`（宿主 niri），不是自研合成器。M2 第一刀把这条链补上：

```
yimi-shell ──(CompositorClient)──> SmithayClient ──NDJSON──> yimi-compositor
                                                        └─> ManagedWindow / Workspace
```

- 新增共享协议 crate `compositor/yimi-compositor-ipc`（serde，无 Smithay 依赖）；
- 合成器新增 Unix socket IPC server：`$XDG_RUNTIME_DIR/yimi-compositor.sock`，
  可用 `--ipc-socket <PATH>` 覆盖；
- Shell 新增 `SmithayClient` adapter，`YIMI_COMPOSITOR=smithay` 时启用；
- Panel/Dock/Search/Launchpad 通过 `compositor_from_env()` 选择 adapter；
- Shell 订阅事件流，工作区、窗口列表、焦点、标题随合成器变化更新；
- IPC 请求/响应/事件有协议 crate 与 adapter 的映射测试。

## 2. 协议

传输：Unix socket，换行分隔 JSON（NDJSON），一次连接可发多个请求；
`subscribe` 先回 ack，之后同一连接只推事件。`version = 1`。

请求：

```json
{"id": 3, "method": "list_windows", "params": {}}
{"id": 4, "method": "focus_window", "params": {"id": 7}}
{"id": 5, "method": "close_window", "params": {"id": 7}}
{"id": 6, "method": "focus_workspace", "params": {"idx": 2}}
```

响应：

```json
{"id":3,"ok":true,"data":[...]}
{"id":4,"ok":false,"error":"missing id"}
```

方法：`version`、`list_windows`、`list_workspaces`、`list_outputs`、
`focus_window`、`close_window`、`focus_workspace`、`subscribe`。

事件：`windows_changed`、`workspaces_changed`、`focus_changed`、`outputs_changed`。
`windows_changed` 与 `focus_changed` 都携带完整窗口列表，Shell 不需要二次查询；
`focus_changed` 先映射成 `Event::WindowsChanged`，Panel 标题和 Dock 运行项一次更新。

窗口字段：`id`、`title`、`app_id`、`workspace_id`（1-based）、`is_focused`、
`is_floating`、`is_minimized`；`pid` 目前为 `null`（后续在 client 数据里补）。

## 3. 线程模型

- IPC 监听线程只负责 accept；每个连接一个线程；
- 查询/命令通过 `calloop::channel` 送回合成器主线程（唯一拥有 `State` 的地方），
  响应再写回连接；
- 订阅者保存为 `mpsc::Sender<String>`；合成器状态变化时广播 JSON 行，
  断开的订阅者在下一次广播时清理；
- 事件与查询都走同一条 calloop loop，不需要锁住 `Space`/`Window`。

## 4. Shell 侧

`compositor_from_env()`：

```rust
match YIMI_COMPOSITOR {
    "smithay" => SmithayClient::from_env() 或回退 NiriClient,
    _ => NiriClient,
}
```

Socket 路径优先 `YIMI_COMPOSITOR_SOCKET`，否则 `$XDG_RUNTIME_DIR/yimi-compositor.sock`。
`SmithayClient` 的查询连接有 2s 超时；订阅连接在 ack 后清掉超时，避免空闲 2s 被误判断开。
订阅成功后先主动查询一次 workspaces/windows 并预置事件，因为 Smithay socket 只推增量，
而 niri 的 event-stream 自带初始快照。

## 5. 验证

### 5.1 自动化

```bash
cd compositor
cargo test -p yimi-compositor-ipc          # 3 passed（请求/错误响应/事件 roundtrip）
cargo test                                 # 6 passed（compositor layout/焦点环）
cargo clippy --all-targets -- -D warnings

cd ../shell
cargo test -p yimi-shell-core              # 43 passed（含 3 个 Smithay 事件映射测试）
cargo clippy --workspace --all-targets -- -D warnings
```

### 5.2 真实嵌套

在 niri 里启动 release 合成器，socket/ipc 都用绝对路径（DSH 沙箱不能写 `/run/user`）：

```bash
cd compositor
./target/release/yimi-compositor \
  --socket "$PWD/.run/wayland-ipc" \
  --ipc-socket "$PWD/.run/ipc.sock" \
  --command '/Applications/Files.mapp/bin/files' \
  --command '/Applications/Terminal.mapp/bin/terminal'
```

用 `dbus-run-session` 启动**新编译的** Shell（避免和宿主已有的 yimi-shell 单实例冲突）：

```bash
WAYLAND_DISPLAY=/abs/path/.run/wayland-ipc \
YIMI_COMPOSITOR=smithay \
YIMI_COMPOSITOR_SOCKET=/abs/path/.run/ipc.sock \
dbus-run-session -- shell/target/debug/yimi-shell
```

结果：

- Panel 显示 4 个工作区（1–4）、焦点窗口标题、时钟/系统状态；
- Dock 显示运行窗口；
- Python IPC 查询得到 4 个 workspace、窗口 `id/title/app_id/workspace`；
- `focus_window` 改变焦点并推 `focus_changed`；`close_window` 关闭窗口并推 `windows_changed`；
- `focus_workspace(2)` 后 workspace 2 active、窗口随工作区切换；
- event stream 在 Shell 空闲时保持连接，不再因 2s 超时断开。

![M2：Panel/Dock 通过 Smithay IPC 读取 4 个工作区和真实窗口](images/compositor-m2-shell-ipc.png)

### 5.3 一键嵌套验收

```bash
./compositor/run-nested.sh
```

脚本会构建路径检查、启动 release 合成器（绝对 socket/IPC）、再启动 Smithay-backed
`yimi-shell`。鼠标可用于 Panel 工作区、Dock、标题栏拖动/最大化/最小化；Super/Alt
快捷键可能被宿主机 niri 截走，键盘部分要等 DRM 会话。

## 6. 已知限制

- **没有重连/退避**：合成器退出后 Shell 的事件线程只记录“事件流断开”，
  不会自动重连；下一次启动会重新连接。Wayland 客户端本身也会随 Display 断开退出，
  真正的“Shell 存活并显示断开”需要把 Shell 放到独立进程 + 重连策略，留给 M6。
- **没有 screenshot / geometry / move_window**：协议只覆盖 Panel/Dock 当前需要的查询与命令。
- **pid 暂缺**：窗口列表 `pid=null`，Dock 分组仍靠 app_id。
- **`focus_changed` 不带独立事件体**：携带完整窗口列表，方便 UI，但不适合大窗口集；
  M3 之后再拆增量。
- **没有认证**：socket 在 `$XDG_RUNTIME_DIR`（0700），依赖用户目录权限；这是桌面会话的常规边界。
- **交互式 resize/SSD/边缘吸附**仍未做；这些不阻塞 M2 的 Shell 切换。

## 7. 下一步：真正能切换 session

当前只能**嵌套**运行 M1/M2。要登录 SDDM/TTY 的 Yimi Smithay session，还缺：

1. **DRM/udev + libinput + GBM/EGL 后端**（现在只有 winit）；
2. `session/yimi-compositor.desktop` 与会话入口脚本（保留 niri/Plasma 回退）；
3. 在该会话里以 `YIMI_COMPOSITOR=smithay` 启动 `yimi-shell`；
4. 真机/TTY 验证输入、DPI、锁屏前的基本可用性。

建议顺序：先完成 DRM 后端 + 最小会话入口，用 TTY 测试脚本验证；确认后再加 SDDM 可见的
`yimi-compositor.desktop`。**在 DRM 后端通过 TTY 验证前，不把 SDDM 默认 session 改成它。**
