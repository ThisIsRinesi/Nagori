"""An optional, evenly spaced clock for inspection and playback."""

from datetime import datetime
from itertools import groupby

from PySide6.QtCore import Qt, QPointF, QRectF, Signal, QVariantAnimation
from PySide6.QtGui import QColor, QPainter, QPen
from PySide6.QtWidgets import QWidget

from theme import alpha, font, glow, ink, mix, MONO
from motion import HOVER_MS, tween
from history import duration


def clock_marks(history, dx, w):
    """Anchor the scale to familiar hours, days and month boundaries."""
    if history.presentation:
        return
    lens = history.lens
    spacing = 48 if lens == "Year" else max(64, w / 12)
    if lens == "Day":
        first = history.bins[history.low]
        minutes = (first["end"] - first["start"]) / 60
        # Avoid floating-point noise changing the stride on a one-pixel resize.
        step = round(spacing * minutes / dx, 6)
        stride = next(
            (n for n in (10, 20, 30, 60, 120, 180, 240, 360, 720) if n >= step),
            1440,
        )
    last = -spacing
    for i, b in enumerate(history.bins[history.low:history.high]):
        x = i * dx
        if x - last < spacing - 0.01:
            continue
        at = datetime.fromtimestamp(b["start"])
        if lens == "Day" and (at.hour * 60 + at.minute) % stride:
            continue
        if lens == "Week" and at.hour:
            continue
        if lens == "Year" and at.day != 1:
            continue
        last = x
        yield x, at.strftime("%b") if lens == "Year" else history.tick(i + history.low)


def spans(bins):
    """Keep the full width of the clock, even across breaks in the recording."""
    start = 0
    for observed, run in groupby(bins, lambda b: bool(b["observed"])):
        end = start + sum(1 for _ in run)
        yield start, end, observed
        start = end


class Times(QWidget):
    inspect = Signal(int)
    drill = Signal(int)
    seek = Signal(float)

    def __init__(self):
        super().__init__()
        self.setMouseTracking(True)
        self.setFixedHeight(64)
        self.history = self.cursor = self.inspected = None
        self.seekable = False
        self.head = self.head_tint = None
        self.spot = self.former = None
        self.focus = tween(self, HOVER_MS, lambda _: self.update())
        self.setAccessibleName("Clock. Hover to inspect focus or select a date to open it.")

    def highlight(self, key, animate):
        if self.spot == key:
            return
        self.focus.stop()
        self.former, self.spot = self.spot, key
        if animate and self.isVisible():
            self.focus.start()
        self.update()

    def follow(self, position, tint=None):
        if self.seekable:
            old = self.head
            self.head = position
            self.head_tint = tint
            if not self.isVisible():
                return
            if old is None:
                self.update()
            else:
                dx = self.width() / len(self.bars)
                x1, x2 = sorted((old * dx, position * dx))
                self.update(int(x1) - 17, 0, int(x2 - x1) + 35, self.height() - 20)

    def settle(self):
        self.focus.stop()
        self.spot = self.former = None
        self.update()

    def display(self, h, picked):
        self.settle()
        self.history = h
        self.cursor = self.head = self.head_tint = self.inspected = None
        self.picked = picked
        self.low, self.high = h.low, h.high
        self.apps = [picked] if picked else h.groups(None)
        self.by_id = {a.index: a for a in self.apps}
        self.bars = []
        for i in range(self.low, self.high):
            best = max(self.apps, key=lambda a: a.amounts[i])
            value = picked.amounts[i] if picked else h.totals[i]
            self.bars.append((value, best.tint, best))
        self.setCursor(
            Qt.CursorShape.PointingHandCursor
            if self.seekable or h.lens != "Day"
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
            if self.seekable:
                self.seek.emit(event.position().x() / self.width() * len(self.bars))
            elif self.history.lens != "Day":
                self.drill.emit(self.index(event) + self.low)

    def mouseDoubleClickEvent(self, event):
        if (
            self.seekable
            and self.history.lens != "Day"
            and event.button() == Qt.MouseButton.LeftButton
        ):
            self.drill.emit(self.index(event) + self.low)

    def mouseMoveEvent(self, event):
        if self.seekable and event.buttons() & Qt.MouseButton.LeftButton:
            self.seek.emit(event.position().x() / self.width() * len(self.bars))
        index = self.index(event)
        if index != self.inspected:
            self.cursor = self.inspected = index
            self.inspect.emit(index + self.low)
            self.update()

    def leaveEvent(self, event):
        self.cursor = self.inspected = None
        self.inspect.emit(-1)
        self.update()

    def tick_color(self, i, key):
        value, tint, _ = self.bars[i]
        if not value:
            return ink.muted if self.history.bins[self.low + i]["observed"] else ink.guide
        app = self.by_id.get(key)
        if app:
            return app.tint if app.amounts[self.low + i] else mix(ink.base, tint, 0.25)
        return tint

    def paintEvent(self, event):
        if not self.history or not self.bars:
            return
        p = QPainter(self)
        p.setRenderHint(QPainter.RenderHint.Antialiasing)
        w = self.width()
        dx = w / len(self.bars)
        mid = (self.height() - 21) / 2
        fading = self.focus.state() == QVariantAnimation.State.Running
        # Only repaint ticks under the moving playhead on playback frames.
        left = max(0, int(event.rect().left() / dx) - 1)
        right = min(len(self.bars), int(event.rect().right() / dx) + 2)
        for i in range(left, right):
            x = (i + 0.5) * dx
            color = self.tick_color(i, self.spot)
            if fading:
                color = mix(self.tick_color(i, self.former), color, self.focus.currentValue())
            focused = self.bars[i][0]
            width = min(dx * 0.55, 3 if focused else 2)
            height = min(mid * 0.52, 11) if focused else 3
            p.setPen(QPen(QColor(color), width, Qt.PenStyle.SolidLine, Qt.PenCapStyle.RoundCap))
            if self.history.bins[self.low + i]["observed"]:
                p.drawLine(QPointF(x, mid - height), QPointF(x, mid + height))
            else:
                p.drawPoint(QPointF(x, mid))
        if self.cursor is not None:
            x = (self.cursor + 0.5) * dx
            p.setPen(QPen(QColor(ink.text), 1.4))
            p.drawLine(QPointF(x, 4), QPointF(x, 2 * mid - 4))
        if self.head is not None:
            self.paint_head(p, dx, mid)
        if event.rect().bottom() >= self.height() - 19:
            self.labels(p, dx, w)
        p.end()

    def labels(self, p, dx, w):
        p.setFont(font(11, 500, MONO))
        y = self.height() - 21
        if self.history.presentation:
            return
        right = -10
        for x, label in clock_marks(self.history, dx, w):
            width = p.fontMetrics().horizontalAdvance(label) + 2
            left = max(0, min(x - width / 2, w - width))
            if left < right + 9:
                continue
            right = left + width
            p.setPen(QColor(ink.guide))
            p.drawLine(QPointF(x, y - 1), QPointF(x, y + 3))
            p.setPen(QColor(ink.muted))
            p.drawText(QRectF(left, y + 3, width, 17), Qt.AlignmentFlag.AlignCenter, label)

    def paint_head(self, p, dx, mid):
        x = min(self.width() - 5, max(5, self.head * dx))
        tint = self.head_tint or ink.text
        p.save()
        p.translate(x, mid)
        p.scale(16, mid)
        glow(p, QPointF(), 1, tint, 108)
        p.restore()
        for color, width in ((alpha(ink.base, 170), 3.6), (QColor(ink.text), 1.35)):
            p.setPen(QPen(color, width))
            p.drawLine(QPointF(x, 5), QPointF(x, 2 * mid - 3))
        at = QPointF(x, 5)
        glow(p, at, 14, tint, 150)
        p.setPen(QPen(QColor(ink.base), 1.5))
        p.setBrush(QColor(tint))
        p.drawEllipse(at, 4.4, 4.4)
        p.setPen(Qt.PenStyle.NoPen)
        p.setBrush(alpha(ink.text, 208))
        p.drawEllipse(at, 1.6, 1.6)
