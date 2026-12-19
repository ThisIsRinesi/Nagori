"""Optional local wallpaper palettes. No wallpaper daemon or shell commands required."""

import colorsys
from functools import lru_cache
import json
import os
from pathlib import Path
import re

try:
    import tomllib
except ImportError:  # Python 3.10 can still read JSON palettes.
    tomllib = None

from PySide6.QtCore import Qt
from PySide6.QtGui import QFont, QColor, QRadialGradient

MONO = "Adwaita Mono"
DEFAULT = (
    "Nagori",
    "#14131c",
    "#f6f1ed",
    "#aaa7ba",
    (
        "#ff8053",
        "#a69aff",
        "#f5d663",
        "#6cdbec",
        "#f484b6",
        "#c2e680",
        "#6695ff",
        "#bbb7ca",
    ),
)


def font(px, weight=500, family="Adwaita Sans"):
    face = QFont(family)
    face.setPixelSize(px)
    face.setWeight(QFont.Weight(weight))
    return face


def valid(color):
    return isinstance(color, str) and re.fullmatch(r"#[0-9a-fA-F]{6}", color)


def rgb(color):
    return tuple(int(color[i : i + 2], 16) for i in (1, 3, 5))


def hex_color(channels):
    return "#" + "".join(f"{round(v):02x}" for v in channels)


def mix(a, b, f):
    return hex_color(x + (y - x) * f for x, y in zip(rgb(a), rgb(b)))


def alpha(color, opacity):
    value = QColor(color)
    value.setAlpha(opacity)
    return value


def glow(p, at, radius, tint, power):
    light = QRadialGradient(at, radius)
    light.setColorAt(0, alpha(tint, power))
    light.setColorAt(0.44, alpha(tint, power // 3))
    light.setColorAt(1, alpha(tint, 0))
    p.setPen(Qt.PenStyle.NoPen)
    p.setBrush(light)
    p.drawEllipse(at, radius, radius)


def luminance(color):
    def linear(c):
        return c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4

    return sum(
        w * linear(x / 255) for x, w in zip(rgb(color), (0.2126, 0.7152, 0.0722))
    )


def contrast(a, b):
    low, high = sorted((luminance(a), luminance(b)))
    return (high + 0.05) / (low + 0.05)


def readable(color, bg):
    end = "#ffffff" if luminance(bg) < 0.179 else "#000000"
    for i in range(21):
        value = mix(color, end, i / 20)
        if contrast(value, bg) >= 4.5:
            return value
    return end


@lru_cache(maxsize=64)
def lit_tint(color):
    """The glass and vinyl have dark backings even on light wallpapers."""
    return readable(color, "#14101e")


def make_palette(name, bg, fg, candidates):
    if not valid(bg):
        return None
    accents = [c for c in candidates if valid(c) and c.lower() != bg.lower()]
    if not accents:
        return None
    # Midtone backgrounds leave very little room for distinct readable hues.
    if 0.08 < luminance(bg) < 0.36:
        bg = mix(bg, "#000000" if luminance(bg) < 0.179 else "#ffffff", 0.4)
    text = readable(fg if valid(fg) else DEFAULT[2], bg)
    muted = readable(mix(bg, text, 0.65), bg)
    # Prefer real accents. Reserve the last slot for the aggregate group.
    chosen = []

    def distance(color):
        return min(
            (sum((x - y) ** 2 for x, y in zip(rgb(color), rgb(c))) for c in chosen),
            default=float("inf"),
        )

    def add(color):
        color = readable(color, bg)
        if distance(color) > 50**2:
            chosen.append(color)

    for accent in accents:
        add(accent)
        if len(chosen) == 7:
            break
    hue = colorsys.rgb_to_hsv(*rgb(accents[0]))[0]
    for i in range(1, 65):
        if len(chosen) == 7:
            break
        add(
            hex_color(
                255 * v
                for v in colorsys.hsv_to_rgb(
                    (hue + i * 0.618034) % 1, 0.56 if i <= 24 else 0.85, 0.94
                )
            )
        )
    if len(chosen) < 7:
        return None
    neutral = mix(muted, text, 0.35)
    if distance(neutral) < 50**2:
        extreme = "#ffffff" if luminance(bg) < 0.179 else "#000000"
        neutral = max((muted, text, readable(bg, bg), extreme), key=distance)
    return name, bg, text, muted, (*chosen, neutral)


def sources():
    def xdg(key, path):
        return Path(os.environ.get("XDG_" + key + "_HOME") or Path.home() / path)

    cache = xdg("CACHE", ".cache")
    return [
        ("Wallpaper", cache / "skwd-wall-v2/colors.json"),
        ("Omarchy", xdg("STATE", ".local/state") / "omarchy/current/theme/colors.toml"),
        ("Omarchy", xdg("CONFIG", ".config") / "omarchy/current/theme/colors.toml"),
        ("Pywal", cache / "wal/colors.json"),
    ]


def read_file(path):
    if not path.is_file() or path.stat().st_size > 131072:
        return {}
    data = path.read_text(encoding="utf-8")
    if path.suffix == ".toml":
        return tomllib.loads(data) if tomllib else {}
    return json.loads(data)


def detect(paths=None):
    for name, path in sources() if paths is None else paths:
        try:
            data = read_file(path)
            if not isinstance(data, dict) or not data:
                continue
            if name == "Wallpaper":
                accents = [data.get("primary"), data.get("tertiary")]
                try:
                    scheme = read_file(path.with_name("scheme.json")).get("base16", {})
                    if scheme.get("base0D") == data.get("primary"):
                        accents.extend(scheme.get("base0" + key) for key in "C8BEAF9")
                except (OSError, ValueError, AttributeError, RecursionError):
                    pass
                palette = make_palette(
                    name, data.get("background"), data.get("surfaceText"), accents
                )
            else:
                special = data.get("special", data)
                colors = data.get("colors", data)
                accents = [special.get("accent")] + [
                    colors.get(f"color{i}")
                    for i in (4, 2, 1, 5, 6, 3, 12, 10, 9, 13, 14, 11)
                ]
                palette = make_palette(
                    name, special.get("background"), special.get("foreground"), accents
                )
            if palette:
                return palette
        except (OSError, ValueError, AttributeError, RecursionError):
            continue
    return DEFAULT


class Palette:
    def __init__(self):
        self.apply(DEFAULT)

    def apply(self, palette):
        self.current = palette
        self.source, self.base, self.text, self.muted, self.colors = palette
        self.panel = mix(self.base, self.text, 0.07)
        self.line = mix(self.base, self.text, 0.18)
        self.guide = mix(self.base, self.text, 0.37)
        self.subtle = mix(self.base, self.text, 0.045)
        self.hover = mix(self.base, self.text, 0.11)
        self.selection = mix(self.panel, self.colors[0], 0.22)
        self.secondary = mix(self.muted, self.text, 0.46)


ink = Palette()
