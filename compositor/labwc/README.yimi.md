# Yimi labwc fork

This directory is a fork of **labwc 0.8.3** (GPL-2.0-or-later), used as the
reference/base for Yimi's compositor.

- Upstream: https://github.com/labwc/labwc
- Base tag: `0.8.3`
- License: GPL-2.0-or-later (see `LICENSE`); the rest of `Yimi-shell` is MIT.
- Yimi-specific config is under `yimi/`.

Build:

```bash
./scripts/build-labwc.sh
./scripts/run-labwc-nested.sh
```

Keep Yimi patches small and documented; do not silently rewrite upstream files.
