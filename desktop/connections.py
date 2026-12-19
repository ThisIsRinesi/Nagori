"""Direct foreground switches, drawn between time-proportional arcs."""

from math import cos, sin, tau, atan2, hypot
from time import monotonic

from PySide6.QtCore import QPointF, QRectF, Qt, Signal
from PySide6.QtGui import (
    QColor,
    QPainter,
    QPainterPath,
    QPen,
    QPixmap,
    QLinearGradient,
)
from PySide6.QtWidgets import QWidget

from history import duration

from theme import ink, MONO, font, glow, alpha
from motion import HOVER_MS, tween, FrameClock


def polar(radius, angle):
    return QPointF(radius * cos(angle), radius * sin(angle))


def arc(center, radius, start, end):
    path = QPainterPath()
    path.moveTo(center + polar(radius, start))
    path.arcTo(
        QRectF(center.x() - radius, center.y() - radius, 2 * radius, 2 * radius),
        -360 * start / tau,
        -360 * (end - start) / tau,
    )
    return path


def layout(groups):
    """Place the seam between the two smallest groups at the top."""
    gaps = 0.024 if len(groups) > 1 else 0
    scale = (tau - gaps * len(groups)) / sum(a.seconds for a in groups)
    order = groups[::2] + groups[1::2][::-1]
    angle = tau * 0.75 - sum(a.seconds * scale + gaps for a in groups[::2]) + gaps / 2
    result = {}
    for group in order:
        stop = angle + group.seconds * scale
        result[group.index] = (angle, stop)
        angle = stop + gaps
    return result


def ports(angles, routes):
    """Split each arc among neighbours in proportion to switch counts."""
    edges = {}
    for (a, b), n in routes.items():
        if a == b:
            continue
        key = tuple(sorted((a, b)))
        edges[key] = edges.get(key, 0) + n
    result = {}
    ids = list(angles)
    for i, a in enumerate(ids):
        start, stop = angles[a]
        neighbours = (ids[i + 1 :] + ids[:i])[::-1]
        amount = sum(edges.get(tuple(sorted((a, b))), 0) for b in neighbours)
        for b in neighbours:
            n = edges.get(tuple(sorted((a, b))), 0)
            if n:
                end = start + (stop - angles[a][0]) * n / amount
                result[a, b] = (start, end)
                start = end
    return result, edges


def spaced(entries, low, high, distance):
    """Pack leader labels without inverting their vertical order."""
    entries.sort()
    step = min(distance, (high - low) / max(1, len(entries) - 1))
    last = low - step
    for i, (desired, k) in enumerate(entries):
        last = min(high - step * (len(entries) - 1 - i), max(last + step, desired))
        yield k, last


class Connections(QWidget):
    pick = Signal(int)
    preview = Signal(object)

    def __init__(self):
        super().__init__()
        self.setAccessibleName(
            "Application switches. Select an arc or its label to follow an app."
        )
        self.setMouseTracking(True)
        self.history = None
        self.picked = None
        self.hover = None
        self.cache = None
        self.previous = None
        self.blend = tween(self, HOVER_MS, lambda _: self.update())
        self.intro = tween(self, 610, lambda _: self.update())
        self.blend.finished.connect(self.clear_blend)
        self.reduced = False
        self.clock = FrameClock(self)
        self.clock.timeout.connect(self.update)
        self.hits = {}
        self.paths = []
        self.started = monotonic()

    def clear_blend(self):
        self.blend.stop()
        self.previous = None

    def motion(self, reduced):
        self.reduced = reduced
        if reduced:
            self.intro.stop()
            self.clear_blend()
        if self.isVisible() and not reduced and self.history and self.history.switches:
            self.clock.start()
        else:
            self.clock.stop()
        self.update()

    def showEvent(self, event):
        self.motion(self.reduced)

    def hideEvent(self, event):
        self.clock.stop()
        self.intro.stop()
        self.clear_blend()

    def display(self, h, picked, reset=True):
        self.clear_blend()
        self.history = h
        self.picked = picked
        self.groups = h.groups(picked)
        self.by_id = {a.index: a for a in self.groups}
        self.angles = layout(self.groups) if self.groups else {}
        self.routes = h.routes(self.groups)
        self.intro.stop()
        if reset and not self.reduced:
            self.started = monotonic()
            self.intro.start()
        self.hover = None
        self.cache = None
        self.hits = {}
        self.motion(self.reduced)

    def bands(self, steps):
        """Sample the two edges of each arc, oriented left to right."""
        if self.cache is None:
            self.build()
        bands = {}
        for app in self.groups:
            a, b = self.angles[app.index]
            half = min(13, max(6, self.r * 0.054)) / 2
            if sin((a + b) / 2) > 0:
                a, b = b, a
                half = -half
            points = []
            for i in range(steps + 1):
                angle = a + (b - a) * i / steps
                points.append(
                    (
                        self.center + polar(self.r + half, angle),
                        self.center + polar(self.r - half, angle),
                    )
                )
            bands[app.index] = (app.tint, points)
        return bands

    def resizeEvent(self, event):
        self.clear_blend()
        self.cache = None

    def target(self, at):
        if not self.hits:
            return None
        for k, box in self.hits.items():
            if box.contains(at):
                return k
        d = at - self.center
        if abs(hypot(d.x(), d.y()) - self.r) > max(18, self.r * 0.12):
            return None
        angle = atan2(d.y(), d.x())
        for k, (a, b) in self.angles.items():
            if (angle - a) % tau <= b - a:
                return k
        return None

    def highlight(self, key):
        if self.hover == key:
            return
        self.hover = key
        self.setToolTip(
            self.by_id[key].name
            + " · "
            + duration(self.by_id[key].seconds)
            + " focused"
            if key is not None
            else ""
        )
        self.setCursor(
            Qt.CursorShape.PointingHandCursor
            if key is not None
            else Qt.CursorShape.ArrowCursor
        )
        self.preview.emit(key)
        if self.cache is not None and not self.reduced and self.isVisible():
            if self.previous is not None:
                painter = QPainter(self.cache)
                painter.setOpacity(1 - self.blend.currentValue())
                painter.drawPixmap(0, 0, self.previous)
                painter.end()
            self.previous = self.cache
            self.blend.stop()
            self.blend.start()
        self.cache = None
        self.update()

    def mouseMoveEvent(self, event):
        self.highlight(self.target(event.position()))

    def leaveEvent(self, event):
        self.highlight(None)

    def mousePressEvent(self, event):
        if event.button() == Qt.MouseButton.LeftButton:
            key = self.target(event.position())
            if key is not None:
                self.pick.emit(key)
            elif self.picked:
                self.pick.emit(self.picked.index)

    def build(self):
        w, h = self.width(), self.height()
        ratio = self.devicePixelRatioF()
        self.cache = QPixmap(self.size() * ratio)
        self.cache.setDevicePixelRatio(ratio)
        self.cache.fill(QColor(ink.base))
        p = QPainter(self.cache)
        p.setRenderHint(QPainter.RenderHint.Antialiasing)
        self.hits = {}
        self.paths = []
        self.compact = w < 625
        key_height = 28 * ((len(self.groups) + 1) // 2) if self.compact else 0
        self.center = c = QPointF(w / 2, (h - key_height) / 2)
        self.r = r = max(
            30,
            min(
                (h - key_height) / 2 - 26,
                w * 0.41 if self.compact else min(w / 2 - 155, w * 0.31),
            ),
        )
        active = (
            self.hover
            if self.hover is not None
            else (self.picked.index if self.picked else None)
        )
        for key, (a, b) in self.angles.items():
            glow(p, c + polar(r * 0.78, (a + b) / 2), r * 0.69,
                 self.by_id[key].tint, 56 if key == active else 20)
        p.setPen(QPen(QColor(ink.line), 1))
        p.setBrush(Qt.BrushStyle.NoBrush)
        p.drawEllipse(c, r + 12, r + 12)
        # Marks outside the ring divide the focused total into hundredths.
        for i in range(100):
            a = tau * (i / 100 - 0.25)
            p.setPen(QPen(QColor(ink.guide if i % 5 == 0 else ink.line), 1))
            p.drawLine(
                c + polar(r + 11, a), c + polar(r + (18 if i % 5 == 0 else 14), a)
            )
        self.draw_switches(p, c, r, active)
        for key, (a, b) in self.angles.items():
            color = QColor(self.by_id[key].tint)
            if active is not None and active != key:
                color.setAlpha(150)
            p.setPen(
                QPen(
                    color,
                    min(13, max(6, r * 0.054)) + (3 if active == key else 0),
                    Qt.PenStyle.SolidLine,
                    Qt.PenCapStyle.FlatCap,
                )
            )
            p.drawPath(arc(c, r, a, b))
            p.setPen(QPen(alpha(ink.text, 104 if key == active else 48), 1))
            p.drawPath(arc(c, r + min(5, r * 0.018), a, b))
        self.labels(p, c, r, active)
        p.end()

    def draw_switches(self, p, c, r, active):
        spans, edges = ports(self.angles, self.routes)
        inner = r - max(7, r * 0.047)
        # Each bundle follows the pair's allocated portion of the two arcs.
        for (a, b), count in sorted(edges.items(), key=lambda e: e[1]):
            pair = (
                self.picked
                and self.hover is not None
                and self.hover != self.picked.index
            )
            hot = (active is None or active in (a, b)) and (
                not pair or self.picked.index in (a, b)
            )
            start, end = spans[a, b]
            far, finish = spans[b, a]
            lines = max(4, min(110, round((end - start + finish - far) * r * 0.27)))
            for i in range(lines):
                u = (i + 0.5) / lines
                x = polar(inner, start + (end - start) * u)
                y = polar(inner, far + (finish - far) * u)
                shape = QPainterPath(c + x)
                shape.cubicTo(c + x * 0.39, c + y * 0.39, c + y)
                gradient = QLinearGradient(c + x, c + y)
                for off, key in [(0, a), (1, b)]:
                    tint = QColor(self.by_id[key].tint)
                    tint.setAlpha((205 if i % 6 == 0 else 115) if hot else 16)
                    gradient.setColorAt(off, tint)
                p.setPen(QPen(gradient, 1.05 if hot else 0.72))
                p.drawPath(shape)
                if hot and i in {lines // 4, lines * 3 // 4}:
                    for origin, dest, reverse in [(a, b, False), (b, a, True)]:
                        if self.routes.get((origin, dest)) and (
                            pair or active is None or active == origin
                        ):
                            self.paths.append(
                                (
                                    shape,
                                    reverse,
                                    QColor(self.by_id[origin].tint),
                                    (origin * 0.382 + dest * 0.618 + i * 0.127) % 1.55,
                                )
                            )
        if not edges:
            p.setFont(font(13))
            p.setPen(QColor(ink.muted))
            p.drawText(self.rect(), Qt.AlignmentFlag.AlignCenter, "No direct switches")

    def labels(self, p, c, r, active):
        w, h = self.width(), self.height()
        if self.compact:
            start = h - 28 * ((len(self.groups) + 1) // 2)
            for i, app in enumerate(self.groups):
                x = (i % 2) * w / 2
                y = start + 28 * (i // 2)
                width = w / 2 - 8
                self.hits[app.index] = QRectF(x, y, width, 28)
                p.setFont(font(11, 500, MONO))
                value = duration(app.seconds)
                size = p.fontMetrics().horizontalAdvance(value)
                p.setPen(QColor(ink.text if active == app.index else ink.muted))
                p.drawText(QPointF(x + width - size, y + 18), value)
                p.setFont(font(12, 600))
                p.setPen(QColor(app.tint))
                text = p.fontMetrics().elidedText(
                    app.name, Qt.TextElideMode.ElideRight, int(width - size - 7)
                )
                p.drawText(QPointF(x, y + 18), text)
            return
        ends = {}
        sides = {-1: [], 1: []}
        for k, (a, b) in self.angles.items():
            angle = (a + b) / 2
            if abs(cos(angle)) < 0.1:
                angle += min((b - a) * 0.24, 0.65)
            ends[k] = polar(r + 10, angle)
            side = 1 if ends[k].x() > 0 else -1
            sides[side].append((ends[k].y() + c.y(), k))
        for side, entries in sides.items():
            labelw = min(198, w / 2 - r - 43)
            tipx = c.x() + side * (r + 37)
            for k, y in spaced(entries, 24, h - 24, 56):
                app = self.by_id[k]
                anchor = c + ends[k]
                x = tipx + 6 if side > 0 else tipx - labelw - 6
                box = QRectF(x, y - 22, labelw, 44)
                self.hits[k] = box
                color = QColor(app.tint)
                p.setPen(QPen(color if active == k else QColor(ink.guide), 1))
                path = QPainterPath(anchor)
                # Exit horizontally before bending so leaders cannot cross the dial.
                path.cubicTo(
                    QPointF(c.x() + side * (r + 12), anchor.y()),
                    QPointF(tipx - side * 20, y),
                    QPointF(tipx, y),
                )
                p.drawPath(path)
                p.setPen(Qt.PenStyle.NoPen)
                p.setBrush(color)
                p.drawEllipse(anchor, 2.8, 2.8)
                p.setBrush(Qt.BrushStyle.NoBrush)
                align = Qt.AlignmentFlag.AlignVCenter | (
                    Qt.AlignmentFlag.AlignRight
                    if side < 0
                    else Qt.AlignmentFlag.AlignLeft
                )
                p.setFont(font(14 if w < 800 else 15, 600))
                p.setPen(color)
                text = p.fontMetrics().elidedText(
                    app.name, Qt.TextElideMode.ElideRight, int(labelw)
                )
                p.drawText(QRectF(x, y - 19, labelw, 20), align, text)
                p.setFont(font(13, 500, MONO))
                p.setPen(QColor(ink.text if active == k else ink.muted))
                p.drawText(QRectF(x, y + 1, labelw, 18), align, duration(app.seconds))

    def paintEvent(self, event):
        if not self.history or not self.history.total:
            return
        if (
            self.cache is None
            or self.cache.devicePixelRatio() != self.devicePixelRatioF()
        ):
            self.build()
        p = QPainter(self)
        if self.intro.state() == self.intro.State.Running:
            u = self.intro.currentValue()
            p.setOpacity(0.18 + 0.82 * u)
            p.drawPixmap(0, 0, self.cache)
            p.setOpacity(1)
            reveal = QPainterPath(self.center)
            reach = hypot(self.width(), self.height())
            reveal.arcTo(
                QRectF(
                    self.center.x() - reach,
                    self.center.y() - reach,
                    reach * 2,
                    reach * 2,
                ),
                90,
                -360 * u,
            )
            reveal.closeSubpath()
            p.setClipPath(reveal)
        p.drawPixmap(0, 0, self.cache)
        if self.previous is not None:
            p.setOpacity(1 - self.blend.currentValue())
            p.drawPixmap(0, 0, self.previous)
            p.setOpacity(1.0)
        if self.reduced:
            return
        p.setRenderHint(QPainter.RenderHint.Antialiasing)
        t = monotonic() - self.started
        # Direction is real. These travelling highlights do not encode event time.
        for path, reverse, tint, phase in self.paths:
            u = (t * 0.26 + phase) % 1.55
            if u > 1:
                continue
            start = max(0, u - 0.085)

            def point(f):
                return path.pointAtPercent(1 - f if reverse else f)

            line = QPainterPath(point(start))
            for j in range(1, 9):
                line.lineTo(point(start + (u - start) * j / 8))
            brush = QLinearGradient(point(start), point(u))
            tail = QColor(tint)
            tail.setAlpha(0)
            brush.setColorAt(0, tail)
            brush.setColorAt(1, QColor(ink.text))
            p.setPen(QPen(brush, 2.1))
            p.drawPath(line)
