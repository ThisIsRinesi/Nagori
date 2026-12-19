"""The record is painted once at display resolution. The platter, label and arm move independently."""

from math import acos, atan2, cos, pi, sin, tau
from PySide6.QtCore import Qt, QPointF, QRectF
from PySide6.QtGui import (
    QPainter,
    QPen,
    QPixmap,
    QColor,
    QConicalGradient,
    QRadialGradient,
    QPainterPath,
)

from theme import alpha, mix, ink, lit_tint


def vector(radius, angle):
    return QPointF(radius * cos(angle), radius * sin(angle))


def circle(p, center, r, color):
    p.setPen(Qt.PenStyle.NoPen)
    p.setBrush(color)
    p.drawEllipse(center, r, r)


def ring(p, center, r, tint, width=1):
    p.setBrush(Qt.BrushStyle.NoBrush)
    p.setPen(QPen(tint, width))
    p.drawEllipse(center, r, r)


def artwork(size, ratio, tracks, edges):
    side = round(size * ratio * 736 / 600)
    pic = QPixmap(side, side)
    pic.setDevicePixelRatio(ratio)
    pic.fill(Qt.GlobalColor.transparent)
    p = QPainter(pic)
    p.setRenderHint(QPainter.RenderHint.Antialiasing)
    p.scale(side / ratio / 736, side / ratio / 736)
    p.translate(368, 368)
    c = QPointF()
    # Fade inside the artwork margin so the halo stays round on narrow tiles.
    glow = QRadialGradient(c, 324)
    glow.setColorAt(0.89, alpha(ink.colors[0], 44))
    glow.setColorAt(0.96, alpha(ink.colors[0], 14))
    glow.setColorAt(1, alpha(ink.colors[0], 0))
    circle(p, c, 324, glow)
    shadow = QRadialGradient(0, 8, 314)
    shadow.setColorAt(0.91, alpha("#000000", 190))
    shadow.setColorAt(1, alpha("#000000", 0))
    circle(p, QPointF(0, 8), 314, shadow)
    circle(p, c, 298, QColor("#0b0b10"))
    ring(p, c, 297, QColor("#646269"), 1.4)
    ring(p, c, 292, QColor("#282631"), 3)
    # Adjacent visits below pixel resolution share a single painted line.
    start = 0
    for i, track in enumerate(tracks):
        end = edges[i + 1]
        width = 177 * (end - start)
        if width * side / 736 < 0.5 and i + 1 < len(tracks):
            continue
        radius = 283 - (start + end) * 88.5
        start = end
        tint = lit_tint(track.app.tint)
        ring(p, c, radius, QColor(mix("#100d19", tint, 0.83)), width + 0.2)
        if width > 1.4:
            ring(p, c, radius + width * 0.5 - 0.25, alpha("#f6ecd7", 147), 0.5)
            ring(p, c, radius - width * 0.5 + 0.4, alpha("#080812", 209), 0.88)
    for j in range(78):
        ring(p, c, 105 + j * 2.28, alpha("#05040e", 85), 0.87)
    for radius in (96, 100, 286, 289, 296):
        ring(p, c, radius, alpha("#e3dcf1", 97), 0.7)
    gloss = QConicalGradient(c, 32)
    for half in (0, 0.5):
        for at, opacity in [
            (0, 0),
            (0.08, 5),
            (0.145, 63),
            (0.17, 23),
            (0.19, 50),
            (0.24, 5),
            (0.37, 1),
            (0.41, 17),
            (0.49, 0),
        ]:
            gloss.setColorAt(half + at, alpha("#fffdf3", opacity))
    circle(p, c, 297, gloss)
    p.end()
    return pic


def draw_surface(p, c, r, pic):
    # Blit the stationary lighting at its native scale before rotating fine details.
    side = round(2 * r * 736 / 600 * pic.devicePixelRatio())
    half = side / pic.devicePixelRatio() / 2
    if side == pic.width():
        p.drawPixmap(c - QPointF(half, half), pic)
    else:
        p.setRenderHint(QPainter.RenderHint.SmoothPixmapTransform)
        p.drawPixmap(
            QRectF(c.x() - half, c.y() - half, 2 * half, 2 * half),
            pic,
            QRectF(pic.rect()),
        )


def draw_record(p, c, r, pic, angle, position, tint, petal_width, preview):
    p.save()
    draw_surface(p, c, r, pic)
    tint = lit_tint(tint)
    p.translate(c)
    p.scale(r / 300, r / 300)
    center = QPointF()
    unplayed = 177 * (1 - position)
    if unplayed > 0:
        ring(p, center, 106 + unplayed / 2, alpha("#090812", 70), unplayed)
    p.save()
    p.rotate(angle)
    # Sparse curved index marks catch the light as the disc moves.
    for i in range(120):
        a = i * tau / 120
        p.setPen(QPen(alpha("#fff9ee", 160 if i % 5 == 0 else 56), 1.3))
        p.drawLine(vector(290, a), vector(295 if i % 5 == 0 else 292, a))
    for i in range(41):
        mark = 108 + ((i * 79) % 172)
        p.setPen(QPen(alpha("#ffffff", 52), 0.9))
        p.drawArc(
            QRectF(-mark, -mark, mark * 2, mark * 2),
            round(i * 137 * 16),
            16 * (i % 13 + 2),
        )
    p.restore()
    if preview is not None:
        ring(p, center, 283 - 177 * preview, alpha("#ffffff", 220), 2.2)
    ring(p, center, 283 - 177 * position, alpha(tint, 170), 1.5)
    # Rosette printed on the centre label.
    p.save()
    p.rotate(angle)
    circle(p, center, 91, QColor(tint))
    for i in range(36):
        p.rotate(10)
        p.setBrush(Qt.BrushStyle.NoBrush)
        p.setPen(QPen(alpha("#17111c", 155), 1.2))
        p.drawEllipse(QRectF(-petal_width, -85, 2 * petal_width, 91))
    p.rotate(12)
    p.setPen(QPen(alpha("#17111c", 190), 3))
    p.drawArc(QRectF(-87, -87, 174, 174), 0, 115 * 16)
    circle(p, QPointF(0, -68), 6, QColor("#fff8eb"))
    p.restore()
    circle(p, center, 22, QColor("#121017"))
    ring(p, center, 16, alpha(tint, 185), 1.5)
    steel = QConicalGradient(center, 22)
    for f, color in [
        (0, "#565259"),
        (0.18, "#fffdf6"),
        (0.46, "#58545e"),
        (0.68, "#e2ded9"),
        (0.9, "#898392"),
        (1, "#565259"),
    ]:
        steel.setColorAt(f, QColor(color))
    circle(p, center, 9, steel)
    # Fixed-length tonearm with its stylus on the current groove.
    pivot = QPointF(278, -231)
    length = 292
    distance = 278**2 + 231**2
    radius = 283 - position * 177
    arm_angle = atan2(231, -278) - acos(
        (distance + length**2 - radius**2) / (2 * distance**0.5 * length)
    )
    needle = pivot + vector(length, arm_angle)
    p.save()
    p.translate(pivot)
    p.rotate(arm_angle * 180 / pi)
    arm = QPainterPath(QPointF())
    arm.lineTo(205, 0)
    arm.cubicTo(238, 0, 242, 14, 269, 4)
    p.setBrush(Qt.BrushStyle.NoBrush)
    for dy, width, color in [
        (6, 19, alpha("#000000", 100)),
        (0, 12, QColor("#37353a")),
        (0, 9, QColor("#b1afb4")),
        (-2, 3, QColor("#f5f1ed")),
    ]:
        p.setPen(QPen(color, width))
        p.drawPath(arm.translated(0, dy))
    p.setPen(QPen(alpha("#ffffff", 90), 1.4))
    p.setBrush(QColor("#222128"))
    p.drawRoundedRect(QRectF(251, -10, 40, 24), 4, 4)
    p.fillRect(QRectF(279, -9, 10, 22), QColor(tint))
    p.restore()
    circle(p, pivot, 32, QColor("#0d0e11"))
    ring(p, pivot, 30, alpha("#cccccc", 135), 1.2)
    steel.setCenter(pivot)
    circle(p, pivot, 23, steel)
    circle(p, pivot, 16, QColor("#23222a"))
    ring(p, pivot, 13, alpha("#ffffff", 67))
    circle(p, needle, 6, alpha(tint, 65))
    circle(p, needle, 2.7, QColor(tint))
    p.restore()
