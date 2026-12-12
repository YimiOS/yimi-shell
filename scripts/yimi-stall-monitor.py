#!/usr/bin/env python3
"""Bounded, procfs-only stall diagnostics; no application content collected."""
import argparse
import json
import logging
from logging.handlers import RotatingFileHandler
import os
from pathlib import Path
import signal
import time


def numbers(path):
    result = {}
    for line in Path(path).read_text().splitlines():
        parts = line.split()
        if len(parts) > 1:
            try:
                result[parts[0].rstrip(':')] = int(parts[1])
            except ValueError:
                pass
    return result


def pressure():
    result = {}
    for kind in ('cpu', 'memory', 'io'):
        try:
            result[kind] = {
                parts[0]: {k: float(v) for k, v in
                           (item.split('=') for item in parts[1:])}
                for parts in (line.split() for line in
                              Path('/proc/pressure', kind).read_text().splitlines())
            }
        except (OSError, ValueError):
            pass
    return result


def processes():
    result = []
    for path in Path('/proc').iterdir():
        if not path.name.isdigit():
            continue
        try:
            name = (path / 'comm').read_text().strip()
            status = numbers(path / 'status')
            stat = (path / 'stat').read_text().rsplit(')', 1)[1].split()
            result.append(dict(pid=int(path.name), name=name,
                               rss_kib=status.get('VmRSS', 0),
                               swap_kib=status.get('VmSwap', 0),
                               anon_kib=status.get('RssAnon', 0),
                               threads=status.get('Threads', 0),
                               state=stat[0], start_ticks=int(stat[19]),
                               cpu_ticks=int(stat[11]) + int(stat[12])))
        except (OSError, ValueError, IndexError):
            continue
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--once', action='store_true')
    parser.add_argument('--interval', type=float, default=5)
    parser.add_argument('--log-dir', type=Path, default=Path(
        os.environ.get('XDG_STATE_HOME', str(Path.home() / '.local/state')))
        / 'yimi/stall-monitor')
    args = parser.parse_args()
    if args.interval < 1:
        parser.error('interval must be at least 1 second')
    os.umask(0o077)
    args.log_dir.mkdir(parents=True, exist_ok=True)
    logger = logging.getLogger('stall-monitor')
    logger.setLevel(logging.INFO)
    handler = RotatingFileHandler(args.log_dir / 'samples.jsonl',
                                  maxBytes=8 * 1024 * 1024, backupCount=7)
    handler.setFormatter(logging.Formatter('%(message)s'))
    logger.addHandler(handler)
    previous = None
    last_snapshot = -float('inf')
    running = True

    def stop(*_):
        nonlocal running
        running = False

    signal.signal(signal.SIGTERM, stop)
    signal.signal(signal.SIGINT, stop)
    while running:
        now = time.monotonic()
        memory = numbers('/proc/meminfo')
        vm = numbers('/proc/vmstat')
        psi = pressure()
        procs = processes()
        reasons = []
        if memory.get('MemAvailable', 0) < 768 * 1024:
            reasons.append('low_memory')
        for kind in ('memory', 'io'):
            if psi.get(kind, {}).get('full', {}).get('avg10', 0) >= 5:
                reasons.append(kind + '_pressure')
        rates = {}
        if previous:
            elapsed = max(now - previous[0], 0.001)
            rates = {key + '_per_sec': round(max(0, vm.get(key, 0) -
                     previous[1].get(key, 0)) / elapsed, 2)
                     for key in ('pswpin', 'pswpout', 'pgmajfault')}
            if rates['pswpin_per_sec'] + rates['pswpout_per_sec'] >= 256:
                reasons.append('swap_activity')
        sample = dict(time=time.strftime('%Y-%m-%dT%H:%M:%S%z'),
                      uptime_seconds=round(float(Path('/proc/uptime').read_text().split()[0]), 1),
                      load=os.getloadavg(), memory_kib=memory, pressure=psi,
                      vm_rates=rates,
                      yimi=[p for p in procs if p['name'].startswith('yimi-')],
                      triggers=reasons)
        # Periodic snapshots also retain evidence when no threshold is crossed.
        if now - last_snapshot >= (60 if reasons else 300):
            sample['top_rss'] = sorted(procs, key=lambda p: p['rss_kib'], reverse=True)[:20]
            sample['blocked'] = [p for p in procs if p['state'] == 'D'][:30]
            sample['diskstats'] = Path('/proc/diskstats').read_text().splitlines()
            last_snapshot = now
        logger.info(json.dumps(sample, ensure_ascii=False, separators=(',', ':')))
        previous = (now, vm)
        if args.once:
            break
        # Interruptible shutdown without waiting for the whole sample interval.
        deadline = now + args.interval
        while running and time.monotonic() < deadline:
            time.sleep(min(0.25, max(0, deadline - time.monotonic())))


if __name__ == '__main__':
    main()
