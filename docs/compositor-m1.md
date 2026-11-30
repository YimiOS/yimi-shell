# Smithay 合成器 M1 实施记录（第一刀）

> 状态：M1 核心窗口管理已落地（2026-11-17）
> 上游计划：[compositor-selection-and-smithay-v0.md](compositor-selection-and-smithay-v0.md)
> M0 记录：[compositor-m0.md](compositor-m0.md)

## 1. 这一刀做了什么

M0 只证明“窗口能开、能画、能拖”。M1 第一刀把合成器从单窗口骨架推到可用的浮动窗口管理：

- **焦点栈 / z 序**：`focus_stack` 记录最近使用顺序；点击、Alt+Tab、新窗口都会置顶并更新栈；
- **Alt+Tab / Shift+Alt+Tab**：在当前工作区内循环焦点；`Super+Tab` 同样可用；
- **4 个静态工作区**：`Super+1..4` 切换，`Super+Shift+1..4` 把焦点窗口移到目标工作区；
  窗口按工作区保存位置，切换时重新映射；
- **最大化 / 还原**：处理 xdg-shell `maximize`/`unmaximize` 请求（GTK 标题栏按钮/双击标题栏会触发），
  也可以用 `Super+Up` 切换；最大化区域是**扣除 layer-shell exclusive zone 后的工作区**；
- **最小化**：处理 xdg `minimize` 请求，或 `Super+H`；窗口从 `Space` 移除但保留在焦点栈里，
  Alt+Tab 可以把它拉回来（M1 暂不接 Dock）；
- **layer-shell**：`zwlr_layer_shell_v1` global、`WlrLayerShellHandler`、初始 configure、
  layer 表面输入/焦点、`non_exclusive_zone` 工作区计算；`yimi-shell` 的 Panel/Dock 已经能显示；
- **layer 叠放顺序**：Overlay/Top 先于普通窗口命中，普通窗口先于 Bottom/Background，避免壁纸层抢走输入。

这一刀**没有**做：交互式 resize、SSD 标题栏/阴影、吸附、工作区切换动画、IPC、XWayland、
输入法、xdg-activation、Dock 最小化/恢复联动。这些留给后续 M1/M2/M5。

## 2. 代码变化

```
compositor/yimi-compositor/src/
  state.rs    ManagedWindow（workspace/location/mode/minimized/restore）、
              focus_stack、switch_workspace/cycle_focus/set_maximized/minimize、
              layer_shell_state、layer handler、work_area
  xdg.rs      maximize/minimize 请求改为真实窗口操作；新窗口注册到 ManagedWindow
  input.rs    Alt+Tab、Super+1..4、Super+Shift+1..4、Super+Up/Down/H；
              layer_under 输入命中；layer 焦点
  layout.rs   cycle_index（焦点环）纯函数 + 测试
```

关键规则：

- `Space` 只包含“当前工作区 + 未最小化”的窗口；其他窗口保存在 `windows` 元数据里；
- 所有位置变化先写回 `ManagedWindow.location`，工作区切换/最小化恢复都从这里取；
- 最大化会记住 `restore_location` / `restore_size`，还原时用 xdg configure 把尺寸交还客户端；
- layer-shell 的 exclusive zone 直接参与 `work_area()`，Panel/Dock 不会被最大化窗口盖住。

## 3. 快捷键

| 快捷键 | 行为 |
|---|---|
| `Alt+Tab` / `Shift+Alt+Tab` | 焦点环前进/后退 |
| `Super+Tab` / `Shift+Super+Tab` | 同上 |
| `Super+1..4` | 切换工作区 |
| `Super+Shift+1..4` | 把焦点窗口移到工作区 |
| `Super+Up` | 最大化 / 还原焦点窗口 |
| `Super+Down` | 最大化时还原，否则最小化 |
| `Super+H` | 最小化焦点窗口 |
| `Super+Q` / `Alt+F4` | 关闭焦点窗口 |

## 4. 验证

### 4.1 自动化

```bash
cd compositor
CARGO_HOME=$PWD/../.cargo-home cargo test          # 6 passed
CARGO_HOME=$PWD/../.cargo-home cargo clippy --all-targets -- -D warnings
```

`layout::cycle_index` 覆盖空环、无当前焦点、前后回绕和单元素环。

### 4.2 layer-shell（真实嵌套）

在 niri 里运行 release 合成器，把嵌套输出扩到 1600×1000，然后启动
`dbus-run-session -- yimi-shell`（避免与宿主机已有的 yimi-shell 单实例冲突）。日志：

```
INFO mapped layer surface namespace="yimi-shell-panel"
INFO mapped layer surface namespace="yimi-shell-dock"
```

Panel 固定在顶部 36px、Dock 固定底部 56px + 12px 边距，exclusive zone 生效。

![M1 layer-shell：Panel/Dock 与普通窗口共存](images/compositor-m1-layers.png)

### 4.3 最大化 / 还原

用一个 Python GTK4 客户端在 2 秒后调用 `window.maximize()`、5 秒后 `unmaximize()`：

```
INFO maximized window area=Rectangle { x: 0, y: 36, width: 1592, height: 852 }
INFO restored window location=Point { x: 609, y: 367 }
```

工作区从 Panel 下方开始、在 Dock 上方结束；还原回到最大化前的位置。

![M1 最大化：窗口填入 Panel/Dock 之间的工作区](images/compositor-m1-maximized.png)

### 4.4 最小化

同一方式调用 `window.minimize()`：

```
INFO window minimized
```

窗口从输出消失，合成器不崩溃；焦点回退到焦点栈中下一个窗口。

### 4.5 仍待在真实输入下验收

沙箱无法向 niri 注入键盘/指针，以下只能人工按键确认：

- [ ] `Alt+Tab` / `Shift+Alt+Tab` 循环焦点，窗口置顶；
- [ ] `Super+1..4` 切换工作区，窗口跟随工作区；
- [ ] `Super+Shift+1..4` 把窗口移到其他工作区；
- [ ] `Super+Up` / `Super+Down` / `Super+H`；
- [ ] 点击 Panel/Dock 不抢走键盘焦点；点击普通窗口恢复焦点；
- [ ] 最小化后用 Alt+Tab 恢复。

## 5. 已知限制

- **没有交互式 resize**：`resize_request` 仍是 no-op；下一步补边缘/角落缩放。
- **没有 SSD**：全部 CSD；Qt/GTK 的标题栏由客户端画。
- **最小化恢复只走 Alt+Tab**：Dock 联动要等 M2 IPC。
- **layer popup 仍未接管**：Panel/Dock 自己的 GTK 菜单如果使用 layer-shell popup，需要后续在
  `WlrLayerShellHandler::new_popup` 里接入 `PopupManager`；当前只保证 layer 表面本身。
- **工作区无动画/概览**：M4。
- **M1 的 `<1%` 空闲 CPU 目标尚未达到**：沿用 M0 的 20ms dispatch，约 2.5%；等 resize/SSD
  落地后统一做事件驱动/帧调度优化，而不是继续拉长轮询间隔牺牲输入延迟。
- **启动时仍有偶发 `[EGL] BAD_SURFACE` 警告**：winit 首帧阶段，后续帧正常。

## 6. 下一步

1. 交互式 resize（右/下边缘与左/上边缘同时移动）；
2. SSD 框架（只给选择 server-side 的客户端画 30px 标题栏、阴影/圆角）；
3. 边缘吸附（左右半屏、上沿最大化）；
4. M2 IPC + `shell-core` Smithay adapter，让 Panel/Dock 不再依赖 niri；
5. 之后再做 minimize-to-Dock、工作区切换动画和概览。
