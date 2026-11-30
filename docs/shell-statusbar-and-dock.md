# Yimi 顶栏与 Dock 计划

> **状态：Tauri Shell 行为参考，已冻结。** 2026-11-13 起 Shell 优先改为独立 Rust + GTK4 原生实现，见 [native-shell-plan.md](native-shell-plan.md)。本文记录现有 Tauri 版的产品行为、已踩过的 layer-shell/WebView 边界和迁移语义；新原生 Shell 要复现行为，但不要照搬 Tauri/WebView 的实现方式。Tauri 版只接受关键 bug 修复。

这份文档记录 Yimi Shell 顶栏和 Dock 的产品行为、实现边界和推进顺序。顶栏和 Dock 都是独立 layer-shell 表面；不能用 36px/56px 的 WebView 直接承载下拉菜单，右键菜单也必须是独立 overlay。

## 1. 顶栏布局

目标布局（从左到右）：

1. **系统菜单**：左侧 Yimi 图标是菜单入口；品牌图标暂时使用 Semi Design `@douyinfe/semi-icons-lab` 的彩色 `IconToken` 占位，后续替换为 Yimi 自有 logo。点击后打开 macOS 风格的 Yimi 菜单，包含“关于本机 / 系统信息”“重启”“关机”。重启和关机先二次确认。
2. **工作区**：现有 niri 工作区胶囊，保留。
3. **焦点窗口标题**：现有标题，保留。
4. **日期时间**：居中，保留。
5. **系统托盘**：只显示向 `org.kde.StatusNotifierWatcher` 注册了 StatusNotifierItem 的应用/系统指示器，不显示所有打开窗口，也不显示 niri 状态文字；位于系统状态左侧。标准 Item 左键调用 `Activate`、右键调用 `ContextMenu`；libappindicator 的菜单接入见下文。
6. **系统状态**：输入法、音量、网络、电池、通知的常驻 indicator。只显示真实存在的设备/服务；没有电池或通知服务时隐藏对应项，不显示假图标。
7. **控制中心**：替代当前“电源”按钮，只显示纯色 `IconSlider` 图标，不显示“控制中心”文字；点击打开右侧注销/重启/关机/确认面板。

### 实现约束

- 顶栏表面高度只有 36px，**下拉/弹出内容必须使用独立 overlay 窗口**，不能在顶栏 WebView 内展开，否则会被 layer-shell surface 裁掉。
- 系统菜单和系统状态/控制中心都使用独立 `menu`/`control` WebView；两者都是**全屏透明 layer-shell overlay**，真正的菜单/卡片由 CSS 固定在顶栏下方左侧/右侧。不要依赖 layer-shell 的 anchor + margin 来定位卡片，也不要让 36px 顶栏直接承载内容。
- 菜单走真实 `niri msg --json` / `systemctl`，不做假列表。
- 系统状态来自真实数据源：输入法 `fcitx5-remote`、音量 `wpctl`、网络 `nmcli`、电池 `/sys/class/power_supply`、通知 `makoctl`；读取失败或设备不存在时隐藏该项。不要回退成随机数或假开关。
- 输入法点击切换 fcitx5 激活状态；音量点击切换静音。网络/电池只显示状态，通知显示当前 mako 通知数量。
- 系统托盘由 Panel 自己拥有 `org.kde.StatusNotifierWatcher` 并托管 StatusNotifierItem；不按 `niri` 窗口列表生成“后台应用”。没有托盘项时保持空，不放占位假图标。
- Watcher 同时接受标准 service 名和 libappindicator 的 object-path 形式：路径注册解析为 `(sender_unique_name, path)`，后续按该 path 查询 `Id`/`Title`/`IconName`/`IconPixmap`/`Menu`；不能假设所有 Item 都在 `/StatusNotifierItem`。
- 托盘图标优先用 Item 的 `IconPixmap`；`IconName` 是绝对路径时直接用 `Pixbuf::from_file_at_scale` 读取，不能只交给 GTK 图标主题（主题不会解析任意绝对文件名）；否则按 `IconName` 从 GTK 图标主题解析。深色/符号图标在深色顶栏上自动提亮，保留彩色图标。
- Clash Verge 使用 libappindicator，只暴露 `Menu`（dbusmenu），没有 `Activate`/`ContextMenu`。图标已实测显示；点击弹出它的原生 dbusmenu 仍待接入，不能宣称普通点击已经打开 Clash 菜单。
- 菜单打开时关闭控制中心，控制中心打开时关闭菜单，避免两个 overlay 同时悬浮。

## 2. Dock 应用管理

Dock 分为三段：左侧是固定应用（启动台、搜索、终端、网页、文件、设置），中间是已打开但未固定的应用，右侧是唯一的回收站入口。

当前已实现：

- 固定段按默认顺序排列，Shell 自身启动项保留；`firefox`/`firefox-esr` 都算“网页”固定项。
- 固定项和未固定运行项都优先使用应用真实图标：Dock 后端按 niri `app_id` 在 `desktop-index` 目录中匹配规范 ID 或 Icon 名，再通过 `resolve_icon` 生成 data URL；Search 也走同一个解析器。匹配不到时才回退到 Semi 图标或首字母。
- 中间段按 niri `app_id` 分组，排除固定应用和 Shell 自身窗口；每个应用一个图标，点击聚焦该应用的窗口；没有未固定运行应用时整段隐藏。
- 右侧只有一个回收站按钮，点击用 `nautilus trash://` 打开回收站。
- Dock 宽度按内容在 340–900 逻辑像素之间动态调整；Rust 侧用原子宽度请求 + GTK 主线程定时器应用，避免从非主线程直接操作 GTK 对象。
- 运行圆点仍按 `app_id` 匹配；聚焦应用的圆点为 success 色。
- **右键菜单**：右键固定项或中间未固定运行应用打开独立 Semi 菜单，不再立即增删。菜单提供“打开”；未固定运行项提供“固定到 Dock”；自定义固定项提供“从 Dock 移除”；有窗口时提供“关闭窗口”。点击遮罩或按 Esc 关闭。菜单使用 Dock WebView 内的 `clientX`/`clientY` 换算屏幕坐标（Dock 在底部居中，后端按屏幕尺寸和当前 Dock 宽度计算原点），并以 Dock 上沿为底边向上展开；`screenX`/`screenY` 和 GDK 指针只作后备。不能依赖原生 WebKit 右键菜单。
- **右键菜单实现**：菜单是独立的 `yimi-dock-menu` 全屏透明 layer-shell overlay，通过 `show_dock_menu` 定位/显示、`close_dock_menu` 关闭、`dock_menu_action` 执行动作；不能塞进 56px Dock 表面，也不使用原生 GTK 菜单。前端全局禁用 WebKit 原生 `contextmenu`，避免它在 layer-shell 上创建 xdg_popup 导致 Dock 崩溃；菜单内容用 Semi 卡片，坐标来自 `clientX`/`clientY` 换算的 Dock 原点，使用 `bottom` 锚定在 Dock 上方；`screenX`/`screenY` 和指针坐标仅作后备。菜单 WebView 首次显示可能错过 `dock-menu-open`，前端轮询 `dock_menu_payload` 兜底。内置六项（启动台/搜索/终端/网页/文件/设置）不可移除，启动台和搜索始终保留。
- 自定义固定项按 niri `app_id` 保存；应用关闭后仍留在左侧，点击未运行项由 `launch_pinned_app` 在 `desktop-index` 目录中按规范 ID 启动，运行中则聚焦。
- **持久化**：保存到 `~/.config/yimi/dock.json`，结构为 `{"pinned": ["<app_id>", ...]}`；最多 32 项，自动去重、裁剪空白/控制字符；写入临时文件后原子替换。文件损坏时 Dock 记录错误并回退到内置六项，不阻塞启动。

后续目标：

- **从 Search/Launchpad 添加**：在应用项上提供“添加到 Dock”；当前只能从运行中的应用右键固定。
- **拖拽排序**：按住应用图标拖动，实时显示插入位置；松手后持久化。固定段内排序，未固定运行项不参与持久化。
- **可访问性**：拖拽之外提供键盘/菜单移动方式；按钮有 `aria-label` 和明确的焦点样式。

### 推进顺序

1. 顶栏系统菜单 + 纯色 `IconSlider` 控制中心入口（已完成首版）。
2. 顶栏 StatusNotifier 系统托盘（已完成首版：mock + Clash Verge/libappindicator 路径注册实测）。
3. 顶栏系统状态 indicator：输入法/音量/网络/电池/通知（已完成首版，真实数据源）。
4. Dock 三段式布局（已完成首版：固定应用 / 未固定运行应用 / 回收站，动态宽度）。
5. Dock 布局持久化 + 添加/移除（已完成第一版：右键菜单固定/移除 + `dock.json`；从 Search/Launchpad 添加仍未做）。
6. Dock 拖拽排序与键盘/菜单移动（计划）。
7. libappindicator/dbusmenu 菜单、真实应用异常状态（后续）。

## 3. 验收

- 点击左侧 Yimi 菜单能看到系统信息、重启、关机；重启/关机有二次确认；系统信息打开或聚焦设置应用（默认“关于”页）。
- 点击右侧“控制中心”打开现有控制中心；两个 overlay 不会同时出现。
- 系统托盘在系统状态（输入法/音量/网络/电池/通知）左侧，只显示注册 StatusNotifierItem 的应用；普通窗口不会出现；标准 Item 点击调用 `Activate`。Clash Verge 的图标可见；它的 dbusmenu 菜单目前未接入，点击不会打开菜单。
- 没有托盘项时右侧只显示系统状态和控制中心图标，不显示 niri 状态文字；没有电池/通知服务时对应图标不出现。
- 音量/输入法 indicator 的点击动作改变真实系统状态；网络/电池/通知显示真实值。
- Dock 左侧固定项、中间未固定运行项、右侧单一回收站；回收站点击能打开文件管理器回收站视图。
- Dock 宽度随内容变化，至少 340px，不遮挡两侧窗口；运行/聚焦圆点正确。
- 右键未固定运行项会打开菜单，选择“固定到 Dock”后才固定；右键自定义固定项可“从 Dock 移除”；重启 Dock 后自定义固定项仍在，内置六项始终存在。
- 右键菜单显示在光标附近、不超出屏幕；点击菜单外或按 Esc 能关闭；菜单打开时 Dock 本身不被裁切。
- Dock 布局文件损坏时仍使用内置六项；`~/.config/yimi/dock.json` 中的 `pinned` 最多 32 项且去重。
- `pnpm -F @yimi/panel typecheck/lint/build`、`cargo fmt/clippy` 通过；真实 niri 会话截图验收。
