# 终端系统标题栏与 GTK 装饰协商

终端由 apps 仓库改为普通 GtkApplicationWindow，不设置自绘 HeaderBar。应用内保留 TDesign 风格标签工具栏；窗口标题与最小化、最大化、关闭由合成器绘制。

本机 GTK4 4.18 使用 `org_kde_kwin_server_decoration_manager` 而非 xdg-decoration 协商 SSD，因此增加 Smithay 已有的 legacy decoration 全局与回调，不依赖 KDE 桌面库。每个 surface 保存请求模式；仅显式请求 Server 才提供系统标题栏，Client/None 不绘制，release 清理。若窗口同时存在 xdg-decoration，以其协商结果为准。所有渲染、窗口布局与输入命中仍复用 decoration.rs。

验证：50 项合成器测试通过，1 项 GLES 默认忽略；clippy、fmt 与 release 构建通过。新增真实 Wayland 协议测试覆盖 Server → Client → Server → release，同时确认已有 xdg CSD 窗口不被覆盖。独立 fcitx5 + 原生 Wayland 终端中，诊断接口确认 server_titlebar=true，真实截图检查无重复标题栏，右键及菜单关闭后的键盘输入通过。截图在 apps 仓库 `tools/.shots/terminal-tdesign-system-titlebar.png`。

预构建安装入口：`sudo bash /tmp/yimi-install-terminal-ssd.sh`。脚本仅更新合成器与终端二进制，保留备份、失败回滚，不重启桌面；保存工作后重新登录生效。实际 DRM 会话与 niri 回退仍需安装后验收。
