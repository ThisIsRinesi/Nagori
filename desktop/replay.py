"""A silent record player for foreground history."""

from bisect import bisect_right
from dataclasses import dataclass
from datetime import datetime
from math import hypot, sin, sqrt, tau
from zlib import crc32
import random
import re
from time import monotonic

from PySide6.QtCore import Qt, QTimer, QPointF, QRectF, Signal
from PySide6.QtGui import QPainter, QColor, QPen, QIcon, QPainterPath
from PySide6.QtWidgets import QWidget

from history import App, duration
from theme import ink, font, MONO, mix, alpha
from record import artwork, draw_record, circle, vector
from motion import FrameClock, smooth, tween


def draw_badge(icons, p, app, rect):
    if app.key not in icons:
        icon = QIcon()
        names = (
            ()
            if app.key.startswith(("zen-site:", "presentation:"))
            else (app.key, app.key.lower(), app.name.lower().replace(" ", "-"))
        )
        for name in names:
            if re.fullmatch(
                r"[a-zA-Z0-9_+-][a-zA-Z0-9._+-]*", name
            ) and QIcon.hasThemeIcon(name):
                icon = QIcon.fromTheme(name)
                if not icon.isNull():
                    break
        icons[app.key] = icon
    icon = icons[app.key]
    if not icon.isNull():
        icon.paint(p, rect.toRect())
    else:
        circle(p, rect.center(), rect.width() / 2, QColor(app.tint))
        p.setPen(QColor(ink.base))
        p.setFont(font(round(rect.width() * 0.58), 700))
        p.drawText(rect, Qt.AlignmentFlag.AlignCenter, app.name[:1].upper())


@dataclass
class Track:
    app: App
    start: int
    end: int
    seconds: int
    index: int

    def stamp(self, history):
        if history.visits and not history.presentation:
            return datetime.fromtimestamp(self.start).strftime("%H:%M:%S")
        return history.tick(self.index, True)

    @property
    def petal_width(self):
        return 12 + crc32(self.app.key.encode()) % 18

    @property
    def length(self):
        return min(7, 1.55 + 0.19 * sqrt(self.seconds))


def tracks(h, picked):
    if h.visits:
        starts = [b["start"] for b in h.bins]
        return [
            Track(h.by_id[a], start, end, end - start, bisect_right(starts, start) - 1)
            for a, start, end in h.visits
            if not picked or picked.index == a
        ]
    result = []
    for i, b in enumerate(h.bins):
        if not h.totals[i]:
            continue
        app = picked or max(h.apps, key=lambda a: a.amounts[i])
        if app.amounts[i]:
            result.append(Track(app, b["start"], b["end"], app.amounts[i], i))
    return result


def moments(h, picked, groups):
    if h.visits:
        return tracks(h, picked)
    # Longer ranges retain per-app totals but lose visit order within a bin.
    return [
        Track(a, b["start"], b["end"], a.amounts[i], i)
        for i, b in enumerate(h.bins)
        for a in groups
        if a.amounts[i]
    ]


def position_at(history, bin_starts, track, fraction):
    stamp = track.start + (track.end - track.start) * fraction
    i = max(0, bisect_right(bin_starts, stamp) - 1)
    b = history.bins[i]
    return i - history.low + (stamp - b["start"]) / (b["end"] - b["start"])


def locate(history, queue, starts, position):
    position = max(0, min(history.high - history.low, position))
    # The ribbon uses equal-width bins even on short local dates.
    i = min(history.high - 1, int(position) + history.low)
    b = history.bins[i]
    stamp = b["start"] + (b["end"] - b["start"]) * (position + history.low - i)
    j = max(0, bisect_right(starts, stamp) - 1)
    t = queue[j]
    if stamp >= t.end and j + 1 < len(queue):
        j += 1
        t = queue[j]
    return j, max(0, min(0.999, (stamp - t.start) / (t.end - t.start)))


class Replay(QWidget):
    pick = Signal(int)
    preview = Signal(object)
    playhead = Signal(float)

    def __init__(self):
        super().__init__()
        self.setMouseTracking(True)
        self.setAccessibleName(
            "Replay. P to play or pause, left and right for visits, R for a random moment."
        )
        self.history = None
        self.hover = None
        self.reduced = False
        self.playing = self.resume_playback = True
        self.disc = None
        self.angle = self.elapsed = 0
        self.index = 0
        self.icons = {}
        self.controls = {}
        self.clock = FrameClock(self)
        self.settled = QTimer(self, interval=100, singleShot=True)
        self.settled.timeout.connect(self.settle_size)
        self.clock.timeout.connect(self.tick)
        self.blend = 1
        self.turn = 0
        self.arrival = tween(self, 560, lambda _: self.update())
        self.focus = tween(self, 165, lambda _: self.update())
        self.previous_hover = None
        self.press = tween(self, 220, lambda _: self.update())
        self.pressed = None
        self.drag = None
        self.preview_index = None

    @property
    def track(self):
        return self.queue[self.index]

    @property
    def position(self):
        return (self.index + self.elapsed / self.track.length) / len(self.queue)

    def display(self, h, picked, reset=True):
        same_range = (
            self.history
            and self.history.lens == h.lens
            and self.bin_starts[0] == h.bins[0]["start"]
        )
        old = self.track.start if same_range else None
        if same_range and self.history.zen_sites != h.zen_sites and self.history.visits:
            old += (
                (self.track.end - self.track.start) * self.elapsed / self.track.length
            )
        self.history = h
        self.picked = picked
        self.by_id = h.by_id
        self.groups = h.groups(picked)
        self.arrival.stop()
        self.press.stop()
        self.focus.stop()
        if reset and not self.reduced:
            self.arrival.start()
        self.queue = tracks(h, picked)
        self.starts = [t.start for t in self.queue]
        self.bin_starts = [b["start"] for b in h.bins]
        self.index = (
            max(0, bisect_right(self.starts, old) - 1) if old is not None else 0
        )
        if old != self.track.start:
            self.elapsed = 0
            if old is not None and self.track.start < old < self.track.end:
                self.elapsed = (
                    self.track.length
                    * (old - self.track.start)
                    / (self.track.end - self.track.start)
                )
        self.elapsed = min(self.elapsed, self.track.length)
        self.disc = None
        self.blend = 1
        self.hover = self.drag = None
        self.icons.clear()
        self.arrange()
        self.sync_clock()
        self.update()

    def motion(self, reduced):
        if reduced != self.reduced:
            if reduced:
                self.resume_playback = self.playing
            else:
                self.playing = self.resume_playback
        self.reduced = reduced
        if reduced:
            self.playing = False
            self.arrival.stop()
            self.press.stop()
            self.focus.stop()
            self.blend = 1
        self.sync_clock()
        self.update()

    def sync_clock(self):
        if (
            self.isVisible()
            and self.history
            and not self.drag
            and (self.playing or self.blend < 1)
        ):
            if not self.clock.isActive():
                self.last = monotonic()
                self.clock.start()
        else:
            self.clock.stop()

    def showEvent(self, event):
        self.sync_clock()

    def hideEvent(self, event):
        self.arrival.stop()
        self.press.stop()
        self.focus.stop()
        self.drag = None
        self.clock.stop()

    def tick(self):
        now = monotonic()
        dt = min(0.08, now - self.last)
        self.last = now
        if self.playing:
            self.elapsed += dt
            self.turn += dt
            self.angle = (self.angle + dt * 32) % 360
            if self.elapsed >= self.track.length:
                self.change(1)
        self.blend = min(1, self.blend + dt / 0.37)
        if self.blend == 1 and not self.playing:
            self.clock.stop()
        self.tell_time()
        self.update()

    def tell_time(self):
        self.playhead.emit(position_at(
            self.history, self.bin_starts, self.track, self.elapsed / self.track.length
        ))

    def jump(self, index, at=0):
        self.from_pos = self.needle()
        self.last_tint = self.track.app.tint
        self.last_width = self.track.petal_width
        self.index = index % len(self.queue)
        self.elapsed = at * self.track.length
        self.blend = 1 if self.reduced or self.drag else 0
        self.sync_clock()
        self.tell_time()
        self.preview.emit(None)
        self.update()

    def change(self, delta):
        self.jump(self.index + delta)

    def surprise(self):
        self.change(random.randrange(1, len(self.queue)) if len(self.queue) > 1 else 0)

    def seek(self, position):
        self.jump(*locate(self.history, self.queue, self.starts, position))

    def toggle(self):
        if self.reduced:
            self.change(1)
            return
        self.playing = not self.playing
        self.sync_clock()
        self.preview.emit(None)
        self.update()

    def needle(self):
        if self.blend == 1:
            return self.position
        return self.from_pos + (self.position - self.from_pos) * smooth(self.blend)

    def description(self, current):
        if (
            self.hover == "Groove"
            and self.preview_index is not None
            and self.preview_index < len(self.queue)
        ):
            visit = self.queue[self.preview_index]
            at = visit.stamp(self.history)
            return (
                at
                + "    ·    "
                + visit.app.name
                + "    ·    "
                + duration(visit.seconds)
            )
        if self.hover == "Play" and not self.reduced:
            return "Pause    P" if self.playing else "Play    P"
        if self.hover in self.controls:
            return self.controls[self.hover][2]
        if self.picked:
            return "Playing " + self.picked.name + "   ·   Escape for all apps"
        return "Drag across the record   ·   R for a random moment"

    def settle_size(self):
        self.disc = None
        self.update()

    def resizeEvent(self, event):
        self.arrange()
        if self.disc is not None:
            self.settled.start()

    def arrange(self):
        w, h = self.width(), self.height()
        self.side = w >= 650
        if self.side:
            self.r = min(w * 0.258, h * 0.443)
            width = min(430, w * 0.39)
            gap = min(w * 0.085, 105)
            left = (w - 2 * self.r - width - gap) / 2
            self.center = QPointF(left + self.r, h * 0.5)
            self.panel = QRectF(left + 2 * self.r + gap, 0, width, h)
        else:
            self.r = min(w * 0.425, (h - 191) * 0.455)
            self.center = QPointF(w * 0.49, self.r * 1.08)
            top = 2.17 * self.r + 7
            width = min(390, w - 12)
            self.panel = QRectF((w - width) / 2, top, width, h - top)

    def target(self, pos):
        for key, (box, fn, title) in self.controls.items():
            if box.contains(pos):
                return key
        if self.r <= 0:
            return None
        distance = hypot(pos.x() - self.center.x(), pos.y() - self.center.y()) / self.r
        if distance < 0.33:
            return "Play"
        if distance <= 0.97:
            return "Groove"
        return None

    def groove(self, pos):
        distance = hypot(pos.x() - self.center.x(), pos.y() - self.center.y()) / max(
            1, self.r
        )
        return min(
            len(self.queue) - 1,
            max(0, int((283 - 300 * distance) / 177 * len(self.queue))),
        )

    def scrub(self, pos):
        if self.drag == "Groove":
            self.preview_index = self.groove(pos)
            self.jump(self.preview_index)
        else:
            fraction = (pos.x() - self.panel.left()) / self.panel.width()
            self.jump(self.index, max(0, min(0.999, fraction)))

    def highlight(self, key):
        if key == self.hover:
            return
        self.previous_hover, self.hover = self.hover, key
        self.focus.stop()
        if not self.reduced and self.isVisible():
            self.focus.start()

    def emphasis(self, key):
        if self.focus.state() != self.focus.State.Running:
            return float(key == self.hover)
        u = self.focus.currentValue()
        return u * (key == self.hover) + (1 - u) * (key == self.previous_hover)

    def mouseMoveEvent(self, event):
        pos = event.position()
        if self.drag:
            self.scrub(pos)
            return
        key = self.target(pos)
        at = self.groove(pos) if key == "Groove" else None
        if (key, at) != (self.hover, self.preview_index):
            self.highlight(key)
            self.preview_index = at
            self.setCursor(
                Qt.CursorShape.PointingHandCursor if key else Qt.CursorShape.ArrowCursor
            )
            self.preview.emit(None)
            self.update()

    def leaveEvent(self, event):
        self.highlight(None)
        self.preview_index = None
        self.preview.emit(None)
        self.update()

    def mousePressEvent(self, event):
        if event.button() != Qt.MouseButton.LeftButton:
            return
        pos = event.position()
        key = self.target(pos)
        if key in ("Groove", "Progress"):
            self.drag = self.hover = key
            self.scrub(pos)
        elif key in self.controls:
            if not self.reduced:
                self.pressed = key
                self.press.stop()
                self.press.start()
            self.controls[key][1]()

    def mouseReleaseEvent(self, event):
        if self.drag:
            self.drag = None
            self.sync_clock()
            self.mouseMoveEvent(event)

    def bands(self, steps):
        # Peel the visible colours off the record as concentric arcs.
        result = {}
        spacing = self.r * 0.59 / len(self.groups)
        for j, app in enumerate(self.groups):
            mid = 0.94 * self.r - (j + 0.5) * spacing
            width = spacing * 0.42
            points = []
            for i in range(steps + 1):
                theta = tau * (0.26 + 0.98 * i / steps)
                points.append(
                    (
                        self.center + vector(mid + width, theta),
                        self.center + vector(mid - width, theta),
                    )
                )
            result[app.index] = (app.tint, points)
        return result

    def paintEvent(self, event):
        if not self.history or self.r < 1:
            return
        p = QPainter(self)
        p.setRenderHint(QPainter.RenderHint.Antialiasing)
        t = self.track
        tint = (
            t.app.tint
            if self.blend == 1
            else mix(self.last_tint, t.app.tint, smooth(self.blend))
        )
        ratio = self.devicePixelRatioF()
        if self.disc is None or self.disc.devicePixelRatio() != ratio:
            self.disc = artwork(self.r * 2, ratio, self.queue)
        intro = (
            self.arrival.currentValue()
            if self.arrival.state() == self.arrival.State.Running
            else 1
        )
        p.save()
        if intro < 1:
            p.setOpacity(intro)
            p.translate(self.center)
            p.scale(0.9 + 0.1 * intro, 0.9 + 0.1 * intro)
            p.translate(-self.center)
        draw_record(
            p,
            self.center,
            self.r,
            self.disc,
            self.angle - 30 * (1 - intro),
            self.needle() * intro,
            tint,
            t.petal_width
            if self.blend == 1
            else self.last_width
            + (t.petal_width - self.last_width) * smooth(self.blend),
            (self.preview_index + 0.5) / len(self.queue)
            if self.hover == "Groove" and self.preview_index is not None
            else None,
        )
        p.restore()
        if intro < 1:
            p.setOpacity(intro)
            p.translate(16 * (1 - intro) if self.side else 0, 9 * (1 - intro))
        self.controls = {
            "Groove": (
                QRectF(),
                None,
                "Outer edge to centre   ·   Click a groove to seek",
            )
        }
        self.paint_player(p, t, tint)

    def paint_player(self, p, t, tint):
        panel = self.panel
        w = panel.width()
        room = panel.height()
        large = self.side and room >= 370
        base = 238 if large else 186
        rows = min(3, len(self.queue) - 1, max(0, int((room - base - 42) / 41)))
        y = panel.top() + (room - base - (rows * 41 + 35 if rows else 0)) / 2
        x = panel.x()
        center = panel.center().x()

        def write(box, word, size, color, weight=500, mono=False, right=False):
            p.setPen(QColor(color))
            p.setFont(font(size, weight, MONO) if mono else font(size, weight))
            align = Qt.AlignmentFlag.AlignRight if right else Qt.AlignmentFlag.AlignLeft
            p.drawText(
                box,
                align | Qt.AlignmentFlag.AlignVCenter,
                p.fontMetrics().elidedText(
                    word, Qt.TextElideMode.ElideRight, int(box.width())
                ),
            )

        exact = bool(self.history.visits)
        mode = (
            "ON REPEAT"
            if len(self.queue) == 1
            else "NOW PLAYING"
            if self.playing
            else "PAUSED"
            if not self.reduced
            else "REPLAY"
        )
        if not exact:
            mode = "HIGHLIGHTS" if not self.picked else "APPEARANCES"
        for i in range(4):
            h = 5 + (1 + sin(9 * self.turn + 2 * i)) * 5
            p.fillRect(QRectF(x + i * 4, y + 10 - h / 2, 2, h), QColor(tint))
        write(QRectF(x + 24, y, w - 125, 20), mode, 11, tint, 600, True)
        write(
            QRectF(x + w - 109, y, 109, 20),
            f"{self.index + 1:02} / {len(self.queue):02}",
            11,
            ink.muted,
            500,
            True,
            True,
        )
        title = QRectF(x, y + 25, w, 62 if large else 44)
        self.controls["Follow"] = (
            title,
            lambda: self.pick.emit(self.track.app.index),
            "All apps" if self.picked else "Follow " + t.app.name + " only",
        )
        badge = 45 if large else 34
        p.save()
        if self.blend < 1:
            u = smooth(self.blend)
            p.translate(0, 9 * (1 - u))
            p.setOpacity(0.32 + 0.68 * u)
        draw_badge(
            self.icons,
            p,
            t.app,
            QRectF(x, title.center().y() - badge / 2, badge, badge),
        )
        size = min(43 if large else 30, int(w / 8))
        while size > 18:
            p.setFont(font(size, 650))
            if p.fontMetrics().horizontalAdvance(t.app.name) < w - badge - 12:
                break
            size -= 1
        write(title.adjusted(badge + 11, 0, 0, 0), t.app.name, size, ink.text, 650)
        p.restore()
        stamp = datetime.fromtimestamp(t.start)
        if self.history.presentation:
            when = f"Visit {self.index + 1}" if exact else "Highlight"
        elif exact:
            when = (
                stamp.strftime("%H:%M:%S")
                + " – "
                + datetime.fromtimestamp(t.end).strftime("%H:%M:%S")
            )
        else:
            when = self.history.tick(t.index, True)
        y = title.bottom() + 3
        write(QRectF(x, y, w - 72, 22), when, 13, ink.secondary, 500, True)
        write(
            QRectF(x + w - 78, y, 78, 22),
            duration(t.seconds),
            13,
            ink.muted,
            500,
            True,
            True,
        )
        y += 44 if large else 35
        self.controls["Progress"] = (
            QRectF(x, y - 9, w, 21),
            None,
            "Drag to scrub this visit",
        )
        p.fillRect(QRectF(x, y, w, 3), QColor(ink.line))
        pos = self.elapsed / t.length * w
        p.fillRect(QRectF(x, y, pos, 3), QColor(tint))
        circle(p, QPointF(x + pos, y + 1.5), 4.5, QColor(tint))
        y += 54 if large else 42
        gap = min(70, w / 4.4)
        self.button(
            p,
            "Random",
            QPointF(center - 1.5 * gap, y),
            self.surprise,
            "Random moment    R",
            tint,
        )
        self.button(
            p,
            "Back",
            QPointF(center - 0.5 * gap, y),
            lambda: self.change(-1),
            "Previous    ←",
            tint,
        )
        self.button(
            p,
            "Play",
            QPointF(center + 0.5 * gap, y),
            self.toggle,
            "Next moment"
            if self.reduced
            else ("Pause    P" if self.playing else "Play    P"),
            tint,
        )
        self.button(
            p,
            "Next",
            QPointF(center + 1.5 * gap, y),
            lambda: self.change(1),
            "Next    →",
            tint,
        )
        if rows:
            y += 53
            write(QRectF(x, y, w, 20), "UP NEXT", 11, ink.muted, 600, True)
            y += 23
            for j in range(1, rows + 1):
                other = self.queue[(self.index + j) % len(self.queue)]
                key = f"queue{j}"
                box = QRectF(x, y, w, 40)
                self.controls[key] = (
                    box,
                    lambda k=j: self.change(k),
                    "Skip to " + other.app.name,
                )
                strength = self.emphasis(key)
                if strength:
                    p.setPen(Qt.PenStyle.NoPen)
                    p.setBrush(alpha(other.app.tint, round(strength * 24)))
                    p.drawRoundedRect(box.adjusted(-6, 1, 6, -1), 7, 7)
                p.save()
                if self.blend < 1:
                    u = smooth(self.blend)
                    p.translate(0, 11 * (1 - u))
                    p.setOpacity(0.4 + 0.6 * u)
                draw_badge(self.icons, p, other.app, QRectF(x + 1, y + 10, 20, 20))
                write(box.adjusted(32, 0, -86, 0), other.app.name, 15, ink.secondary)
                at = "" if self.history.presentation else datetime.fromtimestamp(other.start).strftime(
                    "%H:%M:%S"
                    if exact
                    else "%a %Hh"
                    if self.history.lens == "Week"
                    else "%b %-d"
                )
                write(box, at, 12, ink.muted, 500, True, True)
                p.restore()
                y += 41

    def button(self, p, key, point, fn, tip, tint):
        play = key == "Play"
        self.controls[key] = (QRectF(point.x() - 25, point.y() - 25, 50, 50), fn, tip)
        p.save()
        p.translate(point)
        hot = self.emphasis(key)
        bounce = (
            sin(self.press.currentValue() * tau / 2)
            if self.pressed == key and self.press.state() == self.press.State.Running
            else 0
        )
        scale = 1 + 0.07 * hot - 0.13 * bounce
        p.scale(scale, scale)
        if play:
            if hot:
                circle(p, QPointF(), 31, alpha(tint, round(40 * hot)))
            circle(p, QPointF(), 26, QColor(tint))
        elif hot:
            circle(p, QPointF(), 20, alpha(ink.text, round(24 * hot)))
        color = QColor(ink.base if play else ink.text)
        p.setPen(QPen(color, 2, Qt.PenStyle.SolidLine, Qt.PenCapStyle.RoundCap))
        if key == "Random":
            p.rotate(-19 + 16 * hot + 48 * bounce)
            p.setBrush(Qt.BrushStyle.NoBrush)
            p.drawRoundedRect(QRectF(-9, -9, 18, 18), 4, 4)
            for i in (-4, 0, 4):
                circle(p, QPointF(i, i), 1.5, color)
        elif play and self.playing:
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
        p.restore()
