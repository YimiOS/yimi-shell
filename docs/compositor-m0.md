# Smithay 合成器 M0 实施记录

> 状态：M0 骨架已落地（2026-11-17）
> 上游计划：[compositor-selection-and-smithay-v0.md](compositor-selection-and-smithay-v0.md)
> 代码：`compositor/`（独立 Cargo workspace，`yimi-compositor`）

## 1. M0 做了什么

M0 的目标不是“能日常用”，而是先证明一条最小链路：

```
winit 嵌套窗口 → Smithay Display → xdg-shell 客户端 → Space 浮动摆放 → 渲染回 winit
```

已落地的范围：

- **Smithay 0.7 + winit 嵌套后端**，不碰 DRM/udev，VM 上不会黑屏；
- **xdg-shell**：`xdg_wm_base`、toplevel、popup、初始 configure、client-side decoration；
- **wl_seat**：键盘、指针、滚轮；点击置顶/聚焦；`Alt+F4` / `Super+Q` 关闭焦点窗口；
- **浮动级联摆放**：新窗口等首个 buffer，按输出尺寸居中后按 32px 级联，超出输出时夹紧；
- **标题栏拖动**：处理 xdg-shell `move` 请求，拖动位置 = 按下时窗口位置 + 指针总位移，不做逐帧累加；
- **窗口关闭/客户端断开**：销毁 toplevel 后从 `Space` 移除并重新聚焦最上层窗口；
- **协议基础**：`wl_compositor`、`wl_shm`、`xdg_output_manager_v1`、`xdg_decoration`、
  `linux-dmabuf`、`viewporter`、`wl_data_device`（剪贴板）；
- **自动化烟测入口**：`--command` 可用本合成器的 socket 启动测试客户端。

M0 明确**不做**（留给 M1/M2）：

- layer-shell（Panel/Dock 还不能挂上来）；
- SSD 标题栏/阴影/圆角、最大化/还原、最小化、吸附、工作区、Alt+Tab；
- 交互式 resize、窗口尺寸约束、多显示器；
- IPC（`$XDG_RUNTIME_DIR/yimi-compositor.sock`）、Smithay adapter、Shell 切换；
- XWayland、输入法、锁定/空闲协议、截图/概览。

## 2. 代码结构

```
compositor/
  Cargo.toml                独立 workspace（避免与 apps/native 的 GTK 依赖互相牵制）
  yimi-compositor/
    src/main.rs             参数、winit 初始化、Display/socket、事件循环
    src/state.rs            State、协议 global、Seat/Compositor/Dmabuf/Decoration handler
    src/xdg.rs              toplevel/popup、初始 configure、move 请求、关闭/销毁
    src/input.rs            键盘快捷键、指针焦点、点击置顶、拖动状态机
    src/render.rs           OutputDamageTracker + Space 渲染 + frame callback
    src/layout.rs           居中/级联/夹紧/拖动位置（纯函数 + 单测）
```

关键决定：

- **用 `Space<Window>`**，不自建 surface 列表。M1 加 z 序、工作区和 layer-shell 时可以继续复用；
- **不做显式 pointer grab**。M0 的拖动由 `move_request` 触发，记录按下时的指针/窗口位置，
  后续 motion 直接重算位置；`layout::drag_position` 有“不累计舍入误差”单测；
- **首帧后才摆放**。xdg 初始 commit 常常没有 buffer，`Window::bbox()` 为 0；
  等首个非空 buffer 拿到真实尺寸再居中/级联，避免窗口先闪一下再跳；
- **`OutputDamageTracker` 渲染**。没有 damage 时不提交 buffer，这是空闲 CPU 能压在 3% 以下的原因；
- **强制 CSD**。M0 没有 SSD 绘制能力，`xdg-decoration` 一律回 `client_side`，让 GTK/Qt 自己画标题栏。

## 3. 运行

在现有 Wayland 会话（当前是 niri）里嵌套运行：

```bash
cd compositor
cargo run -p yimi-compositor
```

启动后会打印 socket，例如：

```
WAYLAND_DISPLAY=wayland-3
Yimi compositor ready; nested window 1280x800
```

另开终端，把测试客户端指到该 socket：

```bash
WAYLAND_DISPLAY=wayland-3 GDK_BACKEND=wayland /Applications/Files.mapp/bin/files
WAYLAND_DISPLAY=wayland-3 GDK_BACKEND=wayland /Applications/Terminal.mapp/bin/terminal
WAYLAND_DISPLAY=wayland-3 GDK_BACKEND=wayland nautilus --new-window
```

也可以用 `--command` 让合成器自己拉起测试客户端：

```bash
cargo run -p yimi-compositor -- \
  --command '/Applications/Files.mapp/bin/files' \
  --command '/Applications/Terminal.mapp/bin/terminal' \
  --command 'nautilus --new-window'
```

`--command` 通过 `sh -c` 执行，并注入 `WAYLAND_DISPLAY`、`GDK_BACKEND=wayland`、
`QT_QPA_PLATFORM=wayland`；合成器退出时这些子进程会被结束。

其他参数：

```
--socket <NAME|PATH>   固定 socket 名，或绝对路径（默认自动选 wayland-N）
--width <PX>           嵌套窗口宽（默认 1280）
--height <PX>          嵌套窗口高（默认 800）
```

> **沙箱注意**：DSH 的 workspace-write 策略不允许写 `/run/user/<uid>`。在这种环境里用绝对路径，
> 例如 `--socket "$PWD/.run/wayland-yimi"`；`WAYLAND_DISPLAY` 也传绝对路径，
> libwayland 会直接连接该 socket。正常桌面会话不需要这个绕路。

快捷键：

- `Alt+F4` / `Super+Q`：向焦点窗口发 `close`；
- 拖动客户端标题栏：移动窗口（GTK4/Qt 的 CSD 会发 xdg-shell `move`）。

## 4. 验证记录

### 4.1 自动化

```bash
cd compositor
CARGO_HOME=$PWD/../.cargo-home cargo test          # 5 passed
CARGO_HOME=$PWD/../.cargo-home cargo clippy --all-targets -- -D warnings
```

`layout` 单测覆盖：

- 首个窗口居中；
- 64 个级联序号都不越出输出；
- 8 个槽位后回绕；
- 超大窗口固定到左上角；
- 200 步拖动不累计舍入漂移。

### 4.2 真实嵌套会话

在 niri 会话内启动 `yimi-compositor`（release），把 niri 里的合成器窗口设为浮动并扩到 1600×1000，
然后用 `--command` 拉起 3 个 GTK4 客户端：

- `/Applications/Files.mapp/bin/files`（Yimi Files，GTK4）；
- `/Applications/Terminal.mapp/bin/terminal`（GTK4 + VTE4）；
- `nautilus --new-window`（GTK4/libadwaita）。

结果：

- 3 个 toplevel 都收到初始 configure 并渲染（截图见下）；
- 窗口按居中 + 32px 级联摆放，没有被平铺或自动铺满；
- 关闭测试：一个临时 GTK4 客户端（应用窗口 420×300）在 3 秒后自行退出，
  合成器记录 `toplevel destroyed`，之后继续映射新窗口，没有崩溃；
- 启动时偶发一条 `[EGL] BAD_SURFACE eglQuerySurface` 警告（winit 创建/调整窗口阶段），
  后续帧正常；不影响 M0 验收，列入 M1 清理项。

> 本机是 VMware + llvmpipe（`Accelerated: no`）。上面的帧率/内存数据只代表 VM；
> 真机验收要等 M3/M6。

![M0 nested compositor：3 个浮动 GTK4 窗口](images/compositor-m0-nested.png)

### 4.3 性能（release，VM）

测试条件：release、1600×1000 嵌套输出、Yimi Files + Yimi Terminal + GTK4 示例窗口各一个，
窗口静止（只有终端光标闪烁），用 `top -b -n 2 -d 10 -p <pid>` 取第二个采样：

| 指标 | 结果 | M0 目标 |
|---|---|---|
| 常驻内存 RSS | ≈161 MB（164,580 kB） | < 250 MB |
| 空闲 CPU | 2.5%（top 第二个采样；含启动的 12 分钟平均 2.9%） | < 3% |
| 线程数 | 26 | — |
| 10 分钟 RSS 增长 | 164,144 → 164,580 kB（+436 kB），之后 9 个样本稳定在 164,580 kB | 无持续增长 |

10 分钟采样（每 60s 一次，`/proc/<pid>/status` 的 `VmRSS`）：

```
13:27:36  164144 kB
13:28:36  164556 kB
13:29:36  164580 kB
13:30:36  164580 kB
13:31:36  164580 kB
13:32:36  164580 kB
13:33:36  164580 kB
13:34:36  164580 kB
13:35:36  164580 kB
13:36:36  164580 kB
```

采样命令（宿主机 PID 来自 `niri msg --json windows`）：

```bash
top -b -n 2 -d 10 -p <pid>
```

第一版 M0 的空闲 CPU 是 **27%**：主循环每 1ms 无条件 `backend.bind()` 并跑一遍 damage tracker。
改成“输入/commit/布局变化才置 `redraw_needed`，其余时间只 dispatch 20ms 超时”后降到 2.5%。
这个教训写进代码注释：**没有 damage 时不要碰 EGL**。

> 真机 GPU 下这些数字会不同；M3 做动画后再用 `bench` 脚本做正式回归。

### 4.4 待人工验收（沙箱无法注入指针）

启动合成器并拉起 3 个客户端后，请按下面清单点一遍；这些是 M0 代码已实现、但本机自动化环境
无法代替真实鼠标/键盘的部分：

- [ ] 点击后面窗口的标题栏/内容：窗口升到最上层，键盘输入进入该窗口；
- [ ] 按住标题栏拖动：窗口跟手移动，松手后停在指针处，不累计漂移；
- [ ] `Alt+F4` 或 `Super+Q`：关闭焦点窗口，剩余窗口重新获得焦点；
- [ ] 点窗口里的菜单/下拉框：popup 弹出，点击外部后消失（M0 有 basic popup grab）；
- [ ] 确认客户端标题栏的最大化/最小化按钮：M0 **不会**改变尺寸（M1 才实现），不崩溃即可。

## 5. 已知限制与风险

- **不能点/拖自动化**：DSH 沙箱无法向 niri 注入指针；点击聚焦和真实拖动只能人工验收。
  代码路径已由“客户端自关 → 焦点回退”和拖动纯函数单测覆盖。
- **窗口可能比嵌套输出大**：M0 只给初始 `bounds`，不强行 resize；niri 把嵌套窗口平铺成
  940×916 时，GTK 默认窗口会超出。全屏 DRM 会话（1920×1080）下不是问题。
  M1 做最大化/尺寸约束时一并解决。
- **无 layer-shell**：Panel/Dock 仍只能跑在 niri 上；M1 才给合成器加 `zwlr_layer_shell_v1`。
- **无输入法**：`text-input-v3` / `input-method-v2` 是 M5。
- **无 XWayland**：`xwayland-satellite` 集成是 M5。
- **启动时未做 socket 权限清理**：`--socket` 指向已有活跃 socket 时按 `wayland-server` 的锁文件报
  `AlreadyInUse`；崩溃残留的 socket 会在下次 `bind_absolute` 时被清理（同一路径）。

## 6. 下一步（M1）

按上游计划的 M1 清单推进，建议顺序：

1. **z 序/焦点栈**：把 `Space::raise_element` + `focused` 扩成显式焦点栈，支持 Alt+Tab；
2. **最大化/还原 + 双击标题栏**（先 CSD 双击由客户端处理，合成器只处理按钮/快捷键）；
3. **工作区**：4 个静态工作区，`Super+1..4`，窗口跟随；
4. **layer-shell**：让 `yimi-shell` 的 Panel/Dock 在自研合成器上显示；这是 Shell 切换的前置；
5. **SSD 框架（opt-in）**：只对 `xdg-decoration` 选择 server-side 的客户端绘制 30px 标题栏；
6. **M2 IPC**：socket + `shell-core` 的 Smithay adapter，`YIMI_COMPOSITOR=smithay` 切换。

M1 验收前不要把 `session/niri.kdl` 的默认合成器改掉；niri 会话继续作为回退。
