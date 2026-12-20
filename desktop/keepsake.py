"""Animated thread illustrations for Memories. All geometry is drawn locally."""

from math import sin, cos, tau
from random import Random
from time import monotonic
from zlib import crc32

from PySide6.QtCore import Qt, QPointF, QRectF
from PySide6.QtGui import (
    QPainter,
    QPainterPath,
    QColor,
    QPen,
    QLinearGradient,
    QPixmap,
)
from PySide6.QtWidgets import QWidget
from motion import FrameClock, tween
from theme import ink, alpha, mix, glow


def point(kind, t, v, wave, balance=0):
    """Sample a strand. The same curve guides its moving light."""
    a = t * tau
    if kind == "evening":
        # A setting sun and its low reflection share a horizon.
        r = 121 + 42 * v
        return (r + 10) * cos(a), 46 + (
            r * sin(a) if sin(a) <= 0 else (33 + 16 * v) * sin(a) + 12 * sin(8 * a + wave) * sin(a)
        )
    if kind == "weekend":
        r = 98 + 41 * cos(2 * a) + 19 * v
        return r * cos(a), r * sin(a + v * 0.7) + 33 * sin(2 * a)
    if kind == "then-now":
        # Days 1–28 trace the left loop. The larger share opens wider.
        scale = 0.88 + (balance if t % 1 >= 0.5 else -balance) * 0.23
        return -scale * (148 + 19 * v) * sin(a), (
            scale * (82 + 22 * v) * sin(2 * a + v * 0.25) + 13 * v * sin(a)
        )
    if kind == "debut":
        r = 97 + 32 * cos(5 * a + wave) + 17 * v
        return r * cos(a + v * 0.37), r * sin(a + v * 0.37)
    if kind == "duet":
        # Two loops cross and exchange places.
        return 165 * sin(a) * (1 + 0.11 * v), 79 * sin(2 * a + 0.48 * v) + 12 * v
    if kind == "reunion":
        # Concentric returning waves.
        r = 112 + v * 34 + 14 * sin(3 * a + v * 1.5 + wave)
        return r * cos(a) + 22 * v, r * sin(a) * 0.86 - 14 * v
    if kind == "trail":
        r = 14 + 148 * t + 13 * v
        a = 3.4 * a + 0.36 * v + wave
        return r * cos(a), r * sin(a) * 0.87
    if kind == "first":
        r = 91 + 39 * cos(7 * a + v * 1.7) + 21 * v
        return r * cos(a), r * sin(a)
    if kind == "spell":
        r = 104 + 18 * v + 29 * sin(3 * a + v * 2.1)
        return r * cos(a) + 25 * sin(a * 2), r * sin(a)
    if kind == "anniversary":
        r = 110 + 14 * v + 16 * sin(12 * a + 0.6 * v)
        return r * cos(a + 0.24 * v), r * sin(a + 0.24 * v)
    return 140 * cos(a), 96 * sin(a + v * 0.83)


def star(p, at, r, tint):
    p.setBrush(QColor(tint))
    p.setPen(Qt.PenStyle.NoPen)
    path = QPainterPath(at + QPointF(0, -r))
    for dx, dy in ((0.72, 0), (0, 1), (-0.72, 0), (0, -1)):
        path.quadTo(at, at + QPointF(r * dx, r * dy))
    p.drawPath(path)


class Keepsake(QWidget):
    def __init__(self):
        super().__init__()
        self.setAttribute(Qt.WidgetAttribute.WA_TransparentForMouseEvents)
        self.story = None
        self.reduced = False
        self.clock = FrameClock(self)
        self.clock.timeout.connect(self.update)
        self.arrival = tween(self, 620, lambda _: self.update())
        self.image = None
        self.origin = monotonic()

    def set_story(self, story, reduced):
        self.story = story
        self.highlight = None
        self.pearls = {}
        self.reduced = reduced
        self.arrival.stop()
        self.origin = monotonic()
        self.image = None
        if story:
            self.seed = crc32(f"{story['kind']}/{story['at']}".encode())
            self.balance = 0
            if story["kind"] == "then-now":
                before = story["before"] / story["before_total"]
                after = story["after"] / story["after_total"]
                self.balance = (after - before) / max(0.001, before + after)
            self.wave = (self.seed % 108) * tau / 108
            shades = {"evening": (4, 2, 0), "then-now": (1, 3, 4), "weekend": (5, 0, 2)}
            indices = shades.get(story["kind"], [(self.seed + i) % 7 for i in (0, 2, 4)])
            self.colors = [ink.colors[i] for i in indices]
            if not reduced:
                self.arrival.start()
        self.sync()

    def sync(self):
        if self.story and self.isVisible() and not self.reduced:
            self.clock.start()
        else:
            self.clock.stop()
        self.update()

    def showEvent(self, event):
        self.sync()

    def hideEvent(self, event):
        self.clock.stop()
        self.arrival.stop()

    def render_threads(self):
        # Bucket the texture resolution so a tiling resize reuses the artwork.
        scale = self.resolution
        self.image = QPixmap(round(460 * scale), round(376 * scale))
        self.image.fill(Qt.GlobalColor.transparent)
        p = QPainter(self.image)
        p.setRenderHint(QPainter.RenderHint.Antialiasing)
        p.scale(scale, scale)
        p.translate(230, 188)
        c1, c2, c3 = self.colors
        rng = Random(self.seed)
        glow(p, QPointF(-42, -16), 171, c1, 44)
        glow(p, QPointF(59, 15), 155, c2, 39)
        for i in range(155):
            x, y = rng.uniform(-200, 200), rng.uniform(-170, 170)
            if x * x + y * y > 186**2:
                continue
            p.setBrush(alpha(self.colors[i % 3], rng.randrange(35, 175)))
            r = rng.uniform(0.22, 1.04)
            p.drawEllipse(QPointF(x, y), r, r)
        kind = self.story["kind"]
        gradient = QLinearGradient(-142, -70, 142, 65)
        for frac, color in [
            (0, c1),
            (0.34, mix(c1, ink.text, 0.48)),
            (0.58, c3),
            (1, c2),
        ]:
            gradient.setColorAt(frac, QColor(color))
        for i in range(33):
            v = i / 16 - 1
            path = QPainterPath(QPointF(*point(kind, 0, v, self.wave, self.balance)))
            for j in range(1, 193):
                path.lineTo(*point(kind, j / 192, v, self.wave, self.balance))
            p.setBrush(Qt.BrushStyle.NoBrush)
            p.setOpacity(0.9 if i % 16 == 0 else 0.26 + 0.25 * cos(i * 0.5) ** 2)
            p.setPen(QPen(gradient, 1.12 if i % 16 == 0 else 0.64))
            p.drawPath(path)
        p.setOpacity(1)
        # One pearl per date with matching focus. Untracked days stay dark.
        values = self.story["trace"]
        peak = max((s or 0 for s in values), default=0) or 1
        for i, value in enumerate(values):
            if not value:
                continue
            v = i / max(1, len(values) - 1)
            t = 0.03 + 0.94 * v
            if kind == "then-now":
                t = 0.025 + 0.45 * (i % 28) / 27 + (0.5 if i >= 28 else 0)
            at = QPointF(*point(kind, t, 0.95, self.wave, self.balance))
            self.pearls[i] = at
            r = 1.25 + 3.2 * (value / peak) ** 0.5
            glow(p, at, r * 4, c2 if kind == "then-now" and i >= 28 else c1, 120)
            p.setBrush(QColor(ink.text))
            p.drawEllipse(at, r, r)
            if i == self.story["marker"]:
                star(p, at, 13, ink.text)
        p.end()

    def paintEvent(self, event):
        if not self.story:
            return
        scale = max(0.01, min(self.width() / 416, self.height() / 358))
        resolution = min(3, max(1.5, round(scale * self.devicePixelRatioF() * 2) / 2))
        if self.image is None or self.resolution != resolution:
            self.resolution = resolution
            self.render_threads()
        p = QPainter(self)
        p.setRenderHint(QPainter.RenderHint.Antialiasing)
        p.setRenderHint(QPainter.RenderHint.SmoothPixmapTransform)
        p.translate(self.width() / 2, self.height() / 2)
        now = 0 if self.reduced else monotonic() - self.origin
        u = (
            self.arrival.currentValue()
            if self.arrival.state() == self.arrival.State.Running
            else 1
        )
        p.setOpacity(u)
        scale *= 0.95 + 0.05 * u + 0.009 * sin(now * 1.12)
        p.scale(scale, scale)
        p.rotate(-5 * (1 - u) + 1.6 * sin(now * 0.45))
        p.drawPixmap(
            QRectF(-230, -188, 460, 376), self.image, QRectF(self.image.rect())
        )
        kind = self.story["kind"]
        if self.highlight in self.pearls:
            at = self.pearls[self.highlight]
            glow(p, at, 24, self.colors[0], 210)
            p.setBrush(Qt.BrushStyle.NoBrush)
            p.setPen(QPen(QColor(ink.text), 1.5))
            p.drawEllipse(at, 11, 11)
        for i, v in enumerate((-0.78, 0, 0.78)):
            t = (now * (0.04 + 0.007 * i) + 0.32 * i + 0.08) % 1
            if i == 1 and kind != "trail":
                t = 1 - t
            at = QPointF(*point(kind, t, v, self.wave, self.balance))
            opacity = min(1, t * 12, (1 - t) * 12) if kind == "trail" else 1
            p.setOpacity(u * opacity)
            glow(p, at, 25, self.colors[i], 200)
            star(p, at, 8 + 2 * sin(now * 3 + i), ink.text)
            for j in range(1, 18):
                trail = t - j * 0.002 * (-1 if i == 1 and kind != "trail" else 1)
                if kind == "trail" and trail <= 0:
                    continue
                x, y = point(kind, trail, v, self.wave, self.balance)
                p.setBrush(alpha(ink.text, 185 - 10 * j))
                r = 1.85 - j * 0.09
                p.drawEllipse(QPointF(x, y), r, r)
        p.end()
