# 本批验收反馈：启动、光标热点、多开与输入法焦点

2026-12-08，用户报告五项细节，本轮逐项定位并修订，未替换当前运行的合成器/Shell。

## 1. QQ Music 仍打不开

实际会话日志明确为 `Gtk-WARNING: cannot open display: :1`。此前只修复了 `GTK_IM_MODULE`；Auto 策略即使选择 XWayland，仍继承原生会话的 `GDK_BACKEND=wayland`。QQ Music 旧 Electron 的 GTK 初始化不能使用这个后端。

现在解析为 X11 的子进程统一设置 `GDK_BACKEND=x11` / `YIMI_GDK_BACKEND=x11`，并沿用之前的 `GTK_IM_MODULE=xim` 适配，覆盖直接运行及 bwrap 两条路径；父会话和原生 Wayland 应用不受影响。先修改 yimi-apps 权威 desktop-index 再同步本仓库快照，增加环境解析回归。

此前隔离脚本提前给应用设置 X11 后端，漏测了父会话继承；脚本已修正，`--catalog-launch` 模式强制保留 Wayland 父环境，让产品启动器自行调整。记录 `compositor/.run/compat-qg6qr_df/` 三款应用均映射、延后仍存在。

还在当前实际会话使用新目录 launcher 打开用户已安装 QQ Music（窗口 20），截图 `compositor/.run/acceptance-details/qqmusic-actual-desktop.png` 人工确认音乐馆、列表和封面正常渲染。没有点击登录、播放或更改设置，保留该窗口供用户试用；账号刷新/网络 Promise 警告仍独立存在。

## 2. GTK 红绿灯视觉位置与实际点击错开

用户在诊断终端调整边框后复现。真实 Wayland 跟踪显示 GTK 使用同一个 cursor surface，切换指针时以 `wl_surface.offset(12,11)` / `(-12,-11)` 更新图像相对热点的位置。合成器忽略了该提交增量，箭头尖端可与真实鼠标位置错开约 12px，表现为指向绿色、红色却悬停，指向红色时实际已越出按钮。

`CompositorHandler::commit` 现在识别 cursor surface 的 `CursorImageSurfaceData`，消费每次 buffer_delta，令 hotspot -= delta。每个提交只应用一次，不改窗口按钮命中区域、GTK CSS 或实际输入坐标。新增真实客户端 set_cursor / attach offset 测试，确认 (16,15) 变为 (4,4)，无新 delta 的后续提交不重复偏移。

## 3. 缩放光标与箭头交替

进入服务端边框时，合成器先设缩放光标，再向 Smithay 发送指针离开；离开通知重设默认光标，后续客户端异步更新也可覆盖缩放形状。

现在在指针 motion 通知之后恢复边框光标，并在 resize 期间由合成器保持当前边缘/角落对应形状。真实协议测试覆盖客户端区域进入边框、指针离开默认重置、延迟客户端更新，确认 EwResize 保持。GTK 光标热点偏移修复同时覆盖客户端光标的图像位置。

## 4. Dock 无法新开同应用窗口

已为运行中的内置项、固定项和其他应用的右键菜单增加“新建窗口”，直接执行该应用启动入口而非总是聚焦已有窗口。终端使用既有 non-unique 入口创建新窗口；单实例应用仍由自身决定激活或新增行为，不保证不支持多窗口的程序能被强制多开。正常左键仍是聚焦/恢复，保留上一轮最近窗口记忆。

## 5. 终端 Super+Alt+方向键全部无效

此前方向焦点对任何 keyboard.is_grabbed 都直接返回，误将 fcitx 的 InputMethodKeyboardGrab 作为模态 popup。终端 text-input 激活输入法后自然一直命中该保护。

现在允许输入法抓取下的全局方向导航；独占 layer、popup/其他键盘抓取及拖动期间的输入归属保护保留。新增实际 keyboard_key 入口测试，先按 Meta/Alt，再安装 InputMethodKeyboardGrab，验证方向键能切换目标且不会送入输入法抓取。导航仍按窗口中心的几何方向选择，无该方向目标时不绕回。

## 验证与交付

- 合成器 workspace：47 项常规测试通过，另 1 项 EGL 拖放渲染测试默认忽略（上一轮已显式通过）。
- desktop-index 21 项测试通过；合成器、Shell workspace 和目录 crate clippy 通过；两个 workspace release 构建通过。
- 最终隔离桌面回归：`compositor/.run/p0-503zf1pr/`，零失败，注销清理 840ms。
- 关键坐标和输入所有权逻辑已补充注释，宿主 fcitx profile 哈希未改变。
- 当前会话 QQ Music 已实际启动；其他代码需安装新版后重新登录，重点复测“先缩放边框、再悬停/点击三圆点”、开启中文输入后的终端方向导航、Dock 右键新建窗口。
