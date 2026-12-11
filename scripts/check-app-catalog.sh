#!/usr/bin/env bash
# Guard shared app metadata/identity/icon contracts across the two workspaces.
set -euo pipefail
ROOT=$(CDPATH= cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
if [[ -d "$ROOT/shell" ]]; then
    OTHER=${1:-"$ROOT/../yimi-apps"}
else
    OTHER=${1:-"$ROOT/../yimi-shell"}
fi
for file in Cargo.toml src/lib.rs src/icon.rs; do
    if ! cmp -s "$ROOT/crates/desktop-index/$file" "$OTHER/crates/desktop-index/$file"; then
        echo "应用目录公共契约不同步：$file；请同步后再安装。对照仓库：$OTHER" >&2
        exit 1
    fi
done
for file in Cargo.toml src/lib.rs; do
    if ! cmp -s "$ROOT/crates/appimport/$file" "$OTHER/crates/appimport/$file"; then
        echo "应用导入身份契约不同步：$file；请同步后再安装。" >&2
        exit 1
    fi
done
echo "应用目录元数据、窗口身份、图标解析与 GTK4 加载契约一致。"
