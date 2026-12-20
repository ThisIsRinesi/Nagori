"""Viewer choices only. Never store dates, application names or reports."""

import json
import os
from tempfile import NamedTemporaryFile
from PySide6.QtCore import QLockFile

from history import PERIODS


MOSAIC_STYLES = ("Tiles", "Stained Glass")


class Preferences:
    def __init__(self, path, views):
        self.path = path
        self.views = views

    def valid(self, key, value):
        if key == "mosaic_style":
            return value in MOSAIC_STYLES
        if key == "start_period":
            return isinstance(value, str) and value in PERIODS
        if key == "start_view":
            return isinstance(value, str) and (not value or value in self.views)
        if key == "view":
            return isinstance(value, str) and value in self.views
        return (
            key in ("zen_sites", "smooth_switches", "reduce_motion", "builtin_colors")
            and type(value) is bool
        )

    def read(self):
        try:
            if not self.path.is_file() or self.path.stat().st_size > 8192:
                return {}
            data = json.loads(self.path.read_bytes())
            if not isinstance(data, dict) or data.get("version") != 1:
                return {}
            if data.get("replay_style") == "Stained Glass":
                data.setdefault("mosaic_style", "Stained Glass")
            return {k: v for k, v in data.items() if self.valid(k, v)}
        except (ValueError, OSError, RecursionError):
            return {}

    def save(self, key, value):
        if not self.valid(key, value):
            return False
        temporary = None
        try:
            self.path.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
            lock = QLockFile(str(self.path) + ".lock")
            if not lock.tryLock(50):
                return False
            try:
                data = {"version": 1, **self.read(), key: value}
                with NamedTemporaryFile(
                    mode="w", dir=self.path.parent, delete=False
                ) as file:
                    temporary = file.name
                    json.dump(data, file, indent=2)
                    file.flush()
                    os.fsync(file.fileno())
                os.replace(temporary, self.path)
                temporary = None
            finally:
                lock.unlock()
        except OSError:
            return False
        finally:
            if temporary:
                try:
                    os.unlink(temporary)
                except OSError:
                    pass
        return True
