"""Small in-memory period cache and cancellable, read-only background requests."""

from collections import OrderedDict
import json
from datetime import date
from time import monotonic

from PySide6.QtCore import QProcess, QTimer

from history import History, PERIODS, period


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
        self.delay = QTimer(owner, singleShot=True, interval=90)
        self.delay.timeout.connect(self.prefetch)
        self.pending = []
        self.neighbors = {}

    def cancel(self):
        self.delay.stop()
        self.request.stop()
        self.pending.clear()
        self.neighbors.clear()

    def clear(self):
        self.cancel()
        self.cache.clear()

    def key(self, day, span=1):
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
        return (day, span, tuple(self.owner.report_options()), stat.st_dev, stat.st_ino, config)

    def get(self, day, span=1):
        key = self.key(day, span)
        if key in self.cache:
            expires, raw = self.cache.pop(key)
            if monotonic() < expires:
                self.cache[key] = (expires, raw)
                return raw
        return None

    def put(self, day, raw, span=1):
        key = self.key(day, span)
        if key and raw and len(raw) <= self.LIMIT:
            self.cache.pop(key, None)
            self.cache[key] = (monotonic() + (15 if day == date.today() else 300), raw)
            while (
                len(self.cache) > 9
                or sum(len(row[1]) for row in self.cache.values()) > self.LIMIT
            ):
                self.cache.popitem(last=False)

    def schedule(self, direction):
        """Read the closest recorded ranges first, with a bound on sparse history."""
        self.cancel()
        w = self.owner
        if self.key(w.anchor) is None:
            return
        step = PERIODS[w.lens]
        sides = (1, -1) if direction > 0 else (-1, 1)
        self.pending = [
            delta
            for distance in range(1, 9)
            for delta in (distance * side for side in sides)
            if 1 - w.anchor.toordinal() // step <= w.offset + delta <= 0
        ][:8]
        self.prefetch(defer=True)

    def collect(self, delta, raw):
        try:
            h = History(json.loads(raw), self.owner.lens)
        except (ValueError, TypeError, KeyError, IndexError, AttributeError):
            return
        if h.total:
            self.neighbors[delta] = h

    def prefetch(self, defer=False):
        w = self.owner
        self.delay.stop()
        if not w.isVisible() or w.reader or w.presentation or self.request.running:
            return
        span = PERIODS[w.lens]
        while self.pending and len(self.neighbors) < 4:
            delta = self.pending.pop(0)
            first, last = period(w.lens, w.offset + delta, w.anchor)
            key = self.key(last, span)
            if not key:
                break
            cached = self.get(last, span)
            if cached:
                self.collect(delta, cached)
                continue

            if defer:
                self.pending.insert(0, delta)
                self.delay.start()
                return

            def received(raw):
                if raw and self.key(last, span) == key:
                    self.put(last, raw, span)
                    self.collect(delta, raw)
                self.prefetch()

            self.request.start(first, last, received)
            return
        self.pending.clear()
        w.shelf.populate(self.neighbors)
        self.neighbors.clear()
