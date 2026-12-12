# yimi-gtk

组件接口和交接说明：[COMPONENTS.md](COMPONENTS.md)。其他会话先查看这份速查文档。

Yimi 原生 GTK4 基础组件库，维护入口在 yimi-shell/shell/yimi-gtk。
由当前 Codex 维护任务负责组件演进；后续原生 UI 变更应先复用或补齐这里的组件。
这是基于 TDesign 设计语言的 GTK 适配，不是腾讯官方 GTK 实现。

## 独立组件展示应用

无需安装，直接在 yimi-shell 仓库根目录运行：

```bash
cargo run --manifest-path shell/Cargo.toml -p yimi-gtk --bin yimi-gtk-gallery
```

展示已实现的文字层级、语义颜色、三种按钮及禁用状态、输入框、页面与卡片。
右上角可即时切换明暗主题；按钮可点击，输入框可输入，用 Tab 检查键盘焦点。
开发时可设置 `YIMI_GTK_GALLERY_CAPTURE_DIR=/tmp/yimi-gtk-preview`，自动导出窗口的 light.png / dark.png 供视觉检查。

该应用只依赖基础组件库，不依赖 appkit 或业务应用，不生成桌面安装项。

## 使用

依赖 GTK4 0.11 / GTK 4.18，Rust 1.92。不依赖 libadwaita、Shell 业务或 layer-shell。
Shell workspace 使用 `path = "../yimi-gtk"`；yimi-apps 的 appkit 通过相邻仓库路径依赖，
构建时需将 yimi-shell 和 yimi-apps 放在同一父目录。业务应用通过
`yimi_appkit::components` 使用，不再复制组件 CSS。

在 GTK startup 后为 display 创建一次 `ThemeProvider`，窗口添加 `yimi-window`。
保留 provider，外观变化时调用 `set_theme`。appkit 已连接 Adw StyleManager 的有效
深浅色变化；库本身不写配置、不强制 GTK 全局外观。CSS 只作用于显式 yimi 类。

提供 `button`（Primary / Secondary / Danger）、`page`、`card`、`entry`、`label`。
返回原生 GTK 控件，继续使用原生信号、快捷键、可访问性和布局 API。
按钮包含 hover / active / focus / disabled；输入包含 focus / disabled。
破坏性动作仍须由应用决定是否确认，不能只凭红色按钮推断。

## 设计来源

颜色采用 TDesign 语义角色，并转成 GTK `@define-color`，不直接使用 Web CSS 变量。
来源（2026-12-11 核对）：
- https://github.com/Tencent/tdesign-common/blob/develop/style/web/theme/_light.less
- https://github.com/Tencent/tdesign-common/blob/develop/style/web/theme/_dark.less
- https://github.com/Tencent/tdesign-common/blob/develop/style/web/theme/_size.less

当前仅手工映射需要的颜色角色，并用 GTK 原生布局实现组件；不包含上游组件代码。
24/16/12/8/4 的布局间距与 3/6px 控件圆角作为首版约定。
调整颜色先改 light.css / dark.css，公共状态样式改 components.css。
不要在应用中重写主色、正文色、按钮状态；业务布局与特殊表面可以有独立 CSS。

## 验证与维护

- `cargo check --manifest-path shell/Cargo.toml -p yimi-gtk -p yimi-installer`
- 在 yimi-apps 下 `cargo check --manifest-path apps/native/Cargo.toml --workspace`
- `cargo run --manifest-path apps/native/Cargo.toml -p yimi-appkit --bin yimi-appkit-demo`
  查看公共 page/card/primary button 与原有对话框集成。
- 改组件时检查明暗主题、键盘焦点、禁用、长中文、缩放与可访问名称。
- 不把文件管理、安装、认证、终端配色等业务状态下沉到库里。

## 默认字体

英文和数字使用 Noto Sans，中文回退到 Noto Sans CJK SC。基础标题使用 Bold，
避免泛用字体的字重匹配意外落到 CJK Serif。系统默认依赖已安装的
`fonts-noto-core` / `fonts-noto-cjk`，不从网络加载字体。

在 yimi-shell 根目录运行 `python3 scripts/install-font-defaults.py` 可应用当前用户的
Fontconfig、GTK3/4 和 GSettings 默认值，不修改等宽/serif 默认。
脚本把被修改文件原内容保存到同目录的 `.before-yimi-fonts` 文件，
原 GSettings 字体值保存于 `~/.config/yimi/font-settings.before-yimi-fonts.txt`。
字体规则位于 `assets/99-yimi-noto.conf`。已打开的应用需重启后使用新默认值。
Tauri 共享字体样式由 yimi-apps 的 `packages/theme/src/fonts.css` 维护。

## 本机 GTK 4.18 中文笔画裁切兼容

2026-12-11 对照：相同 Noto Sans CJK SC 字体及布局，在本机默认 GPU / OpenGL
渲染中“色”的底部横笔被裁切，“组、态、与”也出现笔画不完整；Cairo 输出完整。
改变行高、字体优先级、hinting 和关闭 CFF stem darkening 均未消除 GPU 路径的问题。
这是本机 GTK 渲染路径的复现结果，尚未定位上游内部原因。

展示应用在 GTK 初始化前默认选用 `GSK_RENDERER=cairo`，仅影响展示应用，
保留用户显式的 GSK_RENDERER 覆盖；不改全局设置、不在基础库中强制软件渲染。
该兼容方式会使用软件绘制；其他原生应用若复现，可临时以 `GSK_RENDERER=cairo`
启动。后续升级 GTK/驱动后须重新对照验证，再决定是否移除此兼容。

## 终端按需组件（2026-12-12）

首批只覆盖终端现有界面：

| 功能 | 维护入口 |
| --- | --- |
| 新建标签等图标操作（可访问名称、tooltip、焦点） | `icon_button` |
| 动作菜单及快捷键展示 | `menu_button` + 原生 GMenu；VTE 右键菜单复用同样的 popover 样式 |
| 内容查找、上一处、下一处、关闭、反馈 | `SearchToolbar`；SearchEntry 保留 Enter / Shift+Enter / Esc 行为 |
| 标签选中、关闭、拖动及溢出 | appkit `ui::tab_bar` + 原生 AdwTabView |
| 结束运行中标签的确认 | appkit `ui::destructive_confirmation`，默认取消 |
| 关于终端 | 复用 appkit `ui::show_about` |

查找组件不执行正则、不接触 VTE；终端应用负责搜索、空结果、无效正则提示和焦点恢复。
终端 ANSI 色板、等宽字体、PTY、链接处理继续由终端维护。未新增设置页、表格、
树形列表或其他终端目前没有使用的组件。终端原来的 terminal.css 已由公共样式替代。

组件展示应用已加入工具按钮、菜单与查找条。完整标签/菜单/VTE 集成验证：

```bash
GSK_RENDERER=cairo GSETTINGS_BACKEND=memory ADW_DISABLE_PORTAL=1 \
  cargo test --manifest-path ../yimi-apps/apps/native/Cargo.toml \
  -p yimi-terminal terminal_component_flow -- --ignored --test-threads=1
```

此检查需要桌面显示，使用退出即结束的 printf 子进程，不启动交互 shell。
可设置 `YIMI_TERMINAL_CAPTURE_DIR` 导出终端与菜单的明暗主题图片。
运行实际终端时，中文渲染兼容仍按应用启动参数选择；本批不强制改变终端渲染器。
