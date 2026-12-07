#!/usr/bin/env python3
"""Save a screenshot and print window decoration/input diagnostics via local IPC."""
import json
import os
from pathlib import Path
import socket


def request(method):
    ipc = os.environ.get('YIMI_COMPOSITOR_SOCKET',
                         str(Path(os.environ['XDG_RUNTIME_DIR']) / 'yimi-compositor.sock'))
    with socket.socket(socket.AF_UNIX) as connection:
        connection.settimeout(15)
        connection.connect(ipc)
        connection.sendall((json.dumps({'id': 1, 'method': method, 'params': {}}) + '\n').encode())
        response = json.loads(connection.makefile().readline())
    if not response['ok']:
        raise RuntimeError(response.get('error', response))
    return response['data']


if __name__ == '__main__':
    try:
        print(json.dumps(request('inspect_windows'), ensure_ascii=False, indent=2))
        print('Screenshot:', request('screenshot')['path'])
    except (OSError, RuntimeError) as error:
        raise SystemExit(f'桌面诊断失败：{error}；新增接口需要安装新版并重新登录。') from error
