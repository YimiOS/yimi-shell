#!/usr/bin/env bash
# Build the vendored labwc fork used by Yimi-shell.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SRC="$ROOT/compositor/labwc"
BUILD="${LABWC_BUILD_DIR:-$SRC/build}"

missing=()
for tool in meson ninja pkg-config; do
    command -v "$tool" >/dev/null 2>&1 || missing+=("$tool")
done
if [ "${#missing[@]}" -gt 0 ]; then
    echo "缺少构建工具：${missing[*]}" >&2
    echo "Debian: sudo apt install meson ninja-build libwlroots-0.18-dev libsfdo-dev libxcb-icccm4-dev" >&2
    exit 1
fi

if [ -f "$BUILD/build.ninja" ]; then
    meson setup --reconfigure "$BUILD" "$SRC" -Dman-pages=disabled -Dtest=disabled
else
    meson setup "$BUILD" "$SRC" -Dman-pages=disabled -Dtest=disabled
fi
ninja -C "$BUILD"
echo "labwc: $BUILD/labwc"
