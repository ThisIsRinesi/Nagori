"""Small, selectable editions of the current view for nearby recorded periods."""

from dataclasses import replace
from itertools import accumulate
from math import sqrt, tau
from random import Random

from PySide6.QtCore import Qt, QPointF, QRectF, QSize
from PySide6.QtGui import QColor, QPainter, QPainterPath, QPen, QPixmap
from PySide6.QtWidgets import QAbstractButton, QWidget

import glass
from botany import blade, stem
from connections import layout, arc, polar
from history import AppColors, date_label, duration, period
from motion import Changeover, HOVER_MS, tween
from record import artwork, draw_record, circle
from replay import tracks
from sky import flare
from theme import alpha, font, glow, ink, MONO
from views import split_tiles


def compact_label(first, last, narrow):
    if first == last:
        return first.strftime("%b %-d" if narrow else "%a, %b %-d")
    if (last - first).days > 300:
        return f"{first.year}–{last.year}" if first.year != last.year else str(last.year)
    if first.month == last.month:
        return f"{first:%b %-d}–{last.day}"
    if narrow:
        return f"{first:%-m/%-d}–{last:%-m/%-d}"
    return f"{first:%b %-d} – {last:%b %-d}"


def mosaic(p, groups, style):
    box = QRectF(12, 12, 156, 156)
    if style == "Tiles":
        p.setPen(Qt.PenStyle.NoPen)
        for app, rect in split_tiles(groups, box):
            if min(rect.width(), rect.height()) > 3:
                p.setBrush(QColor(app.tint))
                p.drawRoundedRect(rect.adjusted(1.5, 1.5, -1.5, -1.5), 7, 7)
        return
    # At shelf size, coalesce consecutive intervals into a few visible facets.
    panes = []
    for app in groups:
        step = max(1, (len(app.amounts) + 9) // 10)
        amounts = [sum(app.amounts[i:i + step]) for i in range(0, len(app.amounts), step)]
        panes.append(replace(app, amounts=amounts))
    size = QSize(200, 200)
    image = glass.window(size, 1, glass.regions(panes, size), panes)
    clip = QPainterPath()
    clip.addRoundedRect(box, 15, 15)
    p.setClipPath(clip)
    p.drawPixmap(box, image, QRectF(image.rect()))


def constellation(p, h, groups):
    rng = Random(h.bins[0]["start"])
    for app in groups:
        last = None
        center = QPointF(rng.uniform(46, 134), rng.uniform(46, 134))
        for i in range(1 + round(14 * app.seconds / h.total)):
            at = center + polar(36 * sqrt(rng.random()), rng.random() * tau)
            if last:
                p.setPen(QPen(alpha(app.tint, 148), 1.8))
                p.drawLine(last, at)
            glow(p, at, 23, app.tint, 140)
            flare(p, at, 9 if not i else 4, app.tint)
            last = at


def bouquet(p, h, groups):
    flowers = groups[:5]
    for i, app in enumerate(flowers):
        x = (0, -45, 46, -29, 28)[i]
        center = QPointF(90 + x, (47, 80, 85, 111, 120)[i])
        radius = 20 + 22 * sqrt(app.seconds / h.total)
        stem(p, QPointF(90, 172), center, radius, app.tint, i, 1)
        p.save()
        p.translate(center)
        count = 6 + round(12 * app.seconds / h.total)
        for _ in range(count):
            p.rotate(360 / count)
            blade(p, radius, radius * 0.33, 0.2, app.tint, fine=False)
        circle(p, QPointF(), radius * 0.19, QColor("#ffdb87"))
        p.restore()


def chords(p, h, groups):
    center = QPointF(90, 90)
    angles = layout(groups)
    ends = {i: center + polar(65, (a + b) / 2) for i, (a, b) in angles.items()}
    routes = h.routes(groups)
    peak = max(routes.values(), default=1)
    for app in groups:
        i = app.index
        for (src, dst), count in routes.items():
            if src == i and src != dst:
                path = QPainterPath(ends[src])
                path.quadTo(center, ends[dst])
                p.setPen(QPen(alpha(app.tint, 160), 2 + 14 * count / peak))
                p.drawPath(path)
        p.setPen(QPen(QColor(app.tint), 14))
        p.drawPath(arc(center, 76, *angles[i]))


def rhythm(p, groups):
    rows = groups[:6]
    p.setPen(Qt.PenStyle.NoPen)
    for i, app in enumerate(rows):
        y = 90 + (i - (len(rows) - 1) / 2) * 24
        step = max(1, (len(app.amounts) + 19) // 20)
        values = [sum(app.amounts[j:j + step]) for j in range(0, len(app.amounts), step)]
        peak = max(values)
        dx = 160 / len(values)
        p.setBrush(QColor(app.tint))
        for j, value in enumerate(values):
            if value:
                height = 3 + 17 * value / peak
                p.drawRoundedRect(QRectF(10 + j * dx, y - height / 2, dx - 1, height), 2, 2)


def miniature(h, view, style):
    pic = QPixmap(180, 180)
    pic.fill(Qt.GlobalColor.transparent)
    p = QPainter(pic)
    p.setRenderHint(QPainter.RenderHint.Antialiasing)
    p.setRenderHint(QPainter.RenderHint.SmoothPixmapTransform)
    groups = h.groups(None)
    try:
        if view == "Replay":
            queue = tracks(h, None)
            edges = list(accumulate((t.seconds for t in queue), initial=0))
            disc = artwork(154, 1, queue, [n / edges[-1] for n in edges])
            draw_record(p, QPointF(88, 90), 77, disc, 35, 1, groups[0].tint, 21, None)
        elif view == "Mosaic":
            mosaic(p, groups, style)
        elif view == "Night Sky":
            constellation(p, h, groups)
        elif view == "Bloom":
            bouquet(p, h, groups)
        elif view == "Connections":
            chords(p, h, groups)
        elif view == "Rhythm":
            rhythm(p, groups)
    finally:
        p.end()
    return pic


class Edition(QAbstractButton):
    def __init__(self, shelf):
        super().__init__(shelf)
        self.owner = shelf.owner
        self.setCursor(Qt.CursorShape.PointingHandCursor)
        self.setFocusPolicy(Qt.FocusPolicy.TabFocus)
        self.clicked.connect(self.visit)
        self.lift = tween(self, HOVER_MS, lambda _: self.update())
        self.clear()

    def clear(self):
        self.hide()
        self.lift.stop()
        self.lift.setStartValue(0.0)
        self.lift.setEndValue(0.0)
        self.setToolTip("")
        self.setAccessibleName("")
        self.pic = self.delta = self.first = self.last = None

    def set_period(self, delta, h, pic):
        w = self.owner
        self.first, self.last = period(w.lens, w.offset + delta, w.anchor)
        self.delta = delta
        self.pic = pic
        self.total = duration(h.total)
        label = date_label(self.first, self.last) + "   ·   " + self.total + " focused"
        self.setAccessibleName(("Current " if not delta else "") + label)
        self.setToolTip(label)
        self.setCursor(Qt.CursorShape.PointingHandCursor if delta else Qt.CursorShape.ArrowCursor)
        self.show()

    def visit(self):
        if self.delta:
            self.owner.move_period(self.delta)

    def keyPressEvent(self, event):
        if event.key() in (Qt.Key.Key_Return, Qt.Key.Key_Enter):
            self.click()
        else:
            super().keyPressEvent(event)

    def hover(self, target):
        self.lift.stop()
        if not self.owner.reduced:
            self.lift.setStartValue(self.lift.currentValue())
            self.lift.setEndValue(target)
            self.lift.start()
        self.update()

    def enterEvent(self, event):
        self.hover(1.0)
        super().enterEvent(event)

    def leaveEvent(self, event):
        self.hover(0.0)
        super().leaveEvent(event)

    def paintEvent(self, event):
        if not self.pic:
            return
        p = QPainter(self)
        p.setRenderHint(QPainter.RenderHint.Antialiasing)
        p.setRenderHint(QPainter.RenderHint.SmoothPixmapTransform)
        w, h = self.width(), self.height()
        active = self.delta == 0
        hot = float(self.underMouse()) if self.owner.reduced else self.lift.currentValue()
        hot = max(hot, float(self.hasFocus()))
        narrow = w < 177
        stacked = w < 145
        title = compact_label(self.first, self.last, narrow)
        p.setFont(font(12 if narrow else 14, 600))
        tw = p.fontMetrics().horizontalAdvance(title)
        side = min(64, h - 12, w * 0.34)
        if stacked:
            side = min(h - 37, w * 0.62)
            cx, cy = w / 2, side / 2 + 1
        else:
            x = max(0, (w - side - 7 - max(68, tw)) / 2)
            cx, cy = x + side / 2, h / 2 - 3
        size = side * (1 + 0.09 * active + 0.09 * hot - 0.08 * self.isDown())
        p.drawPixmap(QRectF(cx - size / 2, cy - size / 2 - hot * 2, size, size),
                     self.pic, QRectF(self.pic.rect()))
        left = 0 if stacked else cx + side / 2 + 7
        align = Qt.AlignmentFlag
        flags = align.AlignCenter if stacked else align.AlignLeft | align.AlignVCenter
        y = h - 37 if stacked else h / 2 - 24
        p.setPen(QColor(ink.text if active or hot else ink.secondary))
        p.drawText(QRectF(left, y, w - left, 18), flags, title)
        p.setFont(font(11 if narrow else 12, 500, MONO))
        p.setPen(QColor(ink.muted))
        p.drawText(QRectF(left, y + (15 if stacked else 21), w - left, 17), flags, self.total)
        if active or hot:
            p.fillRect(QRectF(w / 2 - 17, h - 3, 34, 2),
                       QColor(ink.colors[0]) if active else alpha(ink.text, round(hot * 120)))
        if self.hasFocus():
            p.setPen(QPen(QColor(ink.text), 1))
            p.setBrush(Qt.BrushStyle.NoBrush)
            p.drawRoundedRect(QRectF(self.rect()).adjusted(1, 1, -1, -1), 9, 9)
        p.end()


class Shelf(QWidget):
    def __init__(self, owner):
        super().__init__()
        self.owner = owner
        self.setAccessibleName("Nearby recorded periods")
        self.buttons = [Edition(self) for _ in range(5)]
        self.change = Changeover(self)
        self.clear()

    def settle(self):
        self.change.finish()
        for b in self.buttons:
            b.lift.stop()
            b.lift.setCurrentTime(b.lift.duration())
            b.update()

    def clear(self):
        self.settle()
        self.items = {}
        self.pictures = {}
        self.kind = None
        for b in self.buttons:
            b.clear()

    def populate(self, neighbors):
        w = self.owner
        if not w.history or w.presentation or w.view == "Memories":
            return
        self.items = dict(neighbors)
        if w.history.total:
            self.items[0] = w.history
        self.pictures.clear()
        if not self.items:
            self.clear()
            return
        self.refresh()

    def refresh(self):
        w = self.owner
        if not self.items or self.isHidden():
            return
        kind = (w.view, w.mosaic_style, ink.current)
        animate = self.isVisible() and not w.reduced and self.kind != kind
        if animate:
            self.change.capture()
        if self.kind != kind:
            self.pictures.clear()
        self.kind = kind
        self.arrange()
        if animate:
            self.change.fade(240)

    def resizeEvent(self, event):
        self.change.finish()
        self.arrange()

    def arrange(self):
        if not self.items or self.isHidden():
            return
        w = self.owner
        count = min(len(self.items), 5 if self.width() >= 735 else 3)
        offsets = sorted(self.items, key=lambda d: (abs(d), d))[:count]
        width = min(234, self.width() // count)
        start = (self.width() - width * count) // 2
        for i, delta in enumerate(sorted(offsets)):
            h = self.items[delta]
            if delta not in self.pictures:
                # Previewing another period must not reserve colors in the live view.
                if delta:
                    colors = AppColors()
                    colors.slots = w.colors.slots.copy()
                    colors.apply(h)
                self.pictures[delta] = miniature(h, w.view, w.mosaic_style)
            button = self.buttons[i]
            button.setGeometry(start + i * width, 0, width, self.height())
            button.set_period(delta, h, self.pictures[delta])
        for button in self.buttons[count:]:
            button.clear()
