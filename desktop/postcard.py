"""Render a local, label-free keepsake without capturing the desktop."""

from datetime import date
from itertools import accumulate
import json
from math import cos, sin, tau
from struct import pack

from PySide6.QtCore import QBuffer, QIODevice, QPointF, QRectF, QSaveFile, QSize, Qt, QTimer
from PySide6.QtGui import QColor, QImage, QPainter, QPainterPath, QPixmap
from PySide6.QtWidgets import (
    QButtonGroup, QDialog, QFileDialog, QHBoxLayout, QLabel, QPushButton, QVBoxLayout,
)

import bloom
from botany import stem
import glass
from history import History
from record import artwork, draw_record
from replay import moments, tracks
from reports import Request
from theme import font, glow, ink, MONO

STYLES = ("Vinyl", "Bloom", "Stained Glass")
SIDE = 720
FRAMES = 100
DELAY = 50


class Postcard:
    def __init__(self, history, style):
        self.style = style
        self.lens = history.lens
        groups = history.groups(None)
        self.tint = groups[0].tint
        if style == "Vinyl":
            queue = tracks(history, None)
            edges = list(accumulate((t.seconds for t in queue), initial=0))
            self.disc = artwork(556, 1, queue, [n / edges[-1] for n in edges])
            self.width = max(queue, key=lambda t: t.seconds).petal_width
        elif style == "Bloom":
            events = moments(history, None, groups)
            self.flowers = bloom.flowers_for(history, groups, events)
            for flower, (center, r) in zip(self.flowers, bloom.layout(656, 540, self.flowers)):
                flower.place(center + QPointF(32, 88), r, 1)
        else:
            size = QSize(592, 524)
            self.regions = glass.regions(groups, size, history.bins[0]["start"])
            self.glass = glass.window(size, 1, self.regions, groups)
            self.panes = [
                (pane, app.tint, i / len(history.bins))
                for app in groups for i, pane in self.regions[app.index].pieces.items()
            ]

    def bouquet(self, p, angle):
        for f in self.flowers:
            root = QPointF(360 + (f.center.x() - 360) * 0.19, 628)
            stem(p, root, f.center, f.radius, f.app.tint, f.phase, 1)
        for f in reversed(self.flowers):
            p.save()
            p.translate(f.center)
            p.rotate(3 * sin(angle + f.phase))
            scale = 0.97 + 0.03 * cos(angle + f.phase)
            p.scale(scale, scale)
            f.petals(p, len(f.ids), ())
            p.drawPixmap(QPointF(-f.core_offset, -f.core_offset), f.core)
            p.restore()

    def window(self, p, t):
        p.save()
        p.translate(64, 98)
        box = QRectF(self.glass.rect())
        path = QPainterPath()
        path.addRoundedRect(box, 24, 24)
        p.setClipPath(path)
        p.drawPixmap(0, 0, self.glass)
        for pane, tint, start in self.panes:
            # Light follows recorded bins, including the space between visits.
            strength = (0.5 + 0.5 * cos(tau * (t - start))) ** 24
            if strength > 0.02:
                glass.illuminate(p, pane, tint, strength)
        glass.sweep(p, box, t)
        p.restore()

    def frame(self, t):
        image = QImage(SIDE, SIDE, QImage.Format.Format_RGB32)
        image.fill(QColor(ink.base))
        p = QPainter(image)
        try:
            p.setRenderHint(QPainter.RenderHint.Antialiasing)
            p.setRenderHint(QPainter.RenderHint.SmoothPixmapTransform)
            center = QPointF(360, 360)
            glow(p, center, 440, self.tint, 38)
            if self.style == "Vinyl":
                draw_record(p, center, 278, self.disc, 360 * t,
                            0.5 - 0.5 * cos(tau * t), self.tint, self.width, None)
            elif self.style == "Bloom":
                self.bouquet(p, tau * t)
            else:
                self.window(p, t)
            p.setPen(QColor(ink.text))
            p.setFont(font(32, 550, "Noto Serif"))
            p.drawText(QRectF(0, 23, SIDE, 52), Qt.AlignmentFlag.AlignCenter, "Nagori")
            p.setPen(QColor(ink.secondary))
            p.setFont(font(17, 550, MONO))
            p.drawText(QRectF(0, 645, SIDE, 48), Qt.AlignmentFlag.AlignCenter,
                       f"{self.lens}   ·   {self.style}".upper())
        finally:
            p.end()
        return image


def chunk(tag, data):
    return tag + pack("<I", len(data)) + data + (b"\0" if len(data) % 2 else b"")


def u24(n):
    return n.to_bytes(3, "little")


def encode(image):
    # Qt writes still WebP. Keep only the opaque image payload in each
    # full-size animation frame, omitting profiles and other metadata.
    buffer = QBuffer()
    buffer.open(QIODevice.OpenModeFlag.WriteOnly)
    if not image.save(buffer, "WEBP", 76):
        raise ValueError("Qt WebP support is required to save keepsakes.")
    data = bytes(buffer.data())
    pos = 12
    while pos + 8 <= len(data):
        tag = data[pos:pos + 4]
        size = int.from_bytes(data[pos + 4:pos + 8], "little")
        start = pos + 8
        if tag in (b"VP8 ", b"VP8L") and start + size <= len(data):
            return chunk(tag, data[start:start + size])
        pos = start + size + size % 2
    raise ValueError("Could not encode a WebP frame.")


def animation(card, path):
    """Yield progress between frames. Closing the generator discards the temporary file."""
    output = QSaveFile(str(path))
    if not output.open(QIODevice.OpenModeFlag.WriteOnly):
        raise OSError(output.errorString())

    def write(data):
        if output.write(data) != len(data):
            raise OSError(output.errorString())

    try:
        size = u24(SIDE - 1) * 2
        write(b"RIFF" + bytes(4) + b"WEBP")
        write(chunk(b"VP8X", b"\x02" + bytes(3) + size))
        write(chunk(b"ANIM", bytes(6)))
        header = bytes(6) + size + u24(DELAY) + b"\x02"
        for index in range(FRAMES):
            write(chunk(b"ANMF", header + encode(card.frame(index / FRAMES))))
            yield index + 1
        length = output.pos() - 8
        if not output.seek(4):
            raise OSError(output.errorString())
        write(pack("<I", length))
        if not output.commit():
            raise OSError(output.errorString())
    finally:
        if output.isOpen():
            output.cancelWriting()


class ExportDialog(QDialog):
    def __init__(self, owner):
        super().__init__(owner)
        self.setWindowTitle("Save a keepsake")
        self.setObjectName("window")
        self.setAttribute(Qt.WidgetAttribute.WA_DeleteOnClose)
        self.history = None
        self.job = None
        self.request = Request(owner)
        self.timer = QTimer(self)
        self.timer.timeout.connect(self.advance)
        self.finished.connect(self.stop)
        layout = QVBoxLayout(self)
        layout.setSpacing(10)
        self.preview = QLabel()
        self.preview.setAlignment(Qt.AlignmentFlag.AlignCenter)
        side = max(200, min(400, owner.width() - 34, owner.height() - 164))
        self.preview.setFixedSize(side, side)
        layout.addWidget(self.preview, 0, Qt.AlignmentFlag.AlignCenter)
        styles = QHBoxLayout()
        self.choices = QButtonGroup(self)
        for style in STYLES:
            button = QPushButton(style)
            button.setCheckable(True)
            button.setAutoDefault(False)
            button.setStyleSheet(f"QPushButton:checked {{background:{ink.selection};color:{ink.text}}}")
            self.choices.addButton(button)
            styles.addWidget(button)
        default = {"Bloom": 1, "Mosaic": 2}.get(owner.view, 0)
        self.choices.buttons()[default].setChecked(True)
        self.choices.buttonClicked.connect(self.render)
        layout.addLayout(styles)
        self.status = QLabel("Loading the recorded day…")
        self.status.setTextFormat(Qt.TextFormat.PlainText)
        self.status.setFont(font(12))
        self.status.setAlignment(Qt.AlignmentFlag.AlignCenter)
        self.status.setWordWrap(True)
        self.status.setMinimumHeight(38)
        layout.addWidget(self.status)
        actions = QHBoxLayout()
        close = QPushButton("Cancel")
        close.clicked.connect(self.reject)
        self.save = QPushButton("Save animation…")
        self.save.setDefault(True)
        self.save.setStyleSheet(f"QPushButton:enabled {{background:{ink.colors[0]};color:{ink.base}}}")
        self.save.clicked.connect(self.choose)
        actions.addWidget(close)
        actions.addStretch()
        actions.addWidget(self.save)
        layout.addLayout(actions)
        self.controls(False)
        if owner.view == "Memories":
            day = date.fromisoformat(owner.album.stories[owner.album.index]["day"])
            self.request.start(day, day, self.loaded)
        else:
            self.history = owner.history
            self.render()

    def controls(self, enabled):
        for button in self.choices.buttons():
            button.setEnabled(enabled)
        self.save.setEnabled(enabled)

    def loaded(self, raw):
        try:
            self.history = History(json.loads(raw), "Day")
            if not self.history.total:
                raise ValueError()
        except (ValueError, KeyError, IndexError, TypeError, AttributeError):
            self.status.setText("The recorded day is unavailable. Close and try another memory.")
            return
        self.render()

    def render(self):
        self.card = Postcard(self.history, self.choices.checkedButton().text())
        frame = self.card.frame(0.4)
        self.preview.setPixmap(QPixmap.fromImage(frame).scaled(
            self.preview.size(), Qt.AspectRatioMode.KeepAspectRatio,
            Qt.TransformationMode.SmoothTransformation,
        ))
        self.status.setText("5-second loop  ·  720 × 720 WebP\nApp names, sites and dates stay private.")
        self.controls(True)

    def choose(self):
        slug = self.card.style.lower().replace(" ", "-")
        path, _ = QFileDialog.getSaveFileName(
            self, "Save animation", f"nagori-{slug}.webp", "Animated WebP (*.webp)"
        )
        if not path:
            return
        if not path.lower().endswith(".webp"):
            self.status.setText("Choose a filename ending in .webp.")
            return
        self.controls(False)
        self.job = animation(self.card, path)
        self.timer.start(1)

    def advance(self):
        try:
            done = next(self.job)
            self.status.setText(f"Saving animation…  {done * 100 // FRAMES}%")
            return
        except StopIteration:
            self.status.setText("Animation saved.")
        except (OSError, ValueError) as error:
            self.status.setText(str(error))
        self.timer.stop()
        self.job = None
        self.controls(True)

    def stop(self):
        self.request.stop()
        self.timer.stop()
        if self.job:
            self.job.close()
            self.job = None
