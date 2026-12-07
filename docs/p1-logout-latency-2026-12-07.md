# P1：注销延迟与退出阶段观测

2026-12-07。用户反馈注销仍慢。本轮工作在用户正在使用的 Yimi Compositor 会话内完成；仅退出隔离嵌套测试实例，没有退出实际桌面。

## 现场证据

上一轮真实会话日志显示：20:09:01.429388 收到 `quit`，20:09:01.429420 即进入 `compositor shutting down`；fcitx5 在同一秒结束 addon 清理。原日志没有记录图形资源析构、事件源释放或会话总线结束，无法据此判定返回 SDDM 的剩余延迟发生在哪里。当前会话启动于 20:09:19，不能把两次登录之间的间隔当作注销耗时。

## 本轮改动

- DRM 事件分发收到退出请求后立即结束循环，避免在退出前再提交一帧。
- 子进程退出改为按状态等待，正常退出无需固定睡眠 200 ms。忽略 TERM 的进程组仍保留 200 ms 宽限期，再发送 KILL。
- 回收阶段也有 200 ms 等待上限，取消无条件 `Child::wait()`，避免卡住的进程让注销无限等待。该上限不涵盖驱动析构或返回 SDDM。
- Shell 记录退出请求时间与 IPC 确认耗时。
- 合成器分别记录子进程清理、State/图形对象释放、事件源释放与整体清理耗时。
- 会话包装器在 `dbus-run-session` 返回后记录结束时间和退出码，便于区分合成器与会话总线退出阶段。

## 验证

- 两个 workspace 共 68 项单元测试通过；包含正常 TERM 退出和忽略 TERM 后强制回收两个真实子进程测试。
- 格式、clippy、release 构建通过；vendored Smithay 的既有依赖警告仍在。
- 在当前 Yimi Compositor 内运行独立嵌套实例：

```bash
YIMI_SMOKE_PORTALS=1 YIMI_SMOKE_ACCESSIBILITY=1 python3 scripts/smoke-nested.py
```

- Dock 终端启动、layer 帧回调、工作区、Search/Launchpad、蓝框窗口和系统菜单注销动作回归全部通过。
- 本次 Shell 日志：IPC 确认 0 ms；合成器子进程清理 6 ms，State/图形对象释放 8 ms，事件源释放 0 ms，整体清理 15 ms。
- 外部测得 789 ms 包含 Python/AT-SPI 辅助程序启动、遍历控件与激活动作开销，不作为实际点击或 DRM 会话注销耗时。
- 结果在 `compositor/.run/p0-83jblik_/`；测试结束后，真实合成器、Shell、fcitx5 仍运行，宿主输入法 profile 校验值未变。

## 生效与剩余验收

当前 root 安装文件仍为上一轮版本。本轮 agent 环境仍有 `NoNewPrivs=1`，需在本机终端执行 `sudo bash scripts/install-local.sh` 更新合成器、Shell 与会话包装器；下一次登录后生效。

真实 DRM 资源释放与 SDDM 返回耗时尚未测量。本轮修正了可确认的额外等待，并补齐定位手段，不把嵌套清理 15 ms 宣称为真实会话注销已完全解决。后续查看日志中从 `logout: sending session quit request` 到 `compositor shutdown complete`，再到 `session bus and compositor exited` 的间隔；最后一项之后若仍慢，继续检查 SDDM/logind 的会话结束阶段。
