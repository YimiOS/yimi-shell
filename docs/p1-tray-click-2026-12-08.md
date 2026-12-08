# 系统托盘点击修复（2026-12-08）

用户反馈：左右键都弹菜单，后台应用无法重新打开主窗口。

原因：Panel 只要发现 SNI 的 Menu 属性，就把左键也路由到 dbusmenu，完全跳过 Activate。没有 Menu 的应用则直接忽略左键。

修复：

- 左键调用 Activate(x,y)，即使应用同时导出了 Menu。ItemIsMenu=true 的项目按协议直接打开菜单。
- Activate 返回错误且有有效 Menu 时回退到菜单；无法识别应用返回成功但内部不执行任何动作的情况，不猜测菜单项。
- 右键显示导出的 dbusmenu；没有菜单时调用 ContextMenu(x,y)。中键调用 SecondaryActivate(x,y)。
- 右键与中键手势消费各自的事件序列，避免误触发左键 clicked。
- D-Bus 调用在工作线程执行，菜单显示回到 GTK 主线程。Menu=/ 视作没有菜单。

回归验证：Shell 工作区测试、clippy；额外在隔离总线执行：

```sh
dbus-run-session -- cargo test --manifest-path shell/Cargo.toml -p yimi-shell-core tray_click_protocol -- --ignored --nocapture
```

协议测试注册真实模拟 SNI（自定义 /Probe 对象路径），确认带 Menu 时左键仍调用 Activate 且传递坐标、右键及 ItemIsMenu 不调用 Activate、激活报错可回退菜单、无菜单的右键发送 ContextMenu、中键发送 SecondaryActivate。此测试默认忽略，防止接管真实桌面 watcher。真实应用恢复效果仍需安装后验收。
