#!/usr/bin/env python3
"""Exercise release compositor/Shell on a private bus inside the current desktop.

Requires python3, PyGObject/GTK4/layer-shell, dbus-run-session, wtype,
and installed Yimi Terminal. YIMI_SMOKE_PORTALS=1 tests real GTK portal
activation; YIMI_SMOKE_ACCESSIBILITY=1 tests Dock and logout button actions
via an isolated AT-SPI bus. Neither option starts host input methods.
Logs and isolated XDG data live in compositor/.run/p0-*/. No DRM takeover.
"""

import json
import ctypes.util
import os
from pathlib import Path
import shlex
import signal
import shutil
import socket
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]


def wait_for(check, label, timeout=20):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        value = check()
        if value:
            print(f"PASS {label}", flush=True)
            return value
        time.sleep(0.1)
    raise RuntimeError(f"Timed out: {label}")


def main():
    if len(sys.argv) != 3 or sys.argv[1] != "--private-bus":
        base = ROOT / "compositor/.run"
        base.mkdir(parents=True, exist_ok=True)
        run = Path(tempfile.mkdtemp(prefix="p0-", dir=base))
        # Only explicitly staged services may activate. Never use host service
        # directories: they can start keyrings/input methods with host state.
        config = run / "bus.conf"
        services = run / "services"
        services.mkdir()
        # Only this explicit probe is activatable. Never expose host services.
        probe = run / "activation-probe.py"
        probe.write_text('''import gi, json, os
from pathlib import Path
from gi.repository import Gio, GLib
Path(__file__).with_name("activation-env.json").write_text(json.dumps(dict(os.environ)))
bus = Gio.bus_get_sync(Gio.BusType.SESSION, None)
bus.call_sync("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus",
              "RequestName", GLib.Variant("(su)", ("dev.yimi.ActivationProbe", 0)),
              None, Gio.DBusCallFlags.NONE, 5000, None)
loop = GLib.MainLoop()
GLib.timeout_add(500, lambda: (loop.quit(), False)[1])
loop.run()
''')
        (services / "dev.yimi.ActivationProbe.service").write_text(
            f"[D-BUS Service]\nName=dev.yimi.ActivationProbe\nExec=/usr/bin/python3 {probe}\n")
        if os.environ.get("YIMI_SMOKE_PORTALS") == "1":
            for name in ("org.freedesktop.portal.Desktop",
                         "org.freedesktop.impl.portal.PermissionStore",
                         "org.freedesktop.impl.portal.desktop.gtk"):
                shutil.copyfile(Path("/usr/share/dbus-1/services") / f"{name}.service",
                                services / f"{name}.service")
        config.write_text(f'''<busconfig>
<type>session</type><listen>unix:tmpdir=/tmp</listen><auth>EXTERNAL</auth>
<servicedir>{services}</servicedir>
<policy context="default"><allow send_destination="*"/>
<allow receive_sender="*"/><allow own="*"/></policy>
</busconfig>''')
        return subprocess.call([
            "dbus-run-session", f"--config-file={config}", "--", sys.executable,
            str(Path(__file__).resolve()), "--private-bus", str(run),
        ])

    run = Path(sys.argv[2])
    print(f"Artifacts: {run}", flush=True)
    ipc = run / "ipc.sock"
    display = run / "wayland"
    processes = []
    handles = []
    failures = []
    env = dict(os.environ, GTK_A11Y="none", GTK_USE_PORTAL="0",
               YIMI_UPDATE_ACTIVATION_ENV="1",
               XDG_CURRENT_DESKTOP="Yimi",
               GSETTINGS_BACKEND="memory", RUST_LOG="info")
    if os.environ.get("YIMI_SMOKE_SSD") == "1":
        env["YIMI_CAPTURE_FRAME"] = str(run / "titlebar-capture.request")
    for key, name in [("XDG_CONFIG_HOME", "config"), ("XDG_DATA_HOME", "data"),
                      ("XDG_STATE_HOME", "state")]:
        (run / name).mkdir()
        env[key] = str(run / name)
    # Install the same CSD theme as the product, using only this test's private
    # XDG configuration; GTK control-action regression now covers its real CSS.
    subprocess.run([sys.executable, str(ROOT / "scripts/install-titlebar-theme.py")],
                   env=env, check=True, stdout=subprocess.DEVNULL)
    if os.environ.get("YIMI_SMOKE_PORTALS") == "1":
        portal_config = run / "config/xdg-desktop-portal"
        portal_config.mkdir()
        shutil.copyfile(ROOT / "scripts/yimi-portals.conf", portal_config / "yimi-portals.conf")

    def launch(args, name, child_env):
        handle = (run / f"{name}.log").open("w")
        handles.append(handle)
        proc = subprocess.Popen(args, env=child_env, stdout=handle,
                                stderr=subprocess.STDOUT, start_new_session=True)
        processes.append(proc)
        return proc

    def rpc(method, **params):
        with socket.socket(socket.AF_UNIX) as sock:
            sock.settimeout(3)
            sock.connect(str(ipc))
            sock.sendall((json.dumps({"id": 1, "method": method, "params": params})
                          + "\n").encode())
            response = json.loads(sock.makefile("r").readline())
            if not response["ok"]:
                raise RuntimeError(response)
            return response.get("data")

    def log(name):
        return (run / f"{name}.log").read_text(errors="replace")

    def keys(*args):
        subprocess.run(["wtype", *args], env=client_env, check=True, timeout=5)

    def read_clipboard(primary=False):
        args = ["wl-paste", "--no-newline", "--type", "text/plain;charset=utf-8"]
        if primary:
            args.append("--primary")
        result = subprocess.run(args, env=client_env, timeout=5, capture_output=True)
        return result.stdout.decode() if result.returncode == 0 else None

    def accessible_click(label, check_only=False, expected=True):
        # AT-SPI uses a dedicated temporary bus, never the host accessibility
        # registry. This invokes the real GTK button action/connected handler.
        subprocess.run([sys.executable, "-c", '''import gi, sys, time
gi.require_version("Atspi", "2.0")
from gi.repository import Atspi
Atspi.set_timeout(2000, 2000)
def find(node, label, depth=0):
    if depth > 15:
        return None
    try:
        if (node.get_role() == Atspi.Role.PUSH_BUTTON
                and label in (node.get_name(), node.get_description())
                and node.get_state_set().contains(Atspi.StateType.SHOWING)):
            return node
        for i in range(node.get_child_count()):
            result = find(node.get_child_at_index(i), label, depth + 1)
            if result:
                return result
    except Exception:
        pass
    return None
for _ in range(80):
    button = find(Atspi.get_desktop(0), sys.argv[1])
    if sys.argv[2] == "check":
        if bool(button) == (sys.argv[3] == "present"):
            print("PASS Dock accessibility state: " + sys.argv[1] + " " + sys.argv[3], flush=True)
            break
    elif button:
        assert button.get_action_iface().do_action(0)
        print("PASS real GTK button action: " + sys.argv[1], flush=True)
        break
    time.sleep(.1)
else:
    raise RuntimeError("Accessible button not found: " + sys.argv[1])
''', label, 'check' if check_only else 'click', 'present' if expected else 'absent'],
                       env=client_env, check=True, timeout=20)

    def host_window_id():
        result = subprocess.run(["niri", "msg", "--json", "windows"],
                                capture_output=True, text=True, timeout=5)
        if result.returncode == 0:
            return next((w["id"] for w in json.loads(result.stdout)
                         if w.get("pid") == compositor.pid), None)
        return None

    def snapshot(name):
        if os.environ.get("YIMI_SMOKE_SCREENSHOTS") != "1":
            return
        window_id = host_window_id()
        if window_id is not None:
            subprocess.run(["niri", "msg", "action", "screenshot-window",
                            "--id", str(window_id), "--path", str(run / f"{name}.png")],
                           check=True, timeout=5)

    try:
        compositor = launch([
            str(ROOT / "compositor/target/release/yimi-compositor"),
            "--socket", str(display), "--ipc-socket", str(ipc),
            "--width", "1100", "--height", "740",
            "--command", f"echo $$ > {shlex.quote(str(run / 'session-child.pid'))}; exec sleep 600",
        ], "compositor", env)
        wait_for(lambda: ipc.exists() and display.exists(), "Wayland and IPC sockets")
        wait_for(lambda: "session D-Bus activation environment ready" in log("compositor"),
                 "session activation environment published before clients")
        subprocess.run(["gdbus", "call", "--session", "--dest", "org.freedesktop.DBus",
                        "--object-path", "/org/freedesktop/DBus", "--method",
                        "org.freedesktop.DBus.StartServiceByName", "dev.yimi.ActivationProbe", "0"],
                       env=env, check=True, timeout=5, stdout=subprocess.DEVNULL)
        activated_env = json.loads((run / "activation-env.json").read_text())
        assert activated_env["WAYLAND_DISPLAY"] == str(display)
        assert activated_env["GDK_BACKEND"] == "wayland"
        assert activated_env["DISPLAY"] == ""
        print("PASS D-Bus activated service receives compositor display", flush=True)
        if os.environ.get("YIMI_SMOKE_PORTALS") == "1":
            portal_started = time.monotonic()
            result = subprocess.run([
                "gdbus", "introspect", "--session", "--dest", "org.freedesktop.portal.Desktop",
                "--object-path", "/org/freedesktop/portal/desktop"],
                env=env, capture_output=True, text=True, timeout=10)
            if result.returncode:
                raise RuntimeError(f"Portal activation failed: {result.stderr}")
            assert "org.freedesktop.portal.Settings" in result.stdout
            assert "org.freedesktop.portal.FileChooser" in result.stdout
            print(f"PASS real GTK portal Settings/FileChooser ready in "
                  f"{time.monotonic() - portal_started:.2f}s", flush=True)
        assert rpc("version")["version"] == 1
        assert rpc("list_outputs")
        assert len(rpc("list_workspaces")) == 4
        print("PASS IPC version/output/workspaces", flush=True)
        client_env = dict(env, WAYLAND_DISPLAY=str(display), GDK_BACKEND="wayland",
                          YIMI_COMPOSITOR="smithay", YIMI_COMPOSITOR_SOCKET=str(ipc))
        client_env.pop("DISPLAY", None)
        if os.environ.get("YIMI_SMOKE_ACCESSIBILITY") == "1":
            a11y_config = run / "a11y-bus.conf"
            a11y_config.write_text('''<busconfig>
<type>accessibility</type><listen>unix:tmpdir=/tmp</listen><auth>EXTERNAL</auth>
<policy context="default"><allow send_destination="*"/>
<allow receive_sender="*"/><allow own="*"/></policy>
</busconfig>''')
            launch(["dbus-daemon", f"--config-file={a11y_config}", "--nofork",
                    "--print-address=1"], "accessibility-bus", env)
            address = wait_for(lambda: log("accessibility-bus").splitlines(),
                               "private accessibility bus started")[0]
            client_env.update(AT_SPI_BUS_ADDRESS=address, GTK_A11Y="atspi")
            launch(["/usr/libexec/at-spi2-registryd"], "accessibility-registry", client_env)
        # Include only this private test bundle root plus installed system apps.
        (run / "bundles").mkdir()
        client_env["YIMI_APPLICATIONS_DIRS"] = f"{run / 'bundles'}:/Applications"
        shell_bin = str(ROOT / "shell/target/release/yimi-shell")
        shell = launch([shell_bin], "shell", client_env)
        wait_for(lambda: "startup complete" in log("shell"), "Panel and Dock mapped")
        wait_for(lambda: 'namespace="yimi-shell-wallpaper"' in log("compositor")
                 or '"yimi-shell-wallpaper"' in log("compositor"),
                 "built-in wallpaper background mapped")
        subprocess.run([shell_bin], env=client_env, check=True, timeout=10,
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        assert shell.poll() is None
        print("PASS Shell second-instance activation", flush=True)

        if os.environ.get("YIMI_SMOKE_ACCESSIBILITY") == "1":
            # No .desktop change: exercise mapp polling and external atomic dock.json edits.
            bundle = run / "bundles/SyncProbe.mapp"
            bundle.mkdir()
            info = bundle / "Info.toml"
            def write_probe(name):
                info.write_text(f'''id = "dev.yimi.SyncProbe"
exec = "/bin/true"
[names]
default = "{name}"
zh_CN = "{name}"
en = "{name}"
''')
            write_probe("Yimi Dock Sync Before")
            layout = run / "config/yimi/dock.json"
            layout.parent.mkdir(parents=True, exist_ok=True)
            def set_probe_pinned(ids):
                pending = layout.with_suffix(".json.pending")
                pending.write_text(json.dumps({"pinned": ids}))
                pending.replace(layout)
            set_probe_pinned(["mapp:dev.yimi.SyncProbe"])
            accessible_click("Yimi Dock Sync Before", check_only=True)
            write_probe("Yimi Dock Sync After")
            accessible_click("Yimi Dock Sync After", check_only=True)
            info.unlink()
            bundle.rmdir()
            accessible_click("dev.yimi.SyncProbe", check_only=True)
            set_probe_pinned([])
            accessible_click("dev.yimi.SyncProbe", check_only=True, expected=False)
            print("PASS live bundle install/update/removal and external Dock pins", flush=True)

        layer_library = ctypes.util.find_library("gtk4-layer-shell")
        if not layer_library:
            raise RuntimeError("GTK layer-shell library not found")
        frame_check = launch([sys.executable, "-c", '''import gi, os
from pathlib import Path
gi.require_version("Gtk", "4.0")
gi.require_version("Gtk4LayerShell", "1.0")
from gi.repository import Gtk, Gtk4LayerShell
app = Gtk.Application(application_id="dev.yimi.LayerFrameCheck")
count = 0
def tick(widget, clock):
    global count
    count += 1
    Path(os.environ["XDG_STATE_HOME"]).joinpath("layer-frames").write_text(str(count))
    return count < 5
def activate(app):
    window = Gtk.ApplicationWindow(application=app)
    Gtk4LayerShell.init_for_window(window)
    Gtk4LayerShell.set_namespace(window, "yimi-frame-callback-check")
    Gtk4LayerShell.set_layer(window, Gtk4LayerShell.Layer.TOP)
    window.set_default_size(180, 60)
    window.set_child(Gtk.Label(label="Layer frame callback check"))
    window.add_tick_callback(tick)
    window.present()
app.connect("activate", activate)
app.run([])
'''], "layer-frame-check", dict(client_env, LD_PRELOAD=layer_library))
        wait_for(lambda: (run / "state/layer-frames").exists()
                 and int((run / "state/layer-frames").read_text() or "0") >= 5,
                 "GTK layer frame clock advances across five callbacks")
        assert "namespace=\"yimi-frame-callback-check\"" in log("compositor")
        frame_check.terminate()
        frame_check.wait(timeout=5)

        terminal = "/Applications/Terminal.mapp/bin/terminal"
        if not Path(terminal).is_file():
            raise RuntimeError(f"Required test client missing: {terminal}")
        if os.environ.get("YIMI_SMOKE_ACCESSIBILITY") == "1":
            accessible_click("终端")
        else:
            launch([terminal], "terminal", client_env)
        windows = wait_for(lambda: rpc("list_windows"), "application window mapped")
        window_id = windows[0]["id"]
        rpc("focus_window", id=window_id)
        wait_for(lambda: any(w["id"] == window_id and w["is_focused"]
                            for w in rpc("list_windows")), "window focused through IPC")
        marker = run / "keyboard-ok"
        keys("printf p0-ok > " + shlex.quote(str(marker)))
        keys("-k", "Return")
        wait_for(lambda: marker.exists() and marker.read_text() == "p0-ok",
                 "virtual keyboard -> terminal -> command execution")
        snapshot("terminal-focused")

        # Independent clients are essential: same-process GTK windows would
        # bypass the compositor's cross-client selection focus handling.
        clipboard_text = "Yimi 剪贴板验证 — 中文与 English"
        for role in ("Writer", "Reader"):
            launch([sys.executable, "-c", '''import gi, os, sys
from pathlib import Path
gi.require_version("Gtk", "4.0")
from gi.repository import Gtk
role = sys.argv[1]
app = Gtk.Application(application_id="dev.yimi.Clipboard" + role)
def activate(app):
    window = Gtk.ApplicationWindow(application=app, title="Clipboard " + role)
    window.set_default_size(480, 100)
    entry = Gtk.Entry()
    if role == "Writer":
        entry.set_text(sys.argv[2])
    entry.connect("changed", lambda entry: Path(os.environ["XDG_STATE_HOME"]).joinpath(
        "clipboard-" + role).write_text(entry.get_text()))
    window.set_child(entry)
    window.present()
    entry.grab_focus()
app.connect("activate", activate)
app.run([])
''', role, clipboard_text], f"clipboard-{role}", client_env)
            probe = wait_for(lambda: next((w for w in rpc("list_windows")
                                           if w["app_id"] == "dev.yimi.Clipboard" + role), None),
                             f"clipboard {role} client mapped")
            rpc("focus_window", id=probe["id"])
            time.sleep(.2)
            if role == "Writer":
                writer_id = probe["id"]
                keys("-M", "ctrl", "-k", "a", "-k", "c", "-m", "ctrl")
                time.sleep(.2)
            else:
                reader_id = probe["id"]
                keys("-M", "ctrl", "-k", "v", "-m", "ctrl")
                pasted = run / "state/clipboard-Reader"
                wait_for(lambda: pasted.exists() and pasted.read_text() == clipboard_text,
                         "Ctrl+C / Ctrl+V between independent GTK clients")
        assert read_clipboard() == clipboard_text
        print("PASS wl-paste reads application clipboard", flush=True)
        cli_text = "wl-copy 中文验证"
        launch(["wl-copy", "--foreground", "--type", "text/plain;charset=utf-8", cli_text],
               "wl-copy", client_env)
        wait_for(lambda: read_clipboard() == cli_text,
                 "wl-copy / wl-paste clipboard roundtrip")
        keys("-M", "ctrl", "-k", "a", "-k", "v", "-m", "ctrl")
        wait_for(lambda: pasted.read_text() == cli_text, "GTK pastes wl-copy selection")
        launch(["wl-copy", "--foreground", "--primary", "--type", "text/plain;charset=utf-8", cli_text], "wl-copy-primary", client_env)
        wait_for(lambda: read_clipboard(primary=True) == cli_text,
                 "primary selection roundtrip")
        for probe_id in (reader_id, writer_id):
            rpc("close_window", id=probe_id)
        wait_for(lambda: len(rpc("list_windows")) == 1, "clipboard test windows closed")
        rpc("focus_window", id=window_id)

        for idx in (2, 1):
            rpc("focus_workspace", idx=idx)
            wait_for(lambda: any(w["idx"] == idx and w["is_active"]
                                for w in rpc("list_workspaces")), f"workspace {idx}")

        for app in ("yimi-search", "yimi-launchpad"):
            overlay = launch([str(ROOT / "shell/target/release" / app)], app, client_env)
            wait_for(lambda: "mapped in" in log(app), f"{app} overlay mapped")
            # Mapping precedes the compositor's focus update/first frame.
            time.sleep(0.7)
            snapshot(f"{app}-open")
            if any(w["is_focused"] for w in rpc("list_windows")):
                failures.append(f"{app}: exclusive overlay did not acquire keyboard focus")
                print(f"FAIL {failures[-1]}", flush=True)
                overlay.terminate()
                overlay.wait(timeout=5)
                rpc("focus_window", id=window_id)
                continue
            rpc("focus_window", id=window_id)
            assert not any(w["is_focused"] for w in rpc("list_windows"))
            print(f"PASS {app} exclusive focus resists IPC focus request", flush=True)
            for idx in (2, 1):
                rpc("focus_workspace", idx=idx)
                assert not any(w["is_focused"] for w in rpc("list_windows"))
            print(f"PASS {app} retains exclusive focus across workspace changes", flush=True)
            keys("-k", "Escape")
            time.sleep(0.7)
            snapshot(f"{app}-escape")
            assert compositor.poll() is None and shell.poll() is None
            keys("printf p0-ok > " + shlex.quote(str(run / f"{app}-closed")))
            keys("-k", "Return")
            wait_for(lambda: (run / f"{app}-closed").exists(),
                     f"{app} Escape returns keyboard input")

            # Reactivate the existing GTK process: a new role/buffer must take
            # focus again, then client destruction must restore the terminal.
            subprocess.run([str(ROOT / "shell/target/release" / app)],
                           env=client_env, check=True, timeout=10)
            wait_for(lambda: not any(w["is_focused"] for w in rpc("list_windows")),
                     f"{app} repeated activation acquires focus")
            overlay.terminate()
            overlay.wait(timeout=5)
            wait_for(lambda: any(w["id"] == window_id and w["is_focused"]
                                for w in rpc("list_windows")),
                     f"{app} destruction restores window focus")

        # A small GTK CSD client keeps all four border edges inside the output,
        # unlike Terminal's restored oversized geometry on narrow host tiles.
        launch([sys.executable, "-c", '''import gi
gi.require_version("Gtk", "4.0")
from gi.repository import Gtk
app = Gtk.Application(application_id="dev.yimi.BorderCheck")
def activate(app):
    window = Gtk.ApplicationWindow(application=app, title="Yimi focus border check")
    window.set_default_size(480, 280)
    header = Gtk.HeaderBar()
    window.set_titlebar(header)
    content = Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
    content.append(Gtk.Label(label="GTK window geometry / focus border"))
    # Exercise actual GTK -> xdg-shell control requests, not compositor IPC.
    for label, action in [("YimiProbeMinimize", window.minimize),
                          ("YimiProbeMaximize", window.maximize),
                          ("YimiProbeRestore", window.unmaximize)]:
        button = Gtk.Button(label=label)
        button.connect("clicked", lambda button, action=action: action())
        content.append(button)
    window.set_child(content)
    window.present()
app.connect("activate", activate)
app.run([])
'''], "border-check", client_env)
        small = wait_for(lambda: next((w for w in rpc("list_windows")
                                      if w["app_id"] == "dev.yimi.BorderCheck"), None),
                         "small GTK CSD window mapped")
        rpc("focus_window", id=small["id"])
        time.sleep(0.5)
        snapshot("small-window-focused")
        if os.environ.get("YIMI_SMOKE_ACCESSIBILITY") == "1":
            max_count = log("compositor").count("maximized window")
            accessible_click("YimiProbeMaximize")
            wait_for(lambda: log("compositor").count("maximized window") > max_count,
                     "real GTK maximize request handled")
            restore_count = log("compositor").count("restored window")
            accessible_click("YimiProbeRestore")
            wait_for(lambda: log("compositor").count("restored window") > restore_count,
                     "real GTK restore request handled")
            accessible_click("YimiProbeMinimize")
            wait_for(lambda: any(w["id"] == small["id"] and w["is_minimized"]
                                 for w in rpc("list_windows")),
                     "real GTK minimize request hides window")
            rpc("focus_window", id=small["id"])
            wait_for(lambda: any(w["id"] == small["id"] and not w["is_minimized"]
                                 for w in rpc("list_windows")),
                     "minimized GTK window restored through Dock focus path")
        rpc("close_window", id=small["id"])
        wait_for(lambda: len(rpc("list_windows")) == 1, "small GTK window closed")

        if os.environ.get("YIMI_SMOKE_SSD") == "1":
            launch(["konsole", "--separate", "-e", "sleep", "600"], "ssd-konsole",
                   dict(client_env, QT_QPA_PLATFORM="wayland"))
            qt = wait_for(lambda: next((w for w in rpc("list_windows")
                                       if "konsole" in w["app_id"].lower()), None),
                          "Qt application with negotiated decorations mapped")
            wait_for(lambda: "server title bar ready" in log("compositor"),
                     "server title bar rasterized for real Qt application")
            time.sleep(.4)
            (run / "titlebar-capture.request").touch()
            rpc("focus_window", id=qt["id"])
            wait_for(lambda: (run / "titlebar-capture.png").exists(),
                     "GPU screenshot of actual title bar scene")
            # Exercise the same explicit IPC capture available in real DRM
            # sessions; unlike the old nested-only request file, no relaunch
            # with a capture environment variable is needed.
            details = rpc("inspect_windows")
            assert any(w["id"] == qt["id"] and w["server_titlebar"]
                       for w in details["windows"])
            capture = Path(rpc("screenshot")["path"])
            assert capture.read_bytes()[:8] == b"\x89PNG\r\n\x1a\n"
            assert capture.stat().st_mode & 0o777 == 0o600
            shutil.copyfile(capture, run / "desktop-ipc-capture.png")
            capture.unlink()
            print("PASS explicit scene screenshot and window decoration diagnostics", flush=True)
            rpc("close_window", id=qt["id"])
            wait_for(lambda: len(rpc("list_windows")) == 1, "Qt application closed")

        rpc("close_window", id=window_id)
        wait_for(lambda: not rpc("list_windows"), "window closed through IPC")
        assert shell.poll() is None
        assert "回退 niri" not in log("shell")
        print("PASS Shell alive without niri fallback", flush=True)
        # Exercise the same session-scoped endpoint used by Shell logout.
        if os.environ.get("YIMI_SMOKE_ACCESSIBILITY") == "1":
            accessible_click("Yimi")
            logout_started = time.monotonic()
            accessible_click("注销")
        else:
            logout_started = time.monotonic()
            rpc("quit")
        assert compositor.wait(timeout=10) == 0
        logout_ms = round((time.monotonic() - logout_started) * 1000)
        assert "compositor shutting down" in log("compositor")
        assert "compositor shutdown complete" in log("compositor")
        assert "compositor state and graphics released" in log("compositor")
        assert "session event sources released" in log("compositor")
        child_pid = int((run / "session-child.pid").read_text())
        assert not Path(f"/proc/{child_pid}").exists()
        print(f"PASS compositor IPC logout and session child cleanup in {logout_ms} ms", flush=True)
        print(f"Nested smoke completed: {len(failures)} failure(s); "
              "DRM/IME/mouse/compositor shortcuts not covered", flush=True)
        (run / "result.json").write_text(json.dumps({"failures": failures,
                                                     "logout_ms": logout_ms}, indent=2))
        return 1 if failures else 0
    finally:
        for proc in reversed(processes):
            try:
                os.killpg(proc.pid, signal.SIGTERM)
            except ProcessLookupError:
                pass
        for proc in reversed(processes):
            try:
                proc.wait(timeout=3)
            except subprocess.TimeoutExpired:
                os.killpg(proc.pid, signal.SIGKILL)
                proc.wait()
        for handle in handles:
            handle.close()


if __name__ == "__main__":
    sys.exit(main())
