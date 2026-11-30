#!/bin/sh
# Preflight for a future yimi-compositor DRM/TTY session. It only reports; it
# does not start the compositor and does not change the current session.
set -u

fail=0
say() { printf '%-34s %s\n' "$1" "$2"; }
ok()  { say "$1" "ok: $2"; }
bad() { say "$1" "MISSING: $2"; fail=1; }

say "yimi compositor DRM preflight" ""

printf '%s\n' '-- devices --'
cards=$(ls /dev/dri/card* 2>/dev/null || true)
renders=$(ls /dev/dri/renderD* 2>/dev/null || true)
[ -n "$cards" ] && ok "/dev/dri/card*" "$cards" || bad "/dev/dri/card*" "no DRM card"
[ -n "$renders" ] && ok "/dev/dri/renderD*" "$renders" || bad "/dev/dri/renderD*" "no render node"

printf '%s\n' '-- session --'
if command -v loginctl >/dev/null 2>&1; then
    say "loginctl session" "$(loginctl 2>/dev/null | head -n 2 | tail -n 1)"
    say "seat" "$(loginctl show-session "$(loginctl 2>/dev/null | awk 'NR==2{print $1}')" -p Seat 2>/dev/null || echo unknown)"
else
    bad "loginctl" "not installed"
fi
say "XDG_SESSION_TYPE" "${XDG_SESSION_TYPE:-unset}"
say "XDG_CURRENT_DESKTOP" "${XDG_CURRENT_DESKTOP:-unset}"
say "groups" "$(id -nG 2>/dev/null || echo unknown)"

printf '%s\n' '-- userspace libs --'
for pc in libdrm gbm egl glesv2 libudev libseat libinput; do
    if pkg-config --exists "$pc" 2>/dev/null; then
        ok "pkg-config $pc" "$(pkg-config --modversion "$pc")"
    else
        bad "pkg-config $pc" "dev package missing"
    fi
done
if command -v seatd >/dev/null 2>&1; then
    ok "seatd" "$(command -v seatd)"
else
    say "seatd" "not on PATH (logind/libseat may still work)"
fi

printf '%s\n' '-- notes --'
say "status" "DRM backend implemented; run from a free VT: yimi-compositor --drm"
say "note" "a running niri/Plasma session owns the seat; --drm will exit with EAGAIN"
say "next" "TTY acceptance, then add session/yimi-compositor.desktop"
exit "$fail"
