"""Nagori desktop viewer for local app activity."""

import argparse
from datetime import date, datetime, timedelta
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
    QBoxLayout,
    QVBoxLayout,
    QScrollArea,
    QSizePolicy,
    QLayout,
    QMenu,
    QToolTip,
    QStackedWidget,
    QButtonGroup,
)

from preferences import MOSAIC_STYLES, Preferences
from settings_panel import SettingsPanel
from reports import Days
from postcard import ExportDialog
from calendar_view import Month, DateButton
from history import (
    AppColors,
    History,
    PERIODS,
    period,
    date_label,
    duration,
    open_label,
)
from connections import Connections
from timeline import Times
from shelf import Shelf, compact_label
from theme import ink, font, detect, DEFAULT
from views import Mosaic, Rhythm
from sky import NightSky
from bloom import Bloom
from motion import Changeover, Metric, Selector, Tab, Caption
from replay import Replay
from memories import Memories

VIEWS = {
    "Connections": Connections,
    "Mosaic": Mosaic,
    "Rhythm": Rhythm,
    "Night Sky": NightSky,
    "Bloom": Bloom,
    "Replay": Replay,
}

TABS = (*VIEWS, "Memories")
PLAYBACK = ("Replay", "Bloom", "Night Sky")


def stylesheet():
    return Template("""
QWidget#window, QScrollArea, QWidget#page, QWidget#stage {background:$base; border:0;}
QLabel {background:transparent; color:$text;}
QLabel[muted="true"] {color:$muted;}
QPushButton#date {padding:4px 0;color:$text;}
QPushButton#date:hover {color:$accent;}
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
        elif name in ("Mosaic", "Tiles"):
            for rect in ((3, 4, 9, 16), (15, 4, 6, 6), (15, 13, 6, 7)):
                p.drawRoundedRect(QRectF(*rect), 1, 1)
        elif name == "Stained Glass":
            p.drawRoundedRect(QRectF(3, 3, 18, 18), 2, 2)
            p.drawLine(16, 3, 8, 21)
            p.drawLine(3, 8, 11, 14)
            p.drawLine(13, 10, 21, 14)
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
        elif name == "Memories":
            for start in (5, 12, 19):
                path = QPainterPath(QPointF(start - 3, 12))
                path.quadTo(start, 2, start + 3, 12)
                path.quadTo(start, 22, start - 3, 12)
                p.drawPath(path)
        elif name == "Timeline":
            p.drawEllipse(QPointF(12, 12), 9, 9)
            p.drawLine(12, 6, 12, 12)
            p.drawLine(12, 12, 16, 14)
        elif name == "Save a keepsake":
            p.drawLine(12, 3, 12, 15)
            p.drawLine(7, 10, 12, 15)
            p.drawLine(17, 10, 12, 15)
            p.drawLine(4, 15, 4, 20)
            p.drawLine(4, 20, 20, 20)
            p.drawLine(20, 20, 20, 15)
        elif name == "Settings":
            for y, x in ((6, 9), (12, 16), (18, 7)):
                p.drawLine(QPointF(3, y), QPointF(x - 2, y))
                p.drawEllipse(QPointF(x, y), 2, 2)
                p.drawLine(QPointF(x + 2, y), QPointF(21, y))
        else:
            x = 9 if name == "Previous" else 15
            for y in (6, 18):
                p.drawLine(QPointF(x, 12), QPointF(24 - x, y))
    p.end()
    icon = QIcon(pix)
    if name in TABS or name in MOSAIC_STYLES:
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
        self.preferences = getattr(args, "preferences", None)
        saved = self.preferences.read() if self.preferences else {}
        self.save_failed = False
        self.smooth_switches = saved.get("smooth_switches", False)
        self.group_zen = getattr(args, "no_zen_sites", False)
        self.zen_sites = not self.group_zen and (
            args.zen_sites or saved.get("zen_sites", False)
        )
        self.presentation_locked = getattr(args, "presentation", False)
        self.presentation = self.presentation_locked
        self.restore_sites = self.zen_sites
        self.aliases = {}
        if self.presentation:
            self.zen_sites = False
        self.follow_colors = not (
            args.builtin_colors or saved.get("builtin_colors", False)
        )
        self.motion_choice = saved.get("reduce_motion", False)
        self.system_reduced = False
        self.days = Days(self)
        self.colors = AppColors()
        self.moment = None
        self.return_range = None
        self.memory_return = None
        self.memory_position = (0, None)
        self.source_at = None
        self.before_album = None
        ink.apply(detect() if self.follow_colors else DEFAULT)
        self.color_timer = QTimer(self)
        self.color_timer.setInterval(5000)
        self.color_timer.timeout.connect(self.check_palette)
        if self.follow_colors:
            self.color_timer.start()
        self.start_period = saved.get("start_period", "Day")
        self.lens = args.period or ("Day" if args.date else self.start_period)
        self.anchor = date.today()
        self.offset = (args.date - self.anchor).days if args.date else 0
        self.reader = self.history = self.picked = None
        self.reduced = args.reduce_motion or self.motion_choice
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
        self.date_text = DateButton()
        self.month = Month(self)
        self.date_text.clicked.connect(self.browse_dates)
        self.date_text.travel.connect(self.move_period)
        self.lenses = action("Day  ⌄", self.period_menu)
        self.lenses.setFont(font(14, 600))
        self.options = action("Settings", self.menu, True)
        self.options.setToolTip("Settings    Ctrl+,")
        identity = row()
        identity.addWidget(self.mark)
        identity.addWidget(self.brand)
        identity.addStretch()
        self.header.addLayout(identity, 1)
        self.header.addWidget(self.prev)
        self.header.addWidget(self.date_text)
        self.header.addWidget(self.next)
        tools = row()
        tools.addStretch()
        tools.addWidget(self.lenses)
        self.timeline_button = action("Timeline", self.toggle_timeline, True)
        self.timeline_button.setCheckable(True)
        tools.addWidget(self.timeline_button)
        self.export = action("Save a keepsake", self.export_keepsake, True)
        self.export.setToolTip("Save a keepsake    Ctrl+E")
        tools.addWidget(self.export)
        tools.addWidget(self.options)
        self.header.addLayout(tools, 1)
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
        self.album = Memories()
        self.album.hide()
        self.album.replay.connect(self.open_memory)
        self.body.addWidget(self.album, 1)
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
        self.mosaic_selector = Selector()
        self.mosaic_selector.setObjectName("views")
        self.mosaic_selector.setAccessibleName("Mosaic layout")
        styles = row()
        styles.setContentsMargins(3, 3, 3, 3)
        styles.setSpacing(2)
        self.mosaic_selector.setLayout(styles)
        self.mosaic_buttons = {}
        self.mosaic_style = saved.get("mosaic_style", "Tiles")
        for name in MOSAIC_STYLES:
            tab = Tab(name, self.mosaic_selector)
            tab.setIcon(symbol(name))
            tab.setIconSize(QSize(16, 16))
            tab.setFont(font(13, 600))
            tab.setToolTip(name)
            tab.setCheckable(True)
            tab.setAutoExclusive(True)
            tab.setChecked(name == self.mosaic_style)
            tab.clicked.connect(lambda checked=False, key=name: self.choose_mosaic_style(key))
            self.mosaic_buttons[name] = tab
            styles.addWidget(tab)
        self.mosaic_selector.select(self.mosaic_buttons[self.mosaic_style], False)
        stats.addWidget(self.mosaic_selector, 0, Qt.AlignmentFlag.AlignCenter)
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
        self.selector = Selector(navigation=True)
        self.selector.setObjectName("views")
        controls = row()
        self.selector.setLayout(controls)
        controls.setContentsMargins(4, 4, 4, 4)
        controls.setSpacing(2)
        self.buttons = QButtonGroup(self)
        self.charts = QStackedWidget()
        self.start_view = saved.get("start_view", "")
        self.view = args.view or self.start_view or saved.get("view", "Replay")
        if self.view == "Memories":
            self.lens = "Day"
        for i, name in enumerate(TABS):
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
        self.create_charts()
        self.transition = Changeover(self.stage)
        self.period_change = Changeover(self.scroll.viewport())
        stage.addWidget(self.charts, 1)
        root.insertWidget(1, self.selector, 0, Qt.AlignmentFlag.AlignHCenter)
        body.addWidget(self.stage, 1)
        body.addSpacing(5)
        self.context = row()
        body.addLayout(self.context)
        self.caption = Caption()
        self.caption.setSizePolicy(
            QSizePolicy.Policy.Ignored, QSizePolicy.Policy.Preferred
        )
        self.context.addWidget(self.caption, 1)
        self.coverage = label("", 12, ink.muted)
        self.coverage.setTextFormat(Qt.TextFormat.RichText)
        self.context.addWidget(self.coverage)
        body.addWidget(self.times)
        self.shelf = Shelf(self)
        self.body.addWidget(self.shelf)
        self.shelf.hide()
        self.popup = QMenu(self)
        self.popup.setStyleSheet("QMenu {menu-scrollable:1;}")
        self.waiting_for_database = False
        self.retry_delay = 0
        self.refresh = QTimer(self)
        self.refresh.setInterval(60000)
        self.refresh.timeout.connect(self.refresh_current)
        self.shortcuts = []
        for key, fn in [
            ("F5", self.reload),
            ("Ctrl+Shift+P", self.toggle_presentation),
            ("Ctrl+G", self.browse_dates),
            ("Ctrl+E", self.export_keepsake),
            ("Alt+Up", self.back),
            ("Z", lambda: self.toggle_zen(not self.zen_sites)),
            ("Left", lambda: self.step(-1)),
            ("P", self.toggle_playback),
            ("T", self.timeline_button.click),
            (
                "R",
                lambda: (
                    self.album.surprise()
                    if self.view == "Memories"
                    else self.playback(self.player.surprise)
                ),
            ),
            ("M", lambda: self.choose_view("Memories")),
            ("Right", lambda: self.step(1)),
            ("Esc", lambda: self.pick(None)),
            ("Alt+Left", lambda: self.move_period(-1)),
            ("Alt+Right", lambda: self.move_period(1)),
            ("Ctrl+K", self.app_menu),
            *[
                (str(i), lambda v=name: self.choose_view(v))
                for i, name in enumerate(TABS, 1)
            ],
            ("Space", lambda: self.change_motion(not self.reduced)),
        ]:
            shortcut = QShortcut(QKeySequence(key), self, activated=fn)
            if key == "Ctrl+Shift+P":
                shortcut.setAutoRepeat(False)
            self.shortcuts.append(shortcut)
        for key in ("Return", "Enter"):
            self.shortcuts.append(
                QShortcut(
                    QKeySequence(key), self.album, activated=self.album.play_current
                )
            )
        self.panel = SettingsPanel(self, TABS)
        self.settings_key = QShortcut(QKeySequence("Ctrl+,"), self, activated=self.menu)
        hints = QApplication.styleHints()
        access = hints.accessibility() if hasattr(hints, "accessibility") else None
        if hasattr(access, "motionPreference"):
            access.motionPreferenceChanged.connect(self.system_motion)
            self.system_motion(access.motionPreference())
        self.selector.motion(self.reduced)
        self.mosaic_selector.motion(self.reduced)
        self.graph.motion(self.reduced)
        self.load()

    def create_charts(self):
        for name in VIEWS:
            chart = VIEWS[name]()
            chart.pick.connect(self.pick)
            chart.preview.connect(self.describe)
            self.charts.addWidget(chart)
        self.charts.setCurrentIndex(
            list(VIEWS).index(self.view if self.view in VIEWS else "Replay")
        )
        self.selector.select(self.buttons.checkedButton(), False)
        self.times = Times()
        self.player = self.charts.widget(list(VIEWS).index("Replay"))
        self.mosaic = self.charts.widget(TABS.index("Mosaic"))
        self.mosaic.set_style(self.mosaic_style)
        for name in PLAYBACK:
            self.charts.widget(TABS.index(name)).playhead.connect(self.follow_playback)
        self.times.seek.connect(self.seek)
        self.times.inspect.connect(self.inspect)
        self.times.drill.connect(self.open_day)

    def follow_playback(self, position):
        if self.sender() == self.graph:
            self.times.follow(position, self.graph.active_tint)

    def discard_reports(self):
        # A chart may retain a previous report in its playback queue, motion
        # frames or cached artwork, even when another chart is on screen.
        self.finish_motion()
        self.content.hide()
        self.album.hide()
        self.album.clear()
        self.shelf.clear()
        self.history = self.picked = self.moment = None
        self.colors = AppColors()
        self.popup.hide()
        self.popup.clear()
        QToolTip.hideText()
        self.scope.setText("All applications  ⌄")
        self.scope.setToolTip("")
        self.caption.clear()
        self.caption.old = ""
        self.caption.setToolTip("")
        while self.charts.count():
            chart = self.charts.widget(0)
            self.charts.removeWidget(chart)
            chart.deleteLater()
        old = self.times
        self.create_charts()
        self.content.layout().replaceWidget(old, self.times)
        old.hide()
        old.deleteLater()
        self.graph.motion(self.reduced)

    @property
    def graph(self):
        return self.charts.currentWidget()

    def seek(self, position):
        if self.history and self.history.total:
            self.graph.seek(position)

    def step(self, delta):
        if self.view == "Memories":
            self.album.step(delta)
            return
        if self.view in PLAYBACK and self.history and self.history.total:
            self.graph.change(delta)

    def toggle_playback(self):
        if self.view in PLAYBACK and self.history and self.history.total:
            self.graph.toggle()

    def playback(self, action):
        if self.view == "Replay" and self.history and self.history.total:
            action()

    def remember(self, key, value):
        if self.preferences:
            self.save_failed = not self.preferences.save(key, value)

    def choose_mosaic_style(self, name):
        if name == self.mosaic_style or name not in MOSAIC_STYLES:
            return
        self.transition.finish()
        self.mosaic_style = name
        button = self.mosaic_buttons[name]
        button.setChecked(True)
        self.mosaic_selector.select(button, not self.reduced)
        self.mosaic.set_style(name)
        self.shelf.refresh()
        self.remember("mosaic_style", name)

    def remember_moment(self):
        if self.history and self.history.total and self.view in PLAYBACK:
            mark = self.times.head
            if (
                self.view == "Bloom"
                and self.graph.seek_mark is None
                and not self.graph.unfolding
                and self.graph.shown == len(self.graph.events)
            ):
                return
            if (
                self.view == "Replay"
                and self.graph.playing
                and not self.graph.index
                and self.graph.elapsed < 0.12
            ):
                self.moment = None
            elif mark is not None and (mark > 0 or not self.graph.playing):
                self.moment = (mark, self.graph.playing)

    def resume_moment(self):
        if not self.moment or not self.history or not self.history.total:
            return
        mark, playing = self.moment
        if self.view == "Replay":
            self.player.playing = playing and not self.reduced
            self.player.seek(mark)
            self.player.blend = 1
            self.player.sync_clock()
        elif self.view in ("Bloom", "Night Sky"):
            self.graph.resume(mark, playing)
        else:
            self.times.head = mark

    def open_memory(self, day, at):
        self.memory_return = (self.lens, self.offset, self.anchor, self.album.position())
        self.source_at = at
        self.view = "Replay"
        self.charts.setCurrentIndex(TABS.index("Replay"))
        self.graph.motion(self.reduced)
        self.player.playing = not self.reduced
        self.activate_tab("Replay")
        self.go_day(day)

    def activate_tab(self, name):
        button = self.buttons.button(TABS.index(name))
        button.setChecked(True)
        self.selector.select(button, not self.reduced)

    def choose_view(self, name):
        if name == self.view:
            return
        self.remember("view", name)
        if name == "Memories" or self.view == "Memories":
            self.activate_tab(name)
            self.source_at = None
            if name == "Memories":
                self.memory_position = (0, None)
                if self.memory_return:
                    self.lens, self.offset, self.anchor, self.memory_position = (
                        self.memory_return
                    )
                    self.memory_return = None
                else:
                    self.before_album = (self.lens, self.offset, self.anchor)
                    self.offset *= PERIODS[self.lens]
                    self.lens = "Day"
            else:
                self.charts.setCurrentIndex(TABS.index(name))
                self.graph.motion(self.reduced)
                if self.before_album:
                    self.lens, self.offset, self.anchor = self.before_album
                    self.before_album = None
            self.view = name
            self.load()
            return
        self.remember_moment()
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
        self.resume_moment()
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
        self.system_reduced = pref == Qt.MotionPreference.ReducedMotion
        self.apply_motion()

    def change_motion(self, checked):
        self.motion_choice = checked
        self.remember("reduce_motion", checked)
        self.apply_motion()

    def apply_motion(self):
        self.reduced = (
            self.args.reduce_motion or self.motion_choice or self.system_reduced
        )
        self.selector.motion(self.reduced)
        self.mosaic_selector.motion(self.reduced)
        self.graph.motion(self.reduced)
        self.album.motion(self.reduced)
        if self.panel.isVisible():
            self.panel.sync()
        if self.view == "Replay" and self.history and self.history.total:
            self.replay_hints()
        if self.view in ("Bloom", "Night Sky") and self.history and self.history.total:
            self.describe(self.graph.hover)
            self.timeline_hints()
        if self.reduced:
            self.month.grid.reveal.stop()
            self.month.grid.update()
            self.finish_motion()

    def finish_motion(self):
        self.transition.finish()
        self.period_change.finish()
        self.mosaic.changeover.finish()
        self.mosaic_selector.select(self.mosaic_buttons[self.mosaic_style], False)
        self.selector.select(self.buttons.checkedButton(), False)
        self.times.settle()
        self.shelf.settle()
        self.caption.settle()
        for metric in (self.total, self.count):
            metric.roll.stop()
            metric.update()

    def toggle_colors(self, enabled):
        self.remember("builtin_colors", not enabled)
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
        for b in (self.prev, self.next, self.options, self.timeline_button, self.export, *self.buttons.buttons(), *self.mosaic_buttons.values()):
            b.setIcon(symbol(b.accessibleName()))
        self.panel.restyle()
        if self.album.stories:
            self.album.present()
        self.draw(reset=False)
        self.update()

    def show_menu(self, widget):
        self.popup.popup(widget.mapToGlobal(widget.rect().bottomLeft()))

    def toggle_presentation(self):
        if self.presentation_locked or self.panel.isVisible():
            return
        self.presentation = not self.presentation
        if self.presentation:
            self.restore_sites = self.zen_sites
            self.zen_sites = False
        else:
            self.zen_sites = self.restore_sites
        self.aliases.clear()
        self.visibility_changed()

    def mask_report(self, report):
        # Keep labels stable between views without keeping a list of names.
        def alias(label):
            number = self.aliases.setdefault(hash(label), len(self.aliases) + 1)
            return f"App {number:02}"

        for app in report.get("apps", []):
            app["label"] = alias(app["label"])
            app["key"] = f"presentation:{hash(app['key'])}"
        for story in report.get("stories", []):
            story["names"] = [alias(name) for name in story["names"]]
            story["presentation"] = True

    def toggle_smoothing(self, enabled):
        if enabled == self.smooth_switches:
            return
        self.remember("smooth_switches", enabled)
        self.smooth_switches = enabled
        self.visibility_changed()

    def toggle_zen(self, enabled):
        if self.presentation or self.group_zen or enabled == self.zen_sites:
            return
        self.remember("zen_sites", enabled)
        self.month.hide()
        self.days.clear()
        if enabled:
            self.colors = AppColors()
        else:
            self.discard_reports()
        self.memory_return = None
        self.memory_position = (0, None)
        self.source_at = None
        self.zen_sites = enabled
        self.load(keep_selection=True)

    def menu(self):
        if not self.presentation:
            self.panel.show_panel()

    def focusNextPrevChild(self, next):
        if hasattr(self, "panel") and self.panel.isVisible():
            start = self.focusWidget() or self
            target = start
            while True:
                target = (
                    target.nextInFocusChain() if next else target.previousInFocusChain()
                )
                if target == start:
                    return True
                if (
                    self.panel.isAncestorOf(target)
                    and target.isVisible()
                    and target.isEnabled()
                    and target.focusPolicy() & Qt.FocusPolicy.TabFocus
                ):
                    target.setFocus(
                        Qt.FocusReason.TabFocusReason
                        if next
                        else Qt.FocusReason.BacktabFocusReason
                    )
                    return True
        return super().focusNextPrevChild(next)

    def visibility_changed(self):
        self.days.clear()
        self.month.hide()
        self.memory_return = None
        self.memory_position = (0, None)
        self.source_at = None
        self.discard_reports()
        self.load()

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
            a.setToolTip(app.domain or open_label(app.opened))
        self.popup.setToolTipsVisible(True)
        self.show_menu(self.scope if self.scope.isVisible() else self.selector)

    def resizeEvent(self, event):
        self.panel.setGeometry(self.rect())
        self.finish_motion()
        self.adapt()
        super().resizeEvent(event)

    def toggle_timeline(self):
        if self.presentation or self.view == "Memories":
            return
        if not self.reduced and self.content.isVisible():
            self.period_change.capture()
        if self.times.inspected is not None:
            self.times.cursor = self.times.inspected = None
            self.inspect(-1)
        self.update_footer()
        self.period_change.fade(210)

    def export_keepsake(self):
        if self.export.isEnabled() and not self.presentation and not self.panel.isVisible():
            ExportDialog(self).open()

    def update_footer(self):
        ready = self.album.stories if self.view == "Memories" else self.history and self.history.total
        self.export.setVisible(not self.presentation)
        self.export.setEnabled(bool(ready) and not self.presentation)
        available = self.view != "Memories" and not self.presentation
        self.timeline_button.setVisible(available)
        self.timeline_button.setEnabled(available and bool(self.history and self.history.total))
        expanded = self.timeline_button.isChecked() or self.presentation
        self.timeline_button.setToolTip("Show shelf    T" if expanded else "Show timeline    T")
        for widget in (self.caption, self.coverage, self.times):
            widget.setVisible(expanded)
        shelf = available and self.history is not None and (not expanded or not self.history.total)
        if shelf and self.shelf.isHidden():
            self.shelf.show()
            self.shelf.refresh()
        elif not shelf:
            self.shelf.hide()

    def adapt_height(self):
        width = self.width() - 2 * self.body.contentsMargins().left()
        replay = self.view == "Replay"
        immersive = replay or self.view == "Bloom"
        self.mosaic_selector.setVisible(self.view == "Mosaic")
        for name, button in self.mosaic_buttons.items():
            button.setText(name if width >= 540 else "")
        for widget in (self.scope, self.total, self.hint, self.count):
            widget.setVisible(not immersive)
        if replay:
            minimum = 366 if width < 660 else 290
        else:
            minimum = 294 if width < 635 else 310
        self.charts.setMinimumHeight(minimum)

    def adapt(self):
        w, h = self.width(), self.height()
        pad = max(10, min(42, w // 27)) + max(0, (w - 1380) // 2)
        short = h < 550
        self.header.setContentsMargins(pad, 5 if short else 12, pad, 3 if short else 7)
        self.brand.setVisible(w >= 640)
        self.mark.setVisible(w >= 405)
        self.body.setContentsMargins(pad, 5 if short or w < 475 else 12, pad, 9)
        self.adapt_height()
        self.lenses.setVisible(self.view != "Memories")
        for i, name in enumerate(TABS):
            button = self.buttons.button(i)
            button.setText(name if w >= 810 else "")
            button.setIconSize(QSize(18, 18) if w >= 375 else QSize(16, 16))
        self.selector.layout().setSpacing(8 if w >= 920 else 3 if w >= 375 else 0)
        compact = w - 2 * pad < 806
        self.context.setDirection(
            QBoxLayout.Direction.TopToBottom if compact else QBoxLayout.Direction.LeftToRight
        )
        self.context.setSpacing(0 if compact else 22)
        self.coverage.setWordWrap(compact)
        align = Qt.AlignmentFlag
        self.caption.setAlignment(align.AlignCenter if compact else align.AlignLeft | align.AlignVCenter)
        self.coverage.setAlignment(align.AlignCenter if compact else align.AlignRight | align.AlignVCenter)
        self.times.setFixedHeight(54 if short or w < 475 else 64)
        self.shelf.setFixedHeight(84 if w < 475 else 68 if short else 98)
        self.update_footer()
        self.caption.setFixedHeight(23 if compact else 32)
        date_size = 14 if w < 490 else 17 if w < 740 else 20
        self.date_text.setFont(font(date_size, 550, "Noto Serif"))
        self.date_text.setFixedWidth(
            min(
                298 if w >= 740 else 200,
                max(
                    36,
                    w
                    - 2 * pad
                    - 90
                    - (34 if not self.timeline_button.isHidden() else 0)
                    - (0 if self.presentation else 34)
                    - (0 if self.lenses.isHidden() else self.lenses.sizeHint().width())
                    - (26 if w < 405 else 66),
                ),
            )
        )
        self.total.setFont(font(min(32, max(22, w // 25), 26 if short else 32), 600))
        self.count.setFont(self.total.font())
        self.caption.setFont(font(12 if w < 520 else 14, 500))
        self.coverage.setFont(font(11 if compact else 12))
        self.update_date()
        if self.history and self.graph is self.charts.widget(
            list(VIEWS).index(self.view)
        ):
            self.describe(None)

    def update_date(self):
        start, end = period(self.lens, self.offset, self.anchor)
        self.options.setVisible(not self.presentation)
        self.date_text.setAccessibleName("Presenting" if self.presentation else "Browse dates")
        self.next.setEnabled(self.offset < 0)
        self.prev.setEnabled((start - date.min).days >= PERIODS[self.lens])
        if self.presentation:
            self.date_text.setText("Presenting")
            self.date_text.setToolTip(
                "Presentation mode for this session" if self.presentation_locked
                else "End presentation with Ctrl+Shift+P"
            )
            return
        text = date_label(start, end)
        if start == end and self.width() >= 740 and self.view != "Memories":
            full = end.strftime("%A, %B %-d, %Y")
            if self.date_text.fontMetrics().horizontalAdvance(full) <= self.date_text.width():
                text = full
        self.date_text.setToolTip(
            text + "   ·   Click for calendar or drag to travel   ·   Ctrl+G"
        )
        if self.width() < 540:
            text = compact_label(start, end, self.width() < 370)
        if self.view == "Memories":
            if self.date_text.fontMetrics().horizontalAdvance("Through " + text) <= self.date_text.width():
                text = "Through " + text
            self.date_text.setToolTip(
                "Memories from the year ending "
                + date_label(end, end)
                + "   ·   Click to change"
            )
        self.date_text.setText(
            self.date_text.fontMetrics().elidedText(
                text, Qt.TextElideMode.ElideMiddle, self.date_text.width()
            )
        )

    def browse_dates(self):
        if self.presentation:
            return
        self.month.open_at(period(self.lens, self.offset, self.anchor)[1])

    def reload(self):
        if self.view == "Memories" and self.album.stories:
            self.memory_position = self.album.position()
        self.days.clear()
        self.load()

    def back(self):
        if self.memory_return:
            self.choose_view("Memories")
        elif self.return_range and self.view != "Memories":
            self.lens, self.offset, self.anchor = self.return_range
            self.return_range = None
            self.load(travel=-1)

    def go_day(self, day):
        if self.view == "Memories":
            self.before_album = None
            self.memory_position = (0, None)
        if self.lens != "Day":
            self.return_range = (self.lens, self.offset, self.anchor)
        previous = period(self.lens, self.offset, self.anchor)[1]
        self.lens = "Day"
        self.anchor = date.today()
        self.offset = (day - self.anchor).days
        self.load(travel=1 if day > previous else -1)

    def choose(self, name):
        self.before_album = None
        self.memory_return = None
        self.memory_position = (0, None)
        self.source_at = None
        self.anchor = date.today()
        self.return_range = None
        self.lens, self.offset = name, 0
        self.load()

    def move_period(self, delta):
        limit = (self.anchor.toordinal() // PERIODS[self.lens]) - 1
        dest = max(-limit, min(0, self.offset + delta))
        if dest != self.offset:
            self.before_album = None
            self.memory_position = (0, None)
            self.source_at = None
            direction = 1 if dest > self.offset else -1
            self.offset = dest
            if not self.offset:
                self.anchor = date.today()
            self.load(travel=direction)

    def open_day(self, index):
        if self.history and self.lens != "Day":
            self.go_day(
                datetime.fromtimestamp(self.history.bins[index]["start"]).date()
            )

    def report_options(self):
        flags = []
        if self.zen_sites:
            flags.append("--zen-sites")
        if self.smooth_switches:
            flags.append("--smooth-switches")
        return flags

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
            *self.report_options(),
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
            and (self.retry_delay or self.history or self.view == "Memories")
            and not self.reader
            and not self.panel.isVisible()
            and not self.popup.isVisible()
            and not self.month.isVisible()
            and (
                self.view == "Memories"
                or (
                    getattr(self.graph, "drag", None) is None
                    and (self.retry_delay or self.graph.hover is None or self.anchor != date.today())
                )
            )
        ):
            self.load(quiet=True)

    def load(self, quiet=False, *, keep_selection=False, travel=0):
        if not quiet:
            self.retry_delay = 0
        self.travel = travel
        self.days.cancel()
        self.waiting_for_database = False
        self.refresh.stop()
        self.cancel()
        if self.offset == 0 and self.anchor != date.today():
            if self.view == "Memories" and self.album.stories:
                self.memory_position = self.album.position()
            self.days.clear()
            self.anchor = date.today()
            quiet = False
        if not quiet:
            self.moment = None
            if not self.reduced and (
                self.content.isVisible() or self.album.isVisible()
            ):
                self.period_change.hold()
            self.album.hide()
            self.album.clear()
            self.transition.finish()
            self.history = None
            self.shelf.clear()
            if not keep_selection or (
                self.picked and self.picked.key.startswith("zen-site:")
            ):
                self.picked = None
            self.content.hide()
            self.notice.setText(
                "Finding memories…" if self.view == "Memories" else "Reading activity…"
            )
            self.notice.show()
            self.scroll.verticalScrollBar().setValue(0)
        self.lenses.setText(self.lens + "  ⌄")
        self.adapt()
        first, last = period(self.lens, self.offset, self.anchor)
        span = PERIODS[self.lens]
        if travel and not self.presentation and self.view != "Memories":
            raw = self.days.get(last, span)
            if raw:
                self.present(raw, False)
                return
        self.read_key = self.days.key(last, span)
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
        arguments = self.flow_args(first, last)
        if self.view == "Memories":
            arguments = [
                "--config",
                str(self.args.config),
                "--database",
                str(self.args.database),
                "memories",
                "--through",
                last.isoformat(),
                *self.report_options(),
            ]
        self.reader.start(str(self.args.backend), arguments)

    def fail(self, message):
        self.cancel()
        self.period_change.finish()
        if self.offset == 0 and not self.waiting_for_database:
            self.retry_delay = min(60, self.retry_delay * 2 or 5)
            self.refresh.start(self.retry_delay * 1000)
            message += f"\nRetrying in {self.retry_delay} seconds."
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
                self.waiting_for_database = True
                self.fail(
                    "No activity database yet.\n\n"
                    "Run ./install.sh from the release folder to set up recording in Hyprland.\n"
                    "Already installed? Check systemctl --user status nagorid.service.\n\n"
                    "Nagori will refresh when your history appears."
                )
                self.retry_delay = 0
                self.refresh.start(5000)
            else:
                self.fail(
                    "Couldn’t read activity. Check the configuration and database, then press F5."
                )
            return
        self.present(bytes(self.reader.readAllStandardOutput()), quiet)

    def present(self, raw, quiet):
        try:
            report = json.loads(raw)
            if not isinstance(report, dict):
                raise ValueError("Expected a report")
            if self.presentation:
                self.mask_report(report)
            filtered = report.get("filtered", False)
            self.options.setToolTip(
                "Settings    Ctrl+,   ·   Some apps are hidden"
                if filtered
                else "Settings    Ctrl+,"
            )
            if self.view == "Memories":
                self.cancel()
                stories = report["stories"]
                if not isinstance(stories, list):
                    raise ValueError("Invalid stories")
                if self.offset == 0:
                    self.refresh.start(60000 if stories else 10000)
                if stories:
                    position = (
                        self.album.position()
                        if quiet and self.album.stories
                        else self.memory_position
                    )
                    self.album.display(stories, position, self.reduced)
                    self.notice.hide()
                    self.album.show()
                else:
                    self.album.hide()
                    self.album.clear()
                    self.notice.setText(
                        "No visible visits this year. Check Settings → Apps."
                        if filtered
                        else "No recorded visits in this year. Choose another date to explore."
                    )
                    self.notice.show()
                self.update_footer()
                self.retry_delay = 0
                self.period_change.fade(320, self.travel)
                return
            data = History(report, self.lens, self.presentation)
            self.retry_delay = 0
        except (ValueError, KeyError, TypeError, IndexError):
            self.fail(
                "The report format is incompatible. Rebuild Nagori and try again."
            )
            return
        fetched = self.reader is not None
        self.cancel()
        self.history = data
        if self.panel.isVisible():
            self.panel.sync()
        self.update_footer()
        if fetched and not self.presentation:
            span = PERIODS[self.lens]
            last = period(self.lens, self.offset, self.anchor)[1]
            if self.days.key(last, span) == self.read_key:
                self.days.put(last, raw, span)
        self.period_change.fade(225 if self.travel else 300, self.travel)
        self.notice.setVisible(not data.total)
        self.content.setVisible(bool(data.total))
        if not data.total:
            if not self.presentation:
                self.days.schedule(self.travel)
            self.picked = None
            if filtered and data.observed:
                self.notice.setText(
                    "No visible focus in this period. Check Settings → Apps."
                )
            elif self.offset == 0 and data.tracker == "reporting":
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
        if not self.presentation:
            self.days.schedule(self.travel)
        if self.source_at is not None and self.view == "Replay":
            for i, visit in enumerate(self.player.queue):
                if visit.start <= self.source_at < visit.end:
                    self.player.jump(i)
                    break
        self.source_at = None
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
        self.moment = None
        self.picked = app if app != self.picked else None
        self.draw(reset=False, animate=not self.reduced)
        if not self.reduced:
            self.transition.fade(180)

    def draw(self, reset=True, animate=False):
        h = self.history
        if not h or not h.total:
            self.shelf.refresh()
            return
        self.colors.apply(h, self.picked)
        self.shelf.refresh()
        self.graph.display(h, self.picked, reset)
        self.coverage.setToolTip("")
        self.scope.setAccessibleName("Choose application")
        self.times.seekable = self.view in PLAYBACK
        self.times.display(h, self.picked)
        if self.moment and not self.times.seekable:
            self.times.head = self.moment[0]
        if self.view == "Replay":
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
            self.graph.tell_time()
            self.hint.setText("Visits" if h.visits else "Stars")
            value = f"{len(self.graph.events):,}"
        elif self.view == "Bloom":
            self.graph.motion(self.reduced)
            self.graph.tell_time()
            self.timeline_hints()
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
        totals = (
            (duration(h.observed), "observed"),
            (duration(h.missing), "untracked"),
            (duration(h.audio), "with background audio"),
        )
        if self.view == "Night Sky":
            self.coverage.setToolTip("   ·   ".join(f"{n} {what}" for n, what in totals))
            self.timeline_hints()
        else:
            self.footer(totals)
        self.graph.motion(self.reduced)
        self.describe(None)

    def footer(self, items):
        # Only local shortcuts and formatted durations. Wrap between groups
        # so a keyboard shortcut always stays beside its action.
        parts = []
        for value, description in items:
            if value:
                value = value.replace(" ", "&nbsp;")
                value = f'<span style="color:{ink.secondary}; font-weight:600">{value}</span>&nbsp;&nbsp;'
            parts.append(value + description.replace(" ", "&nbsp;"))
        self.coverage.setText("&nbsp;&nbsp;&nbsp; &nbsp;&nbsp;&nbsp;".join(parts))

    def timeline_hints(self):
        items = [("← →", "Step")]
        if not self.reduced:
            items.append(("P", "Play / pause"))
        self.footer([*items, ("", "Drag to seek")])

    def replay_hints(self):
        items = [("← →", "Skip")]
        if self.memory_return:
            items.insert(0, ("Alt+↑", "Back to Memories"))
        if not self.reduced:
            items.append(("P", "Play / pause"))
        elif not self.memory_return:
            items.append(("P", "Step"))
        if not self.memory_return:
            items.append(("R", "Random"))
        self.footer(items)

    def caption_text(self, text):
        self.caption.setToolTip(text)
        if self.times.isHidden():
            self.graph.setToolTip(text if self.graph.hover is not None else "")
        self.caption.set_value(
            text,
            not self.reduced
            and self.caption.isVisible()
            and self.times.cursor is None
            and not (self.view == "Bloom" and self.graph.playing)
            and not (self.view == "Replay" and self.player.hover == "Groove")
            and self.content.isVisible(),
        )

    def describe(self, key):
        # Hiding the outgoing chart can emit a final hover event mid-switch.
        if self.charts.currentIndex() != TABS.index(self.view):
            return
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
                (self.picked.domain or self.picked.name)
                + " · "
                + open_label(self.picked.opened)
                + " · "
                if self.picked
                else ""
            )
            + "Choose an application (Ctrl+K)"
        )
        current = self.graph.by_id.get(key) if key is not None else self.picked
        self.times.highlight(key if not self.picked else None, not self.reduced)
        # A visit can change while the pointer stays on one interval.
        # Keep its readout until the pointer leaves the timeline.
        if self.times.inspected is not None:
            return
        if self.view in ("Mosaic", "Rhythm", "Night Sky"):
            index = self.graph.fragment if self.view == "Mosaic" else self.graph.bin
            self.times.cursor = (
                index - h.low
                if index is not None and h.low <= index < h.high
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
        if self.view in ("Night Sky", "Mosaic"):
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
        if self.panel.saving:
            event.ignore()
            return
        self.panel.cancel_read()
        self.days.clear()
        self.shelf.clear()
        self.month.hide()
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
    parser.add_argument("--period", type=str.title, choices=PERIODS)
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
        choices=TABS,
        default=None,
    )
    parser.add_argument(
        "--date", type=date.fromisoformat, help="Open a particular local day"
    )
    parser.add_argument(
        "--builtin-colors",
        action="store_true",
        help="Start with Nagori’s original palette",
    )
    sites = parser.add_mutually_exclusive_group()
    sites.add_argument(
        "--no-zen-sites",
        action="store_true",
        help="Keep Zen grouped for this session, overriding the saved choice",
    )
    sites.add_argument(
        "--zen-sites",
        action="store_true",
        help="Show confirmed Zen website domains separately",
    )
    parser.add_argument("--reduce-motion", action="store_true")
    parser.add_argument(
        "--presentation", action="store_true",
        help="Keep names, sites, dates and clock times hidden throughout this session",
    )
    parser.add_argument(
        "--settings", action="store_true", help="Open the settings panel on launch"
    )
    args = parser.parse_args()
    if args.presentation and (args.settings or args.zen_sites):
        parser.error("--presentation cannot show settings or Zen sites")
    args.preferences = (
        Preferences(args.config.with_name("viewer.json"), TABS)
        if args.config == parser.get_default("config")
        and args.database == parser.get_default("database")
        else None
    )
    if args.date and (args.date > date.today() or args.period not in (None, "Day")):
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
    if args.settings:
        QTimer.singleShot(0, window.menu)
    sys.exit(app.exec())
