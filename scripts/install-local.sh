#!/usr/bin/env bash
# Install already-built release binaries. Does not restart the desktop session.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
if [[ -d "$ROOT/../yimi-apps/crates/desktop-index" ]]; then
    bash "$ROOT/scripts/check-app-catalog.sh" "$ROOT/../yimi-apps"
fi
names=(yimi-compositor yimi-shell yimi-launchpad yimi-search yimi-installer)
sources=("$ROOT/compositor/target/release/yimi-compositor")
for name in "${names[@]:1}"; do
    sources+=("$ROOT/shell/target/release/$name")
done
names+=(yimi-compositor-session)
sources+=("$ROOT/scripts/yimi-compositor-session")

for source in "${sources[@]}"; do
    [[ -f "$source" && -r "$source" ]] || {
        echo "缺少 release 二进制：$source" >&2
        exit 1
    }
done

if [[ "${1:-}" == "--check" ]]; then
    sha256sum "${sources[@]}" "$ROOT/scripts/yimi-portals.conf"
    exit 0
fi
if [[ $# -ne 0 ]]; then
    echo "用法：sudo scripts/install-local.sh；只检查构建文件：scripts/install-local.sh --check" >&2
    exit 1
fi
if [[ $EUID -ne 0 ]]; then
    echo "需要 root 权限，请在本机终端执行：sudo bash '$ROOT/scripts/install-local.sh'" >&2
    exit 1
fi

backup="$(mktemp -d /var/backups/yimi-shell-XXXXXXXX)"
stage="$(mktemp -d /usr/local/bin/.yimi-install-XXXXXXXX)"
installed=()
portal=/usr/share/xdg-desktop-portal/yimi-portals.conf
portal_changed=0

cleanup() {
    for name in "${names[@]}"; do
        rm -f -- "$stage/$name"
    done
    rmdir -- "$stage"
}
rollback() {
    trap - ERR
    echo "安装失败，恢复已替换文件；备份：$backup" >&2
    for name in "${installed[@]}"; do
        if [[ -e "$backup/$name" || -L "$backup/$name" ]]; then
            cp -a -- "$backup/$name" "$stage/$name"
            mv -fT -- "$stage/$name" "/usr/local/bin/$name"
        else
            rm -f -- "/usr/local/bin/$name"
        fi
    done
    if [[ $portal_changed == 1 ]]; then
        if [[ -f "$backup/yimi-portals.conf" ]]; then
            install -m 0644 "$backup/yimi-portals.conf" "$portal"
        else
            rm -f -- "$portal"
        fi
    fi
    exit 1
}
trap cleanup EXIT
trap rollback ERR

# Stage and validate every binary before replacing any installed file.
for i in "${!names[@]}"; do
    name="${names[$i]}"
    if [[ -e "/usr/local/bin/$name" || -L "/usr/local/bin/$name" ]]; then
        cp -a -- "/usr/local/bin/$name" "$backup/$name"
    fi
    install -o root -g root -m 0755 -- "${sources[$i]}" "$stage/$name"
    cmp -- "${sources[$i]}" "$stage/$name"
done
sha256sum "${sources[@]}" "$ROOT/scripts/yimi-portals.conf" > "$backup/release-source-sha256.txt"
if [[ -f "$portal" ]]; then
    cp -a -- "$portal" "$backup/yimi-portals.conf"
fi
portal_changed=1
install -Dm644 "$ROOT/scripts/yimi-portals.conf" "$portal"
cmp "$ROOT/scripts/yimi-portals.conf" "$portal"

for name in "${names[@]}"; do
    installed+=("$name")
    # Rename avoids writing over an executable still used by a running process.
    mv -fT -- "$stage/$name" "/usr/local/bin/$name"
done
for i in "${!names[@]}"; do
    cmp -- "${sources[$i]}" "/usr/local/bin/${names[$i]}"
done
printf '已安装并校验：%s\n' "${names[*]}"
printf '已安装 GTK portal 配置：%s\n' "$portal"
printf '旧版本备份：%s\n' "$backup"
printf '当前桌面进程继续运行；新版本在相关进程下次启动时生效。\n'

# GTK applications keep their own integrated toolbars, so compositor SSD alone
# cannot style them. Install the matching CSD theme for the invoking desktop user.
if [[ -n "${SUDO_USER:-}" && "$SUDO_USER" != root ]]; then
    if ! runuser -u "$SUDO_USER" -- python3 "$ROOT/scripts/install-titlebar-theme.py"; then
        echo "用户标题栏主题安装失败，可稍后以桌面用户运行 scripts/install-titlebar-theme.py" >&2
    fi
fi
