"""Exercise placement under temporary XDG roots, with all systemctl calls mocked."""

from pathlib import Path
import fcntl
import os
import shutil
import subprocess
import sys
import tarfile
from tempfile import TemporaryDirectory
from unittest import TestCase, main
from unittest.mock import patch
import xml.etree.ElementTree as ET

import install
import release
from linux.session import select_session


class SetupTests(TestCase):
    def setUp(self):
        directory = TemporaryDirectory(prefix="nagori test ")
        self.addCleanup(directory.cleanup)
        self.home = Path(directory.name)
        self.layout = install.Layout(
            self.home, self.home / "data", self.home / "config"
        )
        self.root = self.layout.root
        self.layout.data.mkdir()
        mock = patch.object(install, "systemctl")
        self.control = mock.start()
        self.addCleanup(mock.stop)
        self.control.return_value = subprocess.CompletedProcess([], 0, stdout="active")
        self.source = self.home / "archive"
        for name in (
            "LICENSE",
            "README.md",
            "install.sh",
            "nagori",
            "docs/USAGE.md",
            "packaging/install.py",
        ):
            dest = self.source / name
            dest.parent.mkdir(exist_ok=True)
            shutil.copy(install.ROOT / name, dest)
        shutil.copytree(
            install.ROOT / "packaging/linux", self.source / "packaging/linux"
        )
        (self.source / "desktop").mkdir()
        for name in install.PAYLOAD:
            if name.startswith("desktop/"):
                shutil.copy(install.ROOT / name, self.source / name)
        (self.source / "THIRD-PARTY.txt").touch()
        (self.source / "bin").mkdir()
        for binary in ("nagori", "nagorid"):
            (self.source / "bin" / binary).touch()

    def transaction(self, service=False, remove=False):
        owned = self.layout.inspect()
        with TemporaryDirectory(dir=self.layout.data) as tmp:
            work = Path(tmp)
            entries = {}
            if not remove:
                entries = self.layout.plan(self.source, sys.executable, service, owned)
                install.stage(self.source, work / "app", self.layout, entries)
            install.apply(self.layout, owned, entries, work)

    def test_viewer_upgrade_private_data_and_removal(self):
        history = self.layout.data / "nagori/nagori.db"
        history.parent.mkdir()
        history.write_bytes(b"untouched")
        self.transaction()
        self.assertTrue(os.access(self.layout.files["viewer"], os.X_OK))
        self.assertNotIn("service", self.layout.inspect())
        (self.source / "desktop/main.py").write_text("# new module")
        self.transaction()
        self.assertEqual((self.root / "desktop/main.py").read_text(), "# new module")
        self.transaction(remove=True)
        self.assertFalse(self.root.exists())
        self.assertTrue(all(not p.exists() for p in self.layout.files.values()))
        self.assertEqual(history.read_bytes(), b"untouched")
        self.control.assert_not_called()

    def test_unit_desktop_and_icon(self):
        self.transaction(service=True)
        files = self.layout.files
        self.control.assert_any_call("enable", "--now", install.UNIT)
        self.assertIn(str(files["viewer"]), files["desktop"].read_text())
        self.assertIn(
            str(self.root / "packaging/linux/session.py"), files["service"].read_text()
        )
        for directive in ("UMask=0077", "NoNewPrivileges=yes", "LimitCORE=0"):
            self.assertIn(directive, files["service"].read_text())
        for key in ("setup", "viewer", "cli"):
            self.assertIn(str(self.layout.data), files[key].read_text())
            subprocess.run(["sh", "-n", files[key]], check=True)
        ET.parse(files["icon"])
        if shutil.which("desktop-file-validate"):
            subprocess.run(["desktop-file-validate", files["desktop"]], check=True)
        self.transaction(service=True)
        self.control.assert_any_call("stop", install.UNIT)
        self.control.assert_any_call("start", install.UNIT)
        self.transaction(remove=True)
        self.control.assert_any_call("disable", "--now", install.UNIT)

    def test_refuse_conflict_or_modified_payload(self):
        path = self.layout.files["desktop"]
        path.parent.mkdir()
        path.write_text("another app")
        with self.assertRaises(ValueError):
            self.transaction()
        self.assertEqual(path.read_text(), "another app")
        path.unlink()
        self.transaction()
        (self.root / "user-file").touch()
        with self.assertRaises(ValueError):
            self.transaction(remove=True)
        (self.root / "user-file").unlink()
        path.write_text("user changes")
        with self.assertRaises(ValueError):
            self.transaction()
        self.assertEqual(path.read_text(), "user changes")

    def test_rollback_on_enable_failure(self):
        self.transaction()
        record = self.layout.inspect()

        def failure(action, *args, **kwargs):
            if action == "enable":
                raise subprocess.CalledProcessError(1, ["systemctl"])
            return subprocess.CompletedProcess([], 0)

        self.control.side_effect = failure
        with self.assertRaises(subprocess.CalledProcessError):
            self.transaction(service=True)
        self.assertEqual(self.layout.inspect(), record)
        self.assertFalse(self.layout.files["service"].exists())

    def test_other_collectors(self):
        path = self.layout.data / "nagori/nagori.db.lock"
        path.parent.mkdir()
        with path.open("wb") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            self.assertFalse(install.collector_mode(False, False, self.layout.data))
        self.control.assert_not_called()
        with patch.object(install.shutil, "which", return_value="/usr/bin/example"):
            self.assertFalse(install.collector_mode(False, False, self.layout.data))
        self.control.assert_any_call(
            "is-active", "--quiet", "nagori.service", check=False
        )

    def test_fresh_collector_and_unmanaged_unit(self):
        def absent(action, *args, **kwargs):
            if action == "show":
                return subprocess.CompletedProcess([], 0, stdout=state)
            return subprocess.CompletedProcess([], 1)

        self.control.side_effect = absent
        with patch.object(install.shutil, "which", return_value="/usr/bin/example"):
            state = "not-found"
            self.assertTrue(install.collector_mode(False, False, self.layout.data))
            state = "loaded"
            with self.assertRaises(ValueError):
                install.collector_mode(False, False, self.layout.data)

    def test_payload_is_private_and_allowlisted(self):
        (self.source / "desktop/private.py").touch()
        self.transaction()
        self.assertFalse((self.root / "desktop/private.py").exists())
        self.assertEqual((self.root / "bin/nagorid").stat().st_mode & 0o777, 0o700)
        self.assertEqual((self.root / "desktop/main.py").stat().st_mode & 0o777, 0o600)
        module = self.source / "desktop/main.py"
        module.unlink()
        module.symlink_to(self.source / "desktop/private.py")
        with self.assertRaises(ValueError):
            self.transaction()

    def test_release_rejects_private_files_and_paths(self):
        archive = self.home / "test.tar"
        for name in ("desktop/local.py", "desktop/main.py"):
            with self.subTest(name=name):
                file = self.source / name
                file.write_text(str(install.ROOT))
                with tarfile.open(archive, "w") as tar:
                    entry = tarfile.TarInfo(f"nagori/{name}")
                    entry.size = file.stat().st_size
                    with file.open("rb") as stream:
                        tar.addfile(entry, stream)
                with tarfile.open(archive) as tar:
                    with self.assertRaisesRegex(
                        ValueError, "Unexpected archive member|Build-machine path"
                    ):
                        release.check_archive(tar, "nagori")

    def test_session_selection(self):
        active = {"instance": "a", "wl_socket": "wayland-1"}
        second = {"instance": "b", "wl_socket": "wayland-2"}
        self.assertEqual(
            select_session([active], {"HYPRLAND_INSTANCE_SIGNATURE": "old"}),
            ("a", "wayland-1"),
        )
        self.assertIsNone(select_session([active, second], {}))
        self.assertEqual(
            select_session([active, second], {"HYPRLAND_INSTANCE_SIGNATURE": "b"}),
            ("b", "wayland-2"),
        )
        self.assertIsNone(
            select_session([{"instance": "../invalid", "wl_socket": "a"}], {})
        )


if __name__ == "__main__":
    main()
