"""Short, interruptible transitions for the desktop viewer."""

import re
from time import monotonic
from shiboken6 import isValid
from math import pi, sin
from PySide6.QtCore import (
    QEvent,
    QTimer,
    QEasingCurve,
    QPointF,
    QRectF,
    Qt,
    QVariantAnimation,
)
from PySide6.QtGui import QColor, QFont, QFontMetricsF, QPainter, QPainterPath, QPolygonF, QPen
from PySide6.QtWidgets import QLabel, QSizePolicy, QWidget, QPushButton

from theme import ink, alpha


HOVER_MS = 165


def tween(parent, ms, frame, curve=QEasingCurve.Type.OutCubic):
    animation = QVariantAnimation(parent)
    animation.setDuration(ms)
    animation.setStartValue(0.0)
    animation.setEndValue(1.0)
    animation.setEasingCurve(curve)
    animation.valueChanged.connect(frame)
    return animation


class Tab(QPushButton):
    """Native keyboard and screen reader behaviour with a soft hover highlight."""

    def __init__(self, name, selector):
        super().__init__(name, selector)
        self.setAccessibleName(name)
        self.setCursor(Qt.CursorShape.PointingHandCursor)
        self.hover = 0.0
        self.highlight = tween(self, HOVER_MS, self.frame)
        self.selector = selector

    def frame(self, value):
        self.hover = value
        self.selector.update()

    def highlight_to(self, target):
        self.highlight.stop()
        if self.selector.reduced:
            self.frame(target)
        else:
            self.highlight.setStartValue(self.hover)
            self.highlight.setEndValue(target)
            self.highlight.start()

    def enterEvent(self, event):
        self.highlight_to(1.0)
        super().enterEvent(event)

    def leaveEvent(self, event):
        self.highlight_to(0.0)
        super().leaveEvent(event)


class Caption(QLabel):
    """Fade short annotations between subjects, keeping time scrubbing immediate."""

    def __init__(self):
        super().__init__()
        self.setTextFormat(Qt.TextFormat.PlainText)
        self.shift = tween(
            self, 320, lambda _: self.update(), QEasingCurve.Type.InOutCubic
        )

    def settle(self):
        self.shift.stop()
        self.update()

    def set_value(self, value, animate):
        if value == self.text():
            return
        self.old = self.text()
        self.setText(value)
        self.shift.stop()
        if self.old and animate:
            self.shift.start()

    def paintEvent(self, event):
        p = QPainter(self)
        box = QRectF(self.rect())
        if self.alignment() & Qt.AlignmentFlag.AlignLeft:
            # The same three strands as the Nagori mark, leading into the readout.
            p.setRenderHint(QPainter.RenderHint.Antialiasing)
            mid = box.center().y()
            for i, tint in enumerate(ink.colors[:3]):
                p.setPen(QPen(QColor(tint), 1.55, Qt.PenStyle.SolidLine, Qt.PenCapStyle.RoundCap))
                y = mid + 3 * (i - 1)
                line = QPainterPath(QPointF(1, y))
                line.cubicTo(8, y - 10, 14, y + 10, 21, y)
                p.drawPath(line)
            box.setLeft(31)
        p.setPen(QColor(ink.secondary))
        u = (
            self.shift.currentValue()
            if self.shift.state() == QVariantAnimation.State.Running
            else 1
        )
        if u < 1:
            p.setOpacity(1 - smooth(u / 0.55))
            self.draw_line(p, box, self.old)
        p.setOpacity(smooth((u - 0.38) / 0.62))
        self.draw_line(p, box, self.text())

    def draw_line(self, p, box, text):
        visible = self.fontMetrics().elidedText(
            text, Qt.TextElideMode.ElideMiddle, max(0, int(box.width()) - 2)
        )
        p.drawText(box, self.alignment(), visible)


class Selector(QWidget):
    """Keep the indicator attached to the button even when tiling changes."""

    def __init__(self, *, navigation=False):
        super().__init__()
        self.navigation = navigation
        self.active = None
        self.reduced = False
        self.glide = tween(
            self, 320, lambda _: self.update(), QEasingCurve.Type.InOutCubic
        )

    def motion(self, reduced):
        self.reduced = reduced
        if reduced:
            self.glide.stop()
            for tab in self.findChildren(Tab):
                tab.highlight_to(float(tab.underMouse()))

    def position(self):
        target = QRectF(self.active.geometry())
        if self.glide.state() != QVariantAnimation.State.Running:
            return target
        u = self.glide.currentValue()
        a = self.source
        stretch = min(14, abs(a.x() - target.x()) * 0.1) * sin(pi * u)
        return QRectF(
            a.x() + (target.x() - a.x()) * u - stretch,
            target.y(),
            a.width() + (target.width() - a.width()) * u + stretch * 2,
            target.height(),
        )

    def select(self, button, animate):
        if self.active and animate:
            self.source = self.position()
            self.glide.stop()
            self.active = button
            self.glide.start()
        else:
            self.glide.stop()
            self.active = button
        self.update()

    def resizeEvent(self, event):
        self.glide.stop()

    def paintEvent(self, event):
        if self.active is None:
            return
        p = QPainter(self)
        p.setRenderHint(QPainter.RenderHint.Antialiasing)
        if not self.navigation:
            p.setPen(QPen(alpha(ink.text, 24), 1))
            p.setBrush(QColor(ink.subtle))
            p.drawRoundedRect(QRectF(self.rect()).adjusted(0.5, 0.5, -0.5, -0.5), 13, 13)
        p.setPen(Qt.PenStyle.NoPen)
        for tab in self.findChildren(Tab):
            if tab != self.active and tab.hover:
                p.setBrush(alpha(ink.text, round(16 * tab.hover)))
                p.drawRoundedRect(QRectF(tab.geometry()), 9, 9)
        rect = self.position()
        if self.navigation:
            p.setBrush(alpha(ink.colors[0], 21))
            p.drawRoundedRect(rect, 9, 9)
            p.setBrush(QColor(ink.colors[0]))
            p.drawRoundedRect(QRectF(rect.left() + 9, rect.bottom(), rect.width() - 18, 2), 1, 1)
        else:
            p.setBrush(QColor(ink.selection))
            p.setPen(QPen(alpha(ink.colors[0], 54), 1))
            p.drawRoundedRect(rect, 9, 9)


class Metric(QLabel):
    """Use the real old and new strings, with smaller units and tabular digits."""

    def __init__(self):
        super().__init__()
        self.setSizePolicy(QSizePolicy.Policy.Ignored, QSizePolicy.Policy.Preferred)
        self.roll = tween(
            self, 235, lambda _: self.update(), QEasingCurve.Type.InOutCubic
        )
        self.old = ""

    def set_value(self, text, animate):
        if self.text() == text:
            return
        self.roll.stop()
        self.old = self.text()
        self.setText(text)
        if animate and self.old:
            self.roll.start()

    def paintEvent(self, event):
        p = QPainter(self)
        p.setRenderHint(QPainter.RenderHint.TextAntialiasing)
        u = (
            self.roll.currentValue()
            if self.roll.state() == QVariantAnimation.State.Running
            else 1
        )
        if u < 1:
            self.draw_value(p, self.old, -u, 1 - u)
        self.draw_value(p, self.text(), 1 - u, u)

    def draw_value(self, p, text, offset, opacity):
        runs = re.findall(r"[0-9,]+|[a-z]+| +|—", text)
        if not runs:
            return
        number = self.font()
        if hasattr(number, "setFeature"):
            number.setFeature(QFont.Tag("tnum"), 1)
        number.setLetterSpacing(
            QFont.SpacingType.AbsoluteSpacing, -0.035 * number.pixelSize()
        )
        unit = QFont(number)
        unit.setPixelSize(round(number.pixelSize() * 0.66))
        unit.setWeight(QFont.Weight.Medium)
        parts = []
        for run in runs:
            small = run.isalpha()
            face = unit if small else number
            width = QFontMetricsF(face).horizontalAdvance(run)
            parts.append((run, face, width, ink.muted if small else ink.text))
        extent = sum(part[2] for part in parts)
        scale = min(1.0, (self.width() - 2) / max(1, extent))
        metrics = QFontMetricsF(number)
        right = self.alignment() & Qt.AlignmentFlag.AlignRight
        x = self.width() - extent * scale - 1 if right else 0
        baseline = (
            self.height() * (0.5 + offset * 0.56)
            + (metrics.ascent() - metrics.descent()) * 0.5
        )
        p.save()
        p.setOpacity(opacity)
        p.translate(x, baseline)
        p.scale(scale, scale)
        for run, face, width, color in parts:
            p.setFont(face)
            p.setPen(QColor(color))
            p.drawText(QPointF(0, 0), run)
            p.translate(width, 0)
        p.restore()


def smooth(t):
    t = max(0.0, min(t, 1.0))
    return t * t * (3 - 2 * t)


class Changeover(QWidget):
    """Paint above a live destination. An interrupted change starts at the visible frame."""

    def __init__(self, parent):
        super().__init__(parent)
        self.setAttribute(Qt.WidgetAttribute.WA_TransparentForMouseEvents)
        self.hide()
        self.run = tween(self, 440, lambda _: self.update(), QEasingCurve.Type.Linear)
        self.run.finished.connect(self.finish)
        self.before = self.after = self.growth = None
        self.shapes = []
        self.waiting = False
        self.direction = 0
        self.dim = 0.0
        self.wake = tween(self, 350, lambda _: self.update(), QEasingCurve.Type.Linear)

    def finish(self):
        self.run.stop()
        self.wake.stop()
        self.waiting = False
        self.direction = 0
        self.dim = 0.0
        self.hide()
        self.setAttribute(Qt.WidgetAttribute.WA_OpaquePaintEvent, False)
        self.before = self.after = self.growth = None
        self.shapes = []

    def capture(self):
        parent = self.parentWidget()
        pixmap = parent.grab()
        self.finish()
        self.before = pixmap
        self.setGeometry(parent.rect())

    def hold(self):
        self.capture()
        self.waiting = True
        self.raise_()
        self.show()
        self.wake.start()

    def fade(self, ms=190, direction=0):
        self.direction = direction
        if self.before is None:
            return
        self.wake.stop()
        self.waiting = False
        self.run.stop()
        self.run.setDuration(ms)
        self.shapes = []
        self.raise_()
        self.show()
        self.run.start()

    def sample(self, graph):
        offset = QPointF(graph.mapTo(self.parentWidget(), QPointF()))
        return {
            k: (color, [(a + offset, b + offset) for a, b in pairs])
            for k, (color, pairs) in graph.bands(64).items()
        }

    def morph(self, source, destination, direction=1, *, growth=None):
        self.direction = direction
        self.setGeometry(self.parentWidget().rect())
        # Both chart geometries describe the same app IDs in the same snapshot.
        # Bloom keeps growing during the handoff. Let the real widget paint
        # underneath, and follow its moving tips instead of freezing the buds.
        self.growth = growth
        self.after = self.parentWidget().grab() if growth is None else None
        self.setAttribute(Qt.WidgetAttribute.WA_OpaquePaintEvent, growth is None)
        w, h = self.width(), self.height()
        spacing = h * 0.61 / max(1, len(source))
        for index, (key, (color, points)) in enumerate(source.items()):
            if key not in destination:
                self.finish()
                return
            target = destination[key][1]
            # Each colour has its own crossing height, ordered by focused time.
            mid = h * 0.195 + spacing * (index + 0.5)
            half = min(spacing * 0.27, 28)
            samples = []
            for i, ((a, b), (c, d)) in enumerate(zip(points, target)):
                f = i / (len(points) - 1)
                if growth is not None:
                    # Fan out by flower position before settling onto the living stems.
                    x = (
                        0.10 * (a.x() + b.x())
                        + 0.40 * (c.x() + d.x())
                        + 0.17 * w * (f - 0.5)
                    )
                    y = (
                        0.10 * (a.y() + b.y())
                        + 0.40 * (c.y() + d.y())
                        - 0.12 * h * sin(pi * f)
                    )
                    half_at = half * 0.72 * sin(pi * f)
                    delay = 0.08 * (
                        1 - f if target[0][0].y() < target[-1][0].y() else f
                    )
                else:
                    # Bow toward the destination and stagger the leading edge.
                    x = (
                        w * (0.11 + 0.78 * f) * 0.65
                        + (a.x() + b.x() + c.x() + d.x()) * 0.0875
                    )
                    y = (
                        mid * 0.8
                        + (a.y() + b.y() + c.y() + d.y()) * 0.05
                        + min(28, h * 0.063)
                        * sin(2 * pi * f + index * 0.42)
                        * direction
                    )
                    half_at = half * (0.28 + 0.72 * sin(pi * f))
                    delay = 0.16 * (
                        f if direction > 0 else 1 - f
                    ) + 0.045 * index / max(1, len(source) - 1)
                samples.append(
                    (
                        a.x(),
                        a.y(),
                        b.x(),
                        b.y(),
                        c.x(),
                        c.y(),
                        d.x(),
                        d.y(),
                        x,
                        y - half_at,
                        y + half_at,
                        delay,
                    )
                )
            self.shapes.append((key, QColor(color), samples))
        self.raise_()
        self.show()
        self.run.setDuration(695 if growth is not None else 525)
        self.run.start()

    def paintEvent(self, event):
        if self.before is None:
            return
        p = QPainter(self)
        t = self.run.currentValue()
        if not self.shapes:
            if self.waiting:
                self.dim = smooth((self.wake.currentValue() - 0.35) / 0.65)
            opacity = 1 if self.waiting else 1 - smooth(t)
            p.setOpacity(opacity)
            p.drawPixmap(
                round(-self.direction * min(65, self.width() * 0.09) * (1 - opacity)),
                0,
                self.before,
            )
            if self.dim:
                p.setOpacity(self.dim * opacity * 0.86)
                p.fillRect(self.rect(), QColor(ink.base))
                p.setPen(QColor(ink.text))
                p.drawText(
                    self.rect(), Qt.AlignmentFlag.AlignCenter, "Reading activity…"
                )
            return
        reveal = smooth((t - 0.59) / 0.35)
        if self.growth is not None:
            p.setOpacity(1 - smooth((t - 0.24) / 0.49))
        p.fillRect(self.rect(), QColor(ink.base))
        if t < 0.38:
            p.setOpacity(1 - smooth((t - 0.02) / 0.36))
            p.drawPixmap(0, 0, self.before)
        if t > 0.59 and self.after is not None:
            p.setOpacity(reveal)
            p.drawPixmap(0, 0, self.after)
        p.setRenderHint(QPainter.RenderHint.Antialiasing)
        envelope = smooth(t / 0.29) * (1 - smooth((t - 0.63) / 0.35))
        shimmer = sin(t * pi) ** 2
        extents = self.growth() if self.growth else {}
        for key, tint, samples in self.shapes:
            edge, base = [], []
            extent = extents.get(key, 1.0)
            last = len(samples) - 1
            origin = last if samples[0][5] < samples[-1][5] else 0
            for i, (ax, ay, bx, by, cx, cy, dx, dy, x, y, z, delay) in enumerate(
                samples
            ):
                if extent < 1:
                    # Resample the visible segment of the curve, anchored at its root.
                    at = origin + (i - origin) * extent
                    j = min(int(at), last - 1)
                    a, b = samples[j], samples[j + 1]
                    v = at - j
                    cx = a[4] + (b[4] - a[4]) * v
                    cy = a[5] + (b[5] - a[5]) * v
                    dx = a[6] + (b[6] - a[6]) * v
                    dy = a[7] + (b[7] - a[7]) * v
                u = (t - delay) / 0.795
                start = 1 - smooth(u / 0.64)
                end = smooth((u - 0.36) / 0.64)
                middle = 1 - start - end
                edge.append(
                    QPointF(
                        ax * start + cx * end + x * middle,
                        ay * start + cy * end + y * middle,
                    )
                )
                base.append(
                    QPointF(
                        bx * start + dx * end + x * middle,
                        by * start + dy * end + z * middle,
                    )
                )
            if self.growth and key not in extents:
                # The selected flower is the only stalk in a solo view.
                p.setOpacity(0.86 * envelope * (1 - smooth((t - 0.17) / 0.31)))
            else:
                p.setOpacity(0.86 * envelope)
            p.setPen(QPen(tint, 1))
            p.setBrush(tint)
            p.drawPolygon(QPolygonF(edge + base[::-1]))
            if shimmer > 0.12 and self.growth is None:
                p.setOpacity(0.48 * envelope * shimmer)
                p.setPen(QPen(alpha(ink.base, 153), 0.9))
                for f in (0.22, 0.48, 0.74):
                    p.drawPolyline(
                        QPolygonF([a + (b - a) * f for a, b in zip(edge, base)])
                    )


class FrameClock(QTimer):
    """Pace continuous animation with the screen and suspend on loss of exposure."""

    def __init__(self, widget):
        super().__init__(widget)
        self.setTimerType(Qt.TimerType.PreciseTimer)
        self.handle = None
        self.obscured = False
        self.monitor = None
        self.wanted = False
        self.timeout.connect(self.schedule)
        self.set_rate(60)

    def set_rate(self, hz):
        self.period = 1000 / min(144, max(24, hz or 60))
        self.deadline = monotonic() * 1000 + self.period
        self.setInterval(round(self.period))

    def schedule(self):
        now = monotonic() * 1000
        self.deadline += self.period
        if self.deadline <= now:
            self.deadline = now + self.period
        delay = max(1, round(self.deadline - now))
        if delay != self.interval():
            self.setInterval(delay)

    def screen_changed(self, screen):
        if screen != self.monitor:
            if self.monitor and isValid(self.monitor):
                self.monitor.refreshRateChanged.disconnect(self.set_rate)
            self.monitor = screen
            if screen:
                screen.refreshRateChanged.connect(self.set_rate)
        self.set_rate(screen.refreshRate() if screen else 60)

    def start(self):
        self.wanted = True
        handle = self.parent().window().windowHandle()
        if handle and handle != self.handle:
            self.handle = handle
            handle.installEventFilter(self)
            handle.screenChanged.connect(self.screen_changed)
            self.screen_changed(handle.screen())
        self.sync()

    def stop(self):
        self.wanted = False
        super().stop()

    def sync(self):
        if not self.wanted or self.obscured:
            super().stop()
        elif not self.isActive():
            self.deadline = monotonic() * 1000 + self.period
            super().start()

    def eventFilter(self, watched, event):
        if event.type() == QEvent.Type.Expose:
            self.obscured = not watched.isExposed()
            self.sync()
        return False
