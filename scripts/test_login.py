#!/usr/bin/env python3
"""Starting hidden at login, before the desktop's tray is ready (Xvfb only).

Autostart runs `file-minnow gui --hidden` while the panel is still loading, so
the tray host often appears a few seconds later. The window must stay hidden
until then, use the tray once it is there, and close to it. Without a tray the
window is shown after a wait, so the application stays reachable.

Run: python3 scripts/test_login.py --xvfb /path/to/Xvfb [--binary ...]
"""
import argparse
import json
import os
from pathlib import Path
import select
import socket
import subprocess
import sys
import tempfile
import time

parser = argparse.ArgumentParser()
parser.add_argument('--xvfb', default='Xvfb')
parser.add_argument('--binary', default='target/debug/file-minnow')
parser.add_argument('--output', default='artifacts/ui-login')
parser.add_argument('--tray-wait', type=float, default=30, help='Seconds the application waits for a tray (ui.rs TRAY_WAIT)')
args = parser.parse_args()
if os.environ.get('MINNOW_PRIVATE_TEST_SESSION') != '1':
    with tempfile.TemporaryDirectory(prefix='minnow-private-session-', ignore_cleanup_errors=True) as isolated:
        private_env = os.environ.copy()
        for name, folder in [('XDG_RUNTIME_DIR', 'runtime'), ('XDG_CONFIG_HOME', 'config'), ('XDG_DATA_HOME', 'data'), ('XDG_CACHE_HOME', 'cache')]:
            path = Path(isolated) / folder
            path.mkdir(mode=0o700)
            private_env[name] = str(path)
        private_env.update(MINNOW_PRIVATE_TEST_SESSION='1', GIO_USE_VFS='local', GTK_USE_PORTAL='0', GVFS_DISABLE_FUSE='1', GSETTINGS_BACKEND='memory')
        private_env.pop('SESSION_MANAGER', None)
        result = subprocess.run(['dbus-run-session', '--', sys.executable, __file__, *sys.argv[1:]], env=private_env)
        raise SystemExit(result.returncode)

output = Path(args.output).resolve()
output.mkdir(parents=True, exist_ok=True)
binary = str(Path(args.binary).resolve())
read_fd, write_fd = os.pipe()
with (output / 'xvfb.log').open('wb') as xvfb_log:
    display = subprocess.Popen([args.xvfb, '-displayfd', str(write_fd), '-screen', '0', '1280x800x24', '-nolisten', 'tcp'], pass_fds=(write_fd,), stdout=xvfb_log, stderr=xvfb_log)
os.close(write_fd)
children = []
results = {}


def start(command, env, log=None):
    child = subprocess.Popen(command, env=env, stdout=log or subprocess.PIPE, stderr=log, text=log is None)
    children.append(child)
    return child


def stop(child):
    if child.poll() is None:
        child.terminate()
        try:
            child.wait(5)
        except subprocess.TimeoutExpired:
            child.kill()
            child.wait()


try:
    if not select.select([read_fd], [], [], 10)[0]:
        raise RuntimeError('Virtual display did not start')
    number = os.read(read_fd, 80).decode().strip()
    env = os.environ.copy()
    env.update(DISPLAY=f':{number}', XDG_SESSION_TYPE='x11', LIBGL_ALWAYS_SOFTWARE='1')
    env.pop('WAYLAND_DISPLAY', None)
    subprocess.run(['dbus-update-activation-environment', 'DISPLAY=' + env['DISPLAY'], 'XDG_SESSION_TYPE=x11'], env=env, check=True)

    def fixture(name):
        child = start([sys.executable, str(Path(__file__).with_name(name))], env)
        if not select.select([child.stdout], [], [], 5)[0] or child.stdout.readline().strip() != 'ready':
            raise RuntimeError(f'{name} failed to start')
        return child

    fixture('portal_fixture.py')

    class Session:
        """One run of the application, started as the autostart entry does."""

        def __init__(self, name, base, *options):
            self.files, self.cache = base / name / 'files', base / name / 'cache'
            self.files.mkdir(parents=True)
            self.cache.mkdir()
            (self.files / 'invoice.pdf').write_text('fixture')
            paths = json.loads(subprocess.check_output([binary, '--data-dir', str(self.cache), 'paths'], text=True))
            Path(paths['settings']).write_text(json.dumps({'ui': {'global_shortcut': '', 'tray_enabled': True, 'close_to_tray': True}}))
            self.socket = paths['ui_socket']
            with (output / f'{name}.log').open('wb') as log:
                self.app = start([binary, '--data-dir', str(self.cache), 'gui', *options, '--root', str(self.files)], env, log)
            self.started = time.monotonic()

        def state(self, action='status', **values):
            with socket.socket(socket.AF_UNIX) as client:
                client.settimeout(5)
                client.connect(self.socket)
                client.sendall(json.dumps({'action': action, **values}).encode() + b'\n')
                with client.makefile('rb') as response:
                    return json.loads(response.readline())

        def windows(self):
            """Main windows on the screen, as the X server sees them."""
            found = subprocess.run(['xdotool', 'search', '--onlyvisible', '--name', '^File Minnow$'], env=env, capture_output=True, text=True)
            return found.stdout.split()

        def wait(self, predicate, what, seconds=8):
            deadline = time.monotonic() + seconds
            while True:
                if self.app.poll() is not None:
                    raise AssertionError(f'{what}: the application quit ({self.app.returncode})')
                try:
                    if predicate():
                        return
                except (OSError, ValueError):
                    pass
                if time.monotonic() > deadline:
                    raise AssertionError(what)
                time.sleep(.02)

        def never_shown(self, seconds):
            """Watches the screen; the window must not even flash."""
            deadline = time.monotonic() + seconds
            while time.monotonic() < deadline:
                assert self.app.poll() is None, f'the application quit ({self.app.returncode})'
                assert not self.windows(), f'the window appeared {time.monotonic() - self.started:.1f} s after a hidden start'
                time.sleep(.01)

        def close(self):
            """Escape in the window, like the user."""
            window = self.windows()[0]
            subprocess.run(['xdotool', 'windowfocus', '--sync', window], env=env, check=True, timeout=10)
            subprocess.run(['xdotool', 'key', 'Escape'], env=env, check=True, timeout=10)

    def closes_to_tray(session):
        session.state('show')
        session.wait(lambda: session.windows(), 'shown on request')
        session.close()
        session.wait(lambda: not session.windows(), 'Escape hides the window')
        time.sleep(.5)
        assert session.app.poll() is None, 'Escape quit the application instead of hiding it'

    def late_tray(base):
        session = Session('late-tray', base, '--hidden')
        session.never_shown(3)
        tray = fixture('tray_fixture.py')
        try:
            session.wait(lambda: session.state()['tray_available'], 'the tray is used once it appears')
            session.never_shown(1)
            closes_to_tray(session)
        finally:
            stop(session.app)
            stop(tray)

    def opened_before_tray(base):
        # Opened and closed by the user while the panel is still loading.
        session = Session('opened-before-tray', base, '--hidden')
        session.never_shown(1)
        closes_to_tray(session)
        # A window in use stays open when the tray appears.
        session.state('show')
        session.wait(lambda: session.windows(), 'shown again')
        tray = fixture('tray_fixture.py')
        try:
            session.wait(lambda: session.state()['tray_available'], 'the tray is used once it appears')
            time.sleep(.5)
            assert session.windows(), 'the window in use was hidden when the tray appeared'
        finally:
            stop(session.app)
            stop(tray)

    def tray_ready(base):
        tray = fixture('tray_fixture.py')
        try:
            session = Session('tray-ready', base, '--hidden')
            session.wait(lambda: session.state()['tray_available'], 'tray registration')
            session.never_shown(1)
            # Started hidden again (a restored session and the autostart
            # entry together): the running one stays hidden.
            subprocess.run([binary, '--data-dir', str(session.cache), 'gui', '--hidden'], env=env, check=True, timeout=10)
            session.never_shown(1)
            # The panel restarts: the icon goes and comes back, nothing pops up.
            stop(tray)
            session.wait(lambda: not session.state()['tray_available'], 'the tray is gone')
            session.never_shown(1)
            tray = fixture('tray_fixture.py')
            session.wait(lambda: session.state()['tray_available'], 'the tray is back')
            session.never_shown(1)
            closes_to_tray(session)
            stop(session.app)
        finally:
            stop(tray)

    def no_tray(base):
        # Started from the menu: shown at once, and closing it quits.
        session = Session('no-tray-visible', base)
        session.wait(lambda: session.windows(), 'the window opens')
        time.sleep(.5)
        session.close()
        session.app.wait(timeout=8)
        assert session.app.returncode == 0
        # What closing saves is read before the window is gone.
        saved = json.loads((session.cache / 'window.json').read_text())
        assert len(saved['columns']) > 5 and max(saved['columns']) > 100, f'column widths lost on closing: {saved["columns"]}'
        # Started hidden: shown after the wait, or it could not be reached.
        session = Session('no-tray-hidden', base, '--hidden')
        session.never_shown(args.tray_wait - 5)
        session.wait(lambda: session.windows(), 'the window is shown when no tray appears', 15)
        time.sleep(.5)
        session.close()
        session.app.wait(timeout=8)
        assert session.app.returncode == 0

    with tempfile.TemporaryDirectory(prefix='file-minnow-login-') as temp:
        for check in [late_tray, opened_before_tray, tray_ready, no_tray]:
            try:
                check(Path(temp))
                results[check.__name__] = True
            except (AssertionError, subprocess.SubprocessError, OSError) as error:
                results[check.__name__] = f'FAILED: {error}'
            # Leave nothing behind for the next check.
            for child in children[1:]:
                stop(child)
    (output / 'result.json').write_text(json.dumps({'binary': binary, **results}, indent=2) + '\n')
    print(json.dumps(results, indent=2))
    if any(value is not True for value in results.values()):
        raise SystemExit(1)
finally:
    for child in reversed(children):
        stop(child)
    display.terminate()
    display.wait(5)
