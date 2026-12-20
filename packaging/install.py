"""Install the standalone Nagori release for one desktop user."""

import argparse
import fcntl
import hashlib
import json
import os
from pathlib import Path
import shlex
import shutil
import subprocess
import sys
from tempfile import TemporaryDirectory

ROOT = Path(__file__).resolve().parent.parent
APP_ID = "io.github.ThisIsRinesi.Nagori"
UNIT = "nagorid.service"
RECEIPT = ".nagori-install.json"
PAYLOAD = (
    "nagori",
    "install.sh",
    "README.md",
    "LICENSE",
    "THIRD-PARTY.txt",
    "docs/USAGE.md",
    "bin/nagori",
    "bin/nagorid",
    "packaging/install.py",
    "packaging/linux/session.py",
    "packaging/linux/nagori.svg",
    "packaging/linux/nagori.desktop",
    "packaging/linux/nagorid.service",
    "desktop/bloom.py",
    "desktop/botany.py",
    "desktop/connections.py",
    "desktop/history.py",
    "desktop/keepsake.py",
    "desktop/memories.py",
    "desktop/postcard.py",
    "desktop/calendar_view.py",
    "desktop/preferences.py",
    "desktop/reports.py",
    "desktop/settings_panel.py",
    "desktop/shelf.py",
    "desktop/main.py",
    "desktop/motion.py",
    "desktop/glass.py",
    "desktop/record.py",
    "desktop/replay.py",
    "desktop/sky.py",
    "desktop/theme.py",
    "desktop/timeline.py",
    "desktop/transport.py",
    "desktop/views.py",
)


def systemctl(*args, check=True):
    return subprocess.run(
        ["systemctl", "--user", *args],
        text=True,
        stdout=subprocess.PIPE,
        check=check,
        timeout=35,
    )


def in_use(database):
    try:
        with Path(str(database.resolve()) + ".lock").open("rb") as lock:
            fcntl.flock(lock, fcntl.LOCK_SH | fcntl.LOCK_NB)
    except FileNotFoundError:
        return False
    except BlockingIOError:
        return True
    return False


def collector_mode(viewer_only, previous, data):
    if viewer_only:
        if previous:
            raise ValueError(
                "Uninstall the managed collector before switching to viewer-only mode."
            )
        return False
    if not previous and in_use(data / "nagori/nagori.db"):
        print(
            "A collector already owns the database. Keeping it and installing the viewer only."
        )
        return False
    for command in ("systemctl", "hyprctl", "loginctl"):
        if not shutil.which(command):
            raise ValueError(
                f"Missing {command}. Recording needs Hyprland and systemd. Use --viewer-only to skip recording."
            )
    systemctl("show", "--property=Version", "--value")
    if not previous:
        for name in ("nagori.service", UNIT):
            if (
                systemctl("is-active", "--quiet", name, check=False).returncode == 0
                or systemctl("is-enabled", "--quiet", name, check=False).returncode == 0
            ):
                print(f"Keeping the existing {name}. Installing the viewer only.")
                return False
        state = systemctl(
            "show", UNIT, "--property=LoadState", "--value", check=False
        ).stdout.strip()
        if state != "not-found":
            raise ValueError(
                f"An unmanaged {UNIT} exists. Use --viewer-only to keep it."
            )
    if not shutil.which("pactl"):
        print("Optional pactl was not found. Background audio will be unavailable.")
    return True


def desktop_quote(path):
    value = str(path).replace("%", "%%")
    for ch in ("\\", '"', "`", "$"):
        value = value.replace(ch, "\\" + ch)
    return '"' + value.replace("\\", "\\\\") + '"'


def unit_quote(path):
    return (
        '"'
        + str(path).replace("\\", "\\\\").replace('"', '\\"').replace("%", "%%")
        + '"'
    )


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def inventory(root):
    result = {}
    for file in root.rglob("*"):
        if file.is_symlink():
            raise ValueError(f"Unexpected symbolic link in {root}")
        if file.is_file() and file != root / RECEIPT:
            result[str(file.relative_to(root))] = digest(file)
    return result


class Layout:
    def __init__(self, home, data, config):
        for path in (home, data, config):
            if not path.is_absolute() or any(ch in str(path) for ch in "\n\r\t"):
                raise ValueError(
                    "Use absolute HOME and XDG paths without control characters."
                )
        self.data = data
        self.config = config
        self.root = data / "nagori-standalone"
        self.bin = home / ".local/bin"
        self.files = {
            "viewer": self.bin / "nagori-viewer",
            "cli": self.bin / "nagori-cli",
            "setup": self.bin / "nagori-setup",
            "desktop": data / "applications" / f"{APP_ID}.desktop",
            "icon": data / "icons/hicolor/scalable/apps" / f"{APP_ID}.svg",
            "service": config / "systemd/user" / UNIT,
        }

    def inspect(self):
        if not os.path.lexists(self.root):
            return {}
        receipt = self.root / RECEIPT
        if self.root.is_symlink() or not receipt.is_file() or receipt.is_symlink():
            raise ValueError(
                f"Refusing to replace an unowned installation at {self.root}"
            )
        record = json.loads(receipt.read_text())
        if record.get("app") != APP_ID or inventory(self.root) != record.get("payload"):
            raise ValueError(
                f"Installation contents changed. Inspect {self.root} before continuing."
            )
        owned = record["entries"]
        for key, meta in owned.items():
            path = self.files.get(key)
            if (
                not path
                or str(path) != meta["path"]
                or path.is_symlink()
                or not path.is_file()
                or digest(path) != meta["sha256"]
            ):
                raise ValueError(
                    f"Installed file changed or moved. Inspect {path} before continuing."
                )
        return owned

    def entries(self, source, python, service):
        assets = source / "packaging/linux"

        def wrapper(*cmd):
            command = shlex.join(
                [
                    "env",
                    f"XDG_DATA_HOME={self.data}",
                    f"XDG_CONFIG_HOME={self.config}",
                    *map(str, cmd),
                ]
            )
            return f'#!/bin/sh\nexec {command} "$@"\n'.encode()

        desktop = (
            (assets / "nagori.desktop")
            .read_text()
            .replace("@VIEWER@", desktop_quote(self.files["viewer"]))
        )
        entries = {
            "viewer": wrapper(
                f"NAGORI_PYTHON={python}",
                self.root / "nagori",
            ),
            "cli": wrapper(self.root / "bin/nagori"),
            "setup": wrapper(python, "-B", self.root / "packaging/install.py"),
            "desktop": desktop.encode(),
            "icon": (assets / "nagori.svg").read_bytes(),
        }
        if service:
            command = (
                unit_quote(python)
                + " -I -B "
                + unit_quote(self.root / "packaging/linux/session.py")
            )
            entries["service"] = (
                (assets / UNIT)
                .read_text()
                .replace("@COMMAND@", command)
                .replace(
                    "@DIRECTORIES@",
                    unit_quote(f"XDG_DATA_HOME={self.data}")
                    + " "
                    + unit_quote(f"XDG_CONFIG_HOME={self.config}"),
                )
                .encode()
            )
        return entries

    def plan(self, source, python, service, owned):
        entries = self.entries(source, python, service)
        for key in entries.keys() - owned.keys():
            if os.path.lexists(self.files[key]):
                raise ValueError(f"Refusing to overwrite {self.files[key]}")
        return entries


def stage(source, stage_dir, layout, entries):
    for file in PAYLOAD:
        target = stage_dir / file
        target.parent.mkdir(parents=True, exist_ok=True)
        if (source / file).is_symlink() or not (source / file).is_file():
            raise ValueError(f"Expected a regular file at {file}")
        shutil.copy(source / file, target)
        target.chmod(
            0o700
            if file in ("nagori", "install.sh", "bin/nagori", "bin/nagorid")
            else 0o600
        )
    metadata = {
        key: {"path": str(layout.files[key]), "sha256": hashlib.sha256(raw).hexdigest()}
        for key, raw in entries.items()
    }
    record = {"app": APP_ID, "payload": inventory(stage_dir), "entries": metadata}
    (stage_dir / RECEIPT).write_text(json.dumps(record, indent=2) + "\n")


def publish_file(path, content, mode):
    path.parent.mkdir(parents=True, exist_ok=True)
    with TemporaryDirectory(dir=path.parent) as tmp:
        staged = Path(tmp) / "new"
        staged.write_bytes(content)
        staged.chmod(mode)
        staged.replace(path)


def apply(layout, owned, entries, staging):
    """Publish only checked paths and restore the old installation on failure."""
    previous = "service" in owned
    service = "service" in entries
    old = staging / "old"
    saved = {
        key: (layout.files[key].read_bytes(), layout.files[key].stat().st_mode & 0o777)
        for key in owned
    }
    changed = []
    was_active = (
        previous
        and systemctl("is-active", "--quiet", UNIT, check=False).returncode == 0
    )
    was_enabled = (
        previous
        and systemctl("is-enabled", "--quiet", UNIT, check=False).returncode == 0
    )
    if previous:
        if not service:
            systemctl("disable", "--now", UNIT)
        elif was_active:
            systemctl("stop", UNIT)
    try:
        if owned:
            layout.root.rename(old)
        if entries:
            (staging / "app").rename(layout.root)
        for key in sorted(owned.keys() | entries.keys()):
            path = layout.files[key]
            if key in entries:
                publish_file(
                    path, entries[key], 0o755 if path.parent == layout.bin else 0o644
                )
            else:
                path.unlink()
            changed.append(key)
        if service or previous:
            systemctl("daemon-reload")
            if service:
                if not previous:
                    systemctl("enable", "--now", UNIT)
                elif was_active:
                    systemctl("start", UNIT)
    except BaseException:
        if service and not previous and "service" in changed:
            systemctl("disable", "--now", UNIT, check=False)
        for key in reversed(changed):
            if key in saved:
                publish_file(layout.files[key], *saved[key])
            else:
                layout.files[key].unlink(missing_ok=True)
        if entries and not (staging / "app").exists():
            layout.root.rename(staging / "app")
        if old.exists():
            old.rename(layout.root)
        if service or previous:
            systemctl("daemon-reload", check=False)
            if was_enabled:
                systemctl("enable", UNIT, check=False)
            if was_active:
                systemctl("start", UNIT, check=False)
        raise


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--viewer-only", action="store_true", help="Skip collector setup")
    mode.add_argument(
        "--uninstall",
        action="store_true",
        help="Remove this installation and keep history and settings",
    )
    mode.add_argument(
        "--status",
        action="store_true",
        help="Show installed components and collector state",
    )
    parser.add_argument(
        "--yes", action="store_true", help="Confirm collector startup without prompting"
    )
    args = parser.parse_args()
    if os.geteuid() == 0:
        raise ValueError("Run as your desktop user, without sudo.")
    os.umask(0o077)
    home = Path.home()
    data = Path(os.getenv("XDG_DATA_HOME") or home / ".local/share")
    config = Path(os.getenv("XDG_CONFIG_HOME") or home / ".config")
    layout = Layout(home, data, config)
    owned = layout.inspect()
    previous = "service" in owned
    if args.status:
        if not owned:
            print("No standalone installation found.")
            return
        print(layout.root)
        if previous:
            print(systemctl("status", UNIT, "--no-pager", check=False).stdout)
        else:
            print("Viewer only. No collector managed by this installer.")
        return
    if args.uninstall:
        if not owned:
            raise ValueError("No standalone installation found.")
        with TemporaryDirectory(dir=data) as tmp:
            apply(layout, owned, {}, Path(tmp))
        print("Removed Nagori. History and settings were preserved.")
        return
    if ROOT == layout.root:
        raise ValueError("To upgrade, run ./install.sh from a newly extracted release.")
    if sys.version_info < (3, 10):
        raise ValueError("Python 3.10 or newer is required.")
    try:
        from PySide6 import __version_info__ as version
        from PySide6 import QtWidgets
    except ImportError as exc:
        raise ValueError(
            f"PySide6 and its Qt libraries are required. On Arch install pyside6. Set NAGORI_PYTHON to select another interpreter. ({exc})"
        ) from exc
    if version[:2] < (6, 8) or not QtWidgets.QApplication:
        raise ValueError("PySide6 6.8 or newer is required.")
    service = collector_mode(args.viewer_only, previous, data)
    entries = layout.plan(ROOT, sys.executable, service, owned)
    if service and not previous:
        print(
            "Nagori will start recording in Hyprland and at future logins. It stores activity locally and can migrate an existing database.\nBrowser domain capture defaults to on when available. See docs/USAGE.md for privacy controls."
        )
        if not args.yes and (
            not sys.stdin.isatty()
            or input("Enable recording? [y/N] ").strip().lower() not in ("y", "yes")
        ):
            raise ValueError(
                "Cancelled. Run ./install.sh --viewer-only to skip recording."
            )
    data.mkdir(parents=True, exist_ok=True)
    with TemporaryDirectory(dir=data) as tmp:
        folder = Path(tmp)
        source = ROOT
        if (ROOT / "Cargo.toml").is_file():
            import release

            source = folder / "release"
            release.assemble(release.build(), source)
        stage(source, folder / "app", layout, entries)
        for binary in ("nagori", "nagorid"):
            subprocess.run([folder / "app/bin" / binary, "--version"], check=True)
        apply(layout, owned, entries, folder)
    print(f"Launch Nagori from the app menu or run {layout.files['viewer']}")
    if service:
        print(
            "Collector configured for Hyprland. Check it with systemctl --user status nagorid.service"
        )
    print(f"Remove with {layout.files['setup']} --uninstall")


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, subprocess.SubprocessError, EOFError) as exc:
        sys.exit(f"Nagori setup failed. {exc}")
