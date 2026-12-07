#!/usr/bin/env python3
"""Remove old installer backups only; preserve the newest rollback version.

Dry run by default. Root is required for --apply because installer backups are
private root directories. Refuse unexpected contents instead of deleting them.
"""
import argparse
import os
from pathlib import Path
import re
import shutil
import stat

NAMES = {
    'yimi-compositor', 'yimi-shell', 'yimi-launchpad', 'yimi-search',
    'yimi-installer', 'yimi-compositor-session', 'yimi-portals.conf',
    'release-source-sha256.txt',
}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--apply', action='store_true')
    args = parser.parse_args()
    if args.apply and os.geteuid() != 0:
        parser.error('--apply requires root')
    backups = []
    for path in Path('/var/backups').glob('yimi-shell-*'):
        info = path.lstat()
        if (re.fullmatch(r'yimi-shell-[A-Za-z0-9]{8}', path.name)
                and stat.S_ISDIR(info.st_mode) and info.st_uid == 0):
            backups.append((info.st_mtime_ns, path))
    backups.sort(reverse=True)
    if not backups:
        print('没有安装器备份。')
        return
    print(f'保留最近一份回退备份：{backups[0][1]}')
    for _, path in backups[1:]:
        if not args.apply:
            print(f'待清理：{path}')
            continue
        # These directories must contain only the installer's known flat files.
        # Do not follow links, recurse into unknown trees, or delete other backups.
        entries = list(path.iterdir())
        if any(p.name not in NAMES or not stat.S_ISREG(p.lstat().st_mode)
               or p.lstat().st_uid != 0 for p in entries):
            print(f'跳过含未知内容的目录：{path}')
            continue
        shutil.rmtree(path)
        print(f'已清理：{path}')


if __name__ == '__main__':
    main()
