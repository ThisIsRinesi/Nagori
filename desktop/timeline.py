"""A centred streamgraph, shared across all the views."""

from PySide6.QtCore import QTimer, Qt, QPointF, QRectF, Signal, QVariantAnimation
from PySide6.QtGui import QColor, QLinearGradient, QPainter, QPainterPath, QPen, QPixmap
from PySide6.QtWidgets import QWidget

from theme import alpha, font, ink, MONO
from motion import tween
from history import duration


def stream(values, dx, mid):
    """Build one filled band, preserving the values at every bin centre."""
    path = QPainterPath()
    for k, (top, bottom) in enumerate(values):
        x = (k + 0.5) * dx
        if k == 0:
            path.moveTo(0, mid)
            path.cubicTo(0, mid, 0, top, x, top)
        else:
            path.cubicTo(x - dx / 2, values[k - 1][0], x - dx / 2, top, x, top)
    end = len(values) * dx
    path.cubicTo(end, values[-1][0], end, mid, end, mid)
    path.cubicTo(end, mid, end, values[-1][1], end - dx / 2, values[-1][1])
    for k in range(len(values) - 2, -1, -1):
        x = (k + 1) * dx
        path.cubicTo(x, values[k + 1][1], x, values[k][1], x - dx / 2, values[k][1])
    path.cubicTo(0, values[0][1], 0, mid, 0, mid)
    path.closeSubpath()
    return path


class Times(QWidget):
    inspect = Signal(int)
    drill = Signal(int)
    seek = Signal(float)

    def __init__(self):
        super().__init__()
        self.setMouseTracking(True)
        self.setFixedHeight(87)
        self.history = self.cursor = self.cache = None
        self.replay = self.bloom = False
        self.head = None
        self.settled = QTimer(self, singleShot=True, interval=100)
        self.settled.timeout.connect(self.settle_size)
        self.spot = self.former = None
        self.focus = tween(self, 185, lambda _: self.update())
        self.outlines = {}
        self.grow = tween(self, 415, lambda _: self.update())
        self.prior = {}
        self.grow.finished.connect(self.prior.clear)
        self.sweep = tween(self, 720, lambda _: self.update())
        self.setAccessibleName(
            "Focused time by app. Hover to inspect or select a date to open it."
        )

    def highlight(self, key, animate):
        if self.spot == key:
            return
        self.focus.stop()
        self.former, self.spot = self.spot, key
        if animate:
            self.focus.start()
        self.update()

    def follow(self, position):
        if (self.replay or self.bloom) and self.isVisible():
            old = self.head
            self.head = position
            if old is None:
                self.update()
            else:
                dx = self.width() / len(self.bars)
                x1, x2 = sorted((old * dx, position * dx))
                self.update(int(x1) - 7, 0, int(x2 - x1) + 15, self.height() - 20)

    def settle(self):
        self.focus.stop()
        self.spot = self.former = None
        self.grow.stop()
        self.sweep.stop()
        self.prior.clear()
        self.update()

    def heights(self):
        if not self.prior:
            return self.layers
        u = self.grow.currentValue()
        empty = [0.0] * len(self.bars)
        return {
            key: [
                a + (b - a) * u
                for a, b in zip(self.prior.get(key, empty), self.layers.get(key, empty))
            ]
            for key in dict.fromkeys((*self.prior, *self.layers))
        }

    def display(self, h, picked, animate=False):
        morph = animate and h is self.history and picked != self.picked
        old = self.heights() if morph else {}
        self.settle()
        self.cache = None
        self.history = h
        self.cursor = self.head = None
        self.picked = picked
        self.low, self.high = h.low, h.high
        apps = [picked] if picked else h.groups(None)
        self.bars = []
        self.apps = apps
        for i in range(self.low, self.high):
            best = max(apps, key=lambda a: a.amounts[i])
            value = picked.amounts[i] if picked else h.totals[i]
            self.bars.append((value, best.tint, best))
        peak = max(v for v, _, _ in self.bars) or 1
        self.outlines.clear()
        self.layers = {
            a.index: [v / peak for v in a.amounts[self.low : self.high]] for a in apps
        }
        self.colors = {
            **(self.colors if old else {}),
            **{a.index: a.tint for a in apps},
        }
        if old:
            self.prior.update(old)
            self.grow.start()
        elif animate:
            self.sweep.start()
        self.setCursor(
            Qt.CursorShape.PointingHandCursor
            if self.replay or self.bloom or h.lens != "Day"
            else Qt.CursorShape.CrossCursor
        )
        self.update()

    def readout(self, index):
        value, _, top = self.bars[index - self.low]
        if not value:
            return "No focus" if self.history.bins[index]["observed"] else "Untracked"
        if self.picked or top.amounts[index] == value:
            return f"{top.name}  {duration(value)}"
        ranked = sorted(self.apps, key=lambda a: -a.amounts[index])
        names = [f"{a.name}  {duration(a.amounts[index])}" for a in ranked[:2]]
        return f"{duration(value)} total    ·    " + "    /    ".join(names)

    def index(self, event):
        return min(
            len(self.bars) - 1,
            max(0, int(event.position().x() / self.width() * len(self.bars))),
        )

    def mousePressEvent(self, event):
        if event.button() == Qt.MouseButton.LeftButton:
            if self.replay or self.bloom:
                self.seek.emit(event.position().x() / self.width() * len(self.bars))
            elif self.history.lens != "Day":
                self.drill.emit(self.index(event) + self.low)

    def mouseDoubleClickEvent(self, event):
        if (
            (self.bloom or self.replay)
            and self.history.lens != "Day"
            and event.button() == Qt.MouseButton.LeftButton
        ):
            self.drill.emit(self.index(event) + self.low)

    def mouseMoveEvent(self, event):
        if (self.replay or self.bloom) and event.buttons() & Qt.MouseButton.LeftButton:
            self.seek.emit(event.position().x() / self.width() * len(self.bars))
        index = self.index(event)
        if index != self.cursor:
            self.cursor = index
            self.inspect.emit(index + self.low)
            self.update()

    def leaveEvent(self, event):
        self.cursor = None
        self.inspect.emit(-1)
        self.update()

    def resizeEvent(self, event):
        if self.cache is not None:
            self.settled.start()

    def settle_size(self):
        self.cache = None
        self.outlines.clear()
        self.update()

    def flow(self, p, mid, dx):
        p.setRenderHint(QPainter.RenderHint.Antialiasing)
        layers = self.heights()
        top = [mid - (mid - 5) * sum(column) for column in zip(*layers.values())]
        clip = QPainterPath()
        for i in range(len(self.bars)):
            if self.history.bins[i + self.low]["observed"]:
                clip.addRect(QRectF(dx * i, 0, dx, mid * 2))
            else:
                p.fillRect(QRectF(dx * i, mid - 1, dx, 2), QColor(ink.line))
        p.save()
        self.clip = clip
        p.setClipPath(clip)
        p.setPen(QPen(QColor(ink.guide), 1, Qt.PenStyle.DotLine))
        p.drawLine(QPointF(0, mid), QPointF(self.width(), mid))
        for key, amounts in layers.items():
            bottom = [v + 2 * (mid - 5) * a for v, a in zip(top, amounts)]
            if any(amounts):
                path = stream(list(zip(top, bottom)), dx, mid)
                color = self.colors[key]
                gradient = QLinearGradient(0, 4, 0, mid * 2 - 4)
                gradient.setColorAt(0, QColor(color))
                gradient.setColorAt(0.58, alpha(color, 211))
                gradient.setColorAt(1, alpha(color, 122))
                p.fillPath(path, gradient)
                self.outlines[key] = path
            top = bottom
        p.restore()

    def paintEvent(self, event):
        if not self.history:
            return
        p = QPainter(self)
        w = self.width()
        mid = (self.height() - 21) / 2
        dx = w / len(self.bars)
        ratio = self.devicePixelRatioF()
        if self.prior:
            self.flow(p, mid, dx)
        else:
            if self.cache is None or self.cache.devicePixelRatio() != ratio:
                self.cache = QPixmap(self.size() * ratio)
                self.cache.setDevicePixelRatio(ratio)
                self.cache.fill(Qt.GlobalColor.transparent)
                canvas = QPainter(self.cache)
                self.flow(canvas, mid, dx)
                canvas.end()
            if self.settled.isActive() and self.cache.size() != self.size() * ratio:
                p.setRenderHint(QPainter.RenderHint.SmoothPixmapTransform)
                p.drawPixmap(self.rect(), self.cache)
                self.labels(p, dx, w)
                if self.head is not None:
                    self.paint_head(p, dx, mid)
                p.end()
                return
            if self.sweep.state() == QVariantAnimation.State.Running:
                u = self.sweep.currentValue()
                edge = (w + 150) * u - 75
                p.drawPixmap(0, 0, self.cache)
                # A single travelling highlight follows the ribbons, then goes idle.
                p.save()
                p.setCompositionMode(QPainter.CompositionMode.CompositionMode_Plus)
                for radius in (54, 32, 15, 6):
                    p.setOpacity(0.09)
                    p.setClipRect(QRectF(edge - radius, 0, 2 * radius, 2 * mid))
                    p.drawPixmap(0, 0, self.cache)
                p.restore()
            else:
                p.drawPixmap(0, 0, self.cache)
        fading = self.focus.state() == QVariantAnimation.State.Running
        if self.spot in self.outlines or (fading and self.former in self.outlines):
            u = self.focus.currentValue() if fading else 1
            p.save()
            p.setRenderHint(QPainter.RenderHint.Antialiasing)
            p.setClipPath(self.clip)
            opacity = 1 - u if self.spot is None else u if self.former is None else 1
            p.fillRect(QRectF(0, 0, w, mid * 2), alpha(ink.base, round(146 * opacity)))
            for key, strength in ((self.former, 1 - u), (self.spot, u)):
                if strength and key in self.outlines:
                    p.setOpacity(strength)
                    p.fillPath(self.outlines[key], QColor(self.colors[key]))
            p.restore()
        if event.rect().bottom() >= self.height() - 19:
            self.labels(p, dx, w)
        if self.head is not None:
            self.paint_head(p, dx, mid)
        if self.cursor is not None:
            self.paint_cursor(p, dx, mid)

    def labels(self, p, dx, w):
        p.setFont(font(11, 500, MONO))
        last = -100
        for i in range(len(self.bars)):
            x = i * dx
            if x - last > max(65, w / 10) and x + 40 < w:
                label = self.history.tick(i + self.low)
                if (
                    self.history.lens == "Week"
                    and i
                    and label == self.history.tick(i + self.low - 1)
                ):
                    continue
                last = x
                p.setPen(QColor(ink.muted))
                p.drawText(QPointF(x, self.height() - 5), label)

    def paint_head(self, p, dx, mid):
        x = min(self.width() - 3, max(3, self.head * dx))
        p.fillRect(QRectF(0, 0, x, 2 * mid), alpha(ink.base, 64))
        p.setRenderHint(QPainter.RenderHint.Antialiasing)
        p.setPen(QPen(QColor(ink.text), 2))
        p.drawLine(QPointF(x, 3), QPointF(x, 2 * mid - 3))
        p.setBrush(QColor(ink.text))
        p.drawEllipse(QPointF(x, 4), 3, 3)

    def paint_cursor(self, p, dx, mid):
        p.setRenderHint(QPainter.RenderHint.Antialiasing)
        i = self.cursor
        x = (i + 0.5) * dx
        height = (mid - 5) * sum(series[i] for series in self.heights().values())
        p.fillRect(QRectF(x - dx / 2, 0, dx, mid * 2), alpha(ink.text, 20))
        p.setPen(QPen(QColor(ink.text), 1.4))
        p.drawLine(QPointF(x, 0), QPointF(x, mid * 2))
        p.setBrush(QColor(ink.base))
        for y in (mid - height, mid + height):
            p.drawEllipse(QPointF(x, y), 3.5, 3.5)
