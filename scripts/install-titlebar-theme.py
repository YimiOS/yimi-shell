#!/usr/bin/env python3
"""Install Yimi's GTK3/GTK4 client titlebar style for the current desktop user.

Preserve existing user CSS, append one import, and keep one original backup.
This complements negotiated compositor decorations; it creates no duplicate bar
and changes no application actions. Existing applications need to be reopened.
"""
import os
from pathlib import Path


def main():
    if os.geteuid() == 0:
        raise SystemExit('请以桌面用户运行，不能给 root 安装用户标题栏主题。')
    source = Path(__file__).resolve().parents[1] / 'shell/yimi-shell/assets/gtk/yimi-titlebar.css'
    config_home = Path(os.environ.get('XDG_CONFIG_HOME', Path.home() / '.config'))
    for version in ('gtk-3.0', 'gtk-4.0'):
        config = config_home / version
        config.mkdir(parents=True, exist_ok=True)
        css = config / 'gtk.css'
        previous = css.read_text() if css.exists() else ''
        backup = config / 'gtk.css.before-yimi-titlebar'
        if not backup.exists():
            backup.write_text(previous)
        theme = config / 'yimi-titlebar.css'
        contents = source.read_text()
        # GTK3 uses its inherited icon size; this GTK4-only property would emit
        # parser warnings there. Both versions share the same fixed-size SVGs.
        if version == 'gtk-3.0':
            contents = contents.replace('  -gtk-icon-size: 12px;\n', '').replace('  border-spacing: 0;\n', '')
        theme.write_text(contents)
        for asset in source.parent.glob('titlebar-*.svg'):
            (config / asset.name).write_bytes(asset.read_bytes())
        directive = '@import "yimi-titlebar.css";'
        # Install last so it supersedes the older compact-only headerbar rules.
        contents = '\n'.join(line for line in previous.splitlines() if line.strip() != directive)
        css.write_text(contents.rstrip() + '\n' + directive + '\n')
        print(f'已安装 {version} 统一标题栏：{theme}')
        print(f'原始用户样式保留于：{backup}；重新打开应用后生效。')



if __name__ == '__main__':
    main()
