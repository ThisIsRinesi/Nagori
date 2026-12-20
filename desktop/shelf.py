"""Small, selectable editions of the current view for nearby recorded periods."""

from itertools import accumulate
from math import sqrt, tau
from random import Random

from PySide6.QtCore import Qt, QPointF, QRectF, QSize
from PySide6.QtGui import QColor, QPainter, QPainterPath, QPen, QPixmap
from PySide6.QtWidgets import QAbstractButton, QWidget

import glass
from bloom import flowers_for, layout as flower_layout
from botany import stem
from connections import layout, draw_ring, polar
from history import AppColors, date_label, duration, period
from motion import Changeover, HOVER_MS, tween
from record import artwork, draw_record, circle
from replay import moments, tracks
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


def mosaic(p, h, groups, style):
    box = QRectF(12, 12, 156, 156)
    if style == "Tiles":
        p.setPen(Qt.PenStyle.NoPen)
        for app, rect in split_tiles(groups, box):
            if min(rect.width(), rect.height()) > 3:
                p.setBrush(QColor(app.tint))
                p.drawRoundedRect(rect.adjusted(1.5, 1.5, -1.5, -1.5), 7, 7)
        return
    size = QSize(200, 200)
    regions = glass.regions(groups, size, h.bins[0]["start"], preview=True)
    image = glass.window(size, 1, regions, groups)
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
    flowers = flowers_for(h, groups, moments(h, None, groups))
    for f, (center, radius) in zip(flowers, flower_layout(176, 168, flowers)):
        f.center = center + QPointF(2, 4)
        f.radius = radius
        root = QPointF(90 + (f.center.x() - 90) * 0.19, 176)
        stem(p, root, f.center, radius, f.app.tint, f.phase, 1)
    for f in reversed(flowers):
        p.save()
        p.translate(f.center)
        # Sampling every nth visit can collapse a spiral into a single ray.
        # Keep the outermost real petal in each angular slice instead.
        petals = {}
        for i, (angle, extent, _, _) in enumerate(f.spec):
            sector = int(angle % tau * 32 / tau) if len(f.spec) > 32 else i
            if sector not in petals or extent > f.spec[petals[sector]][1]:
                petals[sector] = i
        for i in sorted(petals.values()):
            f.petal(p, i, 1, miniature=True)
        circle(p, QPointF(), f.radius * 0.15, QColor("#ffdb87"))
        p.restore()


def chords(p, h, groups, picked):
    draw_ring(
        p, QPointF(90, 90), 74, layout(groups), {a.index: a for a in groups},
        h.routes(groups), active=picked.index if picked else None, miniature=True,
    )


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


def miniature(h, view, style, picked=None):
    pic = QPixmap(180, 180)
    pic.fill(Qt.GlobalColor.transparent)
    p = QPainter(pic)
    p.setRenderHint(QPainter.RenderHint.Antialiasing)
    p.setRenderHint(QPainter.RenderHint.SmoothPixmapTransform)
    groups = h.groups(picked)
    try:
        if view == "Replay":
            queue = tracks(h, None)
            edges = list(accumulate((t.seconds for t in queue), initial=0))
            disc = artwork(154, 1, queue, [n / edges[-1] for n in edges])
            draw_record(p, QPointF(88, 90), 77, disc, 35, 1, groups[0].tint, 21, None)
        elif view == "Mosaic":
            mosaic(p, h, groups, style)
        elif view == "Night Sky":
            constellation(p, h, groups)
        elif view == "Bloom":
            bouquet(p, h, groups)
        elif view == "Connections":
            chords(p, h, groups, picked)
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
        self.kind = self.focus = None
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
        # A selection can promote a small app out of Others in the live ring.
        focus = w.picked.index if w.view == "Connections" and w.picked else None
        if focus != self.focus:
            self.pictures.pop(0, None)
            self.focus = focus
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
                picked = h.by_id.get(self.focus) if not delta else None
                self.pictures[delta] = miniature(h, w.view, w.mosaic_style, picked)
            button = self.buttons[i]
            button.setGeometry(start + i * width, 0, width, self.height())
            button.set_period(delta, h, self.pictures[delta])
        for button in self.buttons[count:]:
            button.clear()
