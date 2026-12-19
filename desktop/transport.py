"""Playback controls shared by Replay, Bloom and Night Sky."""

from PySide6.QtCore import QPointF, QRectF, Qt
from PySide6.QtGui import QColor, QPainter, QPainterPath, QPen
from PySide6.QtWidgets import QAbstractButton

from motion import HOVER_MS, tween
from record import circle, ring
from theme import alpha, font, glow, ink, MONO


class PlaybackButton(QAbstractButton):
    def __init__(self, parent, action, callback, compact):
        super().__init__(parent)
        self.action = action
        self.compact = compact
        self.tint = ink.colors[0]
        self.setCursor(Qt.CursorShape.PointingHandCursor)
        self.clicked.connect(callback)
        self.highlight = tween(self, HOVER_MS, self.frame)
        self.strength = 0.0
        self.hide()

    def frame(self, strength):
        self.strength = strength
        self.update()

    def focus_to(self, target):
        self.highlight.stop()
        if self.parent().reduced:
            self.frame(target)
        else:
            self.highlight.setStartValue(self.strength)
            self.highlight.setEndValue(target)
            self.highlight.start()

    def enterEvent(self, event):
        self.focus_to(1.0)
        super().enterEvent(event)

    def leaveEvent(self, event):
        self.focus_to(0.0)
        super().leaveEvent(event)

    def paintEvent(self, event):
        p = QPainter(self)
        p.setRenderHint(QPainter.RenderHint.Antialiasing)
        p.translate(self.width() / 2, self.height() / 2)
        hot = max(self.strength, float(self.hasFocus()))
        base = 0.64 if self.compact else min(1.0, self.width() / 59)
        scale = base * (1 + 0.055 * hot - 0.09 * self.isDown())
        p.scale(scale, scale)
        key = self.action
        play = key == "Play"
        if play:
            glow(p, QPointF(), 32, self.tint, round(110 + hot * 140))
            circle(p, QPointF(), 26, QColor(self.tint))
        elif hot:
            circle(p, QPointF(), 21, alpha(ink.text, round(25 * hot)))
        if self.hasFocus():
            ring(p, QPointF(), 28 if play else 23, QColor(ink.text), 1.5)
        color = QColor(ink.base if play else ink.text)
        p.setPen(QPen(color, 2, Qt.PenStyle.SolidLine, Qt.PenCapStyle.RoundCap))
        if key == "Random":
            p.rotate(-19 + 16 * hot)
            p.setBrush(Qt.BrushStyle.NoBrush)
            p.drawRoundedRect(QRectF(-9, -9, 18, 18), 4, 4)
            for i in (-4, 0, 4):
                circle(p, QPointF(i, i), 1.5, color)
        elif play and self.parent().playing:
            for dx in (-5, 2):
                p.fillRect(QRectF(dx, -8, 3.5, 16), color)
        else:
            if key == "Back":
                p.rotate(180)
            if play:
                p.scale(1.24, 1.24)
            triangle = QPainterPath(QPointF(-5, -7))
            triangle.lineTo(6, 0)
            triangle.lineTo(-5, 7)
            triangle.closeSubpath()
            p.fillPath(triangle, color)
            if not play:
                p.drawLine(7, -7, 7, 7)


class Transport:
    def __init__(self, parent, compact=True):
        self.compact = compact
        actions = [
            ("Back", lambda: parent.change(-1), "Previous    ←"),
            ("Play", parent.toggle, ""),
            ("Next", lambda: parent.change(1), "Next    →"),
        ]
        if not compact:
            actions.insert(0, ("Random", parent.surprise, "Random moment    R"))
        self.buttons = {}
        for key, callback, tip in actions:
            button = PlaybackButton(parent, key, callback, compact)
            button.setAccessibleName(tip)
            button.setToolTip(tip)
            self.buttons[key] = button

    def place(self, center, y, gap, tint, reduced_tip="Next moment    P"):
        play = self.buttons["Play"]
        parent = play.parent()
        tip = reduced_tip if parent.reduced else (
            "Pause    P" if parent.playing else "Play    P"
        )
        if play.toolTip() != tip:
            play.setToolTip(tip)
            play.setAccessibleName(tip)
        side = min(round(gap), 42 if self.compact else 62)
        for i, button in enumerate(self.buttons.values()):
            x = center + (i - (len(self.buttons) - 1) / 2) * gap
            if parent.reduced and button.highlight.state() == button.highlight.State.Running:
                button.highlight.stop()
                button.strength = float(button.underMouse())
            button.tint = tint
            button.setGeometry(round(x - side / 2), round(y - side / 2), side, side)
            if button.isHidden():
                button.show()

    def footer(self, p, tint, label, reduced_tip="Next moment    P"):
        parent = self.buttons["Play"].parent()
        center = parent.width() / 2
        y = parent.height() - 22
        p.setFont(font(12, 550, MONO))
        p.setPen(QColor(ink.secondary))
        self.place(center - 53, y, 43, tint, reduced_tip)
        p.drawText(
            QRectF(center + 25, y - 12, 115, 24),
            Qt.AlignmentFlag.AlignLeft | Qt.AlignmentFlag.AlignVCenter,
            label,
        )
