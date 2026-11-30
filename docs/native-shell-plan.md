> **2026-11-30 解冻**：`shell/`、`compositor/` 已恢复开发；本文继续作为设计记录。当前桌面会话仍使用 Noctalia + Umbriel，接回会话另定。

# Yimi 原生 Shell 重写计划

> 状态：计划，未开始实现
> 更新：2026-11-13
> 基线提交：`6b5b136 fix: 修正 Dock 右键菜单定位与首次显示`
> 用途：新对话从这里继续，不要重新讨论技术选型

## 0. 结论

Shell 优先。下一阶段把 Shell 从 **Tauri + WebView** 改为 **独立 Rust + GTK4 + `gtk4-layer-shell` 原生进程**。

- 不用 WebView；
- 不继续扩 Tauri Shell 的功能；
- 不重写 niri 合成器；
- 不先上 C++/Qt；
- 不同时开 Files/Terminal 新战线，先把 Shell 做到可用。

C++/Qt6 只在原生原型达不到视觉/性能目标时评估，见 §9。

## 1. 当前基线

### 1.1 Tauri Shell 已完成

- [apps/panel](https://github.com/YimiOS/yimi-apps/tree/main/apps/panel)：顶栏、系统菜单、控制中心、系统状态、StatusNotifier 托盘。
- [apps/dock](https://github.com/YimiOS/yimi-apps/tree/main/apps/dock)：三段式 Dock、真实图标、右键菜单、固定项持久化。
- [apps/launcher](https://github.com/YimiOS/yimi-apps/tree/main/apps/launcher)：Search/Spotlight MVP。
- [apps/launchpad](https://github.com/YimiOS/yimi-apps/tree/main/apps/launchpad)：Launchpad 网格、分页、文件夹、`layout.toml`。
- [crates/desktop-index](https://github.com/YimiOS/yimi-apps/tree/main/crates/desktop-index)：应用扫描、图标、启动、`.mapp`/`.iapp`。
- [session/niri.kdl](../session/niri.kdl)：启动 `yimi-panel`、`yimi-dock`、`fcitx5`、`mako`。
- 当前分支：`refactor/extract-apps-to-packages`；工作树在基线提交后应为 clean。

### 1.2 已知问题

- Tauri Shell 冷启动慢；Launchpad 首次打开明显卡顿（全量图标解析 + base64 data URL + 全屏 WebView）。
- 多个 WebView 内存占用高；VMware 无硬件加速，动画/模糊成本高。
- WebKit 原生右键菜单会在 layer-shell 上创建 `xdg_popup`，已用全局 `contextmenu` 禁用规避，但属于绕路。
- layer-shell 弹层定位、键盘焦点、多显示器/HiDPI 仍脆弱。
- `apps/panel`、`apps/dock`、`apps/launcher`、`apps/launchpad` 直接调用 `niri msg`，没有通用 `CompositorClient`。
- 真实物理右键尚未由用户最终确认；AT-SPI 无法向 layer-shell 注入右键。
- `/usr/local/bin/yimi-panel`、`yimi-dock` 仍是旧构建；当前验证使用 target 二进制，安装需要 sudo。
- Clash Verge 只暴露 dbusmenu，没有 `Activate`/`ContextMenu`，托盘菜单接入尚未完成。

### 1.3 本机条件

- Debian 13.7，GTK 4.18.6；
- `gtk4-layer-shell` 1.0.4 已安装，pkg-config 名称 `gtk4-layer-shell-0`；
- Rust stable；现有 `crates/desktop-index`、tray/indicator 代码可复用；
- niri 26.04 + `xwayland-satellite` 已可用；
- 当前会话是 Yimi/niri；Plasma 仍保留为回退会话。

## 2. 目标与非目标

### 目标

- 一个不依赖 WebView 的原生 Shell；
- Panel/Dock 常驻、启动快、内存低、空闲 CPU 低；
- 菜单/控制中心/Launchpad/Search 仍可用；
- 保留现有功能语义：固定项、运行项、托盘、系统状态、分页、文件夹、持久化；
- Shell 与合成器之间通过 `CompositorClient` 隔离，niri 只是第一个 adapter；
- 保留 Plasma 回退；不删除 KDE。

### 非目标（本阶段）

- 不写 Smithay 合成器；
- 不实现锁屏、通知中心、多显示器完整支持、屏幕共享；
- 不重写 Settings、AppImage 导入器、应用层工具；
- 不追求与 Semi Design 100% 像素一致；
- 不在第一阶段移植 Launchpad 的所有拖拽细节；
- 不删除 Tauri Shell，直到原生版通过验收。

## 3. 目标架构

```
shell/
  Cargo.toml                 # 独立 Rust workspace
  yimi-shell/                # 常驻二进制：panel + dock + menu + control
  yimi-launchpad/            # 可选独立进程：重 UI，避免阻塞常驻 Shell
  yimi-search/               # 可选独立进程
  shell-core/                # 无 UI：niri adapter、tray、indicators、布局、应用目录
  shell-ui/                  # GTK4 widgets、CSS theme、surface 辅助
```

建议：

- `yimi-shell` 一个常驻进程承载 Panel、Dock、系统菜单、控制中心，共享状态，减少 IPC/内存。
- Launchpad/Search 先独立进程，避免全屏网格和图标加载阻塞常驻 Panel；稳定后再评估是否并入。
- 所有进程只依赖 `shell-core` / `shell-ui`，不依赖 Tauri、WebKit、React。
- 一个 `CompositorClient` trait：

```rust
trait CompositorClient {
    fn outputs(&self) -> Result<Vec<Output>, Error>;
    fn workspaces(&self) -> Result<Vec<Workspace>, Error>;
    fn windows(&self) -> Result<Vec<Window>, Error>;
    fn focused_window(&self) -> Result<Option<Window>, Error>;
    fn focus_window(&self, id: u64) -> Result<(), Error>;
    fn close_window(&self, id: u64) -> Result<(), Error>;
    fn quit_session(&self) -> Result<(), Error>;
}
```

第一阶段只实现 `NiriClient`（子进程 `niri msg --json`）；后续替换为事件流或 Smithay IPC。

## 4. 技术决策

### 4.1 采用 GTK4

- 原生控件、输入法、无障碍、剪贴板、图标主题成熟；
- `gtk4-layer-shell` 已安装；
- Rust 绑定可直接复用现有后端；
- 不需要 WebView 和 base64 图标；
- 起步用 `gtk4-rs`，不急着引入 `relm4`；组件复杂后再评估。

### 4.2 不使用 Tauri 做 Shell

- Tauri 仍可用于 Settings 等**应用**；
- Shell 不再使用 Tauri/React/Semi；
- 不把 WebView 嵌进原生 Shell 作为过渡。

### 4.3 弹层

- 菜单/控制中心继续使用**独立全屏透明 layer-shell surface**；
- 不在 56px Dock surface 内创建 `GtkPopover`/原生菜单；
- 菜单关闭用 backdrop + Escape；
- 所有 surface 明确 `exclusive_zone`、anchor、keyboard interactivity。

### 4.4 图标

- 用 `GtkIconTheme`/`GdkTexture` 直接加载；
- Launchpad 只加载可见页图标；
- 需要缓存时写 `~/.cache/yimi/icons/`，按路径 + mtime 失效；
- 禁止把所有图标转成 base64 一次性传给 UI。

### 4.5 主题

- `shell-ui/theme.css` 映射现有 Semi token（颜色、圆角、阴影、间距）；
- 先保证可读性和层级，不追求逐像素复刻；
- 动画优先使用 GTK 原生 transition；VM 上用 `GSK_RENDERER=cairo` 做 fallback 测试。

### 4.6 托盘与系统状态

- 继续由 Shell 持有 `org.kde.StatusNotifierWatcher`；
- 复用 `apps/panel/src-tauri/src/tray.rs` 的注册/property/icon 解析逻辑；
- 系统状态复用 `apps/panel/src-tauri/src/indicators.rs`，保留“缺失设备就隐藏”的规则；
- Clash Verge dbusmenu 单独作为后续任务，不阻塞 Panel。

## 5. 分阶段清单

### Phase 0：冻结与原型（先做）

- [x] 确认工作树 clean；记录基线提交 `6b5b136`（`bcfefe3` 的父提交）。
- [x] 新建分支 `feat/native-shell`；不直接在旧 Shell 上改。
- [x] 创建 `shell/` workspace 与 `yimi-shell` 空二进制（`shell/Cargo.toml` + `shell/yimi-shell`）。
- [x] 写最小 Panel：GTK4 layer-shell，顶部 36px，显示时钟 + 工作区（namespace `yimi-shell-panel`，Top，exclusive zone 36）。
- [x] 写最小 Dock：底部 56px 居中，显示 3 个固定图标 + 回收站（namespace `yimi-shell-dock`，Top，exclusive zone 68，bottom margin 12）。
- [x] 记录启动时间、RSS、空闲 CPU、真实点击（数据见 §6.1）。
- [x] 做 go/no-go：**Gate 0 通过（go）**，继续 GTK4，不评估 Qt6。

**Gate 0 通过条件**：Panel/Dock 能显示、能点击、无崩溃；启动和空闲指标优于 Tauri 基线；不出现必须换 Qt 的硬阻塞。

**Phase 0 结果（2026-11-13，VMware 无硬件加速的真实 niri 会话）**

- 显示：Panel 与 Dock 均为 `Layer::Top` 的 layer-shell 表面，exclusive zone 生效（窗口从 y=36 开始，Dock 上方预留 68px）。
- 点击：工作区按钮切换 niri 工作区；Dock 的启动台/终端/文件/回收站都能拉起对应程序；没有崩溃。
- 启动、RSS、空闲 CPU 全面优于冻结的 Tauri Shell（见 §6.1）：启动 396ms vs 约 2s，常驻内存 155.5MB 单进程 vs 两个进程合计约 1.4GB，空闲 CPU ≤0.2% vs 约 6.8%。
- 验收中发现工作区切换“不跟手”：原实现每秒 fork 一次 `niri msg --json workspaces`，点击后高亮最多滞后 1s，且 `focus-workspace` 同步阻塞主循环。已改为 `niri msg --json event-stream` 事件驱动 + 点击时乐观切换高亮 + 异步执行 niri 动作，空闲 CPU 同时从 0.8% 降到 0.2%。
- 未做（留给后续 Phase）：Semi 视觉复刻、运行项/右键菜单/动态宽度、系统菜单与控制中心 overlay、托盘与系统状态、Launchpad/Search、多显示器与 HiDPI。
- VM 里 155.5MB 中有 37MB 是 llvmpipe 的 `libLLVM.so.19`（无硬件加速）；真机需要复测这一项。

### Phase 1：Shell core

- [x] `shell-core::compositor`：`CompositorClient` + `NiriClient`。
- [x] `shell-core::indicators`：音量/网络/电池/输入法/通知，保留单元测试。
- [x] `shell-core::tray`：StatusNotifier watcher/host，支持 service 名 + libappindicator path。
- [x] `shell-core::apps`：包装 `desktop-index`，提供按 app_id 查图标/启动。
- [x] `shell-core::dock`：固定项读写 `~/.config/yimi/dock.json`。
- [x] 统一日志与错误返回；禁止 `unwrap()` 导致 Shell 退出。
- [x] `cargo test`、`cargo clippy --all-targets -- -D warnings`。

**Phase 1 结果（2026-11-13，真实 niri 会话）**

- `shell/shell-core`（包名 `yimi-shell-core`）**不依赖 GTK**：compositor（`CompositorClient` + `NiriClient` + `IPC_VERSION = 1`）、indicators、tray（zbus 5 blocking）、apps、dock、error/logging。yimi-shell 只做 GTK 组装。
- Panel 不再自己拼 `niri msg`：工作区列表与焦点来自 `NiriClient::subscribe()`（事件流 + 500ms 重连 + 快照补齐），点击走 `focus_workspace()`（fire-and-forget，子进程后台 `wait()`）。
- 托盘 host 在真实会话里注册到 Clash Verge（libayatana object path 形式：唯一名 + `/org/ayatana/NotificationItem/...`）与 Fcitx（service 名形式），并解析出 Id/Title/Status/IconName/Menu。
- 系统状态读数：音量 42%、Ethernet `Wired connection 1`、fcitx `pinyin`、mako 7 条通知；VM 无电池 → `battery = None`（按设计隐藏，不造假）。
- 托盘与 indicators 在首帧之后启动（放前面会把启动从 403ms 拖到 656ms）：启动 403ms（panel 361 / dock 403）、RSS 154MB、20s 内 2 ticks（0.1%）、12 线程、无僵尸子进程（只有 `niri` 事件流）。重建二进制后的首次启动是 733–776ms（冷缓存），随后稳定在 394–438ms。
- 单实例：GtkApplication 默认唯一模式 + `activate` 里 `built` 标记，第二次启动只 `present()` 已有窗口，`niri msg layers` 不会多出 surface。
- `cargo test -p yimi-shell-core` 21 passed；`cargo fmt --all` 与 `cargo clippy --workspace --all-targets -- -D warnings` 通过。
- 尚未做：托盘像素渲染、dbusmenu 菜单内容、Panel 上的系统状态 —— 属于 Phase 2。Dock 目前仍直接 spawn 二进制；接 `apps::launch_by_app_id` 之前要先让 `crates/desktop-index` 的 `launch()` reap 子进程，否则常驻 Shell 下会积累 `gio` 僵尸。

### Phase 2：Panel

- [x] 顶栏 36px，Top layer，exclusive zone 36。
- [x] 左侧 Yimi 菜单按钮；工作区；焦点窗口标题；时钟。
- [x] 右侧系统状态（输入法/音量/网络/电池/通知）。
- [x] StatusNotifier 托盘，真实图标，左/右键打开 dbusmenu 菜单（Activate/ContextMenu 未实现时不再报错）。
- [x] 控制中心按钮。
- [x] 系统菜单 overlay：系统信息/注销/重启/关机；只有重启/关机二次确认。
- [x] 控制中心 overlay：音量静音/输入法切换/网络/通知/打开设置（电源动作只在系统菜单）。
- [x] 点击遮罩/Escape 关闭；卡片内不误关。
- [x] 键盘导航与 Tab 顺序。
- [x] 真实 niri 会话截图验收。

**Phase 2 结果（2026-11-13，真实 niri 会话，VMware 无硬件加速）**

- Panel 结构：左 `Yimi` 菜单按钮 + 工作区（事件流 + 乐观高亮）；中焦点窗口标题（`WindowsChanged`/`WindowFocusChanged`，空标题隐藏）；右托盘、输入法（文本「拼」/`EN`）、音量、网络、电池（VM 无电池 → 隐藏）、通知计数、控制中心、时钟。
- 托盘：`TrayHost` 真实注册 2–3 项；cc-switch / clash-verge 走 libayatana object path。启动时在 watcher 上发一次 `StatusNotifierHostRegistered`，已有应用会重新注册（否则 Shell 重启后托盘会空到应用重启）。Fcitx 的 `StatusNotifierItem` 被过滤——Panel 已有输入法指示器，不能显示成“两个输入法”。
- 托盘菜单走 **dbusmenu，不走 Activate/ContextMenu**：Clash Verge / CC Switch 是 AppIndicator 应用，两者都没实现（`UnknownMethod: 没有“Activate”这个方法`），菜单全在 `Menu` 属性指向的 `com.canonical.dbusmenu` 对象上。`shell-core::menu` 先 `AboutToShow(0)` 再 `GetLayout(0,-1,[])` 取树，叶子用 `Event(id,"clicked",0,0)`；`yimi-shell::tray_menu` 用独立全屏透明 overlay（namespace `yimi-tray-menu`、exclusive -1、`margin_top(40)`、x 跟随图标并 clamp）渲染，子菜单压栈 + “← 返回”，长菜单放进 `ScrolledWindow`（max 520px）。左键与右键都开这个菜单。实测 Clash 顶层 15 项、子菜单数百项可导航，点“系统代理”后 `gsettings get org.gnome.system.proxy mode` 由 `none` 变 `manual`、再点变回 `none`。
- 系统状态是真实读数且可操作：点音量 → `wpctl set-mute @DEFAULT_AUDIO_SINK@ 1|0`（实测 42% → `[MUTED]` → 42%），点输入法 → `fcitx5-remote -t`；网络/电池/通知点击打开控制中心。音量点击先乐观翻转图标（不等子进程），`indicators::read()` 的五项并行 fork（串行要等最慢的 `nmcli`），后台每 3s 一轮 + 点击后 nudge 立即重读。
- Overlay：`Layer::Overlay`、四边 anchor、**`set_exclusive_zone(-1)`**。exclusive 0 会被 niri 排到 36px Panel 之下，顶部 36px 遮罩点不到（用红底像素扫描定位）。卡片宽 260，菜单贴左 14、控制中心贴右 14，顶部 44；打开时 `KeyboardMode::Exclusive` 并聚焦第一个按钮，关闭先退回 `None` 再隐藏；Escape 由 `EventControllerKey` 捕获，遮罩由 `GestureClick`（button 0）关闭，卡片内点击不会冒泡到遮罩。
- 电源动作都在左上角系统菜单：注销单击执行 `niri msg action quit --skip-confirmation`；重启/关机首次点击改文案 + `.armed`，4s 内不点则复位，第二次才执行 `systemctl`。控制中心不再放电源动作，改为快捷控制（音量静音/取消静音、输入法切换、网络与通知状态、打开设置），全部走 `shell-core`。
- 指标：启动 469–494ms（到 Panel/Dock 首帧），RSS 155–159MB，20s 7 ticks（≈0.35%），13 线程；`context mismatch in svga_surface_destroy` 是 VMware vmwgfx/Mesa 在 overlay show/hide 时的日志噪声。
- 图标：Breeze 主题缺 Adwaita 的 `preferences-system-notifications-symbolic` 等名字，统一走 `themed_icon(&[...])` 候选探测，全部缺失才回退 `image-missing`。新增图标时不要硬编码单个 Adwaita 名称。
- 键盘：overlay 打开时 `KeyboardMode::Exclusive` 并聚焦第一个按钮；`EventControllerKey` 在 Capture 阶段显式处理 Tab / Shift+Tab（在卡片按钮间循环，不依赖 GTK 焦点链）、Escape 关闭。AT-SPI 的 `generate_keyboard_event` 在 layer surface 上无效，Tab 与遮罩点击仍需用户真实键盘/鼠标确认。
- 状态同步：Panel 与控中心共用 `StatusBus`（`Rc<RefCell<Vec<Sender>>>`）；任一处改了音量/输入法就 `nudge()` 所有读取线程，线程 `sleep(150ms)` 等 `wpctl`/`fcitx5-remote` 落地后再读，避免图标“先闪回再变”。Panel 侧点击音量仍先本地乐观翻转。
- 尚未验证/未做：Escape、Tab 顺序、遮罩点击、托盘左右键的**真实**鼠标键盘验收仍待用户；托盘图标尺寸缓存、多显示器属于后续。

### Phase 3：Dock

- [x] 底部居中 56px，exclusive zone 68，宽度按内容 340–900。
- [x] 左侧固定项（启动台/搜索/终端/网页/文件/设置）。
- [x] 中间按 niri `app_id` 分组运行项，排除 Shell 窗口。
- [x] 右侧唯一回收站，`trash://`。
- [x] 真实图标；固定/运行项图标匹配规则与 Tauri 版一致。
- [x] 左键聚焦/启动；回收站打开。
- [x] 右键菜单：打开/固定/移除/关闭窗口。
- [x] 固定项持久化；内置六项不可移除。
- [x] 运行圆点、聚焦色、悬停反馈。
- [x] 真实鼠标右键验收（不能只靠 AT-SPI）。

### Phase 3 结果（2026-11-14，真实 niri 会话）

- **结构**：`dock.rs` 重写为三段——内置六项（启动台/搜索/终端/网页/文件/设置）→ 自定义固定项（`dock.json`）→ app_id 运行项（排除已匹配内置/固定的 app_id）→ 分隔线 → 回收站。宽度按项数 `PADDING + n*40 + (n-1)*gap` 计算并 clamp 到 340–900，项多时先压缩间距。
- **图标**：`app_image()` 先用 `GdkTexture::from_filename` 读绝对路径图标，再退回 `GtkIconTheme`，最后 `application-x-executable-symbolic`；`apps::find_in()` 在目录快照上匹配 app_id（含 `com.microsoft.VSCode` → `Icon=vscode` 的点分后缀启发式），不再每次重画都重新扫 `.desktop`。
- **渲染稳定性**：Dock 记住结构签名（固定项 + 运行 app_id/window_id），焦点变化只切圆点类名、不重建按钮——否则 AT-SPI 节点会失效，脚本会点到别的按钮上。
- **右键菜单**：独立的 `yimi-dock-menu` Overlay（`dock_menu.rs`），卡片贴 Dock 上沿、按图标中心 x 定位并 clamp；菜单项 打开/启动、固定到 Dock/从 Dock 移除（内置项不提供）、关闭窗口；内置六项常驻。
- **实测**：点「终端」（AT-SPI）→ `niri` 聚焦已有 Alacritty（窗口 2 `is_focused=true`）；点运行项会聚焦对应 `window_id`；`cargo test --workspace` 27 passed、clippy `-D warnings` 通过；启动 539/570ms。
- **人工验收（2026-11-14，用户真实鼠标）**：右键菜单能打开、条目能点；悬停高亮、运行圆点（灰=运行/蓝=聚焦）、点击聚焦均正常。
- **固定项持久化（2026-11-14 验证）**：`dock::pin/unpin` 走 `pin_at/unpin_at`（先 `load_at` → `sanitize` → 原子写 `dock.json`），新增 2 个单测覆盖“重复固定不重复、大小写不敏感移除、落盘可读回”；用 `shell-core/examples/dock_ctl.rs` 在真实会话里 pin `desktop:gimp.desktop` → 重启 Shell → Dock 出现 GIMP 固定项 → 点它启动出 `gimp` 窗口（app_id `gimp`），再 unpin + 重启后消失；Clash Verge 固定项跨重启保持。Dock 右上的固定区在重启后仍显示正确图标。
- **2026-11-14 修复三（Dock 宽度 / AppImage 双击）**：
  - Dock 宽度不随关闭应用收缩：根因是 `NiriClient` 只过滤 `WindowsChanged`/`WindowFocusChanged` 等全量事件，niri 的增量 `WindowOpenedOrChanged`/`WindowClosed` 被直接丢弃，Dock 收不到“窗口数变了”。`Event` 增加 `WindowOpenedOrChanged`/`WindowClosed(u64)`，`is_relevant()`/`parse_event()` 解析它们，Dock 与 Panel 都当作“重新查询窗口列表”的信号；实测开/关 VSCode 时 Dock 宽度 386 ↔ 432 正确切换（`set_size_request` + `default_size` + `queue_resize`）。
  - AppImage 双击仍运行而不是安装：文件管理器对**带执行位**的文件直接运行，MIME 关联不生效。现在把 `~/应用/*.AppImage` 设为 644；`appimport` 解包前用 `ExecuteGuard` 临时补执行位、结束后恢复，所以 644 的 AppImage 也能安装；安装器新增“直接运行”按钮（临时 chmod +x 启动后恢复），需要手动运行时不用改文件权限。
- **2026-11-14 修复（用户反馈）**：
  - 固定区与未固定运行区没有视觉分隔 → 在“内置 + 自定义固定项”之后、运行项之前插入 `.dock-separator`（运行项为空时不画）。
  - Clash Verge 固定后图标错误 → 根因是右键“固定到 Dock”用显示名去查目录失败，把窗口 app_id（`clash-verge`）当成规范 ID 存进 `dock.json`，渲染时 `find_by_id` 查不到就退回通用图标。改为按窗口 app_id 走 `apps::find_by_app_id()` 取规范 ID（`desktop:Clash Verge.desktop`）。
  - 固定项匹配运行窗口时把 ID 尾段、去掉 `.desktop` 的尾段、图标名都作为候选键，并做去标点/大小写归一（`Clash Verge.desktop` ↔ `clash-verge`），避免同一应用在固定区和运行区各出现一次。

### Phase 4：Launchpad / Search

**2026-11-14 应用模型调整（用户决定）**

- **Launchpad 只显示“应用程序文件夹”里的应用**（`/Applications` + `~/Applications` 的应用包），不再列出 XDG `.desktop`。
- **Search 仍做兼容**：应用包之外，还要能搜到 `.desktop` 应用（旧应用/系统应用）。
- **AppImage 不再“放一个文件夹里直接运行”**：去掉 AppImage 目录/`.iapp` 文件夹的运行模型；双击 `.AppImage` 调起系统安装器（类似 macOS 打开 dmg），在安装器里把应用拖到 Applications 即完成安装。
- **默认不直接运行 AppImage**；只有用户显式右键“运行”才就地执行。
- 已确认（2026-11-14）：`.iapp` 解包格式保留；原始 AppImage 存放目录（`~/AppImages/`）取消；拖拽安装统一落到 `~/Applications`（用户级），系统级只能管理员手动装；双击 `.AppImage` 调起**原生 GTK 安装小窗**（后续可独立），安装器里拖一下即安装。


- [x] Native Launchpad：GTK4 grid/flow，7×4/页，分页。
- [x] 只加载当前页图标；滚动/翻页再加载。
- [ ] `layout.toml` 读写、文件夹、重命名、拖入/拖出。（读写/文件夹/重命名已实现，但文件夹视图用 `FOLDERS_ENABLED=false` 暂时关闭，等拖拽方案一起开；拖入/拖出待做）
- [x] 排除 Launchpad 自身；显示运行绿点。
- [x] 冷启动目标 < 500ms（VM 实测首帧 371ms，见下）。
- [x] Native Search：应用/文件/窗口/命令/计算器/网页 provider。
- [ ] 键盘上下/Enter/Escape；IME 输入正常。（↑/↓/Enter/Esc 已实现；IME 输入待真实键盘复核）
- [x] 不复制 Tauri 前端状态机；按原生 widget 重新组织。

### Phase 4 进展（2026-11-14，真实 niri 会话）

- **新二进制** `shell/yimi-launchpad`（GTK4 + layer-shell，独立进程）：全屏 Overlay、`namespace=yimi-launchpad`、四边 anchor、`margin top 36 / bottom 68`、`exclusive_zone(-1)`、`KeyboardMode::Exclusive`；Dock 与顶栏保持可见。
- **扫描范围**：只列 `Applications/` 的应用包（`apps::list_bundles()`，过滤 `kind != "desktop"`），排除 Launchpad 自身（`mapp:org.yimi.Launchpad`）。当前机器上只有 CC-Switch / GitHub Desktop / Launchpad 三个包，所以只显示前两个。
- **布局**：`shell-core::launchpad` 新增 `Layout{schema,pages,folders}`（TOML，路径 `$XDG_DATA_HOME/yimi/launchpad/layout.toml`，与 Tauri 版一致），`PAGE_SIZE=28`，`reconcile()` 负责清理已卸载应用、去重、把新应用追加到末页；5 个单测（分页、目录为空不清空、移除/追加、去重、TOML 往返）。
- **渲染**：7×4 `GtkGrid` + 分页圆点；`folder:<id>` 渲染成 2×2 预览 + 名称，点开进入文件夹（返回按钮 + Esc 返回）；焦点变化不重建；运行圆点用 `NiriClient::windows()` 每 2s 轮询。
- **启动**：点格子 → `apps::launch_id()` → 隐藏 Overlay；再次启动二进制（Dock 图标）走 GApplication 单实例 activate → 切换显示/隐藏。
- **冷启动**：首帧 371ms（先 `show()` 再 `glib::idle_add_local_once` 扫目录/加载当前页图标）；目录扫描不再阻塞第一帧。
- **实测**：启动后显示 CC Switch / GitHub Desktop；点 CC Switch 启动并隐藏 Overlay；再次启动切回显示；`cargo test --workspace` 2+33 passed，clippy `-D warnings` 干净。
- **尚未接入**：`session/niri.kdl` 与 Dock 的“启动台”仍指向旧 Tauri `yimi-launchpad`（Phase 5 切换）；搜索框、重命名、拖拽排序/入夹、多显示器尚未做。

### Phase 4 进展二（2026-11-14，原生 Search）

- **新二进制** `shell/yimi-search`：居中 Overlay（不锚定，由合成器居中）、680×440、`namespace=yimi-search`、键盘独占、`default_size` + `size_request`。
- **provider**（纯逻辑在 `shell-core::search`）：
  - 应用：`rank_apps()`（完全相等/前缀/包含/备注/ID 五级 + 名称排序），数据来自 `apps::list_apps()`，因此兼容 XDG `.desktop`（需求里的“Search 做旧应用兼容”）。
  - 窗口：`NiriClient::windows()` 匹配标题/app_id，Enter `focus-window`。
  - 文件：`search_files()` 在 `$HOME` 深度 ≤4、跳过隐藏目录与 node_modules/target/build/dist，预算 20000 项、最多 6 条；后台线程 + 代际号丢弃过期结果。
  - 计算器：`= 表达式`，`shell-core::search::evaluate` 递归下降（`+ - * / %`、括号、小数、一元负号），Enter 用 GDK 剪贴板复制结果；除零/语法错误返回“无法计算”。
  - 命令：`> ` 前缀，设置/启动台/终端/文件/浏览器/注销（重启/关机仍走系统菜单，避免误触）。
  - 网页：`? ` 前缀，转义后 `xdg-open https://duckduckgo.com/?q=...`。
- **键盘**：↑/↓ 移动选中行、Enter 执行、Esc 关闭；空查询显示提示，无结果显示“没有匹配项”。单实例 activate 切换显示/隐藏。
- **实测**：`fire` → Firefox ESR（应用）+ Firefox 窗口；`CLAUDE` → CC Switch（应用）+ `/home/yuany/.../CLAUDE.md`（文件）；`= 1+2*3` → `7 · Enter 复制结果`；首帧 361ms（先 show，再 idle 扫目录）。`cargo test --workspace` 2+38 passed，clippy `-D warnings` 干净。
- **X11 老应用（2026-11-14 修复）**：niri 自己拉起 `xwayland-satellite`（本机是 `:1`）但不会把 `DISPLAY` 导出给 Shell 子进程，导致 `xterm` 这类 `.desktop` 应用启动时报 `DISPLAY is not set`。`desktop-index::sandbox::x11_display()` 现在会读 `/proc/*/cmdline` 找到 `xwayland-satellite :N`，确认 socket 可用后返回；`launch()` 对 `.desktop`（含终端 Exec）注入 `DISPLAY`，`ensure_xwayland()` 也优先复用同一台 satellite。实测 `desktop:debian-xterm.desktop` 启动出 XTerm 窗口。
- **Launchpad 搜索 + 键盘（2026-11-14）**：顶部加 `GtkEntry` 搜索框（按名称/ID/备注过滤，最多 28 条，输入即过滤）；↑/↓ 在格子间移动焦点、到第一行继续向上回到搜索框；←/→ 在同一行内移动；Enter 在搜索框里直接打开第一个结果、在格子上由 GTK 默认激活；Esc 依次“退出文件夹 → 清空搜索 → 关闭”。顺手修了两处视觉问题：`.launchpad-window` 背景色之前是 `transparent`，只靠根 Box 上色，重新映射后整块 Overlay 会变透明，现在窗口自身也画 `rgba(14,14,18,0.72)`；并给 Launchpad 打开 `prefer-dark`，搜索框/文字在 Breeze 主题下不再变浅色。实测输入 `git` 只剩 GitHub Desktop，点它启动并隐藏 Overlay。
- **最近使用排序（2026-11-14）**：`desktop-index::list_app_usage()` 接到 Search：空查询显示最多 6 个“最近使用”应用（副标题标注），非空查询用 `search::rank_apps_with_usage()` 在同分时按最近使用排前（单测 `usage_breaks_ties_between_same_score`）。启动应用仍由 `launch()` 自动写 `usage.json`。
- **Launchpad 文件夹重命名（2026-11-14）**：打开文件夹后头部出现「重命名」，点击变成内联输入框 + 「确定」，Enter/确定提交、Esc 取消；名称去空白、截断 64 字符、空名不保存；提交后原子写回 `layout.toml`。实测把测试文件夹「测试文件夹」改成「工作工具」，`layout.toml` 里 `[[folders]] name` 同步更新；测试后已恢复原布局。拖入/拖出按用户要求排到后面。
- **Electron `.iapp` 与图标一致性（2026-11-14）**：QQ Music（Electron 8）在 niri 下白屏/GPU 崩溃，原因是 `display=auto` 没注入 DISPLAY、且 bwrap 里 `chrome-sandbox` 不可用。现在带 `chrome-sandbox` 的包按 X11 启动，默认 `--disable-gpu --disable-gpu-compositing --no-sandbox`，并默认不进 bwrap（`YIMI_SANDBOX_ELECTRON=1` 可强制），启动前设 `APPDIR`。Dock 内置项改用应用包真实图标（终端/设置），未固定项缺目录时现扫，`matches_app_id` 支持显示名与图标 stem 匹配（DSH 之前显示通用图标）。实测 Launchpad 打开 QQ Music 正常渲染、Dock 与 Launchpad 图标一致。
- **尚未做**：窗口/文件结果的动作按钮、IME 输入复核、多显示器、Launchpad 拖入/拖出。

### Phase 4 进展三（2026-11-14，AppImage 安装器）

- **新二进制** `shell/yimi-installer`：普通 GTK 窗口（非 layer-shell），`GtkApplication` + `HANDLES_OPEN`，双击/命令行带 `%f` 打开；支持把 `.AppImage` 拖进窗口（`GtkDropTarget` + `FileList`）。
- **流程**：窗口显示文件名/来源 → 点“安装” → 后台线程调用 `yimi_app_import::import_appimage_replace(source, false)` 解包成 `~/Applications/<id>.iapp` → 成功后显示路径与“打开启动台”。默认**不**就地运行 AppImage；文件管理器里“作为程序运行”仍然可用。
- **系统关联（用户级，无需 root）**：`session/mime/yimi-appimage.xml` 注册 `application/x-appimage`（`*.AppImage`/`*.appimage`）；`session/apps/yimi-installer.desktop` 声明 `MimeType` + `Exec=yimi-installer %f`、`NoDisplay=true`；`session/install-user-mime.sh` 复制到 `~/.local/share/{mime/packages,applications}` 并 `update-mime-database`/`update-desktop-database`/`xdg-mime default`。
- **实测**：用假 AppImage（shell 脚本模拟 `--appimage-extract`）走完 UI → `~/Applications/Fake.iapp` 生成、状态显示“已安装”；清理后 `xdg-mime query filetype ~/应用/CC-Switch.AppImage` = `application/vnd.appimage`，`xdg-mime query default application/x-appimage` = `yimi-installer.desktop`，`gio open` 直接拉起安装器窗口而不是运行 AppImage。
- **尚未做**：安装前的图标/版本预览（目前显示通用图标与文件名）、系统级（`/Applications`）安装入口、`.mapp` 的安装器入口。

### Phase 5：会话切换

- [x] `session/niri.kdl` 用 `yimi-shell` 替换 `yimi-panel`/`yimi-dock`。
- [x] Launchpad/Search 启动路径改为新二进制。
- [x] `session/install-system.sh` 安装新 binary；保留旧 binary 回退。
- [ ] 确认 Settings 等 Tauri 应用仍能启动。
- [x] 删除 Tauri Shell 的启动项（session 不再 spawn）；代码保留一个 release 周期。
- [ ] 注销/重启/登录验证；Plasma 仍可登录。

**Phase 5 进展（2026-11-14）**

- `session/niri.kdl`：`spawn-at-startup "yimi-shell"` 取代 `yimi-panel`/`yimi-dock`（注释里保留回退方法）；`Mod+D` 改为 `yimi-search`，`Mod+Shift+D` 仍为 `yimi-launchpad`（安装脚本会用原生版覆盖同名 Tauri 二进制）。`niri validate -c session/niri.kdl` 通过。
- Dock 内置项：搜索改为 `yimi-search`（启动失败才回退 `yimi-launcher`），启动台仍为 `yimi-launchpad`；实测点 Dock「启动台」「搜索」分别拉起原生进程，`niri msg layers` 出现 `yimi-launchpad`/`yimi-search`。
- `session/install-system.sh`：默认只装原生 `yimi-shell`/`yimi-launchpad`/`yimi-search`/`yimi-installer` + Settings/AppImage 导入器；Tauri 版 panel/dock/launcher 仅在 `YIMI_INSTALL_TAURI_FALLBACK=1` 时安装；新增系统级 MIME/desktop 安装（`update-mime-database`/`update-desktop-database`/`xdg-mime default`，同时覆盖 `application/x-appimage` 与 `application/vnd.appimage`）。`bash -n` 语法检查通过（sudo 安装尚未在本机执行）。
- 待用户验证：`sudo ./session/install-system.sh` → 注销 → SDDM 选 Yimi → 确认 Panel/Dock/Launchpad/Search/安装器/CD 都正常；黑屏则 Ctrl+Alt+F2 回 TTY 或用 Plasma 登录。

### Phase 6：硬化

**Phase 6 进展一（2026-11-14，VM）**

- **崩溃自动重启**：新增 `session/yimi-shell-supervisor`（POSIX sh）：`niri.kdl` 改为 `spawn-at-startup "yimi-shell-supervisor" "yimi-shell"`，子进程退出后按 1s→2s→…→30s 指数退避重启；日志写 `~/.local/state/yimi/shell.log`，超过 2MB 轮转为 `.1`。Launchpad/Search/Installer 本来就是独立进程，崩溃不会带走 Panel/Dock；这条链路现在还多了一层 Shell 自愈。
- **性能回归脚本**：`session/bench-shell.sh`（安装为 `/usr/local/bin/yimi-bench-shell`）读取运行中 `yimi-shell` 的 RSS/线程数、按采样换算每 20s CPU ticks，并从状态日志取最近一次 `startup complete in N ms`；阈值可用 `MAX_STARTUP_MS`（默认 1500）/`MAX_RSS_KB`（400000）/`MAX_TICKS_PER_20S`（40 = 2%）覆盖，超限返回 1。本机实测：RSS 86MB、12 ticks/20s（≈0.6%）、18 线程，全部通过。
- **多显示器/HiDPI 基础（2026-11-14）**：新增 `yimi-shell/src/monitors.rs`，Panel、Dock、Launchpad、Search 都用 `set_monitor(primary)` 固定到第一个输出；Dock 右键菜单的卡片位置改用 Dock 所在输出的 `monitor.geometry().width()` clamp（原来看 `monitor_at(0)`）。HiDPI 依赖 GTK 的逻辑像素与分数缩放，未写死物理像素。**限制**：每个输出一套 Panel/Dock 还没做（当前只有主输出一套），overlay 跟随合成器放置。
- 待做：无障碍名称与键盘焦点审计、真机（非 VMware）验证。



- [ ] 多显示器、HiDPI、缩放。
- [ ] 多 Seat/键盘布局。
- [ ] 崩溃隔离：Panel/Dock 常驻进程不能因 Launchpad 崩溃退出。
- [ ] 日志、错误提示、自动重启策略。
- [ ] 资源上限和性能回归脚本。
- [ ] 无障碍名称/角色；键盘焦点。
- [ ] 真实硬件（非 VMware）验证。

## 6. 性能目标

先测 Tauri 基线，再定硬指标；建议目标：

| 指标 | 目标 |
|---|---|
| Panel 冷启动 | < 300ms |
| Dock 冷启动 | < 300ms |
| Launchpad 首次显示 | < 500ms |
| Panel+Dock 常驻 RSS | < 150MB |
| 空闲 CPU | < 1% |
| 点击到反馈 | < 100ms |

测量命令示例：

```bash
/usr/bin/time -f 'elapsed=%e rss=%MKB' ./target/release/yimi-shell
ps -o pid,rss,%cpu,etime,cmd -C yimi-shell
niri msg --json windows
niri msg layers
```

VM 无硬件加速，绝对帧率不作为唯一 gate；重点是启动、内存、输入延迟和稳定性。

### 6.1 Phase 0 实测（2026-11-13）

环境：Debian 13.7 trixie / VMware SVGA（`Accelerated: no`，llvmpipe）/ GTK 4.18.6 / gtk4-layer-shell 1.0.4 / niri 26.04 / 1920×1080 单输出。

方法：`shell/.run/bench.sh` 在真实会话里用 `niri msg action spawn-sh` 启动进程，20ms 轮询 `niri msg layers` 直到 namespace 出现记为“可见”；RSS 取进程树（`ps` 合计，含 WebKit 子进程，共享页有重复计）；空闲 CPU 取 `/proc/<pid>/stat` 的 utime+stime 在 5 秒内的增量（100 ticks = 1 核 1 秒）。

| 指标 | 冻结的 Tauri Shell | 原生 yimi-shell（Phase 0） |
|---|---|---|
| 启动到 surface 可见 | panel 2020ms / dock 1970ms | 396ms（进程内：panel mapped 358ms、dock mapped 396ms；20ms 轮询口径 654ms 冷启动） |
| 常驻 RSS | panel 986MB + dock 502MB（进程树） | 155.5MB 单进程（Pss ≈125MB，其中 37MB 是 llvmpipe 的 libLLVM） |
| 空闲 CPU | 20 + 14 ticks / 5s ≈ 6.8% | 0–1 ticks / 5s（≤0.2%） |
| 点击反馈 | 依赖 WebView 事件 | 高亮在点击回调里同步切换，niri 动作异步执行 |

注意：Tauri 的进程树包含 WebKitWebProcess/NetworkProcess，且 `ps` 的 RSS 会重复计共享库，因此绝对值只用于同一台机器上的相对比较；GTK 的 155.5MB 在真机上应低于 VM（llvmpipe 不加载）。

## 7. 测试矩阵

- [ ] Panel/Dock 在 Yimi/niri 会话启动。
- [ ] 系统菜单、控制中心打开/关闭/位置。
- [ ] Dock 右键菜单在 Dock 上方；不压住 Dock。
- [ ] 托盘：Clash Verge、CC-Switch、fcitx5。
- [ ] 音量静音切换、输入法切换、网络图标、电池缺失隐藏。
- [ ] mako 通知计数。
- [ ] 固定/取消固定；重启 Dock 后仍保留。
- [ ] Launchpad 分页/文件夹/拖拽。
- [ ] Search 应用/文件/窗口/计算器。
- [ ] 注销、重启、重新登录。
- [ ] Plasma 回退会话仍可登录。
- [ ] `GSK_RENDERER=cairo` 下可启动。
- [ ] 多显示器/HiDPI 后续补测。

## 8. 复用映射

| 现有代码 | 用途 |
|---|---|
| `apps/panel/src-tauri/src/indicators.rs` | 音量/网络/电池/输入法/通知解析与命令 |
| `apps/panel/src-tauri/src/tray.rs` | StatusNotifier watcher/host、图标解析 |
| `apps/dock/src-tauri/src/lib.rs` | `dock_pinned`/`set_dock_pinned`/`launch_pinned_app`/`open_trash`/`resize_dock`/`app_icons` |
| `crates/desktop-index` | 应用扫描、`resolve_icon`、`launch`、`.mapp`/`.iapp` |
| `apps/launchpad/src-tauri/src/layout.rs` | `layout.toml` 分页/文件夹 |
| `apps/launchpad/src-tauri/src/single_instance.rs` | 单实例锁思路 |
| `session/niri.kdl` | 启动项替换 |
| `apps/*/src/*.css` | 颜色/间距/层级参考，不直接复用 React 组件 |

不要复制 Tauri command 包装、WebView 初始化、React 状态机；只提取纯逻辑。

## 9. C++/Qt6 备选（Gate 0 后再评估）

只有在以下情况才启动 Qt6 原型：

- GTK4 在真实会话中无法满足交互/视觉底线；
- 或 `gtk4-layer-shell` 出现无法绕过的协议/稳定性问题；
- 或明确决定整个桌面转向 Qt/QML。

Qt6 方案：

- Qt6 Quick + `layer-shell-qt`；
- 视觉/动画上限更高，KDE 自身使用 Qt；
- 代价：Qt6 开发包未装、C++/QML 双语言、Rust 后端需 FFI/重写、LGPL/GPL 义务；
- 不要同时维护 GTK4 和 Qt 两套 Shell。

**Gate 0 前不安装 Qt6 开发包，不写 C++。**

## 10. 风险

| 风险 | 缓解 |
|---|---|
| GTK4 layer-shell 弹层仍有限制 | 独立 overlay surface；不在 Dock 内弹 popup |
| IME/键盘焦点 | 先做最小 Entry/焦点测试；fcitx5 真实输入验收 |
| 动画/视觉不如 QML | 先保证功能；Gate 0 评估 Qt 备选 |
| niri IPC 子进程延迟 | 先复用轮询；后续事件流/CompositorClient |
| 重写范围失控 | 严格按 Phase 0–5；不先做锁屏/多显示器 |
| 旧 Tauri Shell 回归 | 保留旧二进制和 session 回退；通过验收再删 |
| 许可证 | GTK LGPL 已接受；Qt 需单独确认 LGPL/GPL |

## 11. 新对话启动说明

新对话第一件事：

1. 读 [CLAUDE.md](../CLAUDE.md) 和本文件；
2. `git status`，确认在 `feat/native-shell` 或当前分支；
3. **Phase 0 / Phase 1 / Phase 2 / Phase 3 已完成**（`shell/` workspace、`shell-core`、完整 Panel + 系统菜单/控制中心 overlay、三段式 Dock）；进入 Phase 4 前先由用户确认；
4. 不要先移植 Launchpad、不要先做多显示器、不要先写 Qt；
5. 每完成一个 Phase，更新本文件 checkbox 和 `CLAUDE.md` 当前状态；
6. 真实右键、真实托盘、真实 IME 必须人工验收，不能只看单元测试。

## 12. 当前待办（不属于原生 Shell）

- [ ] 用户实际右键验证 Tauri Dock 菜单位置。
- [ ] 有 sudo 时安装当前 target 的 `yimi-panel`/`yimi-dock`。
- [ ] Tauri Shell 只接受关键 bug 修复，不再加新功能。
- [ ] Search/Launchpad 的“添加到 Dock”、拖拽排序、键盘移动：等原生 Shell 决定后再做，避免重复实现。
