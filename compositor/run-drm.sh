#!/usr/bin/env bash
# TTY acceptance harness for the DRM backend.
#
# Run this from a *free VT* (not the active niri/Plasma VT). It starts the
# release compositor with a private IPC socket, a D-Bus session, the Smithay
# adapter for yimi-shell, and the installed Terminal/Files clients.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
COMPOSITOR="${YIMI_COMPOSITOR_BIN:-$ROOT/compositor/target/release/yimi-compositor}"
SHELL_BIN="${YIMI_SHELL_BIN:-$ROOT/shell/target/release/yimi-shell}"

if [[ ! -x "$COMPOSITOR" ]]; then
    echo "缺少 $COMPOSITOR" >&2
    echo "先在 compositor/ 执行：cargo build --release -p yimi-compositor" >&2
    exit 1
fi
if [[ ! -x "$SHELL_BIN" ]]; then
    SHELL_BIN=/usr/local/bin/yimi-shell
fi
if [[ ! -x "$SHELL_BIN" ]]; then
    echo "找不到 yimi-shell；在 shell/ 执行 cargo build --release -p yimi-shell" >&2
    exit 1
fi

if [[ -n "${WAYLAND_DISPLAY:-}" && "${YIMI_DRM_FORCE:-0}" != "1" ]]; then
    cat >&2 <<'ERR'
当前仍在 Wayland 会话里（WAYLAND_DISPLAY 已设置）。
DRM 验收必须从空闲 VT 启动：Ctrl+Alt+F3（或 F2..F6）登录后重跑。
如果确实要在嵌套会话里测试，请用 run-nested.sh，而不是本脚本。
ERR
    exit 1
fi

if ! compgen -G '/dev/dri/card*' >/dev/null; then
    echo "没有 /dev/dri/card*；先检查 DRM 设备/驱动。" >&2
    exit 1
fi

IPC="${XDG_RUNTIME_DIR:-/tmp}/yimi-compositor-drm-$$.sock"
rm -f "$IPC"
ARGS=(--drm --ipc-socket "$IPC")

for app in \
    /Applications/Terminal.mapp/bin/terminal \
    /Applications/Files.mapp/bin/files; do
    if [[ -x "$app" ]]; then
        ARGS+=(--command "$app")
    fi
done

ARGS+=(--command "env YIMI_COMPOSITOR=smithay YIMI_COMPOSITOR_SOCKET='$IPC' XDG_CURRENT_DESKTOP=Yimi XDG_SESSION_TYPE=wayland '$SHELL_BIN'")

cat <<INFO
Yimi DRM acceptance session

  compositor: $COMPOSITOR
  shell:      $SHELL_BIN
  IPC:        $IPC

启动后检查：
  1. 日志出现 selected DRM output / DRM session ...
  2. 屏幕出现深色背景；Panel 在顶部、Dock 在底部
  3. 键盘输入、Super+拖动/缩放、点击聚焦
  4. Ctrl+Alt+F1 回 niri，再 Ctrl+Alt+F3 回来，画面恢复
  5. 本终端 Ctrl+C 退出；日志出现 compositor shutting down

注意：当前合成器还没有绘制光标，鼠标指针不可见；这是已知缺口。
可以用键盘启动应用，或在验收前安装 wev 观察 wl_pointer 事件。
INFO

trap 'kill "${PID:-}" 2>/dev/null || true' EXIT INT TERM
dbus-run-session -- "$COMPOSITOR" "${ARGS[@]}" &
PID=$!
wait "$PID"
