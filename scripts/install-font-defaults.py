#!/usr/bin/env python3
"""Apply reversible per-user Noto UI defaults; leave monospace and serif alone."""
import os
from pathlib import Path
import re
import shutil
import subprocess

ROOT = Path(__file__).resolve().parents[1]
CONFIG = Path(os.environ.get('XDG_CONFIG_HOME', Path.home() / '.config'))
FONT = 'Noto Sans, Noto Sans CJK SC 10'


def write_with_backup(path, text):
    path.parent.mkdir(parents=True, exist_ok=True)
    backup = path.with_name(path.name + '.before-yimi-fonts')
    if path.exists() and not backup.exists():
        shutil.copy2(path, backup)
    path.write_text(text)
    print(path)


def main():
    for family in ('Noto Sans', 'Noto Sans CJK SC'):
        actual = subprocess.check_output(['fc-match', '-f', '%{family}', family], text=True)
        if family not in actual.split(','):
            raise SystemExit(f'缺少字体：{family}，请先安装 fonts-noto-core / fonts-noto-cjk。')
    target = CONFIG / 'fontconfig/conf.d/99-yimi-noto.conf'
    write_with_backup(target, (ROOT / 'shell/yimi-gtk/assets/99-yimi-noto.conf').read_text())
    for version in ('gtk-3.0', 'gtk-4.0'):
        path = CONFIG / version / 'settings.ini'
        contents = path.read_text() if path.exists() else '[Settings]\n'
        if re.search(r'^gtk-font-name=', contents, re.M):
            contents = re.sub(r'^gtk-font-name=.*$', f'gtk-font-name={FONT}', contents, flags=re.M)
        else:
            contents = contents.replace('[Settings]', f'[Settings]\ngtk-font-name={FONT}', 1)
        write_with_backup(path, contents)
    if shutil.which('gsettings'):
        backup = CONFIG / 'yimi/font-settings.before-yimi-fonts.txt'
        if not backup.exists():
            old = subprocess.check_output(['gsettings', 'get', 'org.gnome.desktop.interface', 'font-name'], text=True)
            write_with_backup(backup, old)
        subprocess.run(['gsettings', 'set', 'org.gnome.desktop.interface', 'font-name', FONT], check=True)
    subprocess.run(['fc-cache', '-f'], check=True)
    print('已设置 Noto UI 字体；重新打开应用后生效。等宽和 serif 默认保持原设置。')


if __name__ == '__main__':
    main()
