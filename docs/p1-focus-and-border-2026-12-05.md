# P1：浮层焦点与窗口边框修复

2026-12-05。在 P0 的真实嵌套基线上完成以下修复，尚未部署替换系统二进制。

## 独占浮层焦点

此前 Search / Launchpad 显示后，键盘仍送给下面的普通窗口，Esc 不关闭浮层。

合成器现在在 layer surface commit 时检查当前 buffer 与 keyboard-interactivity：

- 仅已附着 buffer 且存活的 Top / Overlay 独占表面自动获得键盘焦点。
- Overlay 优先于 Top，同一层中后映射的表面优先；OnDemand 保留点击聚焦语义。
- 普通窗口、清空焦点与其他 layer 的聚焦请求均遵守独占焦点。
- 浮层隐藏、取消键盘交互或销毁后，恢复剩余独占表面或当前工作区最近使用的普通窗口。
- 焦点变化向 Shell 发布窗口与焦点事件，并取消普通窗口的 activated 状态，避免残留焦点框。

## 蓝色焦点边框

旧实现把 `Space::element_location()` 与 `window.geometry().loc` 相加。Smithay 的 Space 已经把 geometry 原点定位到 element location，渲染时会减去 geometry 的 surface 偏移，因此旧实现重复加入偏移，边框出现在窗口内部并向右下错位。

现在用 Space 中的 geometry 原点及 geometry 尺寸计算外围 2px 边框，不再额外加入 surface 偏移；增加 CSD 正、负及零偏移的回归测试。

## 本轮验证

- 合成器 workspace 格式、clippy、21 项单元测试及 release 构建通过。vendored Smithay 的既有 7 条依赖警告仍在。
- `YIMI_SMOKE_SCREENSHOTS=1 python3 scripts/smoke-nested.py` 退出码 0，`result.json` 无失败。
- Search / Launchpad 自动获取键盘焦点、抵抗普通窗口 IPC 抢焦点、跨工作区保留独占、Esc 关闭后恢复终端输入、重复激活和销毁后恢复焦点，全部通过。
- 小型 GTK4 CSD 窗口截图确认蓝框四边贴合窗口；终端截图确认不再出现之前的右下偏移框。
- Shell 单实例、终端命令执行、工作区切换、IPC 关闭与合成器正常退出，均通过。
- 测试前后宿主 fcitx5 profile SHA-256 一致；测试结束后只剩原有 Shell 与一个宿主 fcitx5。

本轮日志和截图在 `compositor/.run/p0-5k3khrjq/`，不纳入版本控制。关键截图：`small-window-focused.png`、`terminal-focused.png`、`yimi-search-open.png` 和 `yimi-search-escape.png`。

## 剩余限制

- 真实 DRM/TTY、鼠标操作、菜单/控制中心的逐项交互、多个独占浮层叠放和 OnDemand 表面仍需专项验收。
- 终端在较窄嵌套输出中仍可能恢复超过可用区域的尺寸；这是 P0 已登记的独立问题，蓝框修复不会强制改变客户端尺寸。
- 嵌套 EGL 的 BAD_SURFACE 日志仍待定位。
- Google Noto 系统默认字体已加入路线中的视觉统一阶段，本轮未安装或替换系统字体。
