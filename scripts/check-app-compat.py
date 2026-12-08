#!/usr/bin/env python3
"""Isolated installed-AppImage startup probes; no host app profiles or seat takeover."""
import argparse
import json
import os
from pathlib import Path
import signal
import socket
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--private-run', type=Path)
    parser.add_argument('--x11-env-fix', action='store_true')
    parser.add_argument('--catalog-launch', action='store_true')
    args = parser.parse_args()
    if args.private_run is None:
        base = ROOT / 'compositor/.run'
        base.mkdir(parents=True, exist_ok=True)
        run = Path(tempfile.mkdtemp(prefix='compat-', dir=base))
        config = run / 'bus.conf'
        config.write_text('''<busconfig><type>session</type><listen>unix:tmpdir=/tmp</listen>
<auth>EXTERNAL</auth><policy context="default"><allow send_destination="*"/>
<allow receive_sender="*"/><allow own="*"/></policy></busconfig>''')
        command = ['dbus-run-session', f'--config-file={config}', '--', sys.executable,
                   str(Path(__file__).resolve()), '--private-run', str(run)]
        if args.x11_env_fix:
            command.append('--x11-env-fix')
        if args.catalog_launch:
            command.append('--catalog-launch')
        return subprocess.call(command)
    run = args.private_run
    print('Artifacts:', run, flush=True)
    processes, handles = [], []
    env = dict(os.environ, GTK_A11Y='none', GTK_USE_PORTAL='0',
               GSETTINGS_BACKEND='memory', XDG_CURRENT_DESKTOP='Yimi',
               GDK_BACKEND='wayland', GTK_IM_MODULE='wayland')
    for key, folder in [('XDG_CONFIG_HOME', 'config'), ('XDG_DATA_HOME', 'data'),
                        ('XDG_STATE_HOME', 'state'), ('HOME', 'home')]:
        (run / folder).mkdir()
        env[key] = str(run / folder)
    ipc, display = run / 'ipc.sock', run / 'wayland'

    def launch(command, name, child_env):
        handle = (run / f'{name}.log').open('w')
        handles.append(handle)
        child = subprocess.Popen(command, env=child_env, stdin=subprocess.DEVNULL,
                                 stdout=handle, stderr=subprocess.STDOUT, start_new_session=True)
        processes.append(child)
        return child

    def rpc(method, params=None):
        with socket.socket(socket.AF_UNIX) as connection:
            connection.settimeout(5)
            connection.connect(str(ipc))
            connection.sendall((json.dumps({'id': 1, 'method': method, 'params': params or {}}) + '\n').encode())
            response = json.loads(connection.makefile().readline())
            if not response['ok']:
                raise RuntimeError(response)
            return response['data']

    results = {}
    try:
        launch([str(ROOT / 'compositor/target/release/yimi-compositor'), '--socket', str(display),
                '--ipc-socket', str(ipc), '--width', '1100', '--height', '740'], 'compositor', env)
        deadline = time.monotonic() + 10
        while not ipc.exists() or not display.exists():
            if time.monotonic() > deadline:
                raise RuntimeError('nested compositor startup timeout')
            time.sleep(.1)
        client_env = dict(env, WAYLAND_DISPLAY=str(display))
        client_env.pop('DISPLAY', None)
        number = next(n for n in range(10, 100)
                      if not Path(f'/tmp/.X11-unix/X{n}').exists() and not Path(f'/tmp/.X{n}-lock').exists())
        xdisplay = f':{number}'
        satellite = launch(['xwayland-satellite', xdisplay, '-ac'], 'satellite', client_env)
        deadline = time.monotonic() + 10
        while not Path(f'/tmp/.X11-unix/X{number}').exists():
            if satellite.poll() is not None or time.monotonic() > deadline:
                raise RuntimeError('XWayland startup failed')
            time.sleep(.1)
        # Parent HOME is used only to locate installed packages, never passed to apps.
        host_apps = Path(os.environ['HOME']) / 'Applications'
        for name, flags in [('CC-Switch', []), ('github-desktop', ['--no-sandbox', '--disable-gpu', '--disable-gpu-compositing']),
                            ('qqmusic', ['--no-sandbox', '--disable-gpu', '--disable-gpu-compositing'])]:
            bundle = host_apps / f'{name}.iapp'
            if not bundle.exists():
                results[name] = {'missing': True}
                continue
            app_env = dict(client_env, DISPLAY=xdisplay, GDK_BACKEND='x11', YIMI_GDK_BACKEND='x11', APPDIR=str(bundle))
            # Every probe gets an independent disposable application profile.
            for key, folder in [('HOME', 'home'), ('XDG_CONFIG_HOME', 'config'),
                                ('XDG_DATA_HOME', 'data'), ('XDG_STATE_HOME', 'state')]:
                directory = run / name / folder
                directory.mkdir(parents=True)
                app_env[key] = str(directory)
            if args.x11_env_fix:
                app_env['GTK_IM_MODULE'] = 'xim'
            if args.catalog_launch:
                # Preserve the Wayland-only session backend exactly as Shell
                # does; only the product launcher may resolve X11 overrides.
                app_env['GDK_BACKEND'] = 'wayland'
                app_env.pop('YIMI_GDK_BACKEND', None)
                # Route through the product catalog crate with disposable
                # profile/policy; only bundle discovery links to host files.
                (Path(app_env['HOME']) / 'Applications').symlink_to(host_apps, target_is_directory=True)
                policy = Path(app_env['XDG_CONFIG_HOME']) / 'yimi/sandbox'
                policy.mkdir(parents=True)
                (policy / 'optout').write_text(f'iapp:{name}\n')
            before = {w['id'] for w in rpc('list_windows')}
            command = ([str(ROOT / 'crates/desktop-index/target/release/examples/launch'), f'iapp:{name}']
                       if args.catalog_launch else [str(bundle / 'AppRun'), *flags])
            child = launch(command, name, app_env)
            windows = []
            deadline = time.monotonic() + 12
            while time.monotonic() < deadline:
                windows = [w for w in rpc('list_windows') if w['id'] not in before]
                status = child.poll()
                if windows or (status is not None and (not args.catalog_launch or status != 0)):
                    break
                time.sleep(.2)
            results[name] = {'mapped': bool(windows), 'exit_code': child.poll(), 'windows': windows}
            print(name, json.dumps(results[name], ensure_ascii=False), flush=True)
            if windows:
                time.sleep(2)
                visible_ids = {w['id'] for w in rpc('list_windows')}
                results[name]['stable_after_2s'] = any(w['id'] in visible_ids for w in windows)
                capture = Path(rpc('screenshot')['path'])
                (run / f'{name}.png').write_bytes(capture.read_bytes())
                capture.unlink()
                for window in windows:
                    rpc('close_window', {'id': window['id']})
            try:
                os.killpg(child.pid, signal.SIGTERM)
            except ProcessLookupError:
                pass
        (run / 'result.json').write_text(json.dumps(results, ensure_ascii=False, indent=2))
        return 0 if all(value.get('mapped') and value.get('stable_after_2s') for value in results.values()) else 1
    finally:
        for child in reversed(processes):
            try:
                os.killpg(child.pid, signal.SIGTERM)
            except ProcessLookupError:
                pass
        for child in reversed(processes):
            try:
                child.wait(timeout=2)
            except subprocess.TimeoutExpired:
                try:
                    os.killpg(child.pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                child.wait(timeout=2)
        for handle in handles:
            handle.close()


if __name__ == '__main__':
    sys.exit(main())
