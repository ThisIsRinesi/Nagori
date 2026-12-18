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
    if s.get("presentation") and kind == "reunion":
        return name, f"Two recorded visits at least two weeks apart. This one lasted {length}."
    if s.get("presentation") and kind == "spell":
        return name, f"{length} across {s['days']} days accounted for at least 75% of its recorded focus."
    if kind == "reunion":
        return (
            name,
            f"Last recorded on {short(s['previous'])}, then back in focus for {length} on this day.",
        )
    if kind == "duet":
        return "  +  ".join(
            s["names"]
        ), f"You switched directly between these two {s['switches']} times that day."
    if kind == "first":
        return (
            name,
            f"First seen in the past year on this day. You spent {length} here across {s['days']} recorded days.",
        )
    if kind == "trail":
        return (
            f"{s['visits']} visits in {length}",
            f"Starting in {name if len(name) <= 32 else name[:31] + '…'}, you moved between {s['apps']} apps or sites without a recorded break.",
        )
    if kind == "spell":
        return (
            name,
            f"From {short(s['first'])} to {short(s['last'])}, you spent {length} here. Those {s['days']} days account for at least 75% of its focus time in this year of history.",
        )
    if kind == "anniversary":
        return name, f"One year earlier, you spent {length} here in a single visit."
    return name, f"A single visit that lasted {length}. Rewind to the moment it began."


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

    def display(self, story, color):
        self.story = story
        self.color = color
        self.first = date.fromisoformat(story["trace_from"])
        self.hover = None
        self.update()

    def at(self, event):
        return min(
            len(self.story["trace"]) - 1,
            max(
                0,
                int(
                    event.position().x()
                    * len(self.story["trace"])
                    / max(1, self.width())
                ),
            ),
        )

    def mouseMoveEvent(self, event):
        if not self.story:
            return
        self.hover = self.at(event)
        n = self.story["trace"][self.hover]
        self.setCursor(
            Qt.CursorShape.PointingHandCursor if n else Qt.CursorShape.ArrowCursor
        )
        day = self.first + timedelta(days=self.hover)
        self.inspected.emit(
            (f"Day {self.hover + 1}" if self.story.get("presentation") else day.strftime("%b %-d, %Y"))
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
            if self.story["trace"][i]:
                self.open_day.emit(self.first + timedelta(days=i))

    def paintEvent(self, event):
        if not self.story:
            return
        p = QPainter(self)
        p.setRenderHint(QPainter.RenderHint.Antialiasing)
        values = self.story["trace"]
        peak = max((n or 0 for n in values), default=0) or 1
        dx = self.width() / len(values)
        width = min(9, dx * 0.63)
        p.setPen(Qt.PenStyle.NoPen)
        for i, n in enumerate(values):
            x = (i + 0.5) * dx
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
                else alpha(self.color, 255 if active else 140 if n else 48)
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
        self.art.setMinimumHeight(165)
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
        self.reduced = reduced
        self.stories = stories
        self.index = next(
            (i for i, story in enumerate(stories) if self.identity(story) == key),
            min(index, len(stories) - 1),
        )
        self.present()

    def present(self):
        s = self.stories[self.index]
        self.art.set_story(s, self.reduced)
        tint = self.art.colors[0]
        self.kind.setText(TITLES[s["kind"]].upper())
        self.kind.setStyleSheet(f"color:{tint}")
        self.name, message = copy_for(s)
        self.heading.setToolTip(self.name)
        self.stamp.setText(
            "Recorded moment" if s.get("presentation") else datetime.fromtimestamp(s["at"]).strftime("%a, %b %-d, %Y   ·   %H:%M")
        )
        self.stamp.setStyleSheet(f"color:{ink.muted}")
        self.detail.setText(message)
        self.detail.setStyleSheet(f"color:{ink.secondary}")
        self.trace.display(s, tint)
        self.context.setStyleSheet(f"color:{ink.muted}")
        self.describe("")
        self.number.setText(f"{self.index + 1:02} / {len(self.stories):02}")
        for b in (self.previous, self.next, self.shuffle):
            b.setEnabled(len(self.stories) > 1)
        self.play.setStyleSheet(
            f"QPushButton {{background:{tint};color:{ink.base};border-radius:10px;}} QPushButton:hover,QPushButton:focus {{background:{ink.text};}}"
        )
        self.fit()

    def describe(self, text):
        if self.stories:
            self.art.highlight = self.trace.hover
            self.art.update()
            s = self.stories[self.index]
            caption = {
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
            56 + (max(270, word_height) if wide else 175 + word_height)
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
            self.transition.fade(310, 1 if delta > 0 else -1)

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
