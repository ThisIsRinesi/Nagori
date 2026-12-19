"""A silent record player for foreground history."""

from bisect import bisect_right
from dataclasses import dataclass
from datetime import datetime
from itertools import accumulate
from math import hypot, sqrt, tau
from zlib import crc32
import random
import re
from time import monotonic

from PySide6.QtCore import Qt, QTimer, QPointF, QRectF, Signal
from PySide6.QtGui import QPainter, QColor, QIcon
from PySide6.QtWidgets import QMenu, QPushButton, QWidget

from history import App, duration
from theme import ink, font, MONO, mix, alpha
from record import artwork, draw_record, circle, vector
from transport import Transport
from motion import HOVER_MS, FrameClock, smooth, tween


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
        # Give even a glance time to register. A longer stay always lasts
        # longer, with a diminishing cost for each additional minute.
        return 3.4 + 0.6 * sqrt(self.seconds)

    @property
    def time_spent(self):
        if 60 <= self.seconds < 3600:
            minutes, seconds = divmod(self.seconds, 60)
            return f"{minutes}m {seconds:02}s" if seconds else f"{minutes}m"
        return duration(self.seconds)


def index_visits(queue, picked):
    """Keep a few real moments in place while the record plays."""
    visits = {}
    longest = {}
    for i, track in enumerate(queue):
        key = track.app.index
        visits.setdefault(key, []).append(i)
        if key not in longest or track.seconds > queue[longest[key]].seconds:
            longest[key] = i
    candidates = range(len(queue)) if picked else longest.values()
    highlights = sorted(candidates, key=lambda i: -queue[i].seconds)[:3]
    return visits, highlights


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
    # The clock uses equal-width bins even on short local dates.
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
        self.rate = 1.0
        self.speed = QPushButton("1×  ⌄", self)
        self.speed.setAccessibleName("Replay speed")
        self.speed.setToolTip("Replay speed")
        self.speed.setFont(font(13, 600))
        self.speed.setCursor(Qt.CursorShape.PointingHandCursor)
        self.speed.clicked.connect(self.speed_menu)
        self.speed.hide()
        self.arrival = tween(self, 560, lambda _: self.update())
        self.focus = tween(self, HOVER_MS, lambda _: self.update())
        self.previous_hover = None
        self.transport = Transport(self, compact=False)
        self.drag = None
        self.preview_index = None

    def speed_menu(self):
        menu = QMenu(self)
        for rate in (0.5, 1.0, 2.0):
            option = menu.addAction(f"{rate:g}×")
            option.setCheckable(True)
            option.setChecked(rate == self.rate)
            option.triggered.connect(lambda checked, value=rate: self.set_rate(value))
        menu.aboutToHide.connect(menu.deleteLater)
        menu.popup(self.speed.mapToGlobal(self.speed.rect().bottomLeft()))

    def set_rate(self, rate):
        self.rate = rate
        self.speed.setText(f"{rate:g}×  ⌄")
        self.speed.setAccessibleName(f"Replay speed, {rate:g} times")

    @property
    def track(self):
        return self.queue[self.index]

    @property
    def position(self):
        a, b = self.edges[self.index : self.index + 2]
        return a + (b - a) * self.elapsed / self.track.length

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
        self.focus.stop()
        if reset and not self.reduced:
            self.arrival.start()
        self.queue = tracks(h, picked)
        self.visits, self.highlights = index_visits(self.queue, picked)
        seconds = list(accumulate((t.seconds for t in self.queue), initial=0))
        self.edges = [n / seconds[-1] for n in seconds]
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
        self.preview_index = None
        self.blend = 1
        self.unsetCursor()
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
        self.focus.stop()
        self.drag = None
        self.clock.stop()

    def tick(self):
        now = monotonic()
        dt = min(0.08, now - self.last)
        self.last = now
        if self.playing:
            self.elapsed += dt * self.rate
            self.angle = (self.angle + dt * 19) % 360
            if self.elapsed >= self.track.length:
                self.change(1)
        self.blend = min(1, self.blend + dt / 0.68)
        if self.blend == 1 and not self.playing:
            self.clock.stop()
        self.tell_time()
        self.update()

    @property
    def active_tint(self):
        return self.track.app.tint

    def tell_time(self):
        self.playhead.emit(position_at(
            self.history, self.bin_starts, self.track, self.elapsed / self.track.length
        ))

    def jump(self, index, at=0):
        self.previous_index = self.index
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
        if self.hover == "Play" and self.reduced:
            return "Next moment    P"
        if self.hover == "Play" and not self.reduced:
            return "Pause    P" if self.playing else "Play    P"
        if self.hover in self.controls:
            return self.controls[self.hover][2]
        if self.picked:
            return "Following " + self.picked.name + "   ·   Escape for all apps"
        if not self.history.visits or self.history.presentation:
            return "Wider grooves mean more time   ·   Drag from the outside in"
        here = self.track
        visits = self.visits[here.app.index]
        if len(visits) == 1:
            return f"The only recorded visit to {here.app.name} that day"
        if self.index == visits[0]:
            return f"The first of {len(visits)} visits to {here.app.name} that day"
        if self.index in self.highlights:
            return f"The longest of {len(visits)} visits to {here.app.name} that day"
        previous = self.queue[self.index - 1]
        if previous.end == here.start and previous.app.index != here.app.index:
            return f"Back to {here.app.name} after {previous.time_spent} in {previous.app.name}"
        return f"Visit {bisect_right(visits, self.index)} of {len(visits)} to {here.app.name}"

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
            self.r = min(w * 0.258, h * 0.45)
            width = min(430, w * 0.39)
            gap = min(w * 0.085, 105)
            left = (w - 2 * self.r - width - gap) / 2
            self.center = QPointF(left + self.r, h * 0.5)
            self.panel = QRectF(left + 2 * self.r + gap, 0, width, h)
        else:
            self.r = min(w * 0.425, max(0, h - 196) * 0.455)
            self.center = QPointF(w * 0.5, self.r * 1.08)
            top = 2.17 * self.r + 8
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
            max(0, bisect_right(self.edges, (283 - 300 * distance) / 177) - 1),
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
            app = self.queue[at].app if at is not None else None
            if key == "Follow":
                app = self.track.app
            elif key and key.startswith("moment"):
                app = self.queue[int(key[6:])].app
            key = app.index if app else None
            if app and all(group.index != key for group in self.groups):
                key = -1
            self.preview.emit(key)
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
        elif key == "Play":
            self.toggle()
        elif key in self.controls:
            self.controls[key][1]()

    def mouseReleaseEvent(self, event):
        if self.drag:
            self.drag = None
            self.sync_clock()
            self.mouseMoveEvent(event)

    def bands(self, steps):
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
        preview = self.preview_index if self.hover == "Groove" else None
        if self.disc is None or self.disc.devicePixelRatio() != ratio:
            self.disc = artwork(self.r * 2, ratio, self.queue, self.edges)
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
            else self.last_width + (t.petal_width - self.last_width) * smooth(self.blend),
            (self.edges[preview] + self.edges[preview + 1]) / 2
            if preview is not None else None,
        )
        p.restore()
        if intro < 1:
            p.setOpacity(intro)
            p.translate(16 * (1 - intro) if self.side else 0, 9 * (1 - intro))
        self.controls = {}
        self.paint_player(p, t, tint)
        p.end()

    def paint_player(self, p, t, tint):
        panel = self.panel
        w = panel.width()
        room = panel.height()
        large = self.side and room >= 370
        base = 238 if large else 186
        rows = min(len(self.highlights), max(0, int((room - base - 42) / 41)))
        if len(self.queue) < 2:
            rows = 0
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
        # The track changes in place. Keep the controls and the surrounding
        # day still, including when the next title is much longer.
        circle(p, QPointF(x + 4, y + 10), 3.5, QColor(tint))
        write(QRectF(x + 17, y, w - 160, 20), mode, 11, tint, 600, True)
        self.speed.setGeometry(round(x + w - 68), round(y - 6), 68, 32)
        if self.speed.isHidden() != self.reduced:
            self.speed.setVisible(not self.reduced)
        right = x + w - (0 if self.reduced else 75)
        write(
            QRectF(right - 106, y, 106, 20),
            f"{self.index + 1:02} / {len(self.queue):02}",
            11, ink.muted, 500, True, True,
        )
        title = QRectF(x, y + 25, w, 62 if large else 44)
        self.controls["Follow"] = (
            title,
            lambda: self.pick.emit(self.track.app.index),
            "All apps" if self.picked else "Follow " + t.app.name + " only",
        )
        badge = 45 if large else 34
        if self.emphasis("Follow"):
            p.setPen(Qt.PenStyle.NoPen)
            p.setBrush(alpha(tint, round(24 * self.emphasis("Follow"))))
            p.drawRoundedRect(title.adjusted(-6, 0, 6, 0), 9, 9)
        y = title.bottom() + 3

        def sleeve(index, opacity):
            visit = self.queue[index]
            p.save()
            p.setOpacity(p.opacity() * opacity)
            draw_badge(
                self.icons, p, visit.app,
                QRectF(x, title.center().y() - badge / 2, badge, badge),
            )
            size = min(43 if large else 30, int(w / 8))
            while size > 18:
                p.setFont(font(size, 650))
                if p.fontMetrics().horizontalAdvance(visit.app.name) < w - badge - 12:
                    break
                size -= 1
            write(title.adjusted(badge + 11, 0, 0, 0), visit.app.name, size, ink.text, 650)
            if self.history.presentation:
                when = f"Visit {index + 1}" if exact else "Highlight"
            elif exact:
                when = visit.stamp(self.history) + " – " + datetime.fromtimestamp(
                    visit.end
                ).strftime("%H:%M:%S")
            else:
                when = self.history.tick(visit.index, True)
            write(QRectF(x, y, w - 92, 22), when, 13, ink.secondary, 500, True)
            write(
                QRectF(x + w - 90, y, 90, 22), visit.time_spent,
                14, ink.text, 600, True, True,
            )
            p.restore()

        if self.blend < 1 and self.previous_index != self.index:
            sleeve(self.previous_index, 1 - smooth(self.blend / 0.62))
            sleeve(self.index, smooth((self.blend - 0.26) / 0.74))
        else:
            sleeve(self.index, 1)
        y += 44 if large else 35
        self.controls["Progress"] = (
            QRectF(x, y - 9, w, 21),
            None,
            "Drag to scrub this visit",
        )
        p.fillRect(QRectF(x, y, w, 3), QColor(ink.line))
        pos = self.elapsed / t.length * w
        p.fillRect(QRectF(x, y, pos, 3), QColor(tint))
        point = QPointF(x + pos, y + 1.5)
        circle(p, point, 7 + 2 * self.emphasis("Progress"), alpha(tint, 46))
        circle(p, point, 4.5, QColor(tint))
        y += 54 if large else 42
        gap = min(70, w / 4.4)
        self.transport.place(center, y, gap, tint)
        if rows:
            y += 53
            heading = "MOMENTS TO REVISIT" if rows > 1 else "A MOMENT TO REVISIT"
            write(QRectF(x, y, w, 20), heading, 11, ink.muted, 600, True)
            y += 23
            for index in sorted(self.highlights[:rows]):
                other = self.queue[index]
                key = f"moment{index}"
                box = QRectF(x, y, w, 40)
                self.controls[key] = (
                    box,
                    lambda i=index: self.jump(i),
                    "Revisit " + other.app.name + "   ·   " + other.time_spent,
                )
                strength = max(self.emphasis(key), 0.6 if self.index == index else 0)
                if strength:
                    p.setPen(Qt.PenStyle.NoPen)
                    p.setBrush(alpha(other.app.tint, round(strength * 28)))
                    p.drawRoundedRect(box.adjusted(-6, 1, 6, -1), 7, 7)
                if self.history.presentation:
                    at = f"#{index + 1}"
                else:
                    at = datetime.fromtimestamp(other.start).strftime(
                        "%H:%M" if exact else "%a %Hh" if self.history.lens == "Week" else "%b %-d"
                    )
                write(box.adjusted(0, 0, 60 - w, 0), at, 12, ink.muted, 500, True)
                draw_badge(self.icons, p, other.app, QRectF(x + 63, y + 10, 20, 20))
                write(box.adjusted(93, 0, -78, 0), other.app.name, 14, ink.secondary)
                write(box, other.time_spent, 12, ink.muted, 500, True, True)
                y += 41
