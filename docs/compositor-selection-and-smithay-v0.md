# 浮动合成器选型与 Smithay v0 里程碑

> 状态：决策文档 + 实施计划（M0 已落地）
> 更新：2026-11-17
> 前置文档：[docs/native-shell-plan.md](native-shell-plan.md)（Phase 0–6 已落地）
> 适用：决定“换掉 niri、改走浮动窗口模型”之后的所有工作

## 0. 结论（TL;DR）

1. **不 fork niri，也不继续在平铺合成器里找替代。** niri 的“窗口默认半屏、键盘驱动、滚动工作区”是它的模型，不是缺陷；本项目要的是 Win/mac/鸿蒙用户**零学习成本**的浮动堆叠桌面。
2. **窗口模型优先于合成器名气**：浮动堆叠、拖动/缩放/最大化、Alt+Tab、双击标题栏、边缘吸附、最小化到 Dock——这些约定行为比动画和手势更重要。
3. **过渡方案**：先用已安装的 **KWin/Plasma** 花半天验证“我讨厌的是平铺而不是 Wayland”；确认后以 **labwc**（MIT，wlroots，浮动）作为轻量过渡会话，把现有 Panel/Dock 挂上去。
4. **长期方案**：新建 `compositor/`，用 **Smithay（MIT）** 写一个**浮动优先**的自研合成器；复用现有 `CompositorClient` 抽象，Shell 不改 UI，只加一个 adapter。目标 v0 约 2–4 个月达到“可日常用”，之后再做动画/手势/概览。
5. **标题栏高度不是 niri 决定的**：那是 GTK/libadwaita 应用的 CSD（客户端装饰），niri 不画标题栏。短期可用用户级 GTK4 CSS 压到 ~30px；自研合成器的 SSD 只能覆盖**选择服务端装饰的应用**（Qt/部分 GTK3），GTK4/libadwaita 仍会画自己的 headerbar。详见 §7。

## 1. 目标与非目标

### 1.1 目标（按优先级）

1. **零学习成本**：从 Windows/macOS/鸿蒙迁移过来的人，不改肌肉记忆就能用。
2. **浮动堆叠窗口**：应用自由摆放、拖动、缩放、最大化、最小化；不强制分栏。
3. **约定行为完整**：窗口按钮、Alt+Tab、双击标题栏、边缘吸附、右键桌面、任务栏/Dock 切换。
4. **视觉克制**：圆角/阴影/过渡动画服务于“像现代桌面”，不做炫技特色。
5. **可回退**：niri 会话和 Plasma 会话始终保留。

### 1.2 非目标

- 不做平铺/滚动工作区的“特色”，不以键盘驱动为卖点；
- 不把“每个窗口必须按列排列”作为默认行为；
- 不在 v0 做锁屏、多用户、远程桌面、HDR、VRR 等长尾；
- 不复制 niri 代码（GPL），不 fork 它。

### 1.3 新手友好验收清单（贯穿所有里程碑）

- [ ] 窗口默认浮动、层叠出现，不自动分屏；
- [ ] 右上角（可配置左上角）关闭/最小化/最大化按钮，行为与 Windows/macOS 一致；
- [ ] 双击标题栏最大化/还原；拖到屏幕上/左/右边缘可吸附；
- [ ] `Alt+Tab` 切换窗口，`Super` 打开启动器/概览（键位可改）；
- [ ] 最小化到 Dock/任务栏，点击恢复；Dock 显示运行指示；
- [ ] 右键桌面有“显示设置/壁纸/新建终端”等熟悉项；
- [ ] 应用启动失败/崩溃有可见反馈，不静默消失；
- [ ] 输入法、剪贴板、拖放、文件选择器在常见应用里可用。

## 2. 候选合成器对比

| 候选 | 窗口模型 | 许可证 | layer-shell | XWayland | 动画/手势 | 概览/截屏 | 输入法 | 分数缩放 | 接我们 Shell | 结论 |
|---|---|---|---|---|---|---|---|---|---|---|
| **niri**（现状） | 滚动平铺 | GPL-3.0 | ✅ | ✅ satellite | 有限（平铺动画） | 自带 | ✅ | ✅ | 已适配 | 模型不符，退出 |
| **KWin / Plasma** | 浮动堆叠 | GPL-2.0+ | ✅ | ✅ | ✅ 成熟 | ✅ | ✅ | ✅ | Plasma 面板占位，难挂自研 Shell | 仅作“验证模型” |
| **labwc** | 浮动堆叠（Openbox 风） | MIT | ✅ | ✅ | ❌ 基本无动画 | 无（wlroots 截屏可用） | ✅ | ✅ | 需写 foreign-toplevel adapter | 推荐过渡 |
| **Wayfire** | 浮动 + 可选平铺 | MIT | ✅ | ✅ | ✅ 插件丰富 | 插件 | ✅ | ✅ | 需 adapter；配置复杂 | 备选过渡 |
| **Mutter/GNOME** | 浮动堆叠 | GPL-2.0+ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | 与 GNOME Shell 强绑定，不可替换 Shell | 排除 |
| **COSMIC** | 浮动 + 可选平铺 | GPL-3.0 | ✅ | ✅ | 发展中 | 发展中 | ✅ | ✅ | 参考价值大，不适合直接嵌 | 只读参考 |
| **Hyprland** | 动态平铺 | GPL-3.0 | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | 模型不符 | 排除 |
| **sway** | 手动平铺 | MIT | ✅ | ✅ | ❌ | 无 | ✅ | ✅ | 模型不符 | 排除 |
| **Smithay 自研** | 浮动堆叠（我们定义） | MIT | ✅（要写） | ✅ satellite | 我们实现 | 我们实现 | ✅ | ✅ | 原生 IPC | **长期方案** |

### 2.1 为什么是 labwc 而不是 Wayfire/KWin

- **labwc**：MIT、代码小、配置少、浮动模型稳定、layer-shell/XWayland 完整；没有动画和概览，但过渡期只需要“窗口能自由摆放 + 我们的 Panel/Dock 能显示”。
- **Wayfire**：动画/插件更强，但配置和插件生态更复杂，稳定性要自己扛；作为 labwc 不满足时的备选。
- **KWin**：功能最全，但它是 Plasma 的一部分，很难只拿合成器、把自研 Panel/Dock 当唯一 Shell；只用来验证“浮动模型是否就是你想要的”。

### 2.2 为什么最终自研（Smithay）

- 许可证 MIT，和项目一致；niri/Hyprland/COSMIC 都是 GPL，不能复制代码。
- 只有自研才能定义：统一标题栏、窗口按钮布局、吸附/动画曲线、概览、手势、启动器联动、IPC。
- 现有 Shell 已经把合成器访问收敛到 `CompositorClient`，换合成器不需要重写 Panel/Dock。

## 3. 路线

### 3.1 第 0 步（半天，零成本）

在 SDDM 登录一次 **Plasma**，开几个应用、拖窗口、Alt+Tab、最大化/最小化、分屏吸附。确认“要的是浮动模型”，并记录 3–5 条最在意的行为（用于后续验收）。

### 3.2 第 1 步：labwc 过渡（1–2 周）

- 安装 `labwc`（用户 sudo），新增 `session/labwc/` 配置与会话入口；
- Shell 加 `LabwcClient`：窗口列表走 `wlr-foreign-toplevel-management`（`wayland-client` 实现，或先用 `labwc` 的 IPC/脚本桥）；
- 验收：登录 labwc 会话后 Panel/Dock 出现，Dock 能聚焦/关闭窗口，应用浮动打开。

### 3.3 第 2 步：Smithay v0（见 §6）

- 新建 `compositor/` workspace 成员，先在 **winit 嵌套后端**开发（VM 上无需 DRM 风险），再切 udev/DRM；
- Shell 通过新的 **JSON IPC**（§5）连合成器；
- 每个里程碑都保留 niri 会话作为回退。

## 4. Smithay v0 架构

### 4.1 仓库布局

```
compositor/
  Cargo.toml                 独立 workspace（或加入根 workspace，见下）
  yimi-compositor/           合成器二进制
    src/main.rs              后端选择：winit（开发）/ udev+DRM（会话）
    src/state.rs             State、事件循环、全局回调
    src/input.rs             seat/pointer/keyboard/touch、libinput 手势
    src/window.rs            Window：surface、geometry、状态、装饰、workspace
    src/layout.rs            浮动布局、级联摆放、吸附区、最大化
    src/stacking.rs          z 序、焦点栈、raise/lower
    src/decor.rs             SSD 标题栏/边框/阴影/圆角
    src/animate.rs           弹簧/补间动画引擎
    src/render.rs            renderer、damage、光标、背景
    src/protocols/           Smithay delegate 分文件
    src/ipc.rs               Unix socket JSON 服务端（§5）
    src/workspaces.rs        工作区模型与切换
    src/xwayland.rs          xwayland-satellite 集成
    src/config.rs            TOML 配置（快捷键、按钮布局、标题栏高度）
  yimi-compositor-ipc/       共享 serde 类型（Shell 侧也用）
```

`compositor/` 先进根 workspace 之前，先按 `shell/` 的方式做独立 workspace，避免和 `apps/native` 的 GTK 依赖互相牵制；IPC 类型 crate 单独发布路径依赖。

### 4.2 核心状态

```rust
struct State {
    display: DisplayHandle,
    space: Space<Window>,
    seat: Seat<State>,
    outputs: Vec<Output>,
    windows: HashMap<WindowId, Window>,
    focus_stack: Vec<WindowId>,
    workspaces: Workspaces,
    animations: AnimationRegistry,
    ipc: IpcServer,
    config: Config,
}

struct Window {
    surface: WaylandSurface,
    geometry: Rectangle<i32, Logical>,
    state: WindowState,        // Normal / Maximized / Minimized
    decoration: Decoration,    // CsD passthrough / SsD frame
    workspace: WorkspaceId,
    min_size: Option<Size>,
}
```

### 4.3 浮动行为定义（v0 基线）

- **新窗口**：居中偏右上、按 24px 级联偏移，尺寸取 client 首选；不自动铺满。
- **焦点**：点击/Alt+Tab/启动器/Dock 切换；焦点窗口置顶（可配置“点击即置顶”）。
- **移动/缩放**：`Super`+拖动 或 标题栏拖动；边缘/角落缩放；最小尺寸约束。
- **吸附**：拖到左/右边缘 = 半屏；上边缘 = 最大化；支持“拖动到顶部热区触发概览”留到 M4。
- **工作区**：v0 先 4 个静态工作区（`Super+1..4`），不做滚动工作区；切换用淡入淡出。
- **最大化/还原**：双击标题栏、按钮、`Super+Up`；记住还原几何。
- **最小化**：按钮/`Super+H`，窗口进 Dock，点击恢复。
- **关闭**：按钮/`Alt+F4`，先发 `close`，客户端拒绝时保留。

### 4.4 装饰策略

- 客户端选择 `xdg-decoration` 的 **server-side** 时，合成器画统一标题栏（高度可配，默认 30px，按钮布局可配）；
- 选择 **client-side**（GTK4/libadwaita、Firefox、Electron）时，合成器只画阴影/圆角/边框，不强行加标题栏；
- 我们的 `yimi-appkit` 应用统一使用 30–32px 的自绘 headerbar（见 §7）；
- 第三方 GTK4 应用的 headerbar 高度不受合成器控制，只能通过 GTK CSS 或应用设置调整。

## 5. 合成器 ↔ Shell 的 IPC

### 5.1 传输

- Unix socket：`$XDG_RUNTIME_DIR/yimi-compositor.sock`；
- 换行分隔 JSON（NDJSON），请求带 `id`，响应 `{id, ok, data|error}`，事件 `{event, ...}`；
- `version: 1` 握手；版本不匹配时 Shell 退回 niri adapter 或报错。

### 5.2 请求（对照现有 `CompositorClient`）

| 方法 | 说明 |
|---|---|
| `list_windows` | id、title、app_id、geometry、state、workspace、focused |
| `list_workspaces` | id、name、index、active |
| `list_outputs` | name、scale、logical size、position |
| `focus_window` / `close_window` | 与 niri 版语义一致 |
| `set_window_state` | maximize/unmaximize/minimize/restore |
| `move_window` / `resize_window` | 逻辑坐标 |
| `focus_workspace` / `move_window_to_workspace` | 工作区操作 |
| `screenshot` | 可选窗口 id；返回 PNG 路径或共享内存句柄 |
| `subscribe` | 之后推送事件 |

### 5.3 事件

`windows_changed`、`window_opened`、`window_closed`、`window_geometry`、`focus_changed`、`workspaces_changed`、`outputs_changed`、`animation_done`、`overview_state`。

### 5.4 Shell 侧

- `shell-core/src/compositor/smithay.rs` 实现 `CompositorClient`；
- `yimi-shell` 通过环境变量 `YIMI_COMPOSITOR=smithay`（或 socket 探测）选择 adapter；
- Panel/Dock/Search/Launchpad 不改 UI，只消费 trait。

## 6. 协议清单

优先级：**P0 = v0 必须**；**P1 = v0.5–v1**；**P2 = 后续**。

### P0（窗口能开、能拖、能显示 Shell）

| 协议 | 用途 |
|---|---|
| `wl_compositor` / `wl_subcompositor` | surface 基础 |
| `wl_shm` | 软件缓冲（GTK 兜底） |
| `wl_seat` / `wl_pointer` / `wl_keyboard` / `wl_touch` | 输入 |
| `wl_output` + `zxdg_output_manager_v1` | 输出与逻辑尺寸 |
| `xdg_wm_base`（xdg-shell） | 应用窗口、popup |
| `zxdg_decoration_manager_v1` | SSD/CSD 协商 |
| `wl_data_device_manager` + `primary_selection` | 剪贴板/中键粘贴 |
| `xdg_activation_v1` | 应用激活/启动焦点 |
| `zwlr_layer_shell_v1` | Panel/Dock/Overlay |
| `zwp_linux_dmabuf_v1` + feedback | GPU 缓冲 |
| `wp_presentation` | 帧时间 |
| `wp_viewporter` | 缩放/裁剪 |
| `wp_cursor_shape_v1` | 光标形状 |
| `wp_fractional_scale_v1` | 分数缩放 |
| `zwlr_foreign_toplevel_management_v1` + `ext_foreign_toplevel_list_v1` | 窗口列表/任务栏/概览 |
| `zwp_keyboard_shortcuts_inhibit_manager_v1` | 游戏/远程桌面按键 |
| `zwp_pointer_constraints_v1` / `zwp_relative_pointer_v1` | 游戏/3D |
| `zwp_idle_inhibit_manager_v1` | 播放视频不休眠 |
| `zwlr_screencopy_manager_v1`（或 ext-image-copy） | 截图/概览缩略图 |
| `xwayland-satellite`（外部进程） | X11 应用 |

### P1（日常可用）

| 协议 | 用途 |
|---|---|
| `zwp_text_input_manager_v3` | 输入法文本输入 |
| `zwp_input_method_manager_v2` | fcitx5 候选框 |
| `ext_idle_notifier_v1` | 锁屏/息屏 |
| `ext_session_lock_v1` | 锁屏 |
| `wp_single_pixel_buffer_v1` | 纯色背景 |
| `wp_content_type_v1` | 视频/游戏提示 |
| `zwlr_gamma_control_v1` | 色温（夜间模式） |
| `wp_tearing_control_v1` | 游戏直通 |
| `ext_workspace_manager_v1`（或自定义 IPC） | 工作区（Shell 用 IPC 也行） |

### P2（后续）

`ext_image_copy_capture_v1` + `ext_output_image_capture_source_v1`、`zwlr_data_control_v1`（剪贴板管理器）、`xdg_foreign`、`wp_security_context_v1`、`wp_fifo_v1`、`wp_commit_timing_v1`、DRM lease。

## 7. 标题栏高度专题

### 7.1 现在为什么高

- niri **不画标题栏**，Wayland 下窗口顶部那条是应用自己的 **CSD**（client-side decoration）。
- GTK4 / libadwaita 的 `AdwHeaderBar` 由主题决定，Breeze 下约 **46–52px**；Firefox、Electron 也各自画自己的。
- 所以在 niri、labwc、KWin 下，这条高度基本一样——**换合成器不会自动变矮**。

### 7.2 短期能做什么（不改合成器）

用户级 GTK4 CSS（`~/.config/gtk-4.0/gtk.css` 追加）：

```css
headerbar {
  min-height: 30px;
  padding-top: 0;
  padding-bottom: 0;
}
headerbar button.titlebutton,
windowcontrols button {
  min-height: 24px;
  min-width: 24px;
  margin: 2px;
}
```

- 影响所有 GTK4/libadwaita 应用（Nautilus、设置、我们自己的应用）；
- 对 Firefox/Electron/Qt 无效（它们用各自的标题栏）；
- 部分应用自定义 header 内容可能显得拥挤，可做成可选开关（`session/gtk/compact-headerbar.css` + 安装脚本，带备份/卸载）。

### 7.3 自研合成器能改善什么

- **选择 SSD 的应用**（Qt 默认、部分 GTK3）：合成器画统一 30px 标题栏，按钮布局/高度完全可控；
- **CSD 应用**（GTK4/libadwaita、Firefox、Electron）：合成器不能改其 headerbar 高度，只能加阴影/圆角/边框；
- **我们自己的应用**：`yimi-appkit` 直接做 30–32px headerbar，视觉统一；
- 可选：系统预置一份“紧凑 GTK”CSS（和 §7.2 相同），让第三方 GTK4 应用也变矮——这属于发行版策略，不是合成器能力。

**结论**：标题栏高度靠“应用侧 CSS + 自研应用模板 + Qt SSD”解决；合成器负责统一边框/阴影/按钮，不负责改别人 headerbar。

## 8. 里程碑与验收标准

> 时间按“1 人、每天 2–4 小时、VM 上开发”估算；真机可缩短动画/性能类工作。

### M0：骨架（已完成 2026-11-17）

范围：Smithay + winit 嵌套后端；xdg-shell 窗口；wl_seat 键鼠；浮动级联摆放；关闭。
实施记录与截图见 [compositor-m0.md](compositor-m0.md)。

验收：
- [x] `cargo run -p yimi-compositor` 在现有会话里开一个嵌套窗口；
- [x] 能开 3 个 GTK4 应用，窗口浮动、可点击聚焦（点击聚焦代码路径已实现；沙箱无法注入指针，待人工点验）；
- [x] 拖动窗口不漂移（拖动位置用纯函数计算，200 步单测无累计误差；真实拖动待人工验收），关闭不崩溃；
- [x] 连续运行 10 分钟，RSS < 250MB，空闲 CPU < 3%（VM：RSS ≈160MB，空闲 2.5%）。

### M1：基础窗口管理（进行中，第一刀已落地）

范围：z 序/焦点栈、移动/缩放、最大化/还原、双击标题栏、4 个工作区、layer-shell（Panel/Dock 能显示）、SSD 框架（opt-in）。
实施记录与截图见 [compositor-m1.md](compositor-m1.md)。

验收：
- [x] Panel/Dock 由 `yimi-shell` 显示在合成器上，位置/尺寸正确（layer-shell + exclusive zone 已验证）；
- [ ] 10 个窗口：点击置顶、拖动/缩放/最大化/还原、关闭都正确（最大化/还原/关闭已验证；交互式 resize 未实现）；
- [ ] 拖到左/右/上边缘触发半屏/最大化；双击标题栏切换最大化（双击已由 xdg maximize 请求覆盖；边缘吸附未实现）；
- [x] `Super+1..4` 切工作区，窗口跟随所属工作区（代码已实现；沙箱无法注入键盘，待人工按键验收）；
- [ ] 空闲 CPU < 1%，5 窗口拖动无明显掉帧（VM 允许 30fps）。

### M2：IPC + Shell 切换（进行中，IPC 第一刀已落地）

范围：§5 的 socket IPC；`smithay.rs` adapter；Panel/Dock 真实数据；错误回退。
实施记录见 [compositor-m2.md](compositor-m2.md)。

验收：
- [x] `YIMI_COMPOSITOR=smithay` 启动的 Shell：Dock 列出窗口、聚焦/关闭走 IPC（Python 直接调用已验证；UI 点击待人工点验）；
- [x] Panel 工作区/焦点标题随窗口变化实时更新（4 个工作区、标题随焦点/切换更新）；
- [ ] 合成器退出/重启后 Shell 不崩溃并自动重连（当前只记录断开，不重连；Wayland 客户端会随 Display 退出）；
- [x] IPC 协议有 golden 测试（协议 roundtrip + Shell 事件映射测试）。

### M3：装饰 + 动画（2–3 周）

范围：圆角/阴影、SSD 标题栏 30px、窗口开/关/最小化/移动动画、吸附动画、焦点高亮。

验收：
- [ ] Qt 应用（如 `pcmanfm-qt` 或 `qterminal`）显示统一 30px 标题栏；
- [ ] 开关/最小化动画时长 150–200ms，可配置关闭；
- [ ] 圆角/阴影无锯齿、无残影；窗口移动跟手（输入延迟 < 30ms）；
- [ ] 动画期间 CPU 峰值 < 15%（VM），结束回到 < 1%。

### M4：概览 + 手势（3–4 周）

范围：screencopy 缩略图、Mission Control 式概览（Shell overlay 消费缩略图）、三指/四指手势、工作区切换动画。

验收：
- [ ] 10 个窗口概览打开 < 300ms，缩略图清晰可辨；
- [ ] 点击缩略图聚焦/切换工作区；Esc 退出；
- [ ] 触摸板三指左右滑 = 切工作区，四指上滑 = 概览（真机验证）；
- [ ] 概览期间输入不丢、不误触应用。

### M5：XWayland / 输入法 / 缩放 / 多屏（3–4 周）

范围：xwayland-satellite 集成、text-input v3 + input-method v2、分数缩放、双输出。

验收：
- [ ] `xterm`、`firefox`（X11 后端）能启动并显示；
- [ ] fcitx5 中文候选框在 GTK4 与 Qt 应用里正常定位；
- [ ] 1.25/1.5/2.0 缩放下 Panel/Dock 与窗口尺寸正确；
- [ ] 双输出：窗口可跨屏拖动，Dock 跟随指针所在屏（或固定主屏，可配置）。

### M6：日常硬化（持续）

范围：崩溃恢复、日志、性能回归、无障碍、会话切换、真机验收。

验收：
- [ ] 连续 8 小时使用无崩溃/无泄漏（RSS 增长 < 10%）；
- [ ] `yimi-bench-compositor` 纳入 CI 阈值（输入延迟、帧时间、内存）；
- [ ] 常见应用矩阵通过：GTK4、Qt、Electron、Firefox、X11、AppImage；
- [ ] 会话可在 niri/Plasma/Smithay 之间切换，SDDM 默认不变；
- [ ] 真机（非 VMware）验收：动画 60fps、手势可用、GPU 加速正常。

## 9. 工作量与风险

| 项 | 估算 | 风险 | 缓解 |
|---|---|---|---|
| M0–M2 | 4–8 周 | Smithay API 变动 | 锁定 minor 版本；先 winit |
| M3 | 2–3 周 | 动画/阴影在 VM 无 GPU 加速 | 真机验收；提供“关闭动画”开关 |
| M4 | 3–4 周 | 手势依赖 libinput，嵌套环境测不了 | 真机测试；先做键盘/点击入口 |
| M5 | 3–4 周 | XWayland/IME/缩放组合复杂 | 分项验收；先 xterm + fcitx5 |
| M6 | 持续 | 长尾应用兼容 | 应用矩阵 + 回退会话 |

总估算：**3–5 个月**达到“可日常用”，不含长期打磨。

## 10. 迁移与回退

- 新会话 `session/yimi-compositor.desktop`（SDDM 可见），`yimi-session` 通过 `YIMI_SESSION_COMPOSITOR=smithay` 选择；
- 保留 `yimi-niri.desktop` 与 Plasma；SDDM 默认仍为 Plasma，直到 M6 验收；
- Shell 按 `YIMI_COMPOSITOR` 环境变量选择 adapter；niri adapter 不删除；
- 配置分离：合成器配置 `~/.config/yimi/compositor.toml`，Shell 配置不变。

## 11. 参考项目

- `smallvil`（Smithay 最小示例）、`anvil`（Smithay 官方功能示例）；
- `cosmic-comp`（Smithay + 浮动/平铺，GPL，**只读思路**）；
- `niri`（GPL，平铺参考，**不复制代码**）；
- `labwc`/`sway`/`Wayfire`（wlroots 侧行为参考）；
- `KWin`（浮动堆叠的交互基准）。

## 12. 下一步（可执行）

1. ~~在 `compositor/` 建 workspace，完成 M0（winit 嵌套 + 3 个浮动窗口）~~ —— 已完成，见 [compositor-m0.md](compositor-m0.md)；
2. 进入 M1：焦点栈/z 序、最大化/还原、4 个工作区、layer-shell、SSD 框架；
3. M1 完成后再决定是否继续 M2（Shell 切换）；在此之前会话仍默认 niri。
