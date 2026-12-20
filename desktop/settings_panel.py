"""Viewer preferences, app display rules and release information."""

from datetime import datetime
import json
import re
from math import sin
from zlib import crc32

from PySide6.QtCore import Qt, QRectF, QPointF, QProcess, QTimer, QSize, QUrl, Signal
from PySide6.QtGui import (
    QDesktopServices,
    QColor,
    QPainter,
    QPainterPath,
    QPen,
    QLinearGradient,
)
from PySide6.QtWidgets import (
    QWidget,
    QLabel,
    QPushButton,
    QCheckBox,
    QHBoxLayout,
    QVBoxLayout,
    QStackedWidget,
    QScrollArea,
    QLineEdit,
    QListWidget,
    QListWidgetItem,
    QStyledItemDelegate,
    QStyle,
    QMenu,
    QSizePolicy,
    QButtonGroup,
    QLayout,
)

from history import PERIODS
from motion import tween, Tab, Selector, Changeover
from theme import ink, font, mix, alpha, MONO

KEY = Qt.ItemDataRole.UserRole
HIDDEN = KEY + 1
EDITING = KEY + 2
CENTER = Qt.AlignmentFlag.AlignVCenter | Qt.AlignmentFlag.AlignLeft


RELEASES = "https://github.com/ThisIsRinesi/Nagori/releases/latest"
RELEASE_API = "https://api.github.com/repos/ThisIsRinesi/Nagori/releases/latest"


def release_version(tag):
    if not isinstance(tag, str) or not re.fullmatch(r"v?[0-9]{1,8}\.[0-9]{1,8}\.[0-9]{1,8}", tag):
        return None
    return tuple(map(int, tag.removeprefix("v").split(".")))


def recording_details(status):
    if not status:
        return "No activity database yet. Check the selected history or set up recording."

    def timestamp(key):
        value = status.get(key)
        if type(value) is not int:
            return None
        try:
            return datetime.fromtimestamp(value).strftime("%Y-%m-%d %H:%M:%S")
        except (ValueError, OSError, OverflowError):
            return None

    tracker = status["tracker"]
    lines = [{
        "reporting": "The collector is reporting.",
        "never-seen": "No collector has reported to this database yet.",
        "stopped": "The collector stopped.",
        "stale": "The collector missed its expected heartbeat.",
        "disconnected": "Tracking lost its connection. Check the Hyprland session.",
        "locked": "The session is locked.",
        "idle": "The session is idle.",
        "sleeping": "The system entered sleep.",
    }.get(tracker, "Collector state unknown.")]
    if heartbeat := timestamp("last_heartbeat_at"):
        lines.append("Last heartbeat · " + heartbeat)
    if tracker in ("never-seen", "stopped", "stale", "disconnected"):
        lines.append("For managed installs, check systemctl --user status nagorid.service")
    browser = status["browser"]
    if browser == "disabled":
        lines.append("Browser domain recording is disabled in the configuration.")
    elif browser == "never-seen":
        lines.append("No browser reports received yet.")
    elif browser in ("reporting", "stale"):
        if browser == "stale":
            lines.append("No recent browser reports. The browser may be closed.")
        if report := timestamp("last_browser_report_at"):
            lines.append("Last browser report · " + report)
    return "\n".join(lines)


def label(text, size=14, weight=500, muted=False):
    item = QLabel(text)
    item.setTextFormat(Qt.TextFormat.PlainText)
    item.setWordWrap(True)
    item.setFont(font(size, weight))
    item.setProperty("muted", muted)
    item.setSizePolicy(QSizePolicy.Policy.Ignored, QSizePolicy.Policy.Preferred)
    return item


def button(text, slot):
    b = QPushButton(text)
    b.setFont(font(13, 600))
    b.setCursor(Qt.CursorShape.PointingHandCursor)
    b.clicked.connect(slot)
    return b


def row(layout, *widgets):
    line = QHBoxLayout()
    line.setSpacing(7)
    for w in widgets:
        if w is None:
            line.addStretch()
        else:
            line.addWidget(w)
    layout.addLayout(line)
    return line


class Switch(QCheckBox):
    def __init__(self, name, owner, slot):
        super().__init__()
        self.setAccessibleName(name)
        self.owner = owner
        self.setFixedSize(48, 32)
        self.setCursor(Qt.CursorShape.PointingHandCursor)
        self.position = 0.0
        self.glide = tween(self, 185, self.frame)
        self.toggled.connect(self.animate)
        self.clicked.connect(slot)

    def frame(self, value):
        self.position = value
        self.update()

    def animate(self, checked):
        self.glide.stop()
        if self.owner.reduced or not self.isVisible():
            self.frame(float(checked))
        else:
            self.glide.setStartValue(self.position)
            self.glide.setEndValue(float(checked))
            self.glide.start()

    def hitButton(self, pos):
        return self.rect().contains(pos)

    def paintEvent(self, event):
        p = QPainter(self)
        p.setRenderHint(QPainter.RenderHint.Antialiasing)
        if not self.isEnabled():
            p.setOpacity(0.5)
        if self.hasFocus():
            p.setPen(QPen(QColor(ink.text), 1))
            p.drawRoundedRect(QRectF(1, 2, 46, 28), 14, 14)
        u = self.position
        p.setPen(Qt.PenStyle.NoPen)
        p.setBrush(QColor(mix(ink.guide, ink.colors[0], u)))
        p.drawRoundedRect(QRectF(4, 5, 40, 22), 11, 11)
        p.setBrush(QColor(mix(ink.text, ink.base, u)))
        p.drawEllipse(QPointF(15 + 18 * u, 16), 8, 8)
        p.end()


class Ribbon(QWidget):
    """Carry the logo's colors across the header as the panel opens."""

    def __init__(self):
        super().__init__()
        self.setFixedHeight(46)
        self.progress = 0.0

    def paintEvent(self, event):
        p = QPainter(self)
        p.setRenderHint(QPainter.RenderHint.Antialiasing)
        gradient = QLinearGradient(0, 0, self.width(), 0)
        gradient.setColorAt(0, alpha(ink.colors[0], 0))
        gradient.setColorAt(1, alpha(ink.colors[2], 0))
        for f, tint in zip((0.15, 0.5, 0.85), ink.colors):
            gradient.setColorAt(f, QColor(tint))
        for i in range(15):
            curve = QPainterPath()
            for j in range(65):
                t = j / 64
                v = (i - 7) / 7
                y = 23 + (12 + 6 * v) * sin(t * 5.9 + v * 1.55 + 2 * self.progress)
                at = QPointF(t * self.width(), y)
                if j:
                    curve.lineTo(at)
                else:
                    curve.moveTo(at)
            p.setOpacity(0.96 if i % 7 == 0 else 0.39)
            p.setPen(QPen(gradient, 1.65 if i % 7 == 0 else 1))
            p.drawPath(curve)
        p.end()


class AppRow(QStyledItemDelegate):
    @staticmethod
    def rename_rect(width):
        return QRectF(width - 142, 0, 64, 55)

    def sizeHint(self, option, index):
        return QSize(150, 55)

    def paint(self, p, option, index):
        p.save()
        p.setRenderHint(QPainter.RenderHint.Antialiasing)
        p.translate(option.rect.topLeft())
        w = option.rect.width()
        key = index.data(KEY)
        name = index.data()
        hidden = index.data(HIDDEN)
        shade = ink.colors[crc32(key.encode()) % 7]
        p.setPen(Qt.PenStyle.NoPen)
        if index.data(EDITING) or option.state & (
            QStyle.StateFlag.State_MouseOver | QStyle.StateFlag.State_HasFocus
        ):
            p.setBrush(QColor(ink.hover))
            p.drawRoundedRect(QRectF(0, 1, w, 53), 10, 10)
        p.setBrush(alpha(shade, 37))
        p.drawEllipse(QPointF(24, 27), 16, 16)
        p.setPen(QColor(shade))
        p.setFont(font(15, 650))
        p.drawText(
            QRectF(8, 11, 32, 32), Qt.AlignmentFlag.AlignCenter, name[:1].upper()
        )
        for text, y, face, color in (
            (name, 7, font(14, 600), ink.text),
            (key, 27, font(11, 500, MONO), ink.muted),
        ):
            p.setFont(face)
            p.setPen(QColor(color))
            shown = p.fontMetrics().elidedText(
                text, Qt.TextElideMode.ElideMiddle, max(0, w - 197)
            )
            p.drawText(QRectF(51, y, w - 197, 20), CENTER, shown)
        p.setFont(font(12, 600))
        p.setPen(QColor(ink.colors[0] if index.data(EDITING) else ink.secondary))
        p.drawText(self.rename_rect(w), Qt.AlignmentFlag.AlignCenter, "Rename")
        p.setPen(QColor(ink.colors[0] if hidden else ink.muted))
        p.setFont(font(12, 600))
        p.drawText(
            QRectF(w - 73, 0, 49, 55),
            Qt.AlignmentFlag.AlignCenter,
            "Hidden" if hidden else "Visible",
        )
        p.translate(w - 15, 27)
        p.setPen(QPen(QColor(ink.colors[0] if hidden else ink.muted), 1.5))
        p.setBrush(Qt.BrushStyle.NoBrush)
        path = QPainterPath(QPointF(-8, 0))
        path.cubicTo(-3, -8, 3, -8, 8, 0)
        path.cubicTo(3, 8, -3, 8, -8, 0)
        p.drawPath(path)
        p.drawEllipse(QPointF(0, 0), 2, 2)
        if hidden:
            p.drawLine(-7, -7, 7, 7)
        p.restore()


class AppList(QListWidget):
    rename = Signal(QListWidgetItem)

    def mousePressEvent(self, event):
        item = self.itemAt(event.position().toPoint())
        if item and event.button() == Qt.MouseButton.LeftButton:
            rect = self.visualItemRect(item)
            if AppRow.rename_rect(rect.width()).contains(event.position() - rect.topLeft()):
                self.setCurrentItem(item)
                self.rename.emit(item)
                return
        super().mousePressEvent(event)

    def keyPressEvent(self, event):
        if event.key() == Qt.Key.Key_F2 and self.currentItem():
            self.rename.emit(self.currentItem())
            return
        if event.key() in (Qt.Key.Key_Return, Qt.Key.Key_Enter, Qt.Key.Key_Space):
            if self.currentItem() and not self.currentItem().isHidden():
                self.itemClicked.emit(self.currentItem())
            return
        super().keyPressEvent(event)


class SettingsPanel(QWidget):
    def __init__(self, owner, views):
        super().__init__(owner)
        self.hide()
        self.owner = owner
        self.views = views
        self.progress = 0.0
        self.slide = tween(self, 340, self.place)
        self.slide.finished.connect(self.settled)
        self.process = None
        self.saving = False
        self.opened = False
        self.names = {}
        self.defaults = {}
        self.edits = {}
        self.editing = None
        self.saved = set()
        self.pending = set()
        self.revision = None
        self.sheet = QWidget(self)
        self.sheet.setObjectName("sheet")
        self.sheet.setAttribute(Qt.WidgetAttribute.WA_StyledBackground)
        self.sheet.setAccessibleName("Settings")
        self.body = QVBoxLayout(self.sheet)
        self.body.setSizeConstraint(QLayout.SizeConstraint.SetNoConstraint)
        title = label("Settings", 26, 680)
        self.ribbon = Ribbon()
        self.dismiss = button("×", self.dismiss_panel)
        self.dismiss.setFont(font(23))
        self.dismiss.setFixedSize(34, 34)
        self.dismiss.setAccessibleName("Close settings")
        self.dismiss.setToolTip("Close settings    Esc")
        head = row(self.body, title, self.ribbon, self.dismiss)
        head.setStretch(0, 6)
        head.setStretch(1, 5)
        self.tabs = Selector()
        self.tabs.setObjectName("views")
        self.group = QButtonGroup(self)
        buttons = QHBoxLayout(self.tabs)
        buttons.setContentsMargins(4, 4, 4, 4)
        buttons.setSpacing(2)
        for i, text in enumerate(("General", "Apps", "About")):
            tab = Tab(text, self.tabs)
            tab.setFont(font(13, 600))
            tab.setCheckable(True)
            tab.setMinimumWidth(0)
            tab.setSizePolicy(QSizePolicy.Policy.Ignored, QSizePolicy.Policy.Fixed)
            tab.clicked.connect(lambda checked=False, n=i: self.select(n))
            self.group.addButton(tab, i)
            buttons.addWidget(tab, 1)
        self.body.addWidget(self.tabs)
        self.pages = QStackedWidget()
        self.body.addWidget(self.pages, 1)
        self.general_page()
        self.visibility_page()
        self.about_page()
        self.cross = Changeover(self.pages)
        self.status = label("", 12, 500, True)
        self.health = ""
        self.status.setAlignment(Qt.AlignmentFlag.AlignCenter)
        self.body.addWidget(self.status)
        self.restyle()

    def general_page(self):
        scroll = QScrollArea()
        scroll.setWidgetResizable(True)
        scroll.setHorizontalScrollBarPolicy(Qt.ScrollBarPolicy.ScrollBarAlwaysOff)
        self.pages.addWidget(scroll)
        content = QWidget()
        scroll.setWidget(content)
        box = QVBoxLayout(content)
        box.setContentsMargins(1, 5, 5, 5)
        box.setSpacing(15)

        def section(text):
            heading = label(text)
            heading.setFont(font(11, 650, MONO))
            heading.setObjectName("section")
            box.addWidget(heading)

        def setting(title, detail, control):
            words = QVBoxLayout()
            words.setSpacing(4)
            words.addWidget(label(title, 15, 600))
            caption = label(detail, 12, 500, True)
            words.addWidget(caption)
            line = QHBoxLayout()
            line.addLayout(words, 1)
            line.addWidget(control)
            box.addLayout(line)
            return caption

        w = self.owner
        section("APPEARANCE")
        self.colors = Switch("Wallpaper colors", w, self.palette_changed)
        self.palette_text = setting("Wallpaper colors", "", self.colors)
        self.motion = Switch("Reduce motion", w, self.motion_changed)
        self.motion_text = setting("Reduce motion", "", self.motion)
        self.start = button("", self.start_menu)
        self.start.setObjectName("choice")
        self.start.setAccessibleName("Opening view")
        self.start_menu_popup = QMenu(self)
        setting("Opening view", "When you launch Nagori", self.start)
        self.period = button("", self.period_menu)
        self.period.setObjectName("choice")
        self.period.setAccessibleName("Opening period")
        self.period_popup = QMenu(self)
        setting("Opening period", "Memories always opens on a day", self.period)
        self.present = button("Present", lambda: self.go(w.toggle_presentation))
        self.present.setToolTip("Toggle presentation mode    Ctrl+Shift+P")
        setting("Presentation mode", "Hide names, sites and dates · Ctrl+Shift+P", self.present)
        section("HISTORY")
        self.smoothing = Switch("Smooth brief switches", w, self.smoothing_changed)
        hint = "Count visits under 3 seconds toward the previous app. Recordings stay unchanged."
        self.smoothing.setAccessibleDescription(hint)
        setting("Smooth brief switches", hint, self.smoothing)
        self.sites = Switch("Show Zen as websites", w, self.sites_changed)
        self.site_text = setting("Show Zen as websites", "", self.sites)
        self.manage = button("Manage  ›", lambda: self.select(1))
        self.manage.setObjectName("choice")
        self.count = setting("App names and visibility", "Loading…", self.manage)
        section("NAVIGATION")
        row(
            box,
            button("Today", lambda: self.go(lambda: w.choose("Day"))),
            button("Calendar", lambda: self.go(w.browse_dates)),
            button("Refresh", lambda: self.go(w.reload)),
        )
        self.back = button("Back", lambda: self.go(w.back))
        box.addWidget(self.back)
        section("RECORDING")
        self.diagnostics = label("", 13, 500, True)
        box.addWidget(self.diagnostics)
        self.check_status = button("Check again", self.fetch)
        box.addWidget(self.check_status)
        self.warning = label("", 12, 500, True)
        box.addWidget(self.warning)
        box.addStretch()

    def visibility_page(self):
        page = QWidget()
        self.pages.addWidget(page)
        box = QVBoxLayout(page)
        box.setContentsMargins(0, 3, 0, 0)
        box.setSpacing(8)
        self.explain = label(
            "Rename an app or hide it from reports. Recording continues and your history stays intact.",
            13,
            500,
            True,
        )
        box.addWidget(self.explain)
        self.search = QLineEdit()
        self.search.setPlaceholderText("Find an app or window class")
        self.search.setAccessibleName("Search recorded apps")
        self.search.setFont(font(14))
        self.search.setClearButtonEnabled(True)
        self.search.textChanged.connect(self.filter_rows)
        box.addWidget(self.search)
        self.editor = QWidget()
        line = QHBoxLayout(self.editor)
        line.setContentsMargins(0, 0, 0, 0)
        self.name = QLineEdit()
        self.name.setFont(font(14))
        self.name.setMaxLength(80)
        self.name.setToolTip("Display name · up to 80 characters")
        self.name.textEdited.connect(self.edit_name)
        self.name.returnPressed.connect(self.finish_name)
        line.addWidget(self.name, 1)
        self.reset_name = button("Reset", lambda: self.set_name(""))
        self.reset_name.setToolTip("Restore the original app name")
        line.addWidget(self.reset_name)
        line.addWidget(button("Done", self.finish_name))
        self.editor.hide()
        box.addWidget(self.editor)
        self.only = button("Hidden", self.filter_rows)
        self.only.clicked.connect(self.finish_name)
        self.only.setCheckable(True)
        self.restore = button("Show all", self.restore_all)
        row(box, self.only, None, self.restore)
        self.apps = AppList()
        self.apps.setAccessibleName("Recorded apps. Space changes visibility. F2 renames.")
        self.apps.setUniformItemSizes(True)
        self.apps.setItemDelegate(AppRow(self.apps))
        self.apps.setMouseTracking(True)
        self.apps.viewport().setCursor(Qt.CursorShape.PointingHandCursor)
        self.apps.setHorizontalScrollBarPolicy(Qt.ScrollBarPolicy.ScrollBarAlwaysOff)
        self.apps.setVerticalScrollMode(QListWidget.ScrollMode.ScrollPerPixel)
        self.apps.itemClicked.connect(self.toggle)
        self.apps.rename.connect(self.begin_name)
        box.addWidget(self.apps, 1)
        self.empty = label("", 13, 500, True)
        self.empty.setAlignment(Qt.AlignmentFlag.AlignCenter)
        box.addWidget(self.empty, 1)
        self.retry = button("Reload list", self.fetch)
        box.addWidget(self.retry)
        self.undo = button("Discard", self.discard)
        self.apply = button("Apply changes", self.save)
        self.apply.setObjectName("primary")
        row(box, self.undo, None, self.apply)

    def about_page(self):
        page = QWidget()
        self.pages.addWidget(page)
        box = QVBoxLayout(page)
        box.setContentsMargins(2, 6, 2, 0)
        box.setSpacing(12)
        self.version = label("Nagori", 21, 650)
        box.addWidget(self.version)
        self.update_text = label("Check GitHub for a newer stable release.", 14)
        box.addWidget(self.update_text)
        self.check_release = button("Check for updates", self.check_updates)
        self.check_release.setObjectName("choice")
        self.releases = button("View release ↗", lambda: QDesktopServices.openUrl(QUrl(RELEASES)))
        row(box, self.check_release, self.releases, None)
        box.addWidget(label(
            "Checks run only when you ask. No activity or app names are sent. You choose when to install.",
            12, 500, True,
        ))
        box.addStretch()
        self.candidate = False
        self.installed = None
        self.network = None
        self.version_reader = QProcess(self)
        self.version_reader.finished.connect(self.read_version)
        self.version_reader.errorOccurred.connect(self.read_version)

    def read_version(self, *_):
        output = bytes(self.version_reader.readAllStandardOutput()).decode(errors="replace").strip()
        number = output.removeprefix("nagori ")
        # Accept our local candidate suffix while keeping GitHub checks stable-only.
        version, sep, rc = number.partition("-rc.")
        self.installed = release_version(version) if not sep or re.fullmatch(r"[1-9][0-9]{0,7}", rc) else None
        self.candidate = bool(sep and self.installed)
        self.version.setText("Nagori  " + number if self.installed else "Nagori · Version unavailable")

    def check_updates(self):
        from PySide6.QtNetwork import QNetworkAccessManager, QNetworkRequest

        if self.network is None:
            self.network = QNetworkAccessManager(self)
        request = QNetworkRequest(QUrl(RELEASE_API))
        request.setTransferTimeout(10000)
        request.setRawHeader(b"User-Agent", b"Nagori")
        request.setAttribute(
            QNetworkRequest.Attribute.RedirectPolicyAttribute,
            QNetworkRequest.RedirectPolicy.ManualRedirectPolicy,
        )
        self.check_release.setEnabled(False)
        self.update_text.setText("Checking GitHub…")
        reply = self.network.get(request)
        reply.finished.connect(lambda: self.release_result(reply))

    def release_result(self, reply):
        reply.deleteLater()
        self.check_release.setEnabled(True)
        try:
            data = json.loads(bytes(reply.readAll()))
            latest = release_version(data["tag_name"])
            if not latest or data.get("prerelease") or data.get("draft"):
                raise ValueError()
        except (ValueError, TypeError, KeyError):
            self.update_text.setText("Couldn’t check GitHub. Try again later or open the release page.")
            return
        number = ".".join(map(str, latest))
        if not self.installed:
            message = f"Latest release · {number}"
        elif self.installed < latest or (self.installed == latest and self.candidate):
            message = f"Nagori {number} is available."
        elif self.installed == latest:
            message = "You’re up to date."
        else:
            message = f"Your build is newer than the latest release ({number})."
        self.update_text.setText(message)

    def restyle(self):
        self.setStyleSheet(f"""
        QWidget#sheet {{background:{ink.base};border-left:1px solid {ink.line};}}
        QScrollArea, QScrollArea > QWidget > QWidget, QListWidget {{background:{ink.base};border:0;}}
        QLabel#section {{color:{ink.colors[0]};}}
        QLineEdit {{color:{ink.text};background:{ink.subtle};border:1px solid {ink.line};padding:9px 12px;border-radius:10px;selection-background-color:{ink.selection};selection-color:{ink.text};}}
        QLineEdit:focus {{border-color:{ink.colors[0]};}}
        QPushButton#choice, QPushButton#primary {{background:{ink.panel};padding:9px 11px;border-radius:9px;}}
        QPushButton#choice:hover, QPushButton#choice:focus {{background:{ink.hover};}}
        QPushButton#primary:enabled {{background:{ink.colors[0]};color:{ink.base};}}
        QPushButton#primary:enabled:hover, QPushButton#primary:enabled:focus {{background:{ink.text};}}
        QPushButton:checked {{color:{ink.colors[0]};background:{ink.selection};}}
        QWidget#views QPushButton:checked {{background:transparent;}}
        """)
        self.palette_text.setText(
            ink.source if self.owner.follow_colors else "Using Nagori colors"
        )
        self.ribbon.update()
        self.apps.viewport().update()

    def sync(self):
        w = self.owner
        self.colors.setChecked(w.follow_colors)
        self.motion.setChecked(w.reduced)
        self.motion.setEnabled(not (w.args.reduce_motion or w.system_reduced))
        self.motion_text.setText(
            "Set by your system or launch options"
            if not self.motion.isEnabled()
            else "Stop autoplay and transitions"
        )
        self.smoothing.setChecked(w.smooth_switches)
        self.sites.setEnabled(not w.group_zen)
        self.sites.setChecked(w.zen_sites)
        state = w.history.zen_sites if w.history and w.zen_sites else None
        self.site_text.setText(
            "Grouped for this launch by --no-zen-sites"
            if w.group_zen
            else {
                "disabled": "Domain recording is disabled",
                "unavailable": "No sites recorded in this period",
            }.get(state, "Group visits by confirmed domain")
        )
        self.start.setText((w.start_view or "Last used") + "  ⌄")
        self.start.setEnabled(w.preferences is not None)
        self.period.setText(w.start_period + "  ⌄")
        self.period.setEnabled(w.preferences is not None)
        self.warning.setText(
            "Couldn’t save viewer preferences."
            if w.save_failed
            else "Custom history · viewer choices apply to this session."
            if not w.preferences
            else ""
        )
        self.warning.setVisible(bool(self.warning.text()))
        back = (
            "Memories"
            if w.memory_return
            else (w.return_range[0] if w.return_range and w.view != "Memories" else "")
        )
        self.back.setVisible(bool(back))
        self.back.setText("Back to " + back)
        self.tabs.motion(w.reduced)
        if w.reduced:
            if self.slide.state() == self.slide.State.Running:
                self.slide.stop()
                self.place(float(self.opened))
                self.settled()
            self.cross.finish()
            for switch in (self.smoothing, self.sites, self.colors, self.motion):
                switch.animate(switch.isChecked())

    def start_menu(self):
        m = self.start_menu_popup
        m.clear()
        for view in ("", *self.views):
            action = m.addAction(
                view or "Last used", lambda checked=False, v=view: self.choose_start(v)
            )
            action.setCheckable(True)
            action.setChecked(view == self.owner.start_view)
        m.popup(self.start.mapToGlobal(self.start.rect().bottomLeft()))

    def choose_start(self, view):
        self.owner.remember("start_view", view)
        if not self.owner.save_failed:
            self.owner.start_view = view
        self.sync()

    def period_menu(self):
        self.period_popup.clear()
        for period in PERIODS:
            action = self.period_popup.addAction(
                period, lambda checked=False, v=period: self.choose_period(v)
            )
            action.setCheckable(True)
            action.setChecked(period == self.owner.start_period)
        self.period_popup.popup(self.period.mapToGlobal(self.period.rect().bottomLeft()))

    def choose_period(self, period):
        self.owner.remember("start_period", period)
        if not self.owner.save_failed:
            self.owner.start_period = period
        self.sync()

    def palette_changed(self, checked):
        self.owner.toggle_colors(checked)
        self.restyle()
        self.sync()

    def motion_changed(self, checked):
        self.owner.change_motion(checked)
        self.sync()

    def smoothing_changed(self, checked):
        self.owner.toggle_smoothing(checked)
        self.sync()

    def sites_changed(self, checked):
        self.owner.toggle_zen(checked)
        self.sync()

    def select(self, index):
        if index != 1:
            self.finish_name()
        if (index == 2 and not self.installed
                and self.version_reader.state() == QProcess.ProcessState.NotRunning):
            self.version_reader.start(str(self.owner.args.backend), ["--version"])
        previous = self.pages.currentIndex()
        animate = self.isVisible() and not self.owner.reduced and previous != index
        if animate:
            self.cross.capture()
        tab = self.group.button(index)
        tab.setChecked(True)
        self.tabs.select(tab, animate)
        self.pages.setCurrentIndex(index)
        if animate:
            self.cross.fade(210, 1 if index > previous else -1)
        if index == 1:
            (self.name if self.editing else self.search).setFocus()
        else:
            tab.setFocus()

    def show_panel(self):
        if self.opened:
            self.dismiss_panel()
            return
        self.opened = True
        self.after = None
        self.owner.month.hide()
        self.owner.popup.hide()
        for shortcut in self.owner.shortcuts:
            shortcut.setEnabled(False)
        self.sync()
        self.restyle()
        self.setGeometry(self.owner.rect())
        self.select(0)
        self.show()
        self.raise_()
        self.group.button(0).setFocus()
        self.fetch()
        self.animate(1.0)

    def go(self, callback):
        self.after = callback
        self.dismiss_panel()

    def dismiss_panel(self):
        if self.saving:
            return
        if self.dirty():
            self.after = None
            self.select(1)
            self.status.setText("Apply or discard your app changes first.")
            self.status.show()
            return
        self.opened = False
        self.cancel_read()
        self.animate(0.0)

    def animate(self, end):
        self.slide.stop()
        if self.owner.reduced:
            self.place(end)
            self.settled()
        else:
            self.slide.setDuration(340 if end else 235)
            self.slide.setStartValue(self.progress)
            self.slide.setEndValue(end)
            self.slide.start()

    def settled(self):
        if not self.opened:
            self.hide()
            self.cross.finish()
            self.clear_apps()
            self.search.clear()
            for shortcut in self.owner.shortcuts:
                shortcut.setEnabled(True)
            self.owner.options.setFocus()
            if self.after:
                self.after()

    def resizeEvent(self, event):
        self.cross.finish()
        short = self.height() < 550
        pad = 15 if self.width() < 400 else 24
        self.body.setContentsMargins(pad, 5 if short else 17, pad, 7 if short else 18)
        self.body.setSpacing(6 if short else 14)
        self.explain.setVisible(not short)
        self.status.setVisible(not short or self.dirty())
        self.place(self.progress)

    def place(self, progress):
        self.progress = progress
        width = min(436, self.width())
        self.sheet.setGeometry(
            self.width() - round(width * progress), 0, width, self.height()
        )
        self.ribbon.progress = progress
        self.ribbon.update()
        self.update()

    def paintEvent(self, event):
        p = QPainter(self)
        p.fillRect(self.rect(), alpha("#06050c", round(145 * self.progress)))
        p.end()

    def keyPressEvent(self, event):
        if event.key() == Qt.Key.Key_Escape:
            if self.editing:
                self.set_name(self.previous_name)
                self.finish_name()
                return
            self.dismiss_panel()
            return
        super().keyPressEvent(event)

    def mousePressEvent(self, event):
        if event.position().x() < self.sheet.x():
            self.dismiss_panel()

    def cancel_read(self):
        if self.process and not self.saving:
            proc, self.process = self.process, None
            proc.blockSignals(True)
            proc.kill()
            proc.waitForFinished(500)
            proc.deleteLater()

    def request(self, action, patch=None):
        self.cancel_read()
        self.saving = patch is not None
        proc = self.process = QProcess(self)

        def finish(code=-1):
            if self.process is not proc:
                return
            self.process = None
            writing = self.saving
            self.saving = False
            raw = bytes(proc.readAllStandardOutput())
            proc.deleteLater()
            try:
                data = json.loads(raw)
                if code or not data["ok"]:
                    raise ValueError()
                self.revision = data["revision"]
                if writing:
                    self.saved = self.pending.copy()
                    for key, alias in self.edits.items():
                        self.names[key] = alias or self.defaults[key]
                    self.edits.clear()
                    self.owner.visibility_changed()
                    self.status.setText("App changes saved · Recording continues")
                    self.refresh()
                else:
                    self.populate(data)
            except (ValueError, KeyError, TypeError, AttributeError):
                if not writing:
                    self.diagnostics.setText("Couldn’t read recording status. Check the config and database.")
                self.retry.show()
                self.revision = None
                self.status.show()
                self.status.setText(
                    "Couldn’t save. Reload to check for other changes."
                    if writing
                    else "Couldn’t load the app list. Check the config and database."
                )
                self.refresh()

        proc.finished.connect(lambda code, _: finish(code))
        proc.errorOccurred.connect(lambda _: finish())
        timeout = QTimer(proc, singleShot=True, interval=15000)
        timeout.timeout.connect(proc.kill)
        timeout.start()
        args = self.owner.args
        proc.start(
            str(args.backend),
            [
                "--config",
                str(args.config),
                "--database",
                str(args.database),
                "settings",
                action,
            ],
        )
        if patch:
            proc.write(json.dumps(patch, ensure_ascii=False).encode())
        proc.closeWriteChannel()

    def clear_apps(self):
        self.editing = None
        self.editor.hide()
        self.name.clear()
        self.name.setPlaceholderText("")
        self.name.setAccessibleName("")
        self.search.show()
        self.previous_name = ""
        self.names.clear()
        self.defaults.clear()
        self.edits.clear()
        self.apps.clear()

    def fetch(self):
        if self.saving:
            return
        self.retry.hide()
        self.saved.clear()
        self.pending.clear()
        self.revision = None
        self.clear_apps()
        self.only.setChecked(False)
        self.search.clear()
        self.diagnostics.setText("Checking recording status…")
        self.status.setText("Reading local settings…")
        self.request("visibility")
        self.refresh()

    def populate(self, data):
        self.names = data["apps"].copy()
        self.defaults = data.get("defaults", self.names).copy()
        self.saved = set(data["hidden_apps"])
        self.pending = self.saved.copy()
        status = data["status"]
        self.diagnostics.setText(recording_details(status))
        self.health = (
            (
                "Tracker  ·  "
                + status["tracker"]
                + "      Browser  ·  "
                + status["browser"]
            )
            if status
            else "No activity database yet"
        )
        self.status.setText(self.health)
        for key, name in sorted(
            data["apps"].items(),
            key=lambda x: (x[0] not in self.saved, x[1].casefold()),
        ):
            item = QListWidgetItem(name, self.apps)
            item.setData(KEY, key)
            self.mark(item)
        self.refresh()

    def mark(self, item):
        hidden = item.data(KEY) in self.pending
        item.setData(HIDDEN, hidden)
        item.setData(
            Qt.ItemDataRole.AccessibleDescriptionRole, "Hidden" if hidden else "Visible"
        )

    def dirty(self):
        return self.saved != self.pending or bool(self.edits)

    def begin_name(self, item):
        if self.saving or self.revision is None or item.isHidden():
            return
        self.finish_name()
        key = item.data(KEY)
        self.editing = item
        item.setData(EDITING, True)
        self.previous_name = item.text()
        self.name.setPlaceholderText(self.defaults[key])
        self.name.setAccessibleName("Rename " + self.defaults[key])
        self.name.setText(item.text())
        self.search.hide()
        self.editor.show()
        self.name.setFocus()
        self.name.selectAll()

    def set_name(self, text):
        self.name.setText(text)
        self.edit_name(text)

    def edit_name(self, text):
        if not self.editing:
            return
        key = self.editing.data(KEY)
        name = text.strip() or self.defaults[key]
        if name == self.names[key]:
            self.edits.pop(key, None)
        else:
            self.edits[key] = name if name != self.defaults[key] else None
        self.editing.setText(name)
        self.status.setText(self.health)
        self.refresh()

    def finish_name(self):
        if self.editing:
            self.editing.setData(EDITING, False)
            self.editing = None
            self.editor.hide()
            self.search.show()
            self.apps.setFocus()
            self.filter_rows()

    def toggle(self, item):
        if self.saving or self.revision is None:
            return
        self.finish_name()
        self.pending.symmetric_difference_update([item.data(KEY)])
        self.status.setText(self.health)
        self.mark(item)
        self.refresh()

    def discard(self):
        self.finish_name()
        self.edits.clear()
        self.pending = self.saved.copy()
        for i in range(self.apps.count()):
            item = self.apps.item(i)
            item.setText(self.names[item.data(KEY)])
            self.mark(item)
        self.status.setText(self.health)
        self.refresh()

    def restore_all(self):
        self.finish_name()
        self.pending.clear()
        for i in range(self.apps.count()):
            self.mark(self.apps.item(i))
        self.refresh()

    def refresh(self):
        dirty = self.dirty()
        self.check_status.setEnabled(not dirty and self.process is None)
        self.status.setVisible(self.height() >= 550 or not self.retry.isHidden())
        self.count.setText(
            f"{len(self.saved)} of {self.apps.count()} hidden in reports"
            if self.revision
            else "Loading…"
            if self.process
            else "List unavailable"
        )
        self.only.setText(f"Hidden · {len(self.pending)}")
        self.undo.setEnabled(dirty and not self.saving)
        self.restore.setEnabled(
            bool(self.pending) and not self.saving and bool(self.revision)
        )
        self.apply.setEnabled(dirty and not self.saving and bool(self.revision))
        self.apply.setText("Applying…" if self.saving else "Apply changes")
        self.apps.setEnabled(not self.saving and bool(self.revision))
        self.dismiss.setEnabled(not self.saving)
        for i in (0, 2):
            self.group.button(i).setEnabled(not self.saving and not dirty)
        self.filter_rows()

    def filter_rows(self):
        term = self.search.text().strip().casefold()
        first = None
        for i in range(self.apps.count()):
            item = self.apps.item(i)
            key = item.data(KEY)
            match = term in " ".join((item.text(), key, self.defaults[key], self.names[key])).casefold()
            item.setHidden(
                not match or (self.only.isChecked() and not item.data(HIDDEN))
            )
            if not item.isHidden() and first is None:
                first = item
        self.apps.setVisible(first is not None)
        self.empty.setVisible(first is None)
        if first and (
            not self.apps.currentItem() or self.apps.currentItem().isHidden()
        ):
            self.apps.setCurrentItem(first)
        self.empty.setText(
            "Loading apps…"
            if self.process
            else "No matching apps"
            if term
            else "No hidden apps"
            if self.only.isChecked()
            else "No recorded apps"
        )

    def save(self):
        if self.revision and self.dirty() and not self.saving:
            self.finish_name()
            patch = {"revision": self.revision}
            if self.saved != self.pending:
                patch["hidden_apps"] = sorted(self.pending)
            if self.edits:
                patch["app_aliases"] = self.edits
            self.request("update", patch)
            self.refresh()
