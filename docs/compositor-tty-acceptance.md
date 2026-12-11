# 合成器 DRM/TTY 验收步骤

> 当前状态与新会话接手请先读 [合成器交接](compositor-handoff.md)（2026-12-11）。本文保留早期计划/验收步骤，“当前使用 niri”等描述属于制定时背景。

> DRM/KMS 单输出后端代码已在 `compositor/yimi-compositor` 落地，但还没有在
> 真实 TTY 上验收。本文是验收手册；验收通过前 **SDDM/默认 session 不改**，
> 当前桌面继续用 niri + yimi-shell。

## 0. 前置条件

- 机器有可用的 DRM 主节点：`ls /dev/dri/card*`。
- 当前 niri 会话占着 seat/DRM master；验收必须切到 **空闲 VT**。
- 已构建：

```bash
cd compositor
cargo build --release -p yimi-compositor
cd ../shell
cargo build --release -p yimi-shell
```

`compositor/run-drm.sh` 默认使用这两个 release 二进制；`yimi-shell` 找不到时
回退 `/usr/local/bin/yimi-shell`。

## 1. 切到空闲 VT

在 niri 里按 **Ctrl+Alt+F3**（F2..F6 均可）。systemd-logind 会自动拉起
`autovt@tty3`（等同 getty）——如果没出现登录提示，先在 niri 里执行
`sudo systemctl start getty@tty3`，再切过去。

用日常用户登录。此时：

```bash
echo "$XDG_SESSION_TYPE"   # tty
echo "$XDG_RUNTIME_DIR"    # /run/user/1000
```

不要在这个 VT 里启动 niri/Plasma；让 DRM master 保持空闲。

## 2. 预检

```bash
cd ~/文档/GitHub/yimi-shell
compositor/scripts/check-drm-session.sh
```

期望：`/dev/dri/card*`、`renderD*`、`libdrm/gbm/egl/glesv2/libudev/libseat/libinput`
全部 ok，seat 为 `seat0`。

## 3. 先只验合成器（可选，但推荐）

```bash
compositor/target/release/yimi-compositor --drm
```

期望日志顺序：

```text
opened libseat session seat=seat0
opened DRM primary node path=/dev/dri/card0
selected DRM output connector=... mode=... size=(...)
Yimi compositor ready; 1920x1080
```

屏幕应变成深色背景（`#14181c` 附近），没有闪烁/花屏。此时还没有客户端，
按 **Ctrl+C** 退出，确认回到 TTY 提示符。

如果这里失败，先看第 6 节，不要继续 Shell 验收。

## 4. 完整会话验收（合成器 + Shell + 应用）

```bash
compositor/run-drm.sh
```

脚本会：

- 用私有 `--ipc-socket` 启动 `--drm`；
- 通过 `dbus-run-session` 提供 session bus；
- 以 `--command` 启动 Terminal、Files；
- 以 `YIMI_COMPOSITOR=smithay`、`YIMI_COMPOSITOR_SOCKET=...` 启动 yimi-shell；
- 打印检查清单。

### 验收清单

| # | 项目 | 通过标准 |
|---|------|----------|
| 1 | modeset | 屏幕常亮、无花屏；日志的分辨率/刷新率与显示器一致 |
| 2 | 键盘 | Terminal 可输入 `echo ok` 并回车出结果；Ctrl+C 在终端里生效 |
| 3 | 焦点/置顶 | 点击 Terminal/Files 能切换焦点；焦点蓝边跟随；软件光标跟随 |
| 4 | 拖动/缩放 | `Super+左键拖动` 移动窗口；`Super+右键拖动` 缩放；不漂移 |
| 5 | 工作区 | `Super+1..4` 切换；`Super+Shift+左/右` 移窗口 |
| 6 | Shell Panel | 顶部 36px Panel 出现：工作区/焦点标题/时钟/托盘 |
| 7 | Shell Dock | 底部 Dock 出现；点击启动/聚焦 Terminal、Files |
| 8 | IPC | Panel 工作区与焦点标题随窗口变化（Smithay adapter，不回退 niri） |
| 9 | VT 切换 | `Ctrl+Alt+F1` 回 niri，再 `Ctrl+Alt+F3` 回来：画面恢复、输入恢复 |
| 10 | 退出 | `Super+Shift+E` 或本终端 `Ctrl+C`；日志 `compositor shutting down`；回到 TTY/SDDM |
| 11 | 恢复 | Shell 崩溃后 1s 自动重启；也可 `Super+Shift+R` 手动重启 Shell；`Super+Shift+E` 退出合成器回 SDDM |
| 12 | 输入法 | Terminal/编辑器中 `Ctrl+Space` 切拼音，输入 `nihao` 出现候选并可上屏中文 |

会话日志在 `~/.local/state/yimi/compositor/session.log`（超过 2MB 轮转为 `.1`），
合成器、Shell 和子进程的 stderr 都在里面。VT 切换时日志应出现：

```text
DRM session paused
DRM session activated
```

没有 `queue_frame failed`、`render failed`、swapchain 耗尽等错误。

## 4.5 从 SDDM 手动切换（可选）

不想每次切 TTY 时，可以把会话装进 SDDM：

```bash
# 在本仓库根目录运行；session 脚本位于相邻的 Yimi-Desktop 仓库。
sudo ../Yimi-Desktop/session/install-compositor-session.sh
```

脚本只新增 `/usr/share/wayland-sessions/yimi-compositor.desktop`，**不改 SDDM
默认会话**。注销后，在 SDDM 的会话菜单里选择 **Yimi Compositor** 登录。

失败回退：`Ctrl+Alt+F2` 登录 TTY，`pkill yimi-compositor`，或重启后选择
niri/Plasma；现有会话都没有被删除。

## 4.6 输入法

合成器已实现 `zwp_text_input_manager_v3`、`zwp_input_method_manager_v2` 和
`zwp_virtual_keyboard_manager_v1`，SDDM 会话会启动 `fcitx5 -d`。

验收：

1. 打开 Terminal 或任意 GTK4 文本输入框。
2. `Ctrl+Space` 切到拼音（`fcitx5-remote -n` 应返回 `pinyin`）。
3. 输入 `nihao`，确认候选窗出现在光标附近，按空格上屏“你好”。

候选窗由 fcitx5 的 Wayland 前端创建；如果是 input popup，会按
`zwp_input_popup_surface_v2` 渲染在应用窗口之上。日志里应看到
`input method popup mapped` 或 fcitx 的 `INIT IM V2`。

## 5. 光标

DRM 后端现在会绘制**软件光标**：

- 客户端设置的 cursor surface（GTK/Qt 的文本、缩放、手型等）直接渲染；
- 命名光标按系统设置解析 Xcursor 主题，优先级：
  `YIMI_CURSOR_THEME/SIZE` → `XCURSOR_THEME/SIZE` → GTK
  `gtk-cursor-theme-name/size` → KDE `kcminputrc [Mouse] cursorTheme/cursorSize` →
  `default`/Adwaita；
- 选中的主题和尺寸会通过 `XCURSOR_THEME`/`XCURSOR_SIZE` 传给合成器启动的
  Shell 和应用，避免桌面/应用各用一套；
- 主题里找不到该图标才回退到内置箭头；`Hidden` 时隐藏。

验收时确认光标样式和当前桌面一致、热点正确；如果移动鼠标但光标不动，先看是否
`cursor_status` 被设为 `Hidden`。光标绘制在所有窗口/Panel/Dock 之上；硬件
cursor plane 仍是后续优化。

## 6. 常见失败

| 现象 | 原因/处理 |
|------|-----------|
| `libseat session failed` | 不在 logind seat 里；从 TTY 登录，检查 `XDG_SESSION_ID`/`XDG_RUNTIME_DIR` |
| `could not open any DRM primary node ... EAGAIN` | 另一个合成器仍占着 seat；确认已切到空闲 VT，niri 的 session 变为 inactive |
| `no primary DRM node found on this seat` | 设备不在 `seat0`，或 udev 没看到；`ls /dev/dri`、`loginctl seat-status seat0` |
| `no connected DRM connector` | 显示器/线缆/VM 输出未连接；看 `drm_info` 或内核日志 |
| `failed to initialize DRM output` | 驱动 atomic/格式不支持；保留日志，先不要继续 |
| 黑屏但进程还在 | 看日志的 connector/mode；尝试换一个 connected connector（当前只取第一个） |
| Panel/Dock 不出现 | Shell 回退到了 niri；确认 `YIMI_COMPOSITOR=smithay` 且 IPC 路径一致，查 Shell 日志 |
| VT 切回黑屏 | 记录 `DRM session paused/activated` 日志；当前 `activate(false)` 还未在真实 VT 上验证 |

退出后如果 TTY/SDDM 没有恢复，优先按 `Super+Shift+E` 退出合成器；仍无响应时
`Ctrl+Alt+F2` 进 TTY 执行 `pkill yimi-compositor`，再 `sudo systemctl restart sddm`。
查看 `~/.local/state/yimi/compositor/session.log` 的 panic/render/error 行。

## 7. 失败回退

- 不改 SDDM、不改 `session/niri.kdl`、不改默认 session。
- `run-drm.sh` 只启动前台进程；Ctrl+C/退出后 DRM 自动释放。
- 任何时候都可以切回 niri 的 VT 继续工作；niri 会话未被修改。
- 若残留 Shell/终端进程：

```bash
pkill -f yimi-shell
pkill -f 'Terminal.mapp/bin/terminal'
```

## 8. 通过标准

全部满足才算 DRM 后端验收通过：

1. `--drm` 在空闲 VT 能稳定 modeset，不花屏、不崩。
2. 键盘、鼠标点击、Super+拖动/缩放、工作区切换可用。
3. Panel/Dock 通过 Smithay IPC 显示并响应。
4. VT 切走/切回后画面与输入恢复，无 swapchain 错误。
5. 退出后 TTY 恢复，niri 会话仍可正常登录。

2026-12-05 已确认可选 session 由相邻 `Yimi-Desktop/session/` 提供并安装到本机；仍须完成以上验收，并保留 niri 回退；
**不要在同一次变更里改 SDDM 默认 session**。
