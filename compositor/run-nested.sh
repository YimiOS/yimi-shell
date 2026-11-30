#!/usr/bin/env bash
# Nested Yimi compositor + Smithay-backed Shell for interaction testing.
#
# This is the acceptance harness before the DRM session exists. Run it from a
# terminal inside niri/Plasma, then interact with the nested window using the
# mouse. Host niri may still grab Super/Alt shortcuts; use the Panel buttons,
# Dock, title-bar buttons and mouse for this harness.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
RUN="$ROOT/compositor/.run/nested"
SOCK="$RUN/wayland-yimi"
IPC="$RUN/ipc.sock"
COMPOSITOR="$ROOT/compositor/target/release/yimi-compositor"
SHELL_BIN="$ROOT/shell/target/release/yimi-shell"

mkdir -p "$RUN"
for bin in "$COMPOSITOR" "$SHELL_BIN"; do
    if [[ ! -x "$bin" ]]; then
        echo "缺少 $bin" >&2
        echo "先在仓库根执行：" >&2
        echo "  (cd compositor && cargo build --release)" >&2
        echo "  (cd shell && cargo build --release -p yimi-shell)" >&2
        exit 1
    fi
done

rm -f "$SOCK" "$IPC" "$SOCK.lock" "$IPC.lock"

ARGS=(--socket "$SOCK" --ipc-socket "$IPC")
for app in \
    /Applications/Files.mapp/bin/files \
    /Applications/Terminal.mapp/bin/terminal; do
    if [[ -x "$app" ]]; then
        ARGS+=(--command "$app")
    fi
done

cleanup() {
    if [[ -n "${SHELL_PID:-}" ]]; then
        kill "$SHELL_PID" 2>/dev/null || true
    fi
    if [[ -n "${COMPOSITOR_PID:-}" ]]; then
        kill "$COMPOSITOR_PID" 2>/dev/null || true
        wait "$COMPOSITOR_PID" 2>/dev/null || true
    fi
}
trap cleanup EXIT INT TERM

"$COMPOSITOR" "${ARGS[@]}" &
COMPOSITOR_PID=$!

for _ in $(seq 1 100); do
    [[ -S "$SOCK" && -S "$IPC" ]] && break
    sleep 0.1
done
if [[ ! -S "$SOCK" || ! -S "$IPC" ]]; then
    echo "合成器没有及时创建 socket；看 $RUN 下的日志/终端输出" >&2
    exit 1
fi

WAYLAND_DISPLAY="$SOCK" \
YIMI_COMPOSITOR=smithay \
YIMI_COMPOSITOR_SOCKET="$IPC" \
GDK_BACKEND=wayland \
dbus-run-session -- "$SHELL_BIN" &
SHELL_PID=$!

cat <<INFO

Yimi nested compositor is running.

  WAYLAND_DISPLAY=$SOCK
  YIMI_COMPOSITOR_SOCKET=$IPC

Use the mouse inside the nested window: Panel workspace buttons, Dock,
window title bars, drag/maximize/minimize. Host niri may swallow Super/Alt
shortcuts, so keyboard shortcut acceptance still needs the DRM session.

Ctrl+C here stops the nested compositor and Shell.
INFO

wait "$COMPOSITOR_PID"
