"""Time shares and synchronized app activity, using the same foreground snapshot."""

from PySide6.QtCore import Qt, QPointF, QRectF, Signal, QVariantAnimation, QEasingCurve, QTimer
from PySide6.QtGui import QColor, QPainter, QPainterPath, QPen, QLinearGradient
from PySide6.QtWidgets import QWidget

from theme import ink, MONO, font, alpha, mix
from motion import HOVER_MS, Changeover, tween, smooth
import glass
from history import duration
from timeline import clock_marks, spans


def share(seconds, total):
    pct = 100 * seconds / total
    if 0 < pct < 1:
        return "<1%"
    if 99 < pct < 100:
        return ">99%"
    return f"{pct:.0f}%"


def split_tiles(items, rect):
    """Bisect along the long edge, preserving focus area and application order."""
    if not items:
        return
    if len(items) == 1:
        yield items[0], rect
        return
    total = sum(item.seconds for item in items)
    left = 0
    for cut, item in enumerate(items, 1):
        previous = left
        left += item.seconds
        if left * 2 >= total:
            if previous and left + previous > total:
                left = previous
                cut -= 1
            break
    first, second = QRectF(rect), QRectF(rect)
    if rect.width() >= rect.height():
        first.setWidth(rect.width() * left / total)
        second.setLeft(first.right())
    else:
        first.setHeight(rect.height() * left / total)
        second.setTop(first.bottom())
    yield from split_tiles(items[:cut], first)
    yield from split_tiles(items[cut:], second)


class Diagram(QWidget):
    pick = Signal(int)
    preview = Signal(object)

    def __init__(self):
        super().__init__()
        self.setMouseTracking(True)
        self.reduced = False
        self.history = None
        self.hover = None
        self.hits = {}
        self.intro = QVariantAnimation(self)
        self.intro.setStartValue(0.0)
        self.intro.setEndValue(1.0)
        self.intro.setDuration(580)
        self.intro.setEasingCurve(QEasingCurve.Type.Linear)
        self.intro.valueChanged.connect(self.update_frame)
        self.progress = 1.0
        self.focus = tween(self, HOVER_MS, lambda _: self.update())
        self.was = None

    def update_frame(self, progress):
        self.progress = progress
        self.update()

    def motion(self, reduced):
        self.reduced = reduced
        if reduced:
            self.focus.stop()
            self.intro.stop()
            self.update_frame(1.0)

    def hideEvent(self, event):
        self.focus.stop()
        self.intro.stop()
        self.update_frame(1.0)

    def display(self, h, picked, reset=True):
        self.focus.stop()
        self.history = h
        self.picked = picked
        self.groups = h.groups(picked)
        self.by_id = {a.index: a for a in self.groups}
        self.hover = None
        self.hits = {}
        self.setToolTip("")
        self.intro.stop()
        if reset and not self.reduced:
            self.update_frame(0.0)
            self.intro.start()
        else:
            self.update_frame(1.0)
        self.update()

    def target(self, point):
        return next(
            (key for key, rect in self.hits.items() if rect.contains(point)), None
        )

    def highlight(self, key):
        if key == self.hover:
            return
        self.was, self.hover = self.hover, key
        self.focus.stop()
        if not self.reduced and self.isVisible():
            self.focus.start()
        self.setCursor(
            Qt.CursorShape.PointingHandCursor
            if key is not None
            else Qt.CursorShape.ArrowCursor
        )
        self.setToolTip(self.by_id[key].name if key is not None else "")
        self.preview.emit(key)
        self.update()

    def emphasis(self, app):
        value = float(self.hover == app.index)
        if self.focus.state() == QVariantAnimation.State.Running:
            old = float(self.was == app.index)
            value = old + (value - old) * self.focus.currentValue()
        return value

    def visibility(self, app, dim=0.78):
        """Fade other apps gradually on entry and exit, even between targets."""
        if self.hover is None and self.focus.state() != QVariantAnimation.State.Running:
            return 1.0
        weight = float(self.hover is not None)
        if self.focus.state() == QVariantAnimation.State.Running:
            prior = float(self.was is not None)
            weight = prior + (weight - prior) * self.focus.currentValue()
        return 1 - (1 - dim) * (weight - self.emphasis(app))

    def mouseMoveEvent(self, event):
        self.highlight(self.target(event.position()))

    def leaveEvent(self, event):
        self.highlight(None)

    def mousePressEvent(self, event):
        if event.button() == Qt.MouseButton.LeftButton:
            key = self.target(event.position())
            if key is not None:
                self.pick.emit(key)


class Mosaic(Diagram):
    def __init__(self):
        super().__init__()
        self.setAccessibleName("Focus by area. Select a tile, glass region or app name.")
        self.layout_name = "Tiles"
        self.regions = self.window_art = self.bin = self.fragment = None
        self.glass_colors = None
        self.changeover = Changeover(self)
        self.changeover.run.finished.connect(self.reflect)
        self.reflection = tween(self, 1800, lambda _: self.update(), QEasingCurve.Type.InOutSine)
        self.settled = QTimer(self, singleShot=True, interval=100)
        self.settled.timeout.connect(self.rebuild)

    def rebuild(self):
        self.regions = self.window_art = None
        self.update()

    def resizeEvent(self, event):
        self.changeover.finish()
        if self.regions is not None:
            self.settled.start()

    def motion(self, reduced):
        super().motion(reduced)
        if reduced:
            self.changeover.finish()
            self.reflection.stop()

    def hideEvent(self, event):
        self.changeover.finish()
        self.reflection.stop()
        super().hideEvent(event)

    def reflect(self):
        if self.layout_name == "Stained Glass" and not self.reduced and self.isVisible():
            self.reflection.start()

    def display(self, h, picked, reset=True):
        self.changeover.finish()
        self.reflection.stop()
        same_report = self.history is h
        self.bin = self.fragment = None
        super().display(h, picked, reset)
        # Isolating an app usually changes only the overlay. A new report
        # or a different set of visible groups needs new glass boundaries.
        if not same_report or (self.regions and self.regions.keys() != self.by_id.keys()):
            self.regions = self.window_art = None
        colors = tuple(app.tint for app in self.groups)
        if self.glass_colors != colors:
            self.window_art = None
            self.glass_colors = colors
        if reset:
            self.reflect()

    def set_style(self, name):
        if name == self.layout_name:
            return
        self.intro.stop()
        self.progress = 1
        self.reflection.stop()
        animate = self.history and self.isVisible() and not self.reduced
        if animate:
            interrupted = self.changeover.isVisible()
            self.changeover.capture()
            if not interrupted:
                source = self.changeover.sample(self)
        self.layout_name = name
        self.hits = {}
        self.bin = self.fragment = self.hover = self.was = None
        self.focus.stop()
        self.unsetCursor()
        self.setToolTip("")
        self.update()
        if self.history:
            self.preview.emit(None)
        if animate:
            if interrupted:
                self.changeover.fade(205)
            else:
                direction = 1 if name == "Stained Glass" else -1
                self.changeover.morph(source, self.changeover.sample(self), direction)

    def inspect(self, index):
        if self.layout_name == "Stained Glass":
            self.reflection.stop()
            self.bin = index if index >= 0 else None
            self.update()

    def arrange_glass(self):
        if self.regions is None:
            self.glass_size = self.size()
            self.regions = glass.regions(
                self.groups, self.glass_size, self.history.bins[0]["start"]
            )
        return (self.width() / self.glass_size.width(), self.height() / self.glass_size.height())

    def glass_point(self, point):
        sx, sy = self.arrange_glass()
        return QPointF(point.x() / sx, point.y() / sy)

    def target(self, point):
        if self.layout_name == "Stained Glass" and self.history:
            pt = self.glass_point(point)
            return next(
                (key for key, region in self.regions.items() if region.path.contains(pt)), None
            )
        return super().target(point)

    def mouseMoveEvent(self, event):
        point = event.position()
        key = self.target(point)
        old = self.fragment
        self.fragment = None
        if self.layout_name == "Stained Glass" and key is not None:
            self.reflection.stop()
            pt = self.glass_point(point)
            for index, pane in self.regions[key].pieces.items():
                if pane.box.contains(pt) and pane.path.contains(pt):
                    self.fragment = index
                    break
        if self.hover == key and old != self.fragment:
            self.preview.emit(key)
            self.update()
        self.highlight(key)

    def leaveEvent(self, event):
        self.fragment = None
        super().leaveEvent(event)

    def paint_glass(self, p):
        sx, sy = self.arrange_glass()
        ratio = self.devicePixelRatioF()
        if self.window_art is None or self.window_art.devicePixelRatio() != ratio:
            self.window_art = glass.window(self.glass_size, ratio, self.regions, self.groups)
        p.save()
        p.setRenderHint(QPainter.RenderHint.SmoothPixmapTransform)
        p.setOpacity(smooth(self.progress))
        p.scale(sx, sy)
        bounds = QRectF(0, 0, self.glass_size.width(), self.glass_size.height())
        frame = QPainterPath()
        frame.addRoundedRect(bounds.adjusted(2, 2, -2, -2), 12, 12)
        p.setClipPath(frame)
        p.drawPixmap(0, 0, self.window_art)
        if self.reflection.state() == QVariantAnimation.State.Running:
            # Let light find each interval in recorded order. This is a
            # single reveal, and the timeline takes over on inspection.
            if self.bin is None and self.hover is None:
                position = self.reflection.currentValue()
                glass.sweep(p, bounds, position)
                span = self.history.high - self.history.low
                for region in self.regions.values():
                    for i, piece in region.pieces.items():
                        middle = (i - self.history.low + 0.5) / span
                        strength = 1 - abs(position * 1.24 - 0.12 - middle) / 0.12
                        if strength > 0:
                            p.fillPath(piece.path, alpha("#ffe3ae", round(72 * smooth(strength))))
        for app in self.groups:
            region = self.regions[app.index]
            light = 1 if self.picked == app else self.emphasis(app)
            dim = 1 - self.visibility(app, 0.66)
            if self.picked and self.picked != app:
                dim = 0.62 * (1 - light)
            if self.bin is not None:
                dim = 0.52
            if dim:
                p.fillPath(region.path, alpha("#100c18", round(dim * 255)))
            if self.bin is not None:
                piece = region.pieces.get(self.bin)
                if piece and (not self.picked or app == self.picked):
                    glass.illuminate(p, piece, app.tint, 1)
            elif light:
                glass.illuminate(p, region, app.tint, light)
                if app.index == self.hover and self.fragment is not None:
                    pane = region.pieces[self.fragment]
                    glass.illuminate(p, pane, app.tint, light)
            p.save()
            p.setOpacity(p.opacity() * (1 - dim * 0.67))
            glass.lettering(
                p, region, app.name, share(app.seconds, self.history.total),
                duration(app.seconds),
            )
            p.restore()
        p.setPen(QPen(alpha("#ffdfa7", 155), 2))
        p.setBrush(Qt.BrushStyle.NoBrush)
        p.drawPath(frame)
        p.restore()

    def description(self, current):
        app = current or self.groups[0]
        if self.fragment is not None and self.hover == app.index:
            stamp = self.history.tick(self.fragment, True)
            part = duration(app.amounts[self.fragment])
            pct = share(app.seconds, self.history.total)
            return f"{app.name}   ·   {duration(app.seconds)} ({pct})   ·   {stamp}   ·   {part}"
        return f"{app.name}   ·   {duration(app.seconds)}   ·   {share(app.seconds, self.history.total)} of focus"

    def tiles(self):
        for app, box in split_tiles(self.groups, QRectF(self.rect())):
            gap = min(2, box.width() * 0.08, box.height() * 0.08)
            yield app, box, box.adjusted(gap, gap, -gap, -gap)

    def bands(self, steps):
        if self.layout_name == "Stained Glass":
            sx, sy = self.arrange_glass()
            return {
                a.index: (a.tint, self.regions[a.index].band(sx, sy, steps))
                for a in self.groups
            }
        bands = {}
        for app, _, rect in self.tiles():
            xs = (rect.left() + rect.width() * i / steps for i in range(steps + 1))
            points = [(QPointF(x, rect.top()), QPointF(x, rect.bottom())) for x in xs]
            bands[app.index] = (app.tint, points)
        return bands

    def paintEvent(self, event):
        if not self.history:
            return
        p = QPainter(self)
        p.setRenderHint(QPainter.RenderHint.Antialiasing)
        if self.layout_name == "Stained Glass":
            self.paint_glass(p)
            p.end()
            return
        self.hits = {}
        for i, (app, box, tile) in enumerate(self.tiles()):
            self.hits[app.index] = box
            p.save()
            emphasis = 1.0 if app == self.picked else self.emphasis(app)
            if self.picked:
                p.setOpacity(0.42 + 0.58 * emphasis)
            else:
                p.setOpacity(self.visibility(app))
            grow = smooth((self.progress - i * 0.035) / 0.755)
            if grow <= 0:
                p.restore()
                continue
            p.setOpacity(p.opacity() * grow)
            p.translate(tile.center())
            scale = 0.88 + 0.12 * grow
            p.scale(scale, scale)
            w, h = tile.width(), tile.height()
            p.translate(-w * 0.5, -h * 0.5)
            rect = QRectF(0, 0, w, h)
            shade = QLinearGradient(0, 0, w * 0.4, h)
            shade.setColorAt(0, QColor(mix(app.tint, ink.text, 0.22 + 0.12 * emphasis)))
            shade.setColorAt(0.48, QColor(app.tint))
            shade.setColorAt(1, QColor(mix(app.tint, ink.base, 0.16)))
            p.setBrush(shade)
            border = alpha(ink.text, round(225 * emphasis))
            p.setPen(QPen(border, 2.5) if emphasis else QPen(alpha(ink.text, 45), 1))
            radius = min(12, min(w, h) * 0.15)
            if min(w, h) > 2:
                p.drawRoundedRect(rect.adjusted(1, 1, -1, -1), radius, radius)
            else:
                p.fillRect(rect, shade)
            self.tile(p, app, w, h)
            p.restore()

    def tile(self, p, app, w, h):
        if min(w, h) < 14:
            return
        if h > 1.65 * w and w < 96:
            p.translate(0, h)
            p.rotate(-90)
            w, h = h, w
        margin = min(28, max(4, min(w, h) * 0.085))
        width = w - 2 * margin
        p.setPen(QColor(ink.base))
        pct = share(app.seconds, self.history.total)
        large = w > 115 and h > 105
        name_size = min(28, max(12, round(min(w, h) * 0.075)))
        p.setFont(font(name_size, 650))
        metrics = p.fontMetrics()
        name = metrics.elidedText(app.name, Qt.TextElideMode.ElideRight, int(width))
        if not large:
            if h >= 42 and w > 63:
                p.drawText(QPointF(margin, margin + metrics.ascent()), name)
                small = min(
                    31,
                    round((h - margin * 2 - metrics.height()) * 0.72),
                    int(width * 0.34),
                )
                p.setFont(font(max(11, small), 600))
                p.drawText(
                    QPointF(
                        margin, margin + metrics.height() + p.fontMetrics().ascent()
                    ),
                    pct,
                )
            elif width >= metrics.horizontalAdvance(pct):
                p.drawText(QRectF(0, 0, w, h), Qt.AlignmentFlag.AlignCenter, pct)
            return
        p.drawText(QPointF(margin, margin + metrics.ascent()), name)
        top = margin + metrics.height()
        p.setFont(font(round(min(15, max(12, w * 0.04))), 500, MONO))
        p.drawText(
            QPointF(margin, top + p.fontMetrics().ascent() + 3), duration(app.seconds)
        )
        top += p.fontMetrics().height() + 4
        size = int(
            min(
                88,
                width * (0.33 if len(pct) > 3 else 0.385),
                (h - top - margin) * 0.55,
            )
        )
        p.setFont(font(max(size, 16), 650))
        bottom = top + p.fontMetrics().height()
        p.drawText(QPointF(margin - 1, top + p.fontMetrics().ascent()), pct)
        # Each contour uses its own peak so brief visits remain visible.
        amplitude = h - bottom - margin - 4
        if amplitude < 10:
            return
        values = app.amounts[self.history.low : self.history.high]
        stride = max(1, (len(values) + int(width) - 1) // int(width))
        peaks = [max(values[i : i + stride]) for i in range(0, len(values), stride)]
        peak = max(peaks)
        dx = width / len(peaks)
        curve = ridge([amplitude * n / peak for n in peaks], 0, dx)
        p.translate(margin, h - margin)
        light = QLinearGradient(0, -amplitude, 0, 0)
        light.setColorAt(0, alpha(ink.base, 106))
        light.setColorAt(1, alpha(ink.base, 16))
        p.fillPath(curve, light)
        p.setBrush(Qt.BrushStyle.NoBrush)
        for i in range(1, 7):
            p.save()
            p.scale(1, i / 6)
            pen = QPen(alpha(ink.base, 195 if i == 6 else 32 + i * 12), 1.55 if i == 6 else 0.85)
            pen.setCosmetic(True)
            p.setPen(pen)
            p.drawPath(curve)
            p.restore()


def ridge(values, left, dx):
    """Rounded steps between bin centres. Keep each centre at the measured height."""
    path = QPainterPath(QPointF(left, 0))
    for i, v in enumerate(values):
        before = values[i - 1] if i else 0
        x = left + dx * i
        path.cubicTo(x, -before, x, -v, x + dx * 0.5, -v)
    x = left + len(values) * dx
    path.cubicTo(x, -values[-1], x, 0, x, 0)
    return path


class Rhythm(Diagram):
    def __init__(self):
        super().__init__()
        self.setAccessibleName(
            "Focus ridges on a shared time axis. Hover to compare the same interval across apps."
        )
        self.bin = None
        self.lines = []

    def display(self, h, picked, reset=True):
        self.bin = None
        self.lines = []
        super().display(h, picked, reset)

    def resizeEvent(self, event):
        self.lines = []

    def description(self, current):
        app = current or self.picked
        if self.bin is not None:
            i = self.bin
            if not self.history.bins[i]["observed"]:
                return self.history.tick(i, True) + "   ·   Untracked"
            n = app.amounts[i] if app else self.history.totals[i]
            return f"{self.history.tick(i, True)}   ·   {app.name if app else 'All apps'}   {duration(n)}"
        amounts = app.amounts if app else self.history.totals
        i = max(range(len(amounts)), key=amounts.__getitem__)
        prefix = app.name + "   ·   " if app else ""
        return f"{prefix}Peak   {self.history.tick(i, True)}   ·   {duration(amounts[i])} focused"

    def mouseMoveEvent(self, event):
        key = self.target(event.position())
        x = event.position().x()
        prev = self.bin
        self.bin = None
        if self.lines and self.left <= x and key is not None:
            self.bin = min(
                self.history.high - 1, self.history.low + int((x - self.left) / self.dx)
            )
        if prev != self.bin and key == self.hover:
            self.preview.emit(key)
            self.update()
        self.highlight(key)

    def leaveEvent(self, event):
        self.bin = None
        super().leaveEvent(event)

    def geometry_for_rows(self):
        w, h = self.width(), self.height()
        self.left = min(185, max(85, w * 0.20))
        self.dx = (w - self.left) / (self.history.high - self.history.low)
        self.step = min(138, (h - 34) / len(self.groups))
        self.top = (h - 26 - self.step * len(self.groups)) / 2
        peak = max(max(app.amounts) for app in self.groups)
        self.scale = self.step * 0.82 / peak
        # Exclude entire unobserved columns, including interpolated shoulders.
        self.covered = QPainterPath()
        start = self.history.low
        for index in range(start, self.history.high + 1):
            if index == self.history.high or not self.history.bins[index]["observed"]:
                if index > start:
                    self.covered.addRect(
                        QRectF(
                            self.left + (start - self.history.low) * self.dx,
                            0,
                            (index - start) * self.dx,
                            self.height(),
                        )
                    )
                start = index + 1
        for i, app in enumerate(self.groups):
            self.hits[app.index] = QRectF(0, self.top + i * self.step, w, self.step)
            self.lines.append(
                ridge(
                    app.amounts[self.history.low : self.history.high],
                    self.left,
                    self.dx,
                )
            )

    def bands(self, steps):
        if not self.lines:
            self.geometry_for_rows()
        bands = {}
        for row, app in enumerate(self.groups):
            values = app.amounts[self.history.low : self.history.high]
            baseline = self.top + (row + 0.93) * self.step
            points = []
            for i in range(steps + 1):
                pos = i * len(values) / steps
                x = self.left + pos * self.dx
                # Preserve brief peaks when several days share a sample.
                end = min(len(values), int((i + 1) * len(values) / steps))
                amount = max(values[int(pos) : max(int(pos) + 1, end)], default=0)
                points.append(
                    (QPointF(x, baseline - amount * self.scale), QPointF(x, baseline))
                )
            bands[app.index] = (app.tint, points)
        return bands

    def paintEvent(self, event):
        if not self.history:
            return
        if not self.lines:
            self.geometry_for_rows()
        p = QPainter(self)
        p.setRenderHint(QPainter.RenderHint.Antialiasing)
        w = self.width()
        h = self.top + self.step * len(self.groups)
        p.setFont(font(11, 500, MONO))
        bins = self.history.bins[self.history.low:self.history.high]
        for first, end, recorded in spans(bins):
            if not recorded:
                x = self.left + first * self.dx
                width = (end - first) * self.dx
                fade = QLinearGradient(x, 0, x + width, 0)
                for at, strength in ((0, 13), (0.5, 4), (1, 13)):
                    fade.setColorAt(at, alpha(ink.text, strength))
                p.fillRect(QRectF(x, self.top, width, h - self.top), fade)
        last = self.left - 10
        for offset, text in clock_marks(self.history, self.dx, w - self.left):
            x = self.left + offset
            width = p.fontMetrics().horizontalAdvance(text)
            pos = max(self.left, min(x - width / 2, w - width - 1))
            if pos < last + 9:
                continue
            last = pos + width
            p.setPen(QPen(QColor(ink.line), 1, Qt.PenStyle.DotLine))
            p.drawLine(QPointF(x, self.top), QPointF(x, h))
            p.setPen(QColor(ink.muted))
            p.drawText(QPointF(pos, h + 18), text)
        cursor = None
        if self.bin is not None:
            cursor = self.left + (self.bin - self.history.low + 0.5) * self.dx
            p.setPen(QPen(QColor(ink.text), 1))
            p.drawLine(QPointF(cursor, self.top), QPointF(cursor, h))
        for i, app in enumerate(self.groups):
            p.save()
            focus = 1.0 if app == self.picked else self.emphasis(app)
            if self.picked:
                p.setOpacity(0.42 + 0.58 * focus)
            else:
                p.setOpacity(self.visibility(app))
            y = self.top + (i + 0.5) * self.step
            baseline = y + self.step * 0.43
            tint = QColor(mix(app.tint, ink.text, 0.14 * focus))
            if focus:
                p.setPen(Qt.PenStyle.NoPen)
                p.setBrush(alpha(app.tint, round(21 * focus)))
                p.drawRoundedRect(
                    QRectF(0, y - self.step / 2 + 1, w, self.step - 2), 8, 8
                )
                p.setBrush(Qt.BrushStyle.NoBrush)
            p.setPen(tint)
            p.setFont(font(13 if self.left < 125 else 15, 600))
            name = p.fontMetrics().elidedText(
                app.name, Qt.TextElideMode.ElideRight, int(self.left) - 10
            )
            p.drawText(QPointF(0, y - 1), name)
            p.setPen(QColor(ink.text if focus > 0.5 else ink.muted))
            p.setFont(font(11 if self.left < 125 else 13, 500, MONO))
            value = app.seconds if self.bin is None else app.amounts[self.bin]
            untracked = (
                self.bin is not None and not self.history.bins[self.bin]["observed"]
            )
            p.drawText(QPointF(0, y + 15), "—" if untracked else duration(value))
            p.setPen(QPen(QColor(ink.line), 1))
            p.drawLine(QPointF(self.left, baseline), QPointF(w, baseline))
            arrival = smooth((self.progress - i * 0.03) / 0.79)
            scale = self.scale * max(0.001, arrival**0.5)
            p.setClipPath(self.covered)
            if arrival < 1:
                p.setClipRect(
                    QRectF(self.left, 0, (w - self.left) * arrival, h),
                    Qt.ClipOperation.IntersectClip,
                )
            p.translate(0, baseline)
            grad = QLinearGradient(0, -self.step * 0.82 / scale, 0, 0)
            grad.setColorAt(0, QColor(mix(app.tint, ink.text, 0.16)))
            grad.setColorAt(0.34, tint)
            shadow = QColor(tint)
            shadow.setAlpha(28)
            grad.setColorAt(1, shadow)
            p.save()
            p.scale(1, scale)
            p.fillPath(self.lines[i], grad)
            p.restore()
            for level in range(1, 9):
                p.save()
                stroke = QColor(tint)
                stroke.setAlpha(255 if level == 8 else 73)
                pen = QPen(stroke, 1.8 if level == 8 else 0.7)
                pen.setCosmetic(True)
                p.setPen(pen)
                p.scale(1, scale * level / 8)
                p.drawPath(self.lines[i])
                p.restore()
            if cursor is not None:
                p.setBrush(tint)
                p.setPen(QPen(QColor(ink.base), 1.5))
                p.drawEllipse(QPointF(cursor, -value * scale), 4.5, 4.5)
            p.restore()
