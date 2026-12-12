#!/usr/bin/env bash
# Install and start a per-user collector, without restarting the desktop.
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
bin_dir="${XDG_DATA_HOME:-$HOME/.local/share}/yimi"
unit_dir="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user"
install -Dm755 "$root/scripts/yimi-stall-monitor.py" "$bin_dir/yimi-stall-monitor.py"
mkdir -p "$unit_dir"
# Quote and escape systemd ExecStart path syntax (including literal %).
monitor_path="${bin_dir//\\/\\\\}/yimi-stall-monitor.py"
monitor_path="${monitor_path//\"/\\\"}"
monitor_path="${monitor_path//%/%%}"
cat > "$unit_dir/yimi-stall-monitor.service" <<EOF
[Unit]
Description=Yimi lightweight stall diagnostics

[Service]
Type=simple
ExecStart=/usr/bin/python3 "$monitor_path"
Restart=on-failure
RestartSec=10
Nice=10
IOSchedulingClass=idle
UMask=0077
MemoryMax=96M
NoNewPrivileges=yes

[Install]
WantedBy=default.target
EOF
systemctl --user daemon-reload
systemctl --user enable yimi-stall-monitor.service
systemctl --user restart yimi-stall-monitor.service
systemctl --user --no-pager status yimi-stall-monitor.service
