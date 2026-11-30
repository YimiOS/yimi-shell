#!/bin/sh
# Run the labwc fork nested inside the current Wayland session.
set -eu

ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
SRC="$ROOT/compositor/labwc"
BUILD="${LABWC_BUILD_DIR:-$SRC/build}"

if [ ! -x "$BUILD/labwc" ]; then
    "$ROOT/scripts/build-labwc.sh"
fi

# Nested backend: draw inside the current niri session, no DRM/seat takeover.
exec env WLR_BACKENDS=wayland "$BUILD/labwc" -C "$SRC/yimi" "$@"
