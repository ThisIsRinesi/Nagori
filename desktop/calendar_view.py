"""Month navigator. One orbit per day, colored by focus share."""

import calendar
from datetime import date, datetime, timedelta
import json
from math import sqrt, ceil
from random import choice

from PySide6.QtCore import Qt, Signal, QRectF
from PySide6.QtGui import QPainter, QPen, QColor, QKeySequence, QShortcut
from PySide6.QtWidgets import (
    QWidget,
    QPushButton,
    QLabel,
    QHBoxLayout,
    QVBoxLayout,
    QLineEdit,
    QSizePolicy,
)
from theme import ink, font, alpha
from history import duration, History
from motion import tween
from reports import Request


class DateButton(QPushButton):
    travel = Signal(int)

    def __init__(self):
        super().__init__()
        self.setAccessibleName("Browse dates")
        self.setCursor(Qt.CursorShape.PointingHandCursor)
        self.setObjectName("date")
        self.origin = None

    def mousePressEvent(self, event):
        if event.button() == Qt.MouseButton.LeftButton:
            self.origin = event.globalPosition().x()
            self.dragged = False
        super().mousePressEvent(event)

    def mouseMoveEvent(self, event):
        if self.origin is not None and event.buttons() & Qt.MouseButton.LeftButton:
            steps = int((event.globalPosition().x() - self.origin) / 30)
            if steps:
                self.dragged = True
                self.origin += steps * 30
                self.travel.emit(steps)
                return
        super().mouseMoveEvent(event)

    def mouseReleaseEvent(self, event):
        if self.origin is not None and self.dragged:
            self.setDown(False)
            self.origin = None
            return
        self.origin = None
        super().mouseReleaseEvent(event)

    def wheelEvent(self, event):
        dy = event.angleDelta().y()
        if dy:
            self.travel.emit(-1 if dy > 0 else 1)
            event.accept()


class Month(QWidget):
    def __init__(self, owner):
        super().__init__(owner, Qt.WindowType.Popup)
        self.owner = owner
        self.request = Request(owner)
        self.setObjectName("month")
        self.setAttribute(Qt.WidgetAttribute.WA_StyledBackground)
        self.setAccessibleName("Explore history by date")
        outer = QVBoxLayout(self)
        outer.setContentsMargins(13, 10, 13, 10)
        outer.setSpacing(4)
        top = QHBoxLayout()
        outer.addLayout(top)
        self.title = QLabel()
        self.title.setFont(font(19, 650))
        top.addWidget(self.title, 1)
        self.prev = QPushButton("‹")
        self.nex = QPushButton("›")
        for button, step in ((self.prev, -1), (self.nex, 1)):
            button.setFont(font(23))
            button.setAccessibleName("Previous month" if step < 0 else "Next month")
            button.setFixedSize(33, 32)
            button.clicked.connect(lambda _, n=step: self.turn(n))
            top.addWidget(button)
        self.search = QLineEdit()
        self.search.setPlaceholderText("Find an app this month")
        self.search.setClearButtonEnabled(True)
        self.search.textChanged.connect(self.filter)
        outer.addWidget(self.search)
        self.grid = Grid(self)
        outer.addWidget(self.grid, 1)
        self.summary = QLabel()
        self.summary.setTextFormat(Qt.TextFormat.PlainText)
        self.summary.setSizePolicy(
            QSizePolicy.Policy.Ignored, QSizePolicy.Policy.Preferred
        )
        self.summary.setAlignment(Qt.AlignmentFlag.AlignCenter)
        self.summary.setFont(font(13, 550))
        outer.addWidget(self.summary)
        bottom = QHBoxLayout()
        outer.addLayout(bottom)
        self.random = QPushButton("Surprise me")
        self.random.clicked.connect(self.surprise)
        self.today = QPushButton("Today")
        self.today.clicked.connect(lambda: self.select(date.today()))
        bottom.addWidget(self.today)
        bottom.addStretch()
        bottom.addWidget(self.random)
        for b in (self.random, self.today, self.prev, self.nex):
            b.setCursor(Qt.CursorShape.PointingHandCursor)
        for key, fn in [
            ("Esc", self.hide),
            ("PgUp", lambda: self.turn(-1)),
            ("PgDown", lambda: self.turn(1)),
        ]:
            shortcut = QShortcut(QKeySequence(key), self, activated=fn)
            shortcut.setContext(Qt.ShortcutContext.WidgetWithChildrenShortcut)
        self.search.returnPressed.connect(self.open_match)
        self.data = None
        self.days = {}
        self.loading = False

    def open_at(self, day):
        if self.isVisible():
            self.hide()
            return
        self.search.clear()
        self.setStyleSheet(f"""
        QWidget#month {{background:{ink.panel};border:1px solid {ink.line};border-radius:14px;}}
        QLineEdit {{color:{ink.text}; background:{ink.base};border:1px solid {ink.line};border-radius:8px;padding:7px;}}
        QLineEdit:focus {{border-color:{ink.colors[0]};}}
        """)
        self.resize(
            min(430, max(285, self.owner.width() - 14)),
            min(478, max(310, self.owner.height() - 54)),
        )
        btn = self.owner.date_text
        pt = btn.mapToGlobal(btn.rect().bottomLeft())
        pt.setX(pt.x() + (btn.width() - self.width()) // 2)
        bounds = self.owner.screen().availableGeometry()
        pt.setX(max(bounds.left(), min(bounds.right() - self.width(), pt.x())))
        pt.setY(max(bounds.top(), min(bounds.bottom() - self.height(), pt.y() + 3)))
        self.move(pt)
        self.show()
        self.grid.setFocus()
        self.show_month(day)

    def hideEvent(self, event):
        self.request.stop()
        self.grid.reveal.stop()
        self.data = None
        self.days = {}
        self.search.clear()
        super().hideEvent(event)

    def select(self, day):
        self.hide()
        self.owner.go_day(day)

    def surprise(self):
        pool = [d for d, (total, _) in self.days.items() if total]
        if pool:
            self.select(choice([d for d in pool if d != self.selected] or pool))

    def open_match(self):
        self.grid.setFocus()
        match = next((d for d, (n, _) in self.days.items() if n), None)
        if match:
            self.select(match)

    def turn(self, step):
        first = self.selected.replace(day=1)
        if step < 0 and first > date.min:
            self.show_month(first - timedelta(days=1))
        elif step > 0 and first < date.today().replace(day=1):
            self.show_month(
                first + timedelta(days=calendar.monthrange(first.year, first.month)[1])
            )

    def show_month(self, day):
        self.selected = day
        self.first = day.replace(day=1)
        self.last = min(
            date.today(), day.replace(day=calendar.monthrange(day.year, day.month)[1])
        )
        self.title.setText(day.strftime("%B %Y"))
        self.grid.reveal.stop()
        self.prev.setEnabled(self.first > date.min)
        self.nex.setEnabled(self.last < date.today())
        self.data = None
        self.loading = True
        self.grid.hover = None
        self.filter()
        # Flow returns one bin per local day for ranges of at least eight days.
        start = min(self.first, self.last - timedelta(days=7))
        self.request.start(start, self.last, self.loaded)

    def loaded(self, raw):
        self.loading = False
        try:
            self.data = History(json.loads(raw or b""), "Month")
        except (ValueError, TypeError, KeyError, IndexError):
            self.data = None
        if self.data:
            self.owner.colors.apply(self.data)
        self.filter()
        self.grid.reveal.stop()
        if not self.owner.reduced:
            self.grid.reveal.start()

    def filter(self):
        self.days = {}
        query = self.search.text().strip().casefold()
        if self.data:
            apps = [a for a in self.data.apps if a.matches(query)]
            for i, b in enumerate(self.data.bins):
                day = datetime.fromtimestamp(b["start"]).date()
                if self.first <= day <= self.last:
                    entries = sorted(
                        ((a.amounts[i], a) for a in apps if a.amounts[i]),
                        key=lambda pair: -pair[0],
                    )
                    if entries or b["observed"]:
                        self.days[day] = (sum(n for n, _ in entries), entries)
        self.random.setEnabled(any(total for total, _ in self.days.values()))
        self.describe()
        self.grid.update()

    def describe(self):
        if self.loading:
            text = "Reading month…"
        elif not self.data:
            text = "Activity unavailable"
        elif day := self.grid.hover or (
            self.selected if self.grid.hasFocus() else None
        ):
            total, entries = self.days.get(day, (0, []))
            text = day.strftime("%b %-d   ·   ")
            if total:
                text += duration(total) + "   ·   " + entries[0][1].name
            elif day not in self.days:
                text += "Untracked"
            else:
                text += "No matches" if self.search.text() else "No recorded focus"
        else:
            total = sum(n for n, _ in self.days.values())
            count = sum(bool(n) for n, _ in self.days.values())
            text = f"{duration(total)}   ·   {count} active {'day' if count == 1 else 'days'}"
        self.summary.setText(
            self.summary.fontMetrics().elidedText(
                text, Qt.TextElideMode.ElideRight, max(80, self.width() - 32)
            )
        )


class Grid(QWidget):
    def __init__(self, month):
        super().__init__()
        self.month = month
        self.hover = None
        self.setMouseTracking(True)
        self.setFocusPolicy(Qt.FocusPolicy.StrongFocus)
        self.setAccessibleName("Day grid. Use arrows to move, Enter to open.")
        self.reveal = tween(self, 320, lambda _: self.update())

    def cell(self):
        rows = ceil(
            (
                self.month.first.weekday()
                + calendar.monthrange(self.month.first.year, self.month.first.month)[1]
            )
            / 7
        )
        return self.width() / 7, (self.height() - 20) / rows

    def at(self, point):
        w, h = self.cell()
        if not self.rect().contains(point.toPoint()) or point.y() < 20 or h <= 0:
            return
        index = (
            int((point.y() - 20) / h) * 7
            + int(point.x() / w)
            - self.month.first.weekday()
        )
        if 0 <= index < self.month.last.day:
            return self.month.first.replace(day=index + 1)

    def mouseMoveEvent(self, event):
        self.hover = self.at(event.position())
        self.setCursor(
            Qt.CursorShape.PointingHandCursor
            if self.hover
            else Qt.CursorShape.ArrowCursor
        )
        self.month.describe()
        self.update()

    def leaveEvent(self, event):
        self.hover = None
        self.month.describe()
        self.update()

    def mouseReleaseEvent(self, event):
        if event.button() == Qt.MouseButton.LeftButton and (
            day := self.at(event.position())
        ):
            self.month.select(day)

    def wheelEvent(self, event):
        step = event.angleDelta().y()
        if step:
            self.month.turn(-1 if step > 0 else 1)
            event.accept()

    def keyPressEvent(self, event):
        m = self.month
        steps = {
            Qt.Key.Key_Left: -1,
            Qt.Key.Key_Right: 1,
            Qt.Key.Key_Up: -7,
            Qt.Key.Key_Down: 7,
        }
        if event.key() in steps:
            ordinal = max(
                1,
                min(
                    date.today().toordinal(),
                    m.selected.toordinal() + steps[event.key()],
                ),
            )
            day = date.fromordinal(ordinal)
            self.hover = None
            if m.first <= day <= m.last:
                m.selected = day
                m.describe()
                self.update()
            else:
                m.show_month(day)
        elif event.key() in (Qt.Key.Key_Return, Qt.Key.Key_Enter, Qt.Key.Key_Space):
            m.select(m.selected)
        else:
            super().keyPressEvent(event)

    def paintEvent(self, event):
        m = self.month
        if not hasattr(m, "first"):
            return
        p = QPainter(self)
        p.setRenderHint(QPainter.RenderHint.Antialiasing)
        center = Qt.AlignmentFlag.AlignCenter
        w, h = self.cell()
        p.setFont(font(11, 600))
        p.setPen(QColor(ink.muted))
        for i, name in enumerate(("M", "T", "W", "T", "F", "S", "S")):
            p.drawText(QRectF(i * w, 0, w, 19), center, name)
        peak = max((n for n, _ in m.days.values()), default=0) or 1
        u = (
            self.reveal.currentValue()
            if self.reveal.state() == self.reveal.State.Running
            else 1
        )
        for i in range(calendar.monthrange(m.first.year, m.first.month)[1]):
            day = m.first.replace(day=i + 1)
            row, col = divmod(i + m.first.weekday(), 7)
            box = QRectF(col * w, 20 + row * h, w, h)
            selected = day in (self.hover, m.selected)
            radius = min(w, h) * 0.385
            p.setPen(Qt.PenStyle.NoPen)
            p.setBrush(
                QColor(ink.selection if selected else ink.base)
                if day <= m.last
                else Qt.BrushStyle.NoBrush
            )
            p.drawEllipse(box.center(), radius, radius)
            total, entries = m.days.get(day, (0, []))
            if total:
                ring = QRectF(0, 0, 2 * radius, 2 * radius)
                ring.moveCenter(box.center())
                angle = 90 * 16
                amount = round(360 * 16 * u)
                for seconds, app in entries:
                    sweep = round(seconds / total * amount)
                    p.setPen(
                        QPen(
                            QColor(app.tint),
                            min(radius * 0.23, 1.15 + 2.8 * sqrt(total / peak)),
                        )
                    )
                    p.drawArc(ring, angle, -sweep)
                    angle -= sweep
            elif day <= m.last and day not in m.days and not m.loading and m.data:
                p.setPen(QPen(QColor(ink.guide), 1, Qt.PenStyle.DotLine))
                p.drawEllipse(box.center(), radius, radius)
            if selected:
                p.setPen(QPen(QColor(ink.text), 1))
                p.setBrush(Qt.BrushStyle.NoBrush)
                p.drawEllipse(box.center(), radius + 2.6, radius + 2.6)
            p.setPen(
                QColor(ink.text if total or selected else ink.muted)
                if day <= m.last
                else alpha(ink.muted, 70)
            )
            p.setFont(
                font(max(10, min(14, round(radius * 0.82))), 650 if selected else 500)
            )
            p.drawText(box, center, str(day.day))
        p.end()
