"""Nagori desktop viewer for local app activity."""

import argparse
from datetime import date, datetime
import json
import os
from pathlib import Path
import sys
from string import Template

from PySide6.QtCore import Qt, QTimer, QProcess, QSize, QPointF, QRectF
from PySide6.QtGui import (
    QIcon,
    QPainter,
    QPainterPath,
    QColor,
    QPixmap,
    QPen,
    QShortcut,
    QKeySequence,
)
from PySide6.QtWidgets import (
    QApplication,
    QWidget,
    QLabel,
    QPushButton,
    QHBoxLayout,
    QVBoxLayout,
    QScrollArea,
    QSizePolicy,
    QLayout,
    QMenu,
    QStackedWidget,
    QButtonGroup,
)

from history import History, PERIODS, period, date_label, duration, open_label
from connections import Connections
from timeline import Times
from theme import ink, font, detect, DEFAULT
from views import Mosaic, Rhythm
from sky import NightSky
from bloom import Bloom
from motion import Changeover, Metric, Selector, Tab, Caption
from replay import Replay

VIEWS = {
    "Connections": Connections,
    "Mosaic": Mosaic,
    "Rhythm": Rhythm,
    "Night Sky": NightSky,
    "Bloom": Bloom,
    "Replay": Replay,
}


def stylesheet():
    return Template("""
QWidget#window, QScrollArea, QWidget#page, QWidget#stage {background:$base; border:0;}
QLabel {background:transparent; color:$text;}
QLabel[muted="true"] {color:$muted;}
QPushButton#scope {text-align:left;padding:4px 0px;color:$secondary;}
QPushButton#scope:hover {color:$text;}
QPushButton {border:0;background:transparent;color:$secondary;padding:6px 8px;border-radius:6px;}
QPushButton:hover, QPushButton:focus {background:$hover;color:$text;}
QPushButton:disabled {color:$guide;}
QWidget#views QPushButton {background:transparent;color:$muted;padding:7px 10px;}
QWidget#views QPushButton:hover {color:$text;}
QWidget#views QPushButton:checked {color:$accent;}
QWidget#views QPushButton:focus {border:1px solid $accent;padding:6px 9px;}
QMenu {background:$panel;color:$text;border:1px solid $line;padding:6px;}
QMenu::item {padding:7px 21px;border-radius:5px;}
QMenu::separator {height:1px;background:$line;margin:5px 8px;}
QMenu::item:selected {background:$selection;}
QMenu::item:disabled {color:$muted;}
QScrollBar:vertical {background:transparent;width:6px;}
QScrollBar::handle:vertical {background:$guide;border-radius:3px;min-height:24px;}
QScrollBar::add-line:vertical,QScrollBar::sub-line:vertical {height:0;}
QScrollBar::add-page:vertical,QScrollBar::sub-page:vertical {background:transparent;}
""").substitute(**vars(ink), accent=ink.colors[0])


def symbol(name):
    pix = QPixmap(72, 72)
    pix.fill(Qt.GlobalColor.transparent)
    p = QPainter(pix)
    p.setRenderHint(QPainter.RenderHint.Antialiasing)
    p.scale(3, 3)
    if name == "logo":
        for i, color in enumerate(ink.colors[:3]):
            p.setPen(
                QPen(QColor(color), 1.9, Qt.PenStyle.SolidLine, Qt.PenCapStyle.RoundCap)
            )
            line = QPainterPath(QPointF(2 + i * 3, 19))
            line.cubicTo(2 + i * 3, -14, 16 + i * 3, 38, 16 + i * 3, 5)
            p.drawPath(line)
    else:
        p.setPen(
            QPen(QColor(ink.text), 1.8, Qt.PenStyle.SolidLine, Qt.PenCapStyle.RoundCap)
        )
        if name == "Connections":
            p.drawEllipse(QPointF(12, 12), 9, 9)
            line = QPainterPath(QPointF(3, 12))
            line.cubicTo(11, 12, 12, 7, 12, 3)
            line.moveTo(8, 4)
            line.cubicTo(10, 14, 17, 11, 17, 19)
            p.drawPath(line)
        elif name == "Mosaic":
            for rect in ((3, 4, 9, 16), (15, 4, 6, 6), (15, 13, 6, 7)):
                p.drawRoundedRect(QRectF(*rect), 1, 1)
        elif name == "Rhythm":
            for i, dy in enumerate((3, 7, 4, 9, 5)):
                p.drawLine(4 + 4 * i, 12 - dy, 4 + 4 * i, 12 + dy)
        elif name == "Night Sky":
            points = [QPointF(4, 16), QPointF(9, 6), QPointF(14, 13), QPointF(20, 9)]
            p.drawPolyline(points)
            p.setBrush(QColor(ink.text))
            for at in points:
                p.drawEllipse(at, 1.5, 1.5)
        elif name == "Bloom":
            p.translate(12, 12)
            for _ in range(6):
                p.drawEllipse(QRectF(-2.45, -9.6, 4.9, 7.4))
                p.rotate(60)
        elif name == "Replay":
            p.drawEllipse(QPointF(12, 12), 9.5, 9.5)
            p.drawEllipse(QPointF(12, 12), 2.5, 2.5)
            p.drawArc(QRectF(5, 5, 14, 14), 90 * 16, 70 * 16)
            p.drawArc(QRectF(5, 5, 14, 14), 270 * 16, 70 * 16)
        elif name == "Options":
            for x in (5, 12, 19):
                p.drawEllipse(QPointF(x, 12), 0.65, 0.65)
        else:
            x = 9 if name == "Previous" else 15
            for y in (6, 18):
                p.drawLine(QPointF(x, 12), QPointF(24 - x, y))
    p.end()
    icon = QIcon(pix)
    if name in VIEWS:
        for mode, state, tone in (
            (QIcon.Mode.Normal, QIcon.State.Off, ink.secondary),
            (QIcon.Mode.Normal, QIcon.State.On, ink.colors[0]),
            (QIcon.Mode.Active, QIcon.State.On, ink.colors[0]),
        ):
            image = pix.copy()
            painter = QPainter(image)
            painter.setCompositionMode(
                QPainter.CompositionMode.CompositionMode_SourceIn
            )
            painter.fillRect(image.rect(), QColor(tone))
            painter.end()
            icon.addPixmap(image, mode, state)
    return icon


def label(text="", size=14, tint=None, weight=500):
    widget = QLabel(text)
    widget.setTextFormat(Qt.TextFormat.PlainText)
    widget.setFont(font(size, weight))
    widget.setProperty("muted", tint == ink.muted)
    return widget


def action(name, slot, icon=False):
    b = QPushButton("" if icon else name)
    b.setAccessibleName(name)
    if icon:
        b.setIcon(symbol(name))
        b.setIconSize(QSize(18, 18))
        b.setFixedSize(30, 30)
        b.setToolTip(name)
    b.setCursor(Qt.CursorShape.PointingHandCursor)
    b.clicked.connect(slot)
    return b


def row():
    layout = QHBoxLayout()
    layout.setContentsMargins(0, 0, 0, 0)
    layout.setSpacing(4)
    return layout


class Window(QWidget):
    def __init__(self, args):
        super().__init__()
        self.args = args
        self.zen_sites = args.zen_sites
        self.follow_colors = not args.builtin_colors
        ink.apply(detect() if self.follow_colors else DEFAULT)
        self.color_timer = QTimer(self)
        self.color_timer.setInterval(5000)
        self.color_timer.timeout.connect(self.check_palette)
        if self.follow_colors:
            self.color_timer.start()
        self.lens = args.period
        self.anchor = date.today()
        self.offset = (args.date - self.anchor).days if args.date else 0
        self.reader = self.history = self.picked = None
        self.reduced = args.reduce_motion
        self.setFocusPolicy(Qt.FocusPolicy.StrongFocus)
        self.setFocus()
        self.setObjectName("window")
        self.setWindowIcon(symbol("logo"))
        self.setWindowTitle("Nagori")
        self.setStyleSheet(stylesheet())
        self.resize(1020, 810)
        root = QVBoxLayout(self)
        root.setSizeConstraint(QLayout.SizeConstraint.SetNoConstraint)
        root.setSpacing(0)
        root.setContentsMargins(0, 0, 0, 0)
        self.header = row()
        root.addLayout(self.header)
        self.mark = label()
        self.mark.setPixmap(symbol("logo").pixmap(32, 32))
        self.brand = label("Nagori", 20, ink.text, 700)
        self.prev = action("Previous", lambda: self.move_period(-1), True)
        self.next = action("Next", lambda: self.move_period(1), True)
        self.date_text = label("", 15)
        self.date_text.setAlignment(Qt.AlignmentFlag.AlignCenter)
        self.lenses = action("Day  ⌄", self.period_menu)
        self.lenses.setFont(font(14, 600))
        self.options = action("Options", self.menu, True)
        self.header.addWidget(self.mark)
        self.header.addWidget(self.brand)
        self.header.addStretch(1)
        self.header.addWidget(self.prev)
        self.header.addWidget(self.date_text)
        self.header.addWidget(self.next)
        self.header.addStretch(1)
        self.header.addWidget(self.lenses)
        self.header.addWidget(self.options)
        self.scroll = QScrollArea()
        self.scroll.setWidgetResizable(True)
        self.scroll.setHorizontalScrollBarPolicy(Qt.ScrollBarPolicy.ScrollBarAlwaysOff)
        root.addWidget(self.scroll, 1)
        self.page = QWidget()
        self.page.setObjectName("page")
        self.scroll.setWidget(self.page)
        self.body = QVBoxLayout(self.page)
        self.body.setSpacing(5)
        self.body.setSizeConstraint(QLayout.SizeConstraint.SetMinimumSize)
        self.notice = label("Reading activity…", 15, ink.muted)
        self.notice.setAlignment(Qt.AlignmentFlag.AlignCenter)
        self.notice.setWordWrap(True)
        self.body.addWidget(self.notice)
        self.content = QWidget()
        self.body.addWidget(self.content)
        body = QVBoxLayout(self.content)
        body.setContentsMargins(0, 0, 0, 0)
        body.setSpacing(4)
        self.stage = QWidget()
        self.stage.setObjectName("stage")
        stage = QVBoxLayout(self.stage)
        stage.setContentsMargins(0, 0, 0, 0)
        stage.setSpacing(9)
        stats = row()
        summary = QVBoxLayout()
        summary.setSpacing(0)
        self.scope = action("All applications  ⌄", self.app_menu)
        self.scope.setFont(font(13, 550))
        self.scope.setObjectName("scope")
        self.scope.setSizePolicy(
            QSizePolicy.Policy.Ignored, QSizePolicy.Policy.Preferred
        )
        self.total = Metric()
        summary.addWidget(self.scope)
        summary.addWidget(self.total)
        stats.addLayout(summary, 1)
        counts = QVBoxLayout()
        counts.setSpacing(0)
        self.hint = label("Direct switches", 13, ink.muted, 550)
        self.count = Metric()
        for line in (self.hint, self.count):
            line.setAlignment(
                Qt.AlignmentFlag.AlignRight | Qt.AlignmentFlag.AlignVCenter
            )
            counts.addWidget(line)
        stats.addLayout(counts, 1)
        stage.addLayout(stats)
        self.selector = Selector()
        self.selector.setObjectName("views")
        controls = row()
        self.selector.setLayout(controls)
        controls.setContentsMargins(4, 4, 4, 4)
        controls.setSpacing(2)
        self.buttons = QButtonGroup(self)
        self.charts = QStackedWidget()
        self.view = args.view
        for i, (name, cls) in enumerate(VIEWS.items()):
            tab = Tab(name, self.selector)
            tab.clicked.connect(lambda checked=False, view=name: self.choose_view(view))
            tab.setIcon(symbol(name))
            tab.setIconSize(QSize(18, 18))
            tab.setFont(font(13, 600))
            tab.setCheckable(True)
            tab.setChecked(name == self.view)
            tab.setToolTip(f"{name}    {i + 1}")
            self.buttons.addButton(tab, i)
            controls.addWidget(tab)
            chart = cls()
            chart.pick.connect(self.pick)
            chart.preview.connect(self.describe)
            self.charts.addWidget(chart)
        self.charts.setCurrentIndex(list(VIEWS).index(self.view))
        self.selector.select(self.buttons.checkedButton(), False)
        self.transition = Changeover(self.stage)
        self.period_change = Changeover(self.scroll.viewport())
        stage.addWidget(self.charts, 1)
        root.insertWidget(1, self.selector, 0, Qt.AlignmentFlag.AlignHCenter)
        body.addWidget(self.stage, 1)
        self.caption = Caption()
        self.caption.setSizePolicy(
            QSizePolicy.Policy.Ignored, QSizePolicy.Policy.Preferred
        )
        self.caption.setAlignment(Qt.AlignmentFlag.AlignCenter)
        self.caption.setFixedHeight(32)
        body.addWidget(self.caption)
        self.times = Times()
        self.player = self.charts.widget(list(VIEWS).index("Replay"))
        self.player.playhead.connect(self.times.follow)
        self.charts.widget(list(VIEWS).index("Bloom")).playhead.connect(
            self.times.follow
        )
        self.times.seek.connect(lambda position: self.graph.seek(position))
        self.times.inspect.connect(self.inspect)
        self.times.drill.connect(self.open_day)
        body.addWidget(self.times)
        self.coverage = label("", 12, ink.muted)
        self.coverage.setWordWrap(True)
        self.coverage.setAlignment(Qt.AlignmentFlag.AlignCenter)
        body.addWidget(self.coverage)
        self.popup = QMenu(self)
        self.popup.setStyleSheet("QMenu {menu-scrollable:1;}")
        self.waiting_for_database = False
        self.refresh = QTimer(self)
        self.refresh.setInterval(60000)
        self.refresh.timeout.connect(self.refresh_current)
        self.shortcuts = []
        for key, fn in [
            ("F5", self.load),
            ("Z", lambda: self.toggle_zen(not self.zen_sites)),
            ("Left", lambda: self.step(-1)),
            ("P", self.toggle_playback),
            ("R", lambda: self.playback(self.player.surprise)),
            ("Right", lambda: self.step(1)),
            ("Esc", lambda: self.pick(None)),
            ("Alt+Left", lambda: self.move_period(-1)),
            ("Alt+Right", lambda: self.move_period(1)),
            ("Ctrl+K", self.app_menu),
            *[
                (str(i), lambda v=name: self.choose_view(v))
                for i, name in enumerate(VIEWS, 1)
            ],
            ("Space", lambda: self.change_motion(not self.reduced)),
        ]:
            self.shortcuts.append(QShortcut(QKeySequence(key), self, activated=fn))
        hints = QApplication.styleHints()
        access = hints.accessibility() if hasattr(hints, "accessibility") else None
        if hasattr(access, "motionPreference"):
            access.motionPreferenceChanged.connect(self.system_motion)
            self.system_motion(access.motionPreference())
        self.selector.motion(self.reduced)
        self.load()

    @property
    def graph(self):
        return self.charts.currentWidget()

    def step(self, delta):
        if self.view in ("Replay", "Bloom") and self.history and self.history.total:
            self.graph.change(delta)

    def toggle_playback(self):
        if self.view in ("Replay", "Bloom") and self.history and self.history.total:
            self.graph.toggle()

    def playback(self, action):
        if self.view == "Replay" and self.history and self.history.total:
            action()

    def choose_view(self, name):
        if name == self.view:
            return
        animate = self.content.isVisible() and not self.reduced
        index = list(VIEWS).index(name)
        direction = 1 if index > self.charts.currentIndex() else -1
        if animate:
            self.period_change.finish()
            interrupted = self.transition.isVisible()
            self.transition.capture()
            if not interrupted:
                source = self.transition.sample(self.graph)
        self.view = name
        self.adapt_height()
        self.buttons.button(index).setChecked(True)
        self.selector.select(self.buttons.button(index), animate)
        self.charts.setCurrentIndex(index)
        self.graph.motion(self.reduced)
        self.draw(reset=False, animate=animate)
        if animate and not interrupted:
            # The still frame at the end of a morph needs the new values immediately.
            for metric in (self.total, self.count):
                metric.roll.stop()
        self.body.activate()
        self.content.layout().activate()
        self.stage.layout().activate()
        self.charts.layout().activate()
        if animate:
            if interrupted:
                self.transition.fade(205, direction)
            else:
                self.transition.morph(
                    source,
                    self.transition.sample(self.graph),
                    direction,
                    growth=self.graph.stem_growth if name == "Bloom" else None,
                )
        self.scroll.verticalScrollBar().setValue(0)

    def system_motion(self, pref):
        self.change_motion(pref == Qt.MotionPreference.ReducedMotion)

    def change_motion(self, checked):
        self.reduced = self.args.reduce_motion or checked
        self.selector.motion(self.reduced)
        self.graph.motion(self.reduced)
        if self.view == "Replay" and self.history:
            self.replay_hints()
        if self.view == "Bloom" and self.history and self.history.total:
            self.describe(self.graph.hover)
            self.bloom_hints()
        if self.reduced:
            self.finish_motion()

    def finish_motion(self):
        self.transition.finish()
        self.period_change.finish()
        self.selector.select(self.buttons.checkedButton(), False)
        self.times.settle()
        self.caption.settle()
        for metric in (self.total, self.count):
            metric.roll.stop()
            metric.update()

    def toggle_colors(self, enabled):
        self.follow_colors = enabled
        if enabled:
            self.color_timer.start()
        else:
            self.color_timer.stop()
        self.check_palette()

    def check_palette(self):
        if not self.isVisible():
            return
        updated = detect() if self.follow_colors else DEFAULT
        if ink.current == updated:
            return
        self.finish_motion()
        ink.apply(updated)
        self.setStyleSheet(stylesheet())
        self.setWindowIcon(symbol("logo"))
        self.mark.setPixmap(symbol("logo").pixmap(32, 32))
        for b in (self.prev, self.next, self.options, *self.buttons.buttons()):
            b.setIcon(symbol(b.accessibleName()))
        self.draw(reset=False)
        self.update()

    def show_menu(self, widget):
        self.popup.popup(widget.mapToGlobal(widget.rect().bottomLeft()))

    def toggle_zen(self, enabled):
        if enabled == self.zen_sites:
            return
        self.zen_sites = enabled
        self.load(keep_selection=True)

    def menu(self):
        m = self.popup
        m.clear()
        m.addAction("Today", lambda: self.choose("Day"))
        m.addAction("Refresh    F5", self.load)
        sites = m.addAction("Show Zen as websites    Z")
        sites.setCheckable(True)
        sites.setChecked(self.zen_sites)
        sites.triggered.connect(self.toggle_zen)
        if self.zen_sites and self.history:
            status = self.history.zen_sites
            if status == "split":
                count = sum(
                    a.key.startswith("zen-site:") and a.key != "zen-site:"
                    for a in self.history.apps
                )
                message = (
                    f"{count} Zen site"
                    + ("s" if count != 1 else "")
                    + " in this period"
                )
            elif status == "disabled":
                message = "Browser domains disabled in privacy settings"
            else:
                message = "No Zen sites recorded for this period"
            m.addAction(message).setEnabled(False)
        motion = m.addAction("Reduce motion")
        motion.setCheckable(True)
        motion.setChecked(self.reduced)
        motion.setEnabled(not self.args.reduce_motion)
        motion.triggered.connect(self.change_motion)
        palette = m.addAction("Use wallpaper colors")
        palette.setCheckable(True)
        palette.setChecked(self.follow_colors)
        palette.triggered.connect(self.toggle_colors)
        m.addAction("Palette · " + ink.source).setEnabled(False)
        if self.history:
            m.addSeparator()
            m.addAction("Tracker · " + self.history.tracker).setEnabled(False)
        self.show_menu(self.options)

    def period_menu(self):
        self.popup.clear()
        for name in PERIODS:
            self.popup.addAction(
                name, lambda checked=False, lens=name: self.choose(lens)
            )
        self.show_menu(self.lenses)

    def app_menu(self):
        if not self.history or not self.history.total:
            return
        self.popup.clear()
        self.popup.addAction("All applications", lambda: self.pick(None))
        self.popup.addSeparator()
        for app in self.history.apps:
            text = app.name.replace("&", "&&") + "    " + duration(app.seconds)
            a = self.popup.addAction(
                text, lambda checked=False, key=app.index: self.pick(key)
            )
            a.setToolTip(open_label(app.opened))
        self.popup.setToolTipsVisible(True)
        self.show_menu(self.scope if self.scope.isVisible() else self.selector)

    def resizeEvent(self, event):
        self.finish_motion()
        self.adapt()
        super().resizeEvent(event)

    def adapt_height(self):
        width = self.width() - 2 * self.body.contentsMargins().left()
        replay = self.view == "Replay"
        immersive = replay or self.view == "Bloom"
        for widget in (self.scope, self.total, self.hint, self.count):
            widget.setVisible(not immersive)
        self.charts.setMinimumHeight(
            (378 if width < 660 else 290) if replay else (322 if width < 635 else 310)
        )

    def adapt(self):
        w, h = self.width(), self.height()
        pad = max(10, min(42, w // 27)) + max(0, (w - 1380) // 2)
        short = h < 550
        self.header.setContentsMargins(pad, 5 if short else 12, pad, 5 if short else 15)
        self.brand.setVisible(w >= 640)
        self.mark.setVisible(w >= 405)
        self.body.setContentsMargins(pad, 5 if short or w < 475 else 12, pad, 9)
        self.adapt_height()
        for i, name in enumerate(VIEWS):
            button = self.buttons.button(i)
            button.setText(name if w >= 675 else "")
            button.setIconSize(QSize(18, 18) if w >= 375 else QSize(16, 16))
        self.selector.layout().setSpacing(2 if w >= 375 else 0)
        self.times.setFixedHeight(62 if short or w < 475 else 85)
        self.caption.setFixedHeight(26 if short or w < 475 else 32)
        self.date_text.setFont(font(13 if w < 490 else 15, 600))
        self.date_text.setFixedWidth(
            min(
                244 if w >= 740 else 191,
                max(
                    36,
                    w
                    - 2 * pad
                    - 90
                    - self.lenses.sizeHint().width()
                    - (26 if w < 405 else 66),
                ),
            )
        )
        self.total.setFont(font(min(40, max(22, w // 22), 29 if short else 40), 600))
        self.count.setFont(self.total.font())
        self.caption.setFont(font(12 if w < 520 else 14, 550))
        self.coverage.setFont(font(11 if w < 475 else 12))
        self.update_date()
        if self.history and self.graph is self.charts.widget(
            list(VIEWS).index(self.view)
        ):
            self.describe(None)

    def update_date(self):
        start, end = period(self.lens, self.offset, self.anchor)
        text = date_label(start, end)
        self.date_text.setToolTip(text)
        if self.width() < 465:
            text = (
                end.strftime("%b %-d")
                if start == end
                else f"{start:%b %-d} – {end:%b %-d}"
            )
        self.date_text.setText(
            self.date_text.fontMetrics().elidedText(
                text, Qt.TextElideMode.ElideMiddle, self.date_text.width()
            )
        )
        self.next.setEnabled(self.offset < 0)
        self.prev.setEnabled((start - date.min).days >= PERIODS[self.lens])

    def choose(self, name):
        self.anchor = date.today()
        self.lens, self.offset = name, 0
        self.load()

    def move_period(self, delta):
        if delta < 0 and not self.prev.isEnabled():
            return
        if self.offset + delta <= 0:
            self.offset += delta
            if self.offset == 0:
                self.anchor = date.today()
            self.load(travel=delta)

    def open_day(self, index):
        if self.history and self.lens != "Day":
            self.anchor = date.today()
            self.offset = (
                datetime.fromtimestamp(self.history.bins[index]["start"]).date()
                - self.anchor
            ).days
            self.lens = "Day"
            self.load()

    def flow_args(self, first, last):
        return [
            "--config",
            str(self.args.config),
            "--database",
            str(self.args.database),
            "flow",
            "--from",
            first.isoformat(),
            "--through",
            last.isoformat(),
            *(["--zen-sites"] if self.zen_sites else []),
        ]

    def cancel(self):
        if self.reader:
            self.reader.blockSignals(True)
            self.reader.kill()
            self.reader.waitForFinished(500)
            self.reader.deleteLater()
            self.reader = None

    def refresh_current(self):
        if self.waiting_for_database:
            if self.isVisible() and not self.reader and self.args.database.is_file():
                self.load()
            return
        if (
            self.offset == 0
            and self.isVisible()
            and self.history
            and not self.reader
            and not self.popup.isVisible()
            and getattr(self.graph, "drag", None) is None
            and (self.graph.hover is None or self.anchor != date.today())
        ):
            self.load(quiet=True)

    def load(self, quiet=False, *, keep_selection=False, travel=0):
        self.travel = travel
        self.waiting_for_database = False
        self.refresh.stop()
        self.cancel()
        if self.offset == 0 and self.anchor != date.today():
            self.anchor = date.today()
            quiet = False
        if not quiet:
            if not self.reduced and self.content.isVisible():
                self.period_change.hold()
            self.transition.finish()
            self.history = None
            if not keep_selection or (
                self.picked and self.picked.key.startswith("zen-site:")
            ):
                self.picked = None
            self.content.hide()
            self.notice.setText("Reading activity…")
            self.notice.show()
            self.scroll.verticalScrollBar().setValue(0)
        self.lenses.setText(self.lens + "  ⌄")
        self.adapt()
        first, last = period(self.lens, self.offset, self.anchor)
        self.reader = QProcess(self)
        self.reader.finished.connect(lambda code, status: self.receive(code, quiet))
        self.reader.errorOccurred.connect(
            lambda _: self.fail("Couldn’t run the Nagori reporting command.")
        )
        timeout = QTimer(self.reader)
        timeout.setSingleShot(True)
        timeout.timeout.connect(
            lambda: self.fail("Reading activity timed out. Press F5 to retry.")
        )
        timeout.start(30000)
        self.reader.start(
            str(self.args.backend),
            self.flow_args(first, last),
        )

    def fail(self, message):
        self.cancel()
        self.period_change.finish()
        self.notice.setText(message)
        self.notice.show()

    def receive(self, code, quiet):
        if code:
            errors = bytes(self.reader.readAllStandardError())
            if b"Overlapping foreground" in errors:
                self.fail(
                    "This period contains conflicting focus records. Choose another date."
                )
            elif not self.args.database.exists():
                self.fail(
                    "No activity database yet.\n\n"
                    "Run ./install.sh from the release folder to set up recording in Hyprland.\n"
                    "Already installed? Check systemctl --user status nagorid.service.\n\n"
                    "Nagori will refresh when your history appears."
                )
                self.waiting_for_database = True
                self.refresh.start(5000)
            else:
                self.fail(
                    "Couldn’t read activity. Check the configuration and database, then press F5."
                )
            return
        try:
            data = History(
                json.loads(bytes(self.reader.readAllStandardOutput())), self.lens
            )
        except (ValueError, KeyError, TypeError, IndexError):
            self.fail(
                "The report format is incompatible. Rebuild Nagori and try again."
            )
            return
        self.cancel()
        self.history = data
        self.period_change.fade(300, self.travel)
        self.notice.setVisible(not data.total)
        self.content.setVisible(bool(data.total))
        if not data.total:
            self.picked = None
            if self.offset == 0 and data.tracker == "reporting":
                self.notice.setText(
                    "Recording has started. Your first visit will appear here shortly."
                )
            elif self.offset == 0 and data.tracker in (
                "never-seen",
                "stale",
                "stopped",
                "disconnected",
            ):
                self.notice.setText(
                    "Waiting for activity from Hyprland.\nCheck systemctl --user status nagorid.service or press F5 to refresh."
                )
            else:
                self.notice.setText(
                    "No recorded focus" if data.observed else "No tracking coverage"
                )
            self.refresh.start(10000 if self.offset == 0 else 60000)
            return
        if self.picked:
            self.picked = next((a for a in data.apps if a.key == self.picked.key), None)
        self.draw(reset=not quiet)
        self.refresh.start(60000)

    def pick(self, key):
        if not self.history:
            return
        if key == -1:
            self.app_menu()
            return
        app = self.history.by_id.get(key)
        if self.picked is None and app is None:
            return
        if not self.reduced:
            self.period_change.finish()
            self.transition.capture()
        self.picked = app if app != self.picked else None
        self.draw(reset=False, animate=not self.reduced)
        if not self.reduced:
            self.transition.fade(180)

    def draw(self, reset=True, animate=False):
        h = self.history
        if not h or not h.total:
            return
        h.recolor(self.picked)
        self.graph.display(h, self.picked, reset)
        self.scope.setAccessibleName("Choose application")
        self.times.replay = self.view == "Replay"
        self.times.bloom = self.view == "Bloom"
        self.times.display(h, self.picked, animate or (reset and not self.reduced))
        if self.times.replay:
            self.replay_hints()
            self.player.tell_time()
            self.describe(None)
            return
        self.total.set_value(
            duration(self.picked.seconds if self.picked else h.total), animate
        )
        if self.view == "Mosaic":
            self.hint.setText(
                "Apps & sites" if h.zen_sites == "split" else "Applications"
            )
            value = f"{len(h.apps):,}"
        elif self.view == "Night Sky":
            self.hint.setText("Visits" if h.visits else "Stars")
            value = f"{len(self.graph.events):,}"
        elif self.view == "Bloom":
            self.graph.motion(self.reduced)
            self.graph.tell_time()
            self.bloom_hints()
            self.describe(None)
            return
        elif self.view == "Rhythm":
            self.hint.setText("Peak focus")
            value = duration(max(self.picked.amounts if self.picked else h.totals))
        else:
            self.hint.setText("Switches out" if self.picked else "Direct switches")
            count = sum(
                n
                for (a, b), n in h.switches.items()
                if not self.picked or a == self.picked.index
            )
            value = f"{count:,}"
        self.count.set_value(value, animate)
        self.coverage.setText(
            f"{duration(h.observed)} observed    ·    {duration(h.missing)} untracked    ·    {duration(h.audio)} with background audio"
        )
        self.graph.motion(self.reduced)
        self.describe(None)

    def bloom_hints(self):
        self.coverage.setText(
            "Drag the timeline   ·   P   Play / pause   ·   ←  →   Step"
            if not self.reduced
            else "Drag the timeline   ·   ←  →   Step"
        )

    def replay_hints(self):
        self.coverage.setText(
            "←  →   Skip     ·     P   Step     ·     R   Random"
            if self.reduced
            else "←  →   Skip     ·     P   Play / pause     ·     R   Random"
        )

    def caption_text(self, text):
        self.caption.setToolTip(text)
        self.caption.set_value(
            self.caption.fontMetrics().elidedText(
                text,
                Qt.TextElideMode.ElideMiddle,
                max(90, self.width() - self.body.contentsMargins().left() * 2 - 12),
            ),
            not self.reduced
            and self.times.cursor is None
            and not (self.view == "Bloom" and self.graph.playing)
            and not (self.times.replay and self.player.hover == "Groove")
            and self.content.isVisible(),
        )

    def describe(self, key):
        h = self.history
        if not h or not h.total:
            return
        name = self.picked.name if self.picked else "Focused time"
        title = (
            self.scope.fontMetrics().elidedText(
                name, Qt.TextElideMode.ElideRight, max(94, self.scope.width() - 25)
            )
            if self.picked
            else name
        )
        self.scope.setText(title.replace("&", "&&") + "  ⌄")
        self.scope.setToolTip(
            (
                self.picked.name + " · " + open_label(self.picked.opened) + " · "
                if self.picked
                else ""
            )
            + "Choose an application (Ctrl+K)"
        )
        current = self.graph.by_id.get(key) if key is not None else self.picked
        self.times.highlight(key if not self.picked else None, not self.reduced)
        if self.view in ("Rhythm", "Night Sky"):
            self.times.cursor = (
                self.graph.bin - h.low
                if self.graph.bin is not None and h.low <= self.graph.bin < h.high
                else None
            )
            self.times.update()
        if self.view != "Connections":
            self.caption_text(self.graph.description(current))
            return
        if self.picked and current and current != self.picked:
            left = self.picked.index
            right = current.index
            out = self.graph.routes.get((left, right), 0)
            back = self.graph.routes.get((right, left), 0)
            self.caption_text(
                f"{self.picked.name}   → {out}    ← {back}   {current.name}"
            )
            return
        if current and current.index == -1:
            self.caption_text("Choose an app to see its connections")
            return
        choices = [
            (n, a, b)
            for (a, b), n in h.switches.items()
            if current is None or a == current.index
        ]
        if choices:
            n, a, b = max(choices)
            prefix = "Most frequent   " if self.width() >= 600 else ""
            text = f"{prefix}{h.by_id[a].name}  →  {h.by_id[b].name}    ×{n}"
        else:
            text = (
                "No direct switches"
                if not current
                else f"{current.name}  ·  No switches out"
            )
        self.caption_text(text)

    def inspect(self, index):
        if not self.history:
            return
        if self.view == "Night Sky":
            self.graph.inspect(index)
        elif self.view == "Rhythm":
            self.graph.bin = index if index >= 0 else None
            self.graph.update()
        if index < 0:
            self.describe(None)
            return
        message = self.times.readout(index)
        self.caption_text(self.history.tick(index, True) + "   ·   " + message)

    def closeEvent(self, event):
        self.cancel()
        self.finish_motion()
        self.refresh.stop()
        self.color_timer.stop()
        super().closeEvent(event)


def arguments():
    home = Path.home()
    parser = argparse.ArgumentParser(prog="nagori", description=__doc__)
    parser.add_argument(
        "--backend",
        type=Path,
        default=Path(__file__).resolve().parents[1] / "target/debug/nagori",
    )
    parser.add_argument(
        "--database",
        type=Path,
        default=Path(os.getenv("XDG_DATA_HOME") or home / ".local/share")
        / "nagori/nagori.db",
    )
    parser.add_argument(
        "--config",
        type=Path,
        default=Path(os.getenv("XDG_CONFIG_HOME") or home / ".config")
        / "nagori/config.toml",
    )
    parser.add_argument("--period", type=str.title, choices=PERIODS, default="Day")
    parser.add_argument(
        "--view",
        type=lambda name: {
            "trends": "Replay",
            "sundial": "Night Sky",
            "nightsky": "Night Sky",
            "night-sky": "Night Sky",
            "balance": "Bloom",
            "filmstrip": "Bloom",
        }.get(name.lower(), name.title()),
        choices=VIEWS,
        default="Replay",
    )
    parser.add_argument(
        "--date", type=date.fromisoformat, help="Open a particular local day"
    )
    parser.add_argument(
        "--builtin-colors",
        action="store_true",
        help="Start with Nagori’s original palette",
    )
    parser.add_argument(
        "--zen-sites",
        action="store_true",
        help="Show confirmed Zen website domains separately",
    )
    parser.add_argument("--reduce-motion", action="store_true")
    args = parser.parse_args()
    if args.date and (args.date > date.today() or args.period != "Day"):
        parser.error("--date requires a day on or before today in the Day view")
    return args


if __name__ == "__main__":
    args = arguments()
    app = QApplication(sys.argv[:1])
    app.setStyle("Fusion")
    app.setApplicationName("Nagori")
    app.setDesktopFileName("io.github.ThisIsRinesi.Nagori")
    app.setFont(font(14))
    window = Window(args)
    window.show()
    sys.exit(app.exec())
