# 合成器开发：参考 labwc

> 2026-11-30 决定。当前桌面仍是 **niri + yimi-shell**；合成器先开发、后接回会话。

## 方向

- 以 **labwc** 为参考实现：wlroots 用法、配置语义、窗口/工作区行为、外观与快捷键。
- 现有 `compositor/` 的 Smithay 原型保留为历史实验，不再作为新功能主线。
- 新实现优先在 `Yimi-shell` 里推进；完成嵌套/DRM 验证后再考虑替换 niri。

## 许可

- labwc 是 **GPL-2.0-or-later**。
- 直接 fork、复制或修改 labwc 代码：对应部分必须按 GPL-2.0 分发。
- 只参考行为、用 Rust/wlroots 独立实现：可继续保持 MIT。
- 引入任何 labwc 源码前，先在提交/文档里明确许可边界。

## 已完成（2026-11-30）

- 采用 **labwc 0.8.3 fork**，放在 `compositor/labwc/`，保留 GPL-2.0 LICENSE。
- `scripts/build-labwc.sh` 可构建；`scripts/run-labwc-nested.sh` 在 niri 里嵌套运行成功。
- 初始 Yimi 配置在 `compositor/labwc/yimi/`：终端、`yimi-search`、`yimi-launchpad`、关闭窗口键位。

## 首批任务

1. ~~在嵌套会话里运行 labwc，记录配置、窗口规则、layer-shell、输入和输出行为。~~
2. ~~确定 fork labwc；确定构建系统/许可。~~（当前为 C/meson fork）
3. 先复现最小可用：xdg-shell、layer-shell、焦点、工作区、快捷键、输出。
4. 接上 `yimi-shell` 的 `CompositorClient`（或等价 IPC），Panel/Dock 不改。
5. 嵌套验证通过后，再做 DRM/TTY 测试，最后新增独立 session；保留 niri 回退。

## 约束

- 不直接改当前 `session/niri.kdl` 切合成器。
- 不删除 niri、Plasma 或现有回退会话。
- labwc 代码/配置的 GPL 义务必须随分发保留。
