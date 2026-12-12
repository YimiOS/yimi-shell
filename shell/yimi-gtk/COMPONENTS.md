# GTK 组件速查

其他会话开发原生界面时先读此文件。仅按应用实际需求补组件。
维护位置：yimi-shell/shell/yimi-gtk；入口 `src/lib.rs`；样式 `src/components.css`。
业务应用可从 yimi-appkit 的 `components` 转出使用；库本身只依赖 GTK4。

## 初始化与预览

GTK 初始化后，为 display 安装一次 `ThemeProvider::new(&display, Theme::Light)`，
保留 provider，在外观变化时调用 `set_theme(Theme::Dark)`。appkit 已负责此接线。
窗口添加 `yimi-window` 类。颜色修改 light.css / dark.css，勿在应用复制主色。

```bash
cargo run --manifest-path shell/Cargo.toml -p yimi-gtk --bin yimi-gtk-gallery
```

预览默认 Cairo，绕过本机 GTK GPU 中文笔画裁切；基础库不修改渲染器。

## 已有组件

| API | 用途 / 约定 |
| --- | --- |
| `button(text, ButtonVariant::{Primary,Secondary,Danger})` | 文本按钮，返回 GtkButton；业务连接 clicked |
| `icon_button(icon, name, tooltip)` | 图标按钮，可访问名称与 tooltip 分开设置 |
| `menu_button(&menu_model, name)` | GMenu 操作菜单；动作由应用注册 |
| `page()` / `card()` | 纵向容器，统一间距、留白和表面 |
| `entry(placeholder)` | 单行输入，返回 GtkEntry |
| `label(text, class)` | 左对齐、换行、不解析 markup |
| `SearchToolbar::new(placeholder)` | 内容查找条，见下文 |
| `CardTabs::new()` | **新增：TDesign 卡片标签页**，见下文 |

文字类：`yimi-title`、`yimi-subtitle`、`yimi-muted`、`yimi-value`；
语义色类：`yimi-success`、`yimi-warning`、`yimi-danger`。

## CardTabs：交给终端接入者

参考用户提供的 TDesign 卡片标签截图，以及本地 tdesign-react 1.19.0 的
`es/tabs/TabNavItem.js`（card、removable、active、remove 回调）。
GTK 实现是独立编写的 GtkNotebook 封装，未复制 React 源码。
选中项与内容使用同一表面色，标签保持直角卡片外观，不使用胶囊式高亮。

```rust,no_run
use yimi_gtk::{gtk, CardTabs};
use gtk::prelude::*;

let tabs = CardTabs::new();
let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
let tab = tabs.append("终端", &content, true);
tabs.select(&tab);
// 将 tabs.widget() 放入窗口内容区；例如 window.set_child(Some(tabs.widget()))。

// 需要保持 tab 句柄；索引会随着关闭/排序变化。
tab.title.set_text("新的标题");
let weak_notebook = tabs.widget().downgrade();
let weak_child = tab.child.downgrade();
tab.close.connect_clicked(move |_| {
    // 应用先检查运行中进程，必要时异步确认，再执行移除。
    if let (Some(notebook), Some(child)) = (weak_notebook.upgrade(), weak_child.upgrade()) {
        if let Some(index) = notebook.page_num(&child) {
            notebook.remove_page(Some(index));
        }
    }
});
// tabs.add_button().connect_clicked(...)：由应用创建新的 VTE 和标签。
// tabs.widget().connect_switch_page(...)：同步当前终端、标题和查找目标。
// tabs.remove(&tab)：移除指定页；已移除的句柄返回 false。
```

- `append(title, child, closable) -> CardTab`：child 必须没有父容器；不抢已有选择。
- `CardTab` 提供 `child`、`title`、`close`；隐藏 close 可禁止该页关闭。
- 新增、关闭均为请求：**组件不会自动生成内容、移除标签或终止进程**。
- GtkNotebook 原生负责选页、拖动重排、标签溢出箭头、键盘导航及可访问页语义。
- 可直接使用 `widget().current_page/nth_page/connect_switch_page/connect_page_removed`。
- 默认显示新增按钮；`add_button().set_visible(false)` 可隐藏。
- 没有跨窗口拖离、固定标签或终端进程模型；不要假定兼容 AdwTabPage。
- 本批只实现组件、预览、文档和测试。**终端仍需其他会话将 AdwTabView 接到此组件。**

## 确认对话框

GTK 原生应用不能直接承载 TDesign React Dialog；appkit 用 AdwAlertDialog 提供
模态、键盘和响应语义，外观由 `yimi_gtk::style_confirmation_dialog(&dialog)`
应用共享 token。普通确认/破坏性确认的标题左对齐，正文次级色，底部按钮明确区分。
默认响应和关闭响应都设为 cancel；确认操作标记为 destructive。
appkit 的 `ui::destructive_confirmation` 已封装此设置。

如果原生 GTK 应用自行构造 AdwAlertDialog（如多选项文件冲突提示），
加完响应后、present 前调用 `yimi_gtk::style_confirmation_dialog(&dialog)`。
需要文字输入、冲突策略或其他自定义内容时保留应用自己的 body/extra child 和响应 ID。
不做 GtkWindow 假弹窗，不复制 TDesign React 的 DOM/CSS；只统一原生对话框呈现。
展示应用启用 `--features adwaita-preview` 可点“关闭确认弹窗”查看明暗主题。

## SearchToolbar

公开控件：`bar`、`entry`、`previous`、`next`、`close`。
显示：`bar.set_search_mode(true)`，然后 `entry.grab_focus()`。
应用监听 `entry.connect_search_changed/next_match/previous_match`。
组件把上一处/下一处按钮转成 SearchEntry 对应信号；Esc/关闭按钮收起查找条。
`set_feedback(Some("正则表达式无效"), true)` 显示错误；`None, false` 清空。
正则、匹配计数、切换页后的搜索、关闭后恢复业务焦点均由应用负责。
不要为终端设置普通键盘输入自动开启查找，以免抢走 shell 输入。

## appkit 已有适配（不在纯 GTK 库中）

- `ui::tab_bar(&AdwTabView)`：旧 Adw 标签方案，当前终端仍使用它；与 CardTabs 是两套接口。
- `ui::destructive_confirmation(heading, body, label)`：原生 Adw 确认框，已套用
  Yimi/TDesign 风格；response 为 `cancel` / `confirm`，默认和关闭响应均为 cancel；应用监听响应。
  样式助手同时标记 AdwDialog 内容根节点：AdwDialog 展示时会把 contents 移入浮动 surface，
  只给 dialog 本身加 CSS class 无法可靠继承内容样式。
- 关于、文件选择、错误横幅继续复用 appkit `ui`。

## 验证及维护约定

```bash
cargo check --manifest-path shell/Cargo.toml -p yimi-gtk
GSK_RENDERER=cairo cargo test --manifest-path shell/Cargo.toml -p yimi-gtk \
  card_tab_requests_and_stable_handles -- --ignored --test-threads=1
```

测试需要桌面显示，验证关闭/新增请求、排序后稳定句柄和重命名。
修改组件后检查明暗主题、中文长标题、焦点和溢出；API 变化同步更新此文件和预览。
不把 PTY、进程退出确认策略、ANSI 配色或业务配置放入组件库。
