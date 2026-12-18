"""A botanical portrait of a period, unfolding in recorded order."""

from bisect import bisect_right
from collections import defaultdict
from math import sin, cos, sqrt
from random import Random
from time import monotonic

from PySide6.QtCore import Qt, QPointF, QRectF, QTimer, Signal
from PySide6.QtGui import QColor, QPainter, QPen, QPainterPath, QTransform, QPixmap

from botany import Flower, stem, stem_path, wash
from history import duration
from motion import FrameClock, smooth
from replay import moments
from theme import ink, font, alpha, MONO
from views import Diagram


def layout(w, h, n):
    """Flower centres in screen order, with a taller middle stem."""
    if n == 1:
        places = [(0.50, 0.41, 0.38)]
    elif n == 2:
        places = (
            [(0.35, 0.36, 0.32), (0.72, 0.57, 0.24)]
            if w >= h
            else [(0.36, 0.28, 0.26), (0.68, 0.63, 0.24)]
        )
    elif w / h < 1.15:
        places = [
            (0.47, 0.187, 0.176),
            (0.76, 0.384, 0.154),
            (0.227, 0.437, 0.158),
            (0.51, 0.56, 0.124),
            (0.79, 0.686, 0.135),
            (0.22, 0.704, 0.119),
            (0.84, 0.153, 0.092),
            (0.132, 0.254, 0.096),
        ]
    else:
        places = [
            (0.486, 0.276, 0.26),
            (0.745, 0.433, 0.227),
            (0.247, 0.50, 0.218),
            (0.588, 0.648, 0.18),
            (0.104, 0.276, 0.143),
            (0.896, 0.681, 0.144),
            (0.658, 0.166, 0.135),
            (0.373, 0.736, 0.121),
        ]
    if n == 3 and w >= h * 1.15:
        places = [(0.49, 0.324, 0.302), (0.78, 0.55, 0.236), (0.209, 0.582, 0.233)]
    if w / h > 2.65:
        places = [(x, y, min(0.305, r * 1.18)) for x, y, r in places]
    points = [QPointF(x * w, y * h) for x, y, _ in places[:n]]
    for j, point in enumerate(points):
        x, y = point.x(), point.y()
        r = places[j][2] * h
        r = min(r, x * 0.97, (w - x) * 0.97, y * 0.98)
        for k, other in enumerate(points):
            if k != j:
                ratio = places[j][2] / (places[j][2] + places[k][2])
                r = min(
                    r,
                    QPointF.dotProduct(point - other, point - other) ** 0.5
                    * ratio
                    * 1.12,
                )
        yield point, r


class Bloom(Diagram):
    playhead = Signal(float)

    def __init__(self):
        super().__init__()
        self.setAccessibleName(
            "Bloom. Drag the timeline to grow or rewind. P plays or pauses. Left and Right step through visits."
        )
        self.clock = FrameClock(self)
        self.settled = QTimer(self, interval=100, singleShot=True)
        self.settled.timeout.connect(self.settle_size)
        self.clock.timeout.connect(self.tick)
        self.playing = False
        self.elapsed = 0
        self.shown = 0
        self.new_tab = True
        self.unfolding = False
        self.petal = None
        self.warm = False

    def display(self, h, picked, reset=True):
        same = (
            self.history
            and self.history.lens == h.lens
            and self.history.bins[0]["start"] == h.bins[0]["start"]
        )
        resume = same and not reset and not self.new_tab and self.picked is picked
        mark = self.seek_mark if resume else None
        continuing = self.playing if resume else False
        previous = self.marks[self.shown - 1] if same and self.shown else None
        full = same and self.shown == len(self.events)
        super().display(h, picked, False)
        self.petal = None
        apps = [picked] if picked else self.groups
        self.events = moments(h, picked, apps)
        self.seek_mark = None
        self.bin_starts = [b["start"] for b in h.bins]
        self.marks = []
        ids = defaultdict(list)
        for i, t in enumerate(self.events):
            ids[t.app.index if t.app.index in self.by_id else -1].append(i)
            b = h.bins[t.index]
            fraction = (
                (t.start - b["start"]) / (b["end"] - b["start"]) if h.visits else 0.5
            )
            self.marks.append(t.index - h.low + fraction)
        seed = h.bins[0]["start"]
        self.flowers = [Flower(a, ids[a.index], self.events, seed) for a in apps]
        rng = Random(seed)
        self.motes = [(rng.random(), rng.random(), rng.random() * 6) for _ in range(76)]
        self.size_key = None
        self.length = min(13, 3.4 + sqrt(len(self.events)) * 0.47)
        # Equal time per visit compresses idle gaps. Simultaneous summary
        # entries open together rather than implying an order within a bin.
        ranks = {mark: i for i, mark in enumerate(dict.fromkeys(self.marks))}
        self.starts = [
            0.78 + (self.length - 1.55) * ranks[m] / max(1, len(ranks) - 1)
            for m in self.marks
        ]
        self.transforms = {}
        self.open_counts = {}
        self.playing = self.unfolding = False
        if (reset or self.new_tab) and not self.reduced:
            self.start(entering=self.new_tab and not reset)
        elif same and not full and not reset and not self.new_tab:
            self.shown = (
                bisect_right(self.marks, previous) if previous is not None else 0
            )
        else:
            self.shown = len(self.events)
        self.new_tab = False
        if mark is not None:
            self.seek(mark)
        elif continuing and previous is not None:
            self.resume(previous, True)
        self.sync()

    def start(self, *, entering=False):
        # On entry, meet the ribbons just before the overlay disappears.
        self.stem_seconds, self.stagger = (0.57, 0.014) if entering else (0.83, 0.026)
        self.shown = 0
        self.seek_mark = None
        self.elapsed = 0
        self.floor = 0
        self.playing = self.unfolding = True
        self.last = monotonic()

    def sync(self):
        if self.history and self.isVisible() and not self.reduced:
            if not self.clock.isActive():
                self.last = monotonic()
                self.clock.start()
        else:
            self.clock.stop()

    def showEvent(self, event):
        self.sync()

    def hideEvent(self, event):
        self.clock.stop()
        self.new_tab = True
        super().hideEvent(event)

    def motion(self, reduced):
        super().motion(reduced)
        if reduced and self.history and self.unfolding:
            self.playing = self.unfolding = False
            self.shown = len(self.events)
            self.tell_time()
        self.sync()

    def tick(self):
        now = monotonic()
        if self.playing:
            self.elapsed += min(0.09, now - self.last)
            was = self.shown
            self.shown = bisect_right(self.starts, self.elapsed)
            if self.elapsed >= self.length:
                self.playing = self.unfolding = False
            if (not was and self.shown) or not self.playing:
                self.preview.emit(self.hover)
            self.tell_time()
        self.last = now
        self.update()

    def tell_time(self):
        if self.petal is not None:
            mark = self.marks[self.petal]
        elif self.seek_mark is not None:
            mark = self.seek_mark
        elif not self.shown:
            mark = 0
        else:
            i = self.shown - 1
            mark = self.marks[i]
            if self.history.visits and (
                self.unfolding or self.shown == len(self.events)
            ):
                t = self.events[i]
                finish = (
                    self.starts[self.shown]
                    if self.shown < len(self.events)
                    else self.length
                )
                fraction = (
                    (self.elapsed - self.starts[i]) / (finish - self.starts[i])
                    if self.unfolding
                    else 1
                )
                stamp = t.start + fraction * t.seconds
                j = bisect_right(self.bin_starts, stamp) - 1
                b = self.history.bins[j]
                mark = (
                    j
                    - self.history.low
                    + (stamp - b["start"]) / (b["end"] - b["start"])
                )
        self.playhead.emit(mark)

    def toggle(self):
        self.seek_mark = None
        self.petal = None
        if self.reduced:
            self.set_count(0 if self.shown == len(self.events) else len(self.events))
            return
        elif self.playing:
            self.playing = False
        elif self.unfolding:
            self.last = monotonic()
            self.playing = True
        elif self.shown == len(self.events):
            self.start()
        else:
            self.floor = self.shown
            self.elapsed = self.starts[self.shown] if self.shown else 0
            self.last = monotonic()
            self.playing = self.unfolding = True
        self.tell_time()
        self.preview.emit(self.hover)
        self.update()

    def set_count(self, count, mark=None):
        self.seek_mark = mark
        self.playing = self.unfolding = False
        self.shown = max(0, min(len(self.events), count))
        self.petal = None
        self.tell_time()
        self.preview.emit(self.hover)
        self.update()

    def change(self, delta):
        self.set_count(self.shown + delta)

    def seek(self, position):
        position = max(0, min(self.history.high - self.history.low, position))
        self.set_count(bisect_right(self.marks, position), position)

    def resume(self, mark, playing):
        self.seek(mark)
        if playing and not self.reduced and self.shown:
            i = self.shown - 1
            t = self.events[i]
            j = min(self.history.high - 1, int(mark) + self.history.low)
            b = self.history.bins[j]
            stamp = b["start"] + (mark + self.history.low - j) * (b["end"] - b["start"])
            portion = min(1, max(0, (stamp - t.start) / (t.end - t.start)))
            finish = (
                self.starts[self.shown]
                if self.shown < len(self.events)
                else self.length
            )
            self.elapsed = self.starts[i] + portion * (finish - self.starts[i])
            self.stem_seconds, self.stagger = 0.57, 0.014
            self.seek_mark = None
            self.floor = self.shown
            self.last = monotonic()
            self.playing = self.unfolding = True
            self.tell_time()

    def settle_size(self):
        self.size_key = None
        self.update()

    def resizeEvent(self, event):
        if self.history and self.size_key:
            self.settled.start()

    def arrange(self):
        key = (self.width(), self.height(), self.devicePixelRatioF())
        if key == self.size_key:
            return
        self.size_key = key
        self.garden = None
        w, h = key[:2]
        self.art = QRectF(0, 0, w, h - 42)
        for flower, (center, r) in zip(
            self.flowers, layout(w, h - 42, len(self.flowers))
        ):
            if self.settled.isActive() and flower.paths:
                flower.center = center
                flower.zoom = r / flower.radius
            else:
                flower.place(center, r, key[2])
                flower.zoom = 1
        self.button = QRectF(w * 0.5 - 66, h - 38, 34, 34)

    def root(self, flower):
        return QPointF(
            self.width() * 0.5 + (flower.center.x() - self.width() * 0.5) * 0.19,
            self.art.bottom() + 3,
        )

    def growth(self, i):
        if self.unfolding and not self.floor:
            return smooth((self.elapsed - i * self.stagger) / self.stem_seconds)
        return 1

    def stem_growth(self):
        return {f.app.index: self.growth(i) for i, f in enumerate(self.flowers)}

    def bands(self, steps):
        """Trace the whole stalk once. The transition follows the growing tip."""
        self.arrange()
        lookup = {f.app.index: f for f in self.flowers}
        result = {}
        for app in self.groups:
            f = lookup.get(app.index, self.flowers[0])
            root = self.root(f)
            path = stem_path(root, f.center, f.radius, f.phase)
            left = f.center.x() < root.x()
            samples = []
            for j in range(steps + 1):
                t = 1 - j / steps if left else j / steps
                mid = path.pointAtPercent(t)
                tangent = path.pointAtPercent(min(1, t + 0.005)) - path.pointAtPercent(
                    max(0, t - 0.005)
                )
                normal = QPointF(tangent.y(), -tangent.x())
                half = normal * (
                    (-1 if left else 1)
                    * (1.5 + 2.5 * t * t)
                    / max(0.001, sqrt(QPointF.dotProduct(normal, normal)))
                )
                samples.append((mid + half, mid - half))
            result[app.index] = (app.tint, samples)
        return result

    def paintEvent(self, event):
        if not self.history:
            return
        self.arrange()
        p = QPainter(self)
        p.setRenderHint(QPainter.RenderHint.Antialiasing)
        p.setRenderHint(QPainter.RenderHint.SmoothPixmapTransform)
        p.save()
        p.setClipRect(self.art)
        now = 0 if self.reduced else monotonic()
        w, h = self.art.width(), self.art.height()
        self.transforms = {}
        growing = self.growth(len(self.flowers) - 1) < 1
        if not growing:
            if self.garden is None:
                ratio = self.devicePixelRatioF()
                self.garden = QPixmap(self.size() * ratio)
                self.garden.setDevicePixelRatio(ratio)
                self.garden.fill(Qt.GlobalColor.transparent)
                back = QPainter(self.garden)
                back.setRenderHint(QPainter.RenderHint.Antialiasing)
                for f in self.flowers:
                    wash(back, f.center, f.radius * 1.76, f.app.tint, 32)
                    stem(back, self.root(f), f.center, f.radius, f.app.tint, f.phase, 1)
                back.end()
            p.drawPixmap(0, 0, self.garden)
        for i, f in enumerate(self.flowers):
            strength = self.emphasis(f.app)
            growth = self.growth(i)
            end = f.center
            if growing:
                wash(p, end, f.radius * 1.76, f.app.tint, round(32 * growth))
                end = stem(
                    p, self.root(f), f.center, f.radius, f.app.tint, f.phase, growth
                )
            if strength:
                wash(p, end, f.radius * 1.42, f.app.tint, round(54 * strength))
            if not self.reduced:
                end = end + QPointF(
                    sin(now * 0.81 + f.phase) * f.radius * 0.019,
                    cos(now * 0.74 + f.phase) * f.radius * 0.009,
                )
            zoom = f.zoom * growth * (1 + 0.055 * strength)
            self.transforms[f.app.index] = (
                QTransform()
                .translate(end.x(), end.y())
                .rotate(0 if self.reduced else 1.6 * sin(now * 0.59 + f.phase))
                .scale(zoom, zoom)
            )
        p.setPen(Qt.PenStyle.NoPen)
        for x, y, k in self.motes:
            pulse = 0.5 + 0.5 * sin(now * 1.2 + k * 5)
            p.setBrush(alpha(ink.colors[int(k)], round(20 + 75 * pulse)))
            at = QPointF(
                x * w + sin(now * 0.49 + k) * 8, y * h + cos(now * 0.34 + k) * 9
            )
            p.drawEllipse(at, 0.55 + k * 0.16, 0.55 + k * 0.16)
        self.open_counts = {}
        for f in reversed(self.flowers):
            p.save()
            p.setWorldTransform(self.transforms[f.app.index])
            count = bisect_right(f.ids, self.shown - 1)
            self.open_counts[f.app.index] = count
            p.setOpacity(1 if self.hover in (None, f.app.index) else 0.59)
            if count:
                baked = count
                opening = []
                if self.unfolding:
                    while baked > 0 and f.ids[baked - 1] >= self.floor:
                        u = (self.elapsed - self.starts[f.ids[baked - 1]]) / 0.74
                        if u >= 1:
                            break
                        baked -= 1
                        opening.append((baked, smooth(u)))
                f.petals(p, baked, reversed(opening))
                if (
                    self.petal is not None
                    and self.petal < self.shown
                    and self.petal in f.ids
                ):
                    path = f.paths[f.ids.index(self.petal)]
                    p.setPen(QPen(alpha(ink.text, 210), 1.3))
                    p.setBrush(alpha(ink.text, 36))
                    p.drawPath(path)
                p.drawPixmap(QPointF(-f.core_offset, -f.core_offset), f.core)
            else:
                p.setPen(Qt.PenStyle.NoPen)
                p.setBrush(QColor(f.app.tint))
                p.drawEllipse(QPointF(), f.radius * 0.04, f.radius * 0.069)
            p.restore()
        p.restore()
        self.controls(p)
        p.end()

    def controls(self, p):
        c = self.button.center()
        tint = ink.colors[0]
        p.setPen(Qt.PenStyle.NoPen)
        p.setBrush(alpha(tint, 60 if self.warm else 29))
        p.drawEllipse(c, 16, 16)
        p.setBrush(QColor(tint))
        if self.playing:
            for dx in (-4, 1):
                p.drawRoundedRect(QRectF(c.x() + dx, c.y() - 5, 3, 10), 1, 1)
        else:
            path = QPainterPath(c + QPointF(-3, -6))
            path.lineTo(c + QPointF(6, 0))
            path.lineTo(c + QPointF(-3, 6))
            p.fillPath(path, QColor(tint))
        p.setFont(font(13, 600, MONO))
        p.setPen(QColor(ink.text))
        suffix = "petal" if self.shown == 1 else "petals"
        p.drawText(c + QPointF(28, 5), f"{self.shown:,} {suffix}")

    def description(self, current):
        if self.petal is not None:
            t = self.events[self.petal]
            return f"{t.stamp(self.history)}   ·   {t.app.name}   ·   {duration(t.seconds)}"
        if current:
            return f"{current.name}   ·   {duration(current.seconds)}"
        if self.shown and not self.playing and self.shown < len(self.events):
            t = self.events[self.shown - 1]
            return f"{t.stamp(self.history)}   ·   {t.app.name}"
        return (
            "One petal per visit"
            if self.history.visits
            else "One petal per active interval in each flower"
        )

    def find(self, point):
        for f in self.flowers:
            key = f.app.index
            if key not in self.transforms:
                continue
            inverse, ok = self.transforms[key].inverted()
            if not ok:
                continue
            local = inverse.map(point)
            distance = QPointF.dotProduct(local, local)
            if distance > (1.14 * f.radius) ** 2:
                continue
            if distance < (f.radius * 0.16) ** 2:
                return key, None
            for j in reversed(range(self.open_counts[key])):
                if f.paths[j].contains(local):
                    return key, f.ids[j]
        return None, None

    def mouseMoveEvent(self, event):
        point = event.position()
        warm = self.button.contains(point)
        if warm != self.warm:
            self.warm = warm
            self.update()
        old = self.petal
        key, self.petal = self.find(point)
        if self.hover == key and self.petal != old:
            self.preview.emit(key)
            self.update()
        self.highlight(key)
        if old != self.petal:
            self.tell_time()
        if warm:
            self.setCursor(Qt.CursorShape.PointingHandCursor)
        elif key is None:
            self.unsetCursor()

    def leaveEvent(self, event):
        self.warm = False
        self.petal = None
        super().leaveEvent(event)
        if self.history:
            self.tell_time()

    def mousePressEvent(self, event):
        if event.button() != Qt.MouseButton.LeftButton:
            return
        if self.button.contains(event.position()):
            self.toggle()
        else:
            key, i = self.find(event.position())
            if key is not None:
                self.pick.emit(self.events[i].app.index if i is not None else key)
