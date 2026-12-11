# 设置入口与 Dock 图标（2026-12-08）

用户反馈设置未在 Dock 显示，现场确认实际复用了常驻设置按钮，但图标仍是主题提供的旧滑杆图标。旧版设置进程的 /proc/exe 已标记 deleted；磁盘上的 /usr/local/bin/yimi-settings 已是指向 /Applications/Settings.mapp/bin/yimi-settings 的链接，且应用包二进制与 yimi-apps 最新 release SHA256 相同，无需再覆盖安装设置。

已打开新版侧栏设置，窗口 app_id 仍为 yimi-settings，能正确归入常驻设置按钮。旧版进程已退出；保留系统安装脚本创建的管理员备份，不将备份作为启动入口。

Dock 修复：

- 设置图标优先按 mapp:org.yimi.Settings 查应用包，读取 Resources/icon.png，替代旧的 desktop:yimi-settings.desktop 优先键。
- 监听 GAppInfoMonitor 的桌面入口变更，重新扫描目录并主动使渲染签名失效；同路径更换图标也会重新加载纹理，避免一直沿用 Shell 启动时缓存。
- 新增回归测试，目录同时存在旧 desktop 图标和新版 mapp 图标时必须选择应用包，且 yimi-settings 窗口仍合并到常驻按钮。

GAppInfoMonitor 主要通知桌面入口更新，单独改写 mapp 内部文件不保证发出通知；本次系统安装会同时更新 .desktop。运行中的 Shell 需更新后才能获得此次修复。
