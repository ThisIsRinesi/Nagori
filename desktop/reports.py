"""Small in-memory day cache and cancellable, read-only background requests."""

from collections import OrderedDict
from datetime import date, timedelta
from time import monotonic
from PySide6.QtCore import QProcess, QTimer


class Request:
    def __init__(self, owner):
        self.owner = owner
        self.running = None

    def stop(self):
        if self.running:
            process, self.running = self.running, None
            process.blockSignals(True)
            process.kill()
            process.waitForFinished(500)
            process.deleteLater()

    def start(self, first, last, done):
        self.stop()
        p = self.running = QProcess(self.owner)

        def finish(ok=False):
            if self.running is p:
                raw = bytes(p.readAllStandardOutput()) if ok else None
                self.stop()
                done(raw)

        p.finished.connect(lambda code, status: finish(code == 0))
        p.errorOccurred.connect(lambda _: finish())
        timeout = QTimer(p, singleShot=True, interval=30000)
        timeout.timeout.connect(finish)
        timeout.start()
        p.start(str(self.owner.args.backend), self.owner.flow_args(first, last))


class Days:
    # Cache serialized output so widget state never leaks between visits.
    LIMIT = 8 * 1024 * 1024

    def __init__(self, owner):
        self.owner = owner
        self.cache = OrderedDict()
        self.request = Request(owner)
        self.delay = QTimer(owner, singleShot=True, interval=180)
        self.delay.timeout.connect(self.prefetch)
        self.pending = []

    def cancel(self):
        self.delay.stop()
        self.request.stop()
        self.pending.clear()

    def clear(self):
        self.cancel()
        self.cache.clear()

    def key(self, day):
        args = self.owner.args
        try:
            stat = args.database.stat()
        except OSError:
            return None
        try:
            config = args.config.stat().st_mtime_ns
        except FileNotFoundError:
            config = None
        except OSError:
            return None
        return (day, self.owner.zen_sites, stat.st_dev, stat.st_ino, config)

    def get(self, day):
        key = self.key(day)
        if key in self.cache:
            expires, raw = self.cache.pop(key)
            if monotonic() < expires:
                self.cache[key] = (expires, raw)
                return raw
        return None

    def put(self, day, raw):
        key = self.key(day)
        if key and raw and len(raw) <= self.LIMIT:
            self.cache.pop(key, None)
            self.cache[key] = (monotonic() + (15 if day == date.today() else 300), raw)
            while (
                len(self.cache) > 9
                or sum(len(row[1]) for row in self.cache.values()) > self.LIMIT
            ):
                self.cache.popitem(last=False)

    def schedule(self, day, direction):
        self.cancel()
        if self.key(day) is None:
            return
        offsets = (1, -1) if direction > 0 else (-1, 1)
        self.pending = [
            day + timedelta(days=i)
            for i in offsets
            if date.min.toordinal() <= day.toordinal() + i <= date.today().toordinal()
        ]
        self.delay.start()

    def prefetch(self):
        if not self.owner.isVisible() or self.owner.reader:
            return
        while self.pending:
            day = self.pending.pop(0)
            key = self.key(day)
            if not key or self.get(day):
                continue

            def received(raw):
                if self.key(day) == key:
                    self.put(day, raw)
                if self.pending:
                    self.delay.start()

            self.request.start(day, day, received)
            break
