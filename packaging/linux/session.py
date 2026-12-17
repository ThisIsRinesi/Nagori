"""Follow Hyprland across logins without persisting a compositor signature."""

import json
import os
from pathlib import Path
import signal
import subprocess
import sys
from threading import Event

ROOT = Path(__file__).resolve().parents[2]


def select_session(instances, env):
    # A user manager can outlive a compositor. Use its preferred session only
    # while it is still present. Never guess between multiple active sessions.
    sessions = []
    for instance in instances:
        signature = instance.get("instance")
        display = instance.get("wl_socket")
        if not all(
            isinstance(v, str) and v and "/" not in v and v not in (".", "..")
            for v in (signature, display)
        ):
            continue
        session = (signature, display)
        if signature == env.get("HYPRLAND_INSTANCE_SIGNATURE"):
            return session
        sessions.append(session)
    return sessions[0] if len(sessions) == 1 else None


def current():
    try:
        raw = subprocess.check_output(
            ["hyprctl", "-j", "instances"],
            text=True,
            stderr=subprocess.DEVNULL,
            timeout=3,
        )
        instances = json.loads(raw)
        if isinstance(instances, list):
            return select_session(
                [i for i in instances if isinstance(i, dict)], os.environ
            )
    except (subprocess.SubprocessError, ValueError):
        # Some hyprctl versions emit incomplete JSON before login.
        pass
    return None


def main():
    stop = Event()
    for sig in (signal.SIGINT, signal.SIGTERM):
        signal.signal(sig, lambda *_: stop.set())
    while not stop.is_set():
        session = current()
        if not session:
            stop.wait(4)
            continue
        signature, display = session
        env = dict(
            os.environ, HYPRLAND_INSTANCE_SIGNATURE=signature, WAYLAND_DISPLAY=display
        )
        socket = Path(env["XDG_RUNTIME_DIR"]) / "hypr" / signature / ".socket2.sock"
        if not socket.is_socket():
            stop.wait(2)
            continue
        print("Starting Nagori in the active Hyprland session", flush=True)
        with subprocess.Popen([ROOT / "bin/nagorid"], env=env) as child:
            try:
                while not stop.wait(3):
                    if child.poll() is not None:
                        return child.returncode or 1
                    if not socket.is_socket() and current() != session:
                        break
            finally:
                if child.poll() is None:
                    child.terminate()
                    try:
                        child.wait(timeout=8)
                    except subprocess.TimeoutExpired:
                        child.kill()
    return 0


if __name__ == "__main__":
    sys.exit(main())
