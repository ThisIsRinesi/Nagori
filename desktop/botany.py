"""Botanical drawing primitives for Bloom, in flower-local coordinates."""

from math import cos, sin, pi, sqrt, log1p, degrees
from random import Random
from zlib import crc32

from PySide6.QtCore import Qt, QPointF
from PySide6.QtGui import (
    QColor,
    QPainter,
    QPainterPath,
    QPen,
    QPixmap,
    QLinearGradient,
    QRadialGradient,
    QTransform,
)

from motion import smooth
from theme import ink, alpha, mix

GOLDEN = pi * (3 - sqrt(5))


def vector(angle, radius):
    return QPointF(cos(angle) * radius, sin(angle) * radius)


def wash(p, center, radius, color, strength):
    gradient = QRadialGradient(center, radius)
    gradient.setColorAt(0, alpha(color, strength))
    gradient.setColorAt(0.52, alpha(color, strength // 3))
    gradient.setColorAt(1, alpha(color, 0))
    p.setPen(Qt.PenStyle.NoPen)
    p.setBrush(gradient)
    p.drawEllipse(center, radius, radius)


def outline(curl, petal=True):
    path = QPainterPath()
    if petal:
        path.cubicTo(-0.42, -0.26, -1.74 + curl, -0.89, curl, -1)
        path.cubicTo(1.55 + curl, -0.92, 0.57, -0.29, 0, 0)
    else:
        path.cubicTo(-0.94, -0.3, curl - 1.4, -0.56, curl, -1)
        path.cubicTo(curl + 0.4, -0.68, 1.56, -0.42, 0, 0)
    return path


def blade(p, length, width, curl, tint, petal=True, fine=True):
    """Two transparent washes, a lit rim and curved lines following the fold."""
    p.save()
    p.scale(width, length)
    path = outline(curl, petal)
    gradient = QLinearGradient(0, 0, curl * 0.16, -1)
    gradient.setColorAt(0, alpha(mix(ink.base, tint, 0.23), 245))
    gradient.setColorAt(0.43, alpha(tint, 158 if petal else 80))
    gradient.setColorAt(0.85, alpha(tint, 207 if petal else 115))
    light = mix(tint, "#fff4d6", 0.66 if petal else 0.24)
    gradient.setColorAt(1, alpha(light, 237))
    p.fillPath(path, gradient)
    p.setBrush(Qt.BrushStyle.NoBrush)
    pen = QPen(alpha(light, 160 if petal else 88), 0.85)
    pen.setCosmetic(True)
    p.setPen(pen)
    p.drawPath(path)
    if fine:
        fold = QPainterPath()
        fold.cubicTo(0.18, -0.31, curl - 0.36, -0.73, curl, -1)
        if petal:
            fold.cubicTo(1.55 + curl, -0.92, 0.57, -0.29, 0, 0)
        else:
            fold.cubicTo(curl + 0.4, -0.68, 1.56, -0.42, 0, 0)
        p.fillPath(fold, alpha(ink.base, 48 if petal else 75))
        pen.setWidthF(0.75)
        for j in range(-3, 4) if petal else [0]:
            rib = QPainterPath(QPointF(0, -0.05))
            rib.cubicTo(
                j * 0.09,
                -0.36,
                curl + j * 0.32,
                -0.74,
                curl + j * 0.105,
                -0.98 + abs(j) * 0.018,
            )
            pen.setColor(alpha(light, 155 if j == 0 else 64))
            p.setPen(pen)
            p.drawPath(rib)
    p.restore()


def stem_path(root, at, r, phase):
    height = root.y() - at.y()
    dx = at.x() - root.x()
    bow = sin(phase) * min(height * 0.22, r * 0.85)
    path = QPainterPath(root)
    path.cubicTo(
        root + QPointF(dx * 0.16 + bow, -height * 0.46),
        at + QPointF(-dx * 0.28 - bow, height * 0.38),
        at,
    )
    return path


def stem(p, root, at, r, tint, phase, growth):
    """A cubic stem with alternating leaves positioned along its tangent."""
    height = root.y() - at.y()
    path = stem_path(root, at, r, phase)
    green = mix("#70be9a", tint, 0.22)
    if growth < 1:
        part = QPainterPath(root)
        for i in range(1, 25):
            part.lineTo(path.pointAtPercent(growth * i / 24))
    else:
        part = path
    gradient = QLinearGradient(root, at)
    gradient.setColorAt(0, alpha(green, 0))
    gradient.setColorAt(0.23, alpha(green, 150))
    gradient.setColorAt(1, alpha(tint, 208))
    p.setPen(QPen(gradient, max(1.25, min(4, r * 0.025))))
    p.setBrush(Qt.BrushStyle.NoBrush)
    p.drawPath(part)
    for j in range(3):
        f = 0.16 + j * 0.174 + 0.059 * sin(phase + j)
        k = smooth((growth - f) * 3)
        if k <= 0:
            continue
        p.save()
        p.translate(path.pointAtPercent(f))
        side = 1 if j % 2 else -1
        angle = 90 - path.angleAtPercent(f)
        p.rotate(angle + side * (26 + 22 * k + 9 * sin(phase + j)))
        length = min(height * 0.37, r * 1.43) * (1 - j * 0.15) * k
        blade(
            p, length, length * (0.115 + 0.04 * cos(phase)), side * 0.88, green, False
        )
        p.restore()
    return part.currentPosition()


class Flower:
    """Cache fully open petals. Only the growing tips need new paths each frame."""

    def __init__(self, app, ids, events, seed):
        self.app = app
        self.ids = ids
        self.phase = Random(crc32(app.key.encode()) ^ seed).uniform(-pi, pi)
        self.layer = None
        self.spec = []
        count = len(ids)
        for rank, i in enumerate(ids):
            seconds = events[i].seconds
            extent = 0.45 + 0.55 * min(1, log1p(seconds) / log1p(7200))
            if count < 5:
                angle = -pi / 2 + self.phase * 0.14 + (rank - (count - 1) / 2) * 0.84
                width = 0.49
            else:
                angle = self.phase + rank * (2 * pi / count if count < 10 else GOLDEN)
                width = max(0.09, min(0.48, 3.3 / count**0.82))
            self.spec.append((angle, extent, width, 0.44 * sin(rank * 11 + self.phase)))
        self.paths = []

    def place(self, center, radius, ratio):
        self.center = center
        self.radius = radius
        self.ratio = ratio
        self.layer = None
        self.paths = []
        for angle, extent, width, curl in self.spec:
            length = radius * extent
            tr = (
                QTransform()
                .rotate(degrees(angle) + 90)
                .translate(0, -radius * 0.04)
                .scale(width * length, length)
            )
            self.paths.append(tr.map(outline(curl)))
        side = max(1, round(radius * 1.1 * ratio))
        self.core = QPixmap(side, side)
        self.core.setDevicePixelRatio(ratio)
        self.core.fill(Qt.GlobalColor.transparent)
        painter = QPainter(self.core)
        painter.setRenderHint(QPainter.RenderHint.Antialiasing)
        self.core_offset = side / (2 * ratio)
        painter.translate(self.core_offset, self.core_offset)
        self.heart(painter)
        painter.end()

    def petal(self, p, j, k):
        angle, extent, width, curl = self.spec[j]
        length = self.radius * extent
        p.save()
        p.rotate(degrees(angle) + 90 - (1 - k) * (26 + 14 * curl))
        p.translate(0, -self.radius * 0.04)
        blade(
            p,
            length * (0.12 + 0.88 * k),
            length * width * (0.06 + 0.94 * k * k),
            curl,
            self.app.tint,
            True,
            len(self.spec) < 90,
        )
        p.restore()

    def petals(self, p, opened, unfolding):
        if self.layer is None or opened < self.baked:
            side = max(1, round(self.radius * 2.4 * self.ratio))
            self.layer = QPixmap(side, side)
            self.layer.setDevicePixelRatio(self.ratio)
            self.layer.fill(Qt.GlobalColor.transparent)
            self.baked = 0
        half = self.layer.width() / self.ratio / 2
        if opened > self.baked:
            paint = QPainter(self.layer)
            paint.setRenderHint(QPainter.RenderHint.Antialiasing)
            paint.translate(half, half)
            for j in range(self.baked, opened):
                self.petal(paint, j, 1)
            paint.end()
            self.baked = opened
        p.drawPixmap(QPointF(-half, -half), self.layer)
        for j, k in unfolding:
            self.petal(p, j, k)

    def heart(self, p):
        r = self.radius
        tint = self.app.tint
        gold = mix("#ffdb87", tint, 0.24)
        p.setPen(Qt.PenStyle.NoPen)
        if len(self.ids) < 5:
            # Filaments inside a slender cup.
            for j in range(7):
                a = -pi * 0.5 + self.phase * 0.14 + (j - 3) * 0.155
                tip = vector(a, r * (0.31 + 0.09 * sin(j * 5 + self.phase)))
                p.setPen(QPen(alpha(gold, 194), 0.85))
                p.drawLine(QPointF(), tip)
                p.setPen(Qt.PenStyle.NoPen)
                p.setBrush(QColor(gold))
                p.drawEllipse(tip, r * 0.016, r * 0.029)
            for side in (-1, 1):
                p.save()
                p.rotate(58 * side)
                blade(
                    p,
                    r * 0.33,
                    r * 0.068,
                    -side * 0.97,
                    mix("#74b992", tint, 0.25),
                    False,
                )
                p.restore()
            return
        disc = r * 0.153
        gradient = QRadialGradient(QPointF(), disc)
        gradient.setColorAt(0, QColor(mix(tint, ink.base, 0.54)))
        gradient.setColorAt(1, QColor(mix(tint, ink.base, 0.92)))
        p.setBrush(gradient)
        p.drawEllipse(QPointF(), disc, disc)
        for j in range(68):
            u = sqrt((j + 0.5) / 68)
            point = vector(self.phase + GOLDEN * j, disc * u * 1.11)
            size = max(0.7, disc * (0.04 + 0.055 * u))
            p.setBrush(alpha(gold, round(62 + 187 * u)))
            p.drawEllipse(point, size, size)
