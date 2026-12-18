"""A map of visits. Each application occupies one patch of sky."""

from collections import defaultdict
from math import cos, sin, pi, sqrt, log1p
from random import Random
from time import monotonic
from zlib import crc32

from PySide6.QtCore import QPointF, QRectF, QTimer, Qt
from PySide6.QtGui import QColor, QPainter, QPen, QPixmap, QRadialGradient

from history import duration
from motion import FrameClock, smooth
from replay import moments
from theme import ink, font, alpha, mix
from views import Diagram


def rows(n, aspect):
    # A shorter middle row gives the adjacent constellations room to interleave.
    count = max(1, min(n, round(sqrt(n * 1.55 / aspect))))
    short, extra = divmod(n, count)
    result = [short] * count
    for i in range(extra):
        result[i // 2 if i % 2 == 0 else -1 - i // 2] += 1
    return result


def glow(p, at, radius, tint, power):
    light = QRadialGradient(at, radius)
    light.setColorAt(0, alpha(tint, power))
    light.setColorAt(0.36, alpha(tint, power // 3))
    light.setColorAt(1, alpha(tint, 0))
    p.setPen(Qt.PenStyle.NoPen)
    p.setBrush(light)
    p.drawEllipse(at, radius, radius)


def flare(p, at, size, tint):
    p.setPen(QPen(alpha(tint, 155), 1.0))
    for dx, dy in ((size, 0), (0, size * 1.45)):
        d = QPointF(dx, dy)
        p.drawLine(at - d, at + d)
    p.setPen(Qt.PenStyle.NoPen)
    p.setBrush(QColor(tint))
    p.drawEllipse(at, size * 0.35, size * 0.35)
    p.setBrush(QColor("#ffffff"))
    p.drawEllipse(at, size * 0.2, size * 0.2)


class NightSky(Diagram):
    def __init__(self):
        super().__init__()
        self.setAccessibleName(
            "Night Sky. Hover a star to see its time, click to isolate its app."
        )
        self.clock = FrameClock(self)
        self.settled = QTimer(self, interval=100, singleShot=True)
        self.settled.timeout.connect(self.settle_size)
        self.clock.timeout.connect(self.update)
        self.field = None
        self.bin = self.star = None
        self.intro.setDuration(850)
        self.origin = monotonic()

    def display(self, h, picked, reset=True):
        super().display(h, picked, reset)
        self.visible_groups = [picked] if picked else self.groups
        self.bin = self.star = None
        self.events = moments(h, picked, self.visible_groups)
        self.members = defaultdict(list)
        for i, t in enumerate(self.events):
            key = t.app.index if t.app.index in self.by_id else -1
            self.members[key].append(i)
        self.field = None
        if reset:
            self.origin = monotonic()
        self.sync()

    def sync(self):
        if (
            self.isVisible()
            and self.history
            and not self.reduced
            and self.hover is None
            and self.bin is None
            and len(self.events) > 1
        ):
            if not self.clock.isActive():
                self.clock.start()
        else:
            self.clock.stop()

    def showEvent(self, event):
        self.sync()

    def hideEvent(self, event):
        self.clock.stop()
        super().hideEvent(event)

    def motion(self, reduced):
        super().motion(reduced)
        self.sync()

    def settle_size(self):
        self.field = None
        self.update()

    def resizeEvent(self, event):
        if self.field is not None:
            if len(self.events) < 20:
                self.field = None
            else:
                self.settled.start()

    def arrange(self):
        w, h = self.width(), self.height()
        counts = rows(len(self.visible_groups), w / h)
        self.positions = [None] * len(self.events)
        self.cells = {}
        self.branches = {}
        self.hits = {}
        i = 0
        for row, cols in enumerate(counts):
            width, height = w / cols, h / len(counts)
            for col in range(cols):
                app = self.visible_groups[i]
                i += 1
                seed = crc32(app.key.encode())
                rand = Random(seed)
                box = QRectF(col * width, row * height, width, height)
                box.translate(
                    0,
                    (-1 if i % 2 else 1) * height * 0.06
                    if 0 < row < len(counts) - 1
                    else 0,
                )
                center = box.center() - QPointF(0, 11)
                self.cells[app.index] = box
                self.hits[app.index] = QRectF(
                    box.left() + 5, box.bottom() - 24, width - 10, 22
                )
                ids = self.members[app.index]
                # Space the main stars apart and let each find a nearby parent.
                bright = sorted(ids, key=lambda j: -self.events[j].seconds)[:10]
                self.branches[app.index] = []
                placed = []
                for j in bright:
                    if not placed:
                        x, y = rand.uniform(-0.3, 0.3), rand.uniform(-0.3, 0.3)
                    else:

                        def candidate():
                            angle = rand.random() * 2 * pi
                            radius = sqrt(rand.random())
                            x, y = cos(angle) * radius, sin(angle) * radius
                            dist, parent = min(
                                ((x - u) ** 2 + (y - v) ** 2, k) for u, v, k in placed
                            )
                            return dist, parent, x, y

                        _, parent, x, y = max(candidate() for _ in range(14))
                        self.branches[app.index].append((parent, j))
                    placed.append((x, y, j))
                for j in ids:
                    if j not in bright:
                        angle = rand.random() * 2 * pi
                        r = sqrt(rand.random())
                        placed.append((cos(angle) * r, sin(angle) * r, j))
                for x, y, j in placed:
                    self.positions[j] = center + QPointF(
                        x * width * 0.41, y * (height - 36) * 0.46
                    )

    def bands(self, steps):
        self.arrange()
        result = {}
        for app in self.groups:
            box = self.cells.get(app.index, next(iter(self.cells.values())))
            points = []
            for j in range(steps + 1):
                u = j / steps
                mid = box.center() + QPointF(
                    (u - 0.5) * box.width() * 0.76,
                    box.height() * 0.14 * sin(7 * u) - 10,
                )
                d = QPointF(0, box.height() * 0.075 * sin(pi * u))
                points.append((mid - d, mid + d))
            result[app.index] = (app.tint, points)
        return result

    def render_field(self):
        self.arrange()
        scale = self.devicePixelRatioF()
        self.field = QPixmap(self.size() * scale)
        self.field.setDevicePixelRatio(scale)
        self.field.fill(QColor(ink.base))
        p = QPainter(self.field)
        p.setRenderHint(QPainter.RenderHint.Antialiasing)
        rand = Random(17)
        w, h = self.width(), self.height()
        for app in self.visible_groups:
            box = self.cells[app.index]
            glow(p, box.center(), max(box.width(), box.height()) * 0.61, app.tint, 28)
        # Fine, low contrast grain behind the actual stars.
        for k in range(4):
            p.setPen(QPen(alpha(ink.text, 22 + k * 10), 0.75 + k * 0.22))
            p.drawPoints(
                [
                    QPointF(rand.random() * w, rand.random() * h)
                    for _ in range(w * h // 1900)
                ]
            )
        for app in self.visible_groups:
            ids = self.members[app.index]
            bright = sorted(ids, key=lambda j: -self.events[j].seconds)[:10]
            tint = app.tint
            p.setPen(QPen(alpha(tint, 130), 1.1))
            for a, b in self.branches[app.index]:
                p.drawLine(self.positions[a], self.positions[b])
            for j in reversed(bright):
                at = self.positions[j]
                size = (3 + min(10, log1p(self.events[j].seconds) * 1.1)) * (
                    1 - 0.055 * bright.index(j)
                )
                size *= min(1, self.cells[app.index].height() / 140)
                glow(p, at, size * 3.6, tint, 116)
                flare(p, at, size, tint)
            p.setPen(Qt.PenStyle.NoPen)
            for j in ids:
                if j in bright:
                    continue
                size = min(2.65, 0.8 + log1p(self.events[j].seconds) * 0.32)
                p.setBrush(alpha(tint, round(65 + size * 62)))
                p.drawEllipse(self.positions[j], size, size)
            label = self.hits[app.index]
            p.setFont(font(12 if label.width() < 180 else 14, 600))
            text = p.fontMetrics().elidedText(
                app.name, Qt.TextElideMode.ElideRight, int(label.width() - 6)
            )
            p.setPen(QColor(mix(tint, ink.text, 0.35)))
            p.drawText(label, Qt.AlignmentFlag.AlignCenter, text)
        p.end()

    def comet(self, p):
        t = (monotonic() - self.origin) / 1.46
        i = int(t) % len(self.events)
        here = self.events[i]
        end = (i + 1) % len(self.events)
        nxt = self.events[end]
        a, b = self.positions[i], self.positions[end]
        u = smooth((t % 1 - 0.15) / 0.85)
        if (
            not end
            or here.end < nxt.start
            or here.index == nxt.index
            and not self.history.visits
        ):
            # Never draw a crossing through a tracking gap.
            p.setOpacity(abs(1 - 2 * u))
            at = a if u < 0.5 else b
        else:
            d = b - a
            bend = QPointF(d.y(), -d.x()) * 0.15

            def point(v):
                return a + d * v + bend * (4 * v * (1 - v))

            at = point(u)
            for n in range(12):
                p.setPen(QPen(alpha(ink.text, 180 - 14 * n), 2 - n * 0.12))
                p.drawLine(
                    point(max(0, u - n * 0.018)), point(max(0, u - (n + 1) * 0.018))
                )
        glow(p, at, 26, here.app.tint, 195)
        flare(p, at, 10, ink.text)

    def paintEvent(self, event):
        if not self.history:
            return
        if (
            self.field is None
            or self.field.devicePixelRatioF() != self.devicePixelRatioF()
        ):
            self.render_field()
        p = QPainter(self)
        p.setRenderHint(QPainter.RenderHint.Antialiasing)
        p.setOpacity(smooth(self.progress))
        if (
            self.settled.isActive()
            and self.field.size() != self.size() * self.devicePixelRatioF()
        ):
            p.setRenderHint(QPainter.RenderHint.SmoothPixmapTransform)
            p.drawPixmap(self.rect(), self.field)
            p.end()
            return
        p.drawPixmap(0, 0, self.field)
        if self.hover is not None or self.was is not None:
            for app in self.visible_groups:
                strength = self.emphasis(app)
                if strength:
                    box = self.cells[app.index]
                    glow(
                        p,
                        box.center(),
                        max(box.width(), box.height()) * 0.59,
                        app.tint,
                        round(42 * strength),
                    )
        if self.bin is not None:
            b = self.history.bins[self.bin]
            p.setPen(QPen(QColor(ink.text), 1.2))
            p.setBrush(Qt.BrushStyle.NoBrush)
            for j, t in enumerate(self.events):
                if self.star == j or (
                    self.star is None and t.start < b["end"] and t.end > b["start"]
                ):
                    p.drawEllipse(self.positions[j], 8, 8)
        elif self.clock.isActive():
            self.comet(p)
        p.end()

    def inspect(self, index):
        self.bin = index if index >= 0 else None
        self.sync()
        self.update()

    def nearest(self, point):
        if self.field is None or self.settled.isActive():
            self.settled.stop()
            self.render_field()
        best = None
        distance = 11
        for i, at in enumerate(self.positions):
            d = (at - point).manhattanLength()
            if d < distance:
                best, distance = i, d
        return best

    def point_at(self, point):
        previous = self.star
        self.star = self.nearest(point) if point is not None else None
        self.bin = None
        if self.star is not None:
            t = self.events[self.star]
            self.bin = t.index
            key = t.app.index if t.app.index in self.by_id else -1
        else:
            key = self.target(point) if point is not None else None
        same = self.hover == key
        self.highlight(key)
        if same and previous != self.star:
            self.preview.emit(key)
            self.update()
        self.sync()

    def mouseMoveEvent(self, event):
        self.point_at(event.position())

    def leaveEvent(self, event):
        self.point_at(None)

    def mousePressEvent(self, event):
        if event.button() == Qt.MouseButton.LeftButton:
            i = self.nearest(event.position())
            if i is not None:
                self.pick.emit(self.events[i].app.index)
            else:
                super().mousePressEvent(event)

    def description(self, current):
        if self.star is not None:
            t = self.events[self.star]
            stamp = t.stamp(self.history)
            return f"{stamp}   ·   {t.app.name}   ·   {duration(t.seconds)}"
        if current:
            n = len(self.members[current.index])
            return f"{current.name}   ·   {duration(current.seconds)}   ·   {n:,} {'star' if n == 1 else 'stars'}"
        what = "visit" if self.history.visits else "active interval per group"
        return f"One star per {what}   ·   Hover to see when"
