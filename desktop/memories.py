"""Rediscover earlier visits without writing a journal or sending anything away."""

from datetime import date, datetime, timedelta
from random import randrange

from PySide6.QtCore import Qt, Signal, QRectF
from PySide6.QtGui import QPainter, QColor, QFontMetrics
from PySide6.QtWidgets import (
    QWidget,
    QLabel,
    QPushButton,
    QBoxLayout,
    QVBoxLayout,
    QHBoxLayout,
    QSizePolicy,
)

from theme import ink, font, alpha, MONO
from history import duration
from keepsake import Keepsake
from motion import Changeover

TITLES = {
    "anniversary": "On this day",
    "debut": "The first visit",
    "evening": "Longest evening",
    "weekend": "Weekend record",
    "then-now": "Then and now",
    "reunion": "Old friends",
    "duet": "In tandem",
    "trail": "Rabbit hole",
    "first": "First sighting",
    "spell": "A brief fascination",
    "moment": "A moment in time",
}


def short(day):
    return date.fromisoformat(day).strftime("%b %-d, %Y")


def copy_for(s):
    name = s["names"][0]
    kind = s["kind"]
    length = duration(s.get("seconds", 0))
    private = s.get("presentation")
    if kind == "debut":
        if s["years"]:
            ago = "One year" if s["years"] == 1 else f"{s['years']} years"
            return name, f"{ago} ago on this day, Nagori caught your first visit here. It lasted {length}."
        return name, (
            f"It started with {length}. You came back on {s['days'] - 1} more days, "
            f"bringing your time here to {duration(s['total'])}."
        )
    if kind == "evening":
        when = "that evening" if private else "between 6 pm and midnight"
        return name, f"You spent {length} here {when}. That’s a record for this album."
    if kind == "weekend":
        when = "One weekend" if private else f"The weekend of {short(s['saturday'])}"
        return name, f"{when} stands out. By Sunday night you’d spent {length} here, your biggest weekend in this album."
    if kind == "then-now":
        before = s["before"] / s["before_total"]
        after = s["after"] / s["after_total"]
        if not before:
            return name, f"Missing from the first four weeks, then {after:.1%} of your recorded focus in the latest four."
        if not after:
            return name, f"It held {before:.1%} of your focus in the first four weeks. There’s no recorded time here in the latest four."
        if after >= 2 * before:
            lead = "Its share of your focus at least doubled"
        elif before >= 2 * after:
            lead = "Its share of your focus fell by half or more"
        else:
            lead = "Its share of your focus grew" if after > before else "Its share of your focus fell"
        return name, (
            f"{lead}, from {before:.1%} in your first four weeks "
            f"to {after:.1%} in the latest four."
        )
    if kind == "reunion":
        gap = (date.fromisoformat(s["day"]) - date.fromisoformat(s["previous"])).days
        return name, f"After {gap} days between sightings, you spent {length} here on the day you returned."
    if kind == "duet":
        return "  +  ".join(s["names"]), (
            f"Back and forth, {s['switches']} times in one day. Replay takes you to the first exchange."
        )
    if kind == "first":
        return name, f"Here’s where it first appears in this album. By the end, {length} across {s['days']} days."
    if kind == "trail":
        first, last = (n if len(n) <= 24 else n[:23] + "…" for n in (name, s["names"][-1]))
        ending = "right back where you started" if first == last else f"in {last}"
        return f"{s['visits']} visits in {length}", (
            f"You started in {first}, moved through {s['apps']} apps or sites and ended up {ending}."
        )
    if kind == "spell":
        when = "In one short stretch" if private else f"From {short(s['first'])} to {short(s['last'])}"
        return name, f"{when}, you spent {length} here. Those {s['days']} days hold at least three quarters of its time in this album."
    if kind == "anniversary":
        return name, f"A year earlier on this day, you stayed here for {length} in a single visit."
    return name, f"One uninterrupted visit of {length}. Replay takes you back to the beginning."


class Trace(QWidget):
    """One bar per local date, centered on a memory where possible."""

    inspected = Signal(str)
    open_day = Signal(object)

    def __init__(self):
        super().__init__()
        self.setFixedHeight(58)
        self.setMouseTracking(True)
        self.story = None
        self.hover = None
        self.setAccessibleName("Daily focus. Choose a recorded day to replay it.")

    def display(self, story, colors):
        self.story = story
        self.colors = colors
        self.setFixedHeight(80 if story["kind"] == "then-now" else 58)
        self.first = date.fromisoformat(story["trace_from"])
        self.hover = None
        self.update()

    def day(self, index):
        if self.story["kind"] == "then-now" and index >= 28:
            return date.fromisoformat(self.story["recent"]) + timedelta(days=index - 28)
        return self.first + timedelta(days=index)

    def spacing(self):
        gap = 18 if self.story["kind"] == "then-now" else 0
        return gap, max(1, self.width() - gap) / len(self.story["trace"])

    def at(self, event):
        gap, dx = self.spacing()
        x = event.position().x()
        if gap and x >= 28 * dx:
            if x < 28 * dx + gap:
                return None
            x -= gap
        return min(len(self.story["trace"]) - 1, max(0, int(x / dx)))

    def mouseMoveEvent(self, event):
        if not self.story:
            return
        self.hover = self.at(event)
        if self.hover is None:
            self.unsetCursor()
            self.inspected.emit("")
            self.update()
            return
        n = self.story["trace"][self.hover]
        self.setCursor(
            Qt.CursorShape.PointingHandCursor if n else Qt.CursorShape.ArrowCursor
        )
        day = self.day(self.hover)
        index = self.hover + 1
        if self.story["kind"] == "then-now":
            index = self.hover % 28 + 1
        self.inspected.emit(
            (f"Day {index}" if self.story.get("presentation") else day.strftime("%b %-d, %Y"))
            + "   ·   "
            + ("Untracked" if n is None else duration(n))
        )
        self.update()

    def leaveEvent(self, event):
        self.hover = None
        self.inspected.emit("")
        self.update()

    def mousePressEvent(self, event):
        if self.story and event.button() == Qt.MouseButton.LeftButton:
            i = self.at(event)
            if i is not None and self.story["trace"][i]:
                self.open_day.emit(self.day(i))

    def paintEvent(self, event):
        if not self.story:
            return
        p = QPainter(self)
        p.setRenderHint(QPainter.RenderHint.Antialiasing)
        values = self.story["trace"]
        peak = max((n or 0 for n in values), default=0) or 1
        gap, dx = self.spacing()
        width = min(9, dx * 0.63)
        p.setPen(Qt.PenStyle.NoPen)
        for i, n in enumerate(values):
            x = (i + 0.5) * dx + (gap if i >= 28 else 0)
            if n is None:
                p.fillRect(
                    QRectF(x - width * 0.4, 34, width * 0.8, 1), QColor(ink.guide)
                )
                continue
            high = 3 + 30 * n / peak
            active = i == self.story["marker"]
            p.setBrush(
                QColor(ink.text)
                if i == self.hover
                else alpha(self.colors[int(bool(gap) and i >= 28)], 255 if active else 174 if n else 48)
            )
            p.drawRoundedRect(
                QRectF(x - width / 2, 36 - high, width, high),
                width * 0.45,
                width * 0.45,
            )
            if active:
                p.setBrush(QColor(ink.text))
                p.drawEllipse(QRectF(x - 2, 39, 4, 4))
        p.setPen(QColor(ink.muted))
        p.setFont(font(11, 500, MONO))
        if gap:
            for i, title in [(0, "Then"), (28, "Now")]:
                x = 0 if i == 0 else 28 * dx + gap
                p.setPen(QColor(ink.muted))
                p.setFont(font(11, 500, MONO))
                if not self.story.get("presentation"):
                    title += self.day(i).strftime(" · %b %-d, %Y")
                if p.fontMetrics().horizontalAdvance(title) > 28 * dx:
                    if not self.story.get("presentation"):
                        title = self.day(i).strftime("%b %-d, %Y")
                p.drawText(QRectF(x, 42, 28 * dx, 16), Qt.AlignmentFlag.AlignCenter, title)
                p.setFont(font(14, 650))
                p.setPen(QColor(self.colors[int(i > 0)]))
                amount = self.story["after" if i else "before"]
                p.drawText(QRectF(x, 58, 28 * dx, 21), Qt.AlignmentFlag.AlignCenter,
                           duration(amount) if amount else "None recorded")
            p.end()
            return
        for i in (0, len(values) - 1):
            day = self.first + timedelta(days=i)
            align = Qt.AlignmentFlag.AlignRight if i else Qt.AlignmentFlag.AlignLeft
            p.drawText(
                QRectF(0, 42, self.width(), 16),
                align | Qt.AlignmentFlag.AlignVCenter,
                f"Day {i + 1}" if self.story.get("presentation") else day.strftime("%b %-d"),
            )
        p.end()


def label(size, weight=500, mono=False):
    widget = QLabel()
    widget.setFont(font(size, weight, MONO) if mono else font(size, weight))
    widget.setTextFormat(Qt.TextFormat.PlainText)
    widget.setSizePolicy(QSizePolicy.Policy.Ignored, QSizePolicy.Policy.Preferred)
    return widget


class Memories(QWidget):
    replay = Signal(object, object)

    def __init__(self):
        super().__init__()
        self.stories = []
        self.index = 0
        self.reduced = False
        self.setAccessibleName(
            "Memories. Use arrow keys to browse and Enter to replay."
        )
        layout = QVBoxLayout(self)
        layout.setContentsMargins(0, 0, 0, 0)
        layout.setSpacing(8)
        self.scene = QWidget()
        self.scene.setObjectName("stage")
        layout.addWidget(self.scene, 1)
        self.split = QBoxLayout(QBoxLayout.Direction.TopToBottom, self.scene)
        self.split.setContentsMargins(0, 0, 0, 0)
        self.art = Keepsake()
        self.art.setMinimumHeight(132)
        self.split.addWidget(self.art, 6)
        self.words = QWidget()
        self.words.setMaximumWidth(530)
        text = QVBoxLayout(self.words)
        text.setContentsMargins(5, 0, 5, 0)
        text.setSpacing(9)
        self.kind = label(12, 650, True)
        self.heading = label(36, 650)
        self.detail = label(16)
        self.detail.setWordWrap(True)
        self.stamp = label(13, 550, True)
        self.trace = Trace()
        self.context = label(12)
        self.context.setAlignment(Qt.AlignmentFlag.AlignCenter)
        self.trace.inspected.connect(self.describe)
        self.trace.open_day.connect(self.visit)
        text.addStretch()
        for item in (self.kind, self.heading, self.stamp, self.detail):
            text.addWidget(item)
        text.addSpacing(8)
        text.addWidget(self.context)
        text.addWidget(self.trace)
        text.addStretch()
        self.split.addWidget(self.words, 5)
        self.transition = Changeover(self.scene)
        self.nav = QHBoxLayout()
        layout.addLayout(self.nav)
        self.nav.setSpacing(5)
        self.nav.addStretch()
        self.previous = self.button("‹", "Previous memory    ←", lambda: self.step(-1))
        self.number = label(12, 600, True)
        self.number.setSizePolicy(
            QSizePolicy.Policy.Fixed, QSizePolicy.Policy.Preferred
        )
        self.number.setAlignment(Qt.AlignmentFlag.AlignCenter)
        self.number.setFixedWidth(67)
        self.nav.addWidget(self.number)
        self.next = self.button("›", "Next memory    →", lambda: self.step(1))
        self.shuffle = self.button("Shuffle", "Random memory    R", self.surprise)
        self.play = self.button(
            "Replay moment", "Replay this moment    Enter", self.play_current
        )
        self.nav.addStretch()
        self.wide = None

    def button(self, name, hint, fn):
        b = QPushButton(name)
        b.setToolTip(hint)
        b.setAccessibleName(hint)
        b.setCursor(Qt.CursorShape.PointingHandCursor)
        b.setFixedHeight(36)
        b.setFont(font(13 if len(name) > 1 else 23, 600))
        b.clicked.connect(fn)
        self.nav.addWidget(b)
        return b

    def clear(self):
        self.transition.finish()
        self.stories = []
        self.name = ""
        self.art.set_story(None, True)
        self.trace.story = None
        for item in (
            self.heading,
            self.stamp,
            self.detail,
            self.context,
            self.kind,
            self.number,
        ):
            item.clear()
            item.setToolTip("")

    @staticmethod
    def identity(story):
        # Within each family a single foreground visit can start only one
        # story. Labels can change and need not be retained for navigation.
        return story["kind"], story["at"]

    def position(self):
        return self.index, self.identity(self.stories[self.index])

    def display(self, stories, position, reduced):
        index, key = position
        previous = self.stories[self.index] if self.stories else None
        changed_motion = self.reduced != reduced
        self.reduced = reduced
        self.stories = stories
        self.index = next(
            (i for i, story in enumerate(stories) if self.identity(story) == key),
            min(index, len(stories) - 1),
        )
        # A quiet refresh should leave a reader’s hover and animation intact.
        if changed_motion or previous != stories[self.index]:
            self.present()
        else:
            self.update_navigation()

    def present(self):
        s = self.stories[self.index]
        self.art.set_story(s, self.reduced)
        tint = self.art.colors[0]
        title = "Anniversary" if s.get("years") else TITLES[s["kind"]]
        self.kind.setText(title.upper())
        self.kind.setStyleSheet(f"color:{tint}")
        self.name, message = copy_for(s)
        self.heading.setToolTip(self.name)
        self.stamp.setText(
            "Recorded moment" if s.get("presentation") else datetime.fromtimestamp(s["at"]).strftime("%a, %b %-d, %Y   ·   %H:%M")
        )
        self.stamp.setStyleSheet(f"color:{ink.muted}")
        self.detail.setText(message)
        self.detail.setStyleSheet(f"color:{ink.secondary}")
        self.trace.display(s, self.art.colors)
        self.context.setStyleSheet(f"color:{ink.muted}")
        self.describe("")
        self.update_navigation()
        self.play.setStyleSheet(
            f"QPushButton {{background:{tint};color:{ink.base};border-radius:10px;}} QPushButton:hover,QPushButton:focus {{background:{ink.text};}}"
        )
        self.fit()

    def update_navigation(self):
        self.number.setText(f"{self.index + 1:02} / {len(self.stories):02}")
        for b in (self.previous, self.next, self.shuffle):
            b.setEnabled(len(self.stories) > 1)

    def describe(self, text):
        if self.stories:
            self.art.highlight = self.trace.hover
            self.art.update()
            s = self.stories[self.index]
            caption = {
                "then-now": "Daily focus in each 28-day period",
                "trail": "All focus by day",
                "duet": "Combined focus by day",
            }.get(s["kind"], "Focus by day")
            self.context.setText(text or caption)

    def fit(self):
        if not self.stories:
            return
        wide = self.width() >= 740 and self.width() > self.height() * 1.06
        if wide != self.wide:
            self.wide = wide
            self.split.setDirection(
                QBoxLayout.Direction.LeftToRight
                if wide
                else QBoxLayout.Direction.TopToBottom
            )
            self.split.setAlignment(
                self.words,
                Qt.AlignmentFlag.AlignVCenter
                if wide
                else Qt.AlignmentFlag.AlignHCenter,
            )
            for item in (self.kind, self.heading, self.stamp, self.detail):
                item.setAlignment(
                    Qt.AlignmentFlag.AlignLeft if wide else Qt.AlignmentFlag.AlignCenter
                )
        compact = self.width() < 410
        self.words.layout().setSpacing(6 if compact else 9)
        self.shuffle.setText("↝" if compact else "Shuffle")
        self.play.setText("Replay" if compact else "Replay moment")
        self.number.setFixedWidth(54 if compact else 67)
        width = min(510, round(self.width() * (0.43 if wide else 0.94))) - 10
        self.words.setFixedWidth(max(160, width))
        self.detail.setFont(font(14 if compact else 16))
        self.stamp.setFont(font(11 if compact else 13, 550, MONO))
        size = min(48, max(25, width // 9))
        available = width - 16
        lines = [self.name]
        s = self.stories[self.index]
        if (
            s["kind"] == "duet"
            and QFontMetrics(font(23, 650)).horizontalAdvance(self.name) > available
        ):
            lines = [s["names"][0], "+ " + s["names"][1]]
            size = min(size, 31)
        while (
            size > 22
            and max(map(QFontMetrics(font(size, 650)).horizontalAdvance, lines))
            > available
        ):
            size -= 1
        self.heading.setFont(font(size, 650))
        metrics = self.heading.fontMetrics()
        self.heading.setText(
            "\n".join(
                metrics.elidedText(line, Qt.TextElideMode.ElideMiddle, available)
                for line in lines
            )
        )
        self.words.layout().activate()
        word_height = self.words.layout().heightForWidth(self.words.width())
        self.words.setMinimumHeight(max(185, word_height))
        self.setMinimumHeight(
            56 + (max(270, word_height) if wide else 142 + word_height)
        )

    def resizeEvent(self, event):
        self.transition.finish()
        self.fit()

    def step(self, delta):
        if len(self.stories) < 2:
            return
        if not self.reduced:
            self.transition.capture()
        self.index = (self.index + delta) % len(self.stories)
        self.present()
        if not self.reduced:
            self.transition.fade(430, 1 if delta > 0 else -1)

    def surprise(self):
        if len(self.stories) > 1:
            self.step(randrange(1, len(self.stories)))

    def play_current(self):
        if self.stories:
            self.visit(date.fromisoformat(self.stories[self.index]["day"]))

    def visit(self, day):
        s = self.stories[self.index]
        self.replay.emit(day, s["at"] if day.isoformat() == s["day"] else None)

    def motion(self, reduced):
        self.reduced = reduced
        if self.stories:
            self.transition.finish()
            self.art.set_story(self.stories[self.index], reduced)
