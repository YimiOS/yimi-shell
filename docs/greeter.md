# Yimi greeter 开发记录

2026-12-11 开始开发，位于 `shell/yimi-greeter`。体验参考此前记录的 Noctalia 家族 greeter；参考来源仅留开发文档。

## 认证边界

GTK4 登录界面通过 `GREETD_SOCK` 使用 greetd 的长度前缀 JSON 协议。greetd/PAM 负责认证，UI 支持多次认证提示、信息提示、取消重试；socket I/O 放在独立线程。密码不写日志或配置，提交后清空输入框。

认证成功固定发送 `cmd = ["/usr/local/bin/yimi-compositor-session"]`，复用现有 Yimi DRM 会话入口，不扫描桌面会话、不允许选择其他合成器。

## 本地验证

```sh
cargo test --manifest-path shell/Cargo.toml -p yimi-greeter
cargo build --manifest-path shell/Cargo.toml -p yimi-greeter
YIMI_GREETER_PREVIEW=1 shell/target/debug/yimi-greeter
```

预览模式禁用认证操作。真实模式必须由 greetd 提供 socket，并运行在已有 Wayland 显示服务内。

## 当前范围与后续验收

本轮提供可编译的登录客户端和协议测试，不修改系统登录管理器，不安装或启用 greetd。尚未完成真实 PAM/TTY 登录验收、多屏、用户列表、键盘布局和电源操作。

生产接入前需要专用 greeter 合成器模式：禁用终端、启动命令和桌面快捷键，保证认证成功后旧 greeter 显示服务退出并释放 seat，再启动用户 Yimi DRM 会话。不能直接用普通桌面模式作为受限登录环境。当前未提供系统 greetd 配置，待上述生命周期与权限边界完成后再交付安装入口。
