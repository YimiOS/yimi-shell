# Smithay 0.7.0 vendor patch

Yimi compositor uses Smithay 0.7.0. Its `zwlr_layer_surface_v1` pre-commit hook
validates `LayerSurfaceCachedState` even after the layer-surface role has been
destroyed. GTK4-layer-shell closes a layer-shell window by destroying the
`zwlr_layer_surface_v1` and then committing the `wl_surface` once more; that
final commit resets size/anchors to zero and the hook posts

    width 0 requested without setting left and right anchors

to the client. The client connection is killed, which made the whole
`yimi-shell` process lose its Wayland display whenever Panel/Dock menus,
control center or the launchpad overlay were closed.

Upstream `LayerSurface::pre_commit_hook` now checks `surface.is_alive()`
before validating. This vendor copy backports that check to
`src/wayland/shell/wlr_layer/handlers.rs`.

Remove the `[patch.crates-io]` entry and this directory once Smithay publishes
a 0.7.x release containing the fix. License: MIT (see `LICENSE.txt`).
