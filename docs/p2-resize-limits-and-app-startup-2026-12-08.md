# P2 / P3：窗口尺寸约束与 X11 应用启动崩溃

2026-12-08，按用户要求继续开发、积累一批后统一安装验收。本轮未替换正在运行的 Shell 或合成器。

## 窗口尺寸约束

- 交互式缩放从已提交的 xdg-shell `SurfaceCachedState` 读取 min/max，而不是固定只用 64×64 下限。
- 每个轴独立处理：未声明最小值时保留 64px fallback（明确更小的最大值会相应降低 fallback）；最大值为 0 表示不限制；明确的较小最小尺寸也保留；矛盾的 max 不得突破 min。
- 同时声明相同 min/max 的固定尺寸窗口，外沿缩放不会改变大小或拖动位置。
- 左侧/顶部到达尺寸限制时保持对侧边缘不动；先将拖动计算中的负尺寸归一化，再构造 Smithay Size，避免越过对边时触发 debug 断言。
- 本轮范围是交互式 resize。最大化、全屏和分屏仍是各自的窗口管理策略，不把本次检查当成所有客户端尺寸策略均已验收。
- 新增最小/最大值、单轴约束、固定尺寸、锚定边界和真实 Wayland 客户端提交限值的测试。

## 应用兼容性：复现与根因

Tauri / Electron / AppImage 启动兼容性已在开发路线 P3，本轮针对用户报告的 CC Switch、GitHub Desktop、QQ Music 推进修复。

实际会话可启动 xwayland-satellite；不是简单缺少 XWayland。CC Switch AppRun 明确通过 hook 选择 X11，Electron bundle 由现有目录规则选择 X11。会话为原生 Wayland 应用设置了 `GTK_IM_MODULE=wayland`，但 X11 子进程也继承了它，导致 GTK Wayland IM context 在 X11 GdkDisplay 上调用 `gdk_wayland_display_get_wl_display`，CC Switch 和 GitHub Desktop 在映射窗口前崩溃（SIGSEGV）。

隔离基线：`compositor/.run/compat-qk5l7ghv/`，CC Switch 和 GitHub Desktop 退出 -11，QQ Music 能映射。

仅更改 X11 子进程的 `GTK_IM_MODULE=xim` 后三者均映射：`compositor/.run/compat-i8c9amkv/`。曾同时试验 WebKit dmabuf 禁用开关，随后删去该开关单独重测，确认它不是本次启动崩溃修复的必要条件，未加入产品代码。

## 启动器修复

- 共享 `desktop-index` 增加 X11 输入模块适配：只将继承的 `wayland` 改成 `xim`，保留明确的 fcitx、ibus、空值及未设置状态。
- XIM 使用已有 `XMODIFIERS` 和 fcitx X11 frontend，不改父会话环境、输入法 profile 或原生 Wayland 应用配置。
- 直接运行 bundle 与用户显式启用的 bubblewrap 路径都应用同一规则。Electron 既有启动参数保持不变，不增加全局兼容开关。
- 先修改权威仓库 `yimi-apps/crates/desktop-index`，再同步本仓库 `crates/desktop-index` 快照；两个仓库的 lib.rs/sandbox.rs 一致。权威仓库改动尚未提交。
- 增加 `examples/launch.rs` 用于从命令行调用 Dock/Search 共用的目录启动 API；它不是另一套启动策略。

## 可重复验证

```bash
cargo build --release --offline --manifest-path crates/desktop-index/Cargo.toml --example launch
python3 scripts/check-app-compat.py --catalog-launch
```

脚本使用私有会话总线、嵌套合成器、独立 XWayland、每应用独立 HOME/XDG 配置；只读取已安装 bundle 程序，不读取真实账号、仓库列表、设置或聊天数据。不占用真实 seat，不发送登录或其他外部消息，结束后只清理自己创建的进程组。

实际目录 API 回归：`compositor/.run/compat-4tveazb8/`，三者都成功映射；延后截图人工确认 CC Switch 完整欢迎对话框、GitHub Desktop 完整欢迎页、QQ Music 主界面（在线内容仍在加载）。这验证启动及首屏渲染，不等同于账户登录、音乐播放或所有输入法交互均通过。用户原配置下的最终统一验收留待安装。

QQ Music 在隔离基线也可以启动，本轮没有为其找到独立的必现崩溃根因；保留实际会话复测项。用户级 `github-desktop.desktop` 还指向历史 cage wrapper，本轮未修改该外部脚本；本轮验证的是 Dock/Search 的 iapp 目录启动路径。

## 构建检查

- 合成器 workspace 37 项测试、Shell workspace 45 项测试、desktop-index 20 项测试通过。
- 合成器和 desktop-index clippy、两个 workspace release 构建通过；vendored Smithay 仍有已有依赖警告。
- 新测试脚本 Python 语法检查、格式检查、diff 检查和本地安装产物检查通过。
- 系统应用本身仍有 bundled GLib/GIO 模块版本冲突日志；本轮没有宣称这些独立警告已经修复。

完整桌面回归记录为 `compositor/.run/p0-w_y7zrz0/`，零失败，注销清理 788ms。真实用户配置下的三款应用、中文输入、账号/播放和固定对话框现场行为待统一安装后检查。

最终构建的目录启动复验为 `compositor/.run/compat-diejq_mj/`：三款应用均映射，延后 2 秒仍保持窗口存在，零失败；结果包含 `stable_after_2s=true`。仅在测试临时 HOME 内写入沙箱策略与应用初始数据，宿主输入法 profile 哈希保持不变。Shell workspace clippy 同样通过。
