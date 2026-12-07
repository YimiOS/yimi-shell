# P1：剪贴板与键盘锁定指示灯

2026-12-07。用户在 Yimi Compositor 真机会话中报告无法复制粘贴、Caps Lock / Num Lock 指示灯不亮。

## 环境核实

- 当前会话使用已安装的 `yimi-compositor --drm`，Shell 连接 `wayland-1`。
- 进程表中两个名称类似的条目分别是 `/bin/sh yimi-compositor-session` 与真正的 DRM 合成器，属于同一会话，并非两个 DRM 会话竞争设备。
- 当前运行版本只公布 `wl_data_device_manager`；没有 primary selection 或 data-control global。
- 源码虽然创建了 DataDeviceState，但键盘焦点变化时没有调用 `set_data_device_focus`，普通应用不能正确接收或设置剪贴板。
- SeatHandler 没有实现 LED 状态回调，也没有把 XKB 锁定状态写入 libinput 键盘设备。

## 修复

- 在所有键盘焦点变化时同步普通剪贴板和主选区的客户端焦点；清除焦点时也清除对应选择焦点。
- 接入 primary-selection-v1、wlr-data-control-v1 和 ext-data-control-v1，支持主选区、`wl-copy` / `wl-paste` 及兼容剪贴板管理器。
- 跟踪 libinput 添加/移除的键盘设备；Caps/Num/Scroll LED 状态改变时，把缓存状态同步到当前活动 DRM 会话的键盘。
- 新键盘接入、VT 切回时重新同步 LED；暂停会话时不向已被撤销的设备写状态。嵌套实例不写宿主键盘 LED。

## 验证

- 合成器 workspace：23 项测试、格式检查、clippy、release 构建通过，既有 vendored Smithay 警告保持记录。
- 在隔离嵌套会话里启动两个独立 GTK 进程，以真实键盘事件路径执行 Ctrl+C / Ctrl+V，包含中文的字符串完整粘贴通过。不能用同进程两个窗口代替此测试，否则会绕过跨客户端焦点逻辑。
- `wl-paste` 读取应用复制内容通过；`wl-copy` / `wl-paste` 读写通过；GTK 粘贴命令行设置的剪贴板通过；主选区读写通过。
- 同时回归 Dock 终端按钮、layer 帧时钟、工作区、Search/Launchpad、窗口边框测试客户端与系统菜单注销，全部通过。
- 结果目录：`compositor/.run/p0-0k7lxqe_/`，`result.json` 无失败。宿主输入法 profile 校验值未变，实际桌面进程保持运行。

## 生效与限制

当前运行的合成器无法热替换该协议处理与 libinput 回调，需要安装并重新登录：

```bash
sudo sh /tmp/yi-install
```

`/tmp/yi-install` 仍指向本仓库安装脚本；重启系统后临时文件可能消失，完整入口为 `sudo bash scripts/install-local.sh`。本轮 agent 仍受 `NoNewPrivs=1` 限制，尚未替换系统文件。

实体 LED 点亮、多个键盘及 VT 恢复需要新版 DRM 会话现场确认。本轮没有通过写 sysfs 或向宿主注入锁定按键改变用户键盘状态；尚不能把硬件验收标记为通过。XWayland 仍未接入，剪贴板源程序退出后的内容持久化需要剪贴板管理器，本次未实现。
