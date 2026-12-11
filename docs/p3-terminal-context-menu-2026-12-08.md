# 终端右键菜单与输入法抓取兼容

## 根因

普通 shell 中无右键菜单并非 VTE 没有菜单功能。实际桌面启用 fcitx5 后，输入法持续持有 `InputMethodKeyboardGrab`。`xdg.rs` 将这个 grab 当作另一个模态菜单，与新 popup 的 serial 比较失败，调用 `ungrab(All)`，GTK 随即收到 `popup_done` 并销毁刚创建的菜单。

无输入法的嵌套会话不能复现。实际 DRM 会话的临时终端协议日志确认 popup 创建后立即收到 `popup_done`；带独立 HOME、XDG 路径、运行目录与 D-Bus 的嵌套 fcitx5 会话也复现了同样故障，未修改宿主输入法配置。

## 修复

- 只对 `InputMethodKeyboardGrab` 保留既有键盘路由及客户端焦点，由客户端工具包将键盘事件分发给菜单；不覆盖仍存活的输入法协议 grab。
- 继续安装 `PopupPointerGrab`，保留菜单点击、外部点击关闭与子菜单处理。
- 其他模态键盘抓取继续采用原有 serial 校验；鼠标 grab 校验不变。
- apps 仓库的终端改为 VTE 原生菜单模型与 setup 信号，按选区/链接更新动作状态，并修正 URL 正则的 multiline 编译标志。

## 验证

- 两项 Wayland 协议回归：无输入法时安装普通菜单键盘 grab；有输入法时菜单不被立即关闭、鼠标 grab 建立且输入法 grab 类型保留。
- 合成器 49 项测试通过，1 项 GLES 测试默认忽略；clippy、release 构建通过。vendored Smithay 的既有警告保留。
- 独立 fcitx5 会话下，经过 XTest → 嵌套 Winit → 原生 Wayland 客户端的真实右键事件验证菜单显示与重复打开，AT-SPI 激活全选和复制；随后通过相同物理键盘路径输入 shell 命令，确认菜单关闭后输入法键盘路由仍工作。
- XWayland 下验证实际复制文本与粘贴到 shell 的结果；原生 Wayland 的键盘菜单入口也已验证。
- 尚需安装后在实际 DRM 会话用物理鼠标验收；没有重启或替换正在运行的桌面进程。

## 安装

已准备 `/tmp/yimi-install-terminal-menu.sh`，只更新预构建的合成器与终端二进制，保留旧版本并在失败时回滚，不安装其他 Shell 组件。用户执行：

```sh
sudo bash /tmp/yimi-install-terminal-menu.sh
```

保存工作后注销并重新登录 Yimi Compositor，新合成器才会生效。终端应用包仍为 `/Applications/Terminal.mapp`。
