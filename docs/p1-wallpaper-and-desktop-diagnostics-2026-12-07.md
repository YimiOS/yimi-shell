# 简单壁纸与真实桌面诊断

2026-12-07，用户反馈安装并重新登录后标题栏按钮仍无效果，要求自行截图检查、清理旧安装备份并添加简单壁纸。

## 当前实际会话

- 已尝试 `grim`，实际合成器返回不支持 `wlr-screencopy-unstable-v1`，本轮无法取得正在运行的旧版本 DRM 桌面截图。不能将嵌套截图当成用户当前桌面，也不能据此宣称按钮已修复。
- 当前会话日志未出现新增服务端标题栏的点击记录。新接口增加逐窗口装饰模式、是否绘制服务端标题栏、geometry、位置、最大化/最小化状态、鼠标位置及抓取状态，便于下一轮区分协议协商与命中问题。
- 新增截图/诊断代码需要替换合成器并重新登录；旧版本无法动态添加这些接口。

## 壁纸

内置 SVG：`shell/yimi-shell/assets/wallpapers/yimi-dusk.svg`。深蓝绿色山形与淡色月亮，无文字。SVG 编译进 Shell，可用 `Cover` 适配画面；背景 layer-shell 表面覆盖整个输出，exclusive zone 为 -1，键盘模式为 None，鼠标输入区域为空。

正常 Shell 会自动创建背景。为避免重启当前桌面，已通过本地 release 的 `yimi-shell --wallpaper-only` 临时加载同一张壁纸；实际会话日志确认 `yimi-shell-wallpaper` 已映射。该辅助进程使用独立应用 id，不会激活 Shell 菜单或覆盖 Panel/Dock。

## 截图接口

安装新版并重新登录后执行：

```bash
python3 scripts/inspect-desktop.py
```

同用户 IPC 新增 `inspect_windows` 与 `screenshot`。截图沿用显示场景的窗口、layer、标题栏、输入法与鼠标元素，单次渲染至离屏 GPU 目标，适用于 DRM/Winit，不改变当前显示缓冲区。PNG 使用 0600 权限和 create-new 写入当前 `XDG_RUNTIME_DIR`，不接受任意输出路径。不进行后台连续截屏。此接口不等同于标准 screencopy 协议，`grim` 仍待以后接入。

## 安装备份

发现 `/var/backups/yimi-shell-*` 下 6 份安装器备份，均为 root 所有。当前 agent 有 `NoNewPrivs=1`，无权删除，因此尚未清理。

新增 `scripts/prune-install-backups.py`，默认只列出计划；`--apply` 需 root。只处理安装器命名格式匹配、root 所有的目录，保留最新一份，拒绝删除含未知内容、符号链接或子目录的备份，不处理应用数据或其他备份。

本轮 `/tmp/yi-install` 已配置为先安装构建产物，再执行上述清理。执行后会保留刚安装前的系统版本作为唯一回退副本：

```bash
sudo sh /tmp/yi-install
```

## 验证

- 30 项合成器 workspace 测试、合成器和 Shell clippy、两个 release 构建通过。
- 完整隔离回归：`compositor/.run/p0-mx4qv2zc/`，零失败，注销清理 790ms。
- 验证内置背景映射、真实 GTK 控制请求、Qt 装饰模式诊断及新 IPC PNG 截图；截图签名和 0600 权限通过检查，图片已人工查看。
- `desktop-ipc-capture.png` 是嵌套会话截图，不是实际 DRM 桌面。实际按钮问题仍未完成现场验收。
- 宿主 fcitx5 profile 哈希未改变。

后续实际会话已取得截图。用户澄清反馈指统一样式覆盖缺失；已安装 GTK3/GTK4 样式并拍摄真实应用标题栏，见 [修订记录](p1-unified-gtk-titlebars-2026-12-07.md)。旧安装备份已清理至一份。
