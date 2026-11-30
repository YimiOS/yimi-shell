#!/bin/sh
# yimi-shell 性能回归：读当前进程的 RSS/线程/空闲 CPU，并取日志里的启动耗时。
#
# 用法：scripts/bench-shell.sh [采样秒数]
# 阈值可用环境变量覆盖：MAX_STARTUP_MS / MAX_RSS_KB / MAX_TICKS_PER_20S
set -u

seconds="${1:-20}"
max_startup="${MAX_STARTUP_MS:-1500}"
max_rss="${MAX_RSS_KB:-400000}"
max_ticks="${MAX_TICKS_PER_20S:-40}"

pid=$(pgrep -x yimi-shell | head -1)
if [ -z "${pid:-}" ]; then
    echo "yimi-shell 未运行" >&2
    exit 1
fi

state="${XDG_STATE_HOME:-$HOME/.local/state}/yimi"
log="$state/shell.log"
startup=$(grep -a -o 'startup complete in [0-9]* ms' "$log" 2>/dev/null | tail -1 | grep -o '[0-9]*' || echo 0)

rss=$(awk '/VmRSS/{print $2}' "/proc/$pid/status")
threads=$(awk '/Threads/{print $2}' "/proc/$pid/status")
cpu_start=$(awk '{print $14+$15}' "/proc/$pid/stat")
sleep "$seconds"
cpu_end=$(awk '{print $14+$15}' "/proc/$pid/stat")
ticks=$((cpu_end - cpu_start))
ticks20=$((ticks * 20 / seconds))

status=0
check() {
    name="$1"
    value="$2"
    limit="$3"
    if [ "$value" -gt "$limit" ]; then
        printf 'FAIL %-14s %s > %s\n' "$name" "$value" "$limit"
        status=1
    else
        printf 'ok   %-14s %s (limit %s)\n' "$name" "$value" "$limit"
    fi
}

check startup_ms "$startup" "$max_startup"
check rss_kb "$rss" "$max_rss"
check ticks_20s "$ticks20" "$max_ticks"
printf 'info pid=%s threads=%s sample=%ss log=%s\n' "$pid" "$threads" "$seconds" "$log"
exit "$status"
