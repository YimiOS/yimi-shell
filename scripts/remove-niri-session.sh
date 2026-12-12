#!/usr/bin/env bash
# Remove the standalone Niri and legacy Yimi+niri login sessions.
# Deliberately leaves Plasma/KDE files and unrelated user configuration untouched.
set -euo pipefail

if [[ ${EUID:-$(id -u)} -ne 0 ]]; then
    echo "请在本机管理员终端运行：sudo bash '$0'" >&2
    exit 1
fi

sessions=(
    /usr/share/wayland-sessions/niri.desktop
    /usr/share/wayland-sessions/yimi.desktop
)
launchers=(
    /usr/local/bin/niri
    /usr/local/bin/niri-session
    /usr/local/bin/yimi-session
)
portal=/usr/share/xdg-desktop-portal/niri-portals.conf
systemd_units=(
    /usr/lib/systemd/user/niri.service
    /usr/lib/systemd/user/niri-shutdown.target
)

# Guard against an unexpected session layout before changing system files.
[[ -f /usr/share/wayland-sessions/plasma.desktop ]] || {
    echo "未找到 Plasma 会话文件；未执行清理。" >&2
    exit 1
}

rm -f -- "${sessions[@]}" "${launchers[@]}" "${systemd_units[@]}"
rm -f -- "$portal"

# The command is normally invoked with sudo. Remove only the desktop user's
# Niri-specific configuration; preserve the rest of ~/.config/yimi.
desktop_user="${SUDO_USER:-}"
if [[ -n "$desktop_user" && "$desktop_user" != root ]]; then
    desktop_home="$(getent passwd "$desktop_user" | cut -d: -f6)"
    if [[ -n "$desktop_home" && -d "$desktop_home" ]]; then
        rm -rf -- "$desktop_home/.config/niri"
        if [[ -d "$desktop_home/.config/yimi" ]]; then
            find "$desktop_home/.config/yimi" -maxdepth 1 -type f \
                -name 'niri.kdl*' -delete
        fi
        for dir in "$desktop_home/.cache" "$desktop_home/.local/state" \
                   "$desktop_home/.local/share"; do
            [[ ! -d "$dir" ]] || find "$dir" -maxdepth 3 \
                -iname '*niri*' -exec rm -rf -- {} +
        done
    fi
fi

echo "已移除 Niri 与旧 Yimi+niri 登录项及启动文件。"
echo "已删除 Niri portal 配置及桌面用户的 Niri 配置/缓存。"
echo "Plasma/KDE 会话及其他用户配置未更改。"
echo "当前运行中的 Yimi Compositor 会话不受影响。"
