"""A stained-glass treemap. The leading separates apps and the facets measure time."""

from bisect import bisect_left
from itertools import accumulate
from math import atan2, cos, sin, pi, sqrt
from random import Random
from zlib import crc32

from PySide6.QtCore import QPointF, QRectF, Qt
from PySide6.QtGui import (
    QColor, QLinearGradient, QPainter, QPainterPath, QPen, QPixmap,
    QPolygonF, QRadialGradient,
)

from theme import alpha, mix, glow, lit_tint, font, MONO


def area(poly):
    total = 0
    u, v = poly[-1]
    for x, y in poly:
        total += u * y - v * x
        u, v = x, y
    return total / 2


def clip(poly, dx, dy, offset):
    """Keep the half plane whose projection onto (dx, dy) is below offset."""
    result = []
    u, v = poly[-1]
    last = dx * u + dy * v - offset
    for x, y in poly:
        current = dx * x + dy * y - offset
        if (last > 0) != (current > 0):
            t = last / (last - current)
            result.append((u + t * (x - u), v + t * (y - v)))
        if current <= 0:
            result.append((x, y))
        u, v, last = x, y, current
    return result


def partition(edges, boundary, seed=130, *, panels=False):
    """Split a convex region proportionally at cumulative duration boundaries."""
    rng = Random(seed)

    def divide(poly, first, end):
        if end == first + 1:
            yield poly
            return
        middle = (edges[first] + edges[end]) / 2
        cut = bisect_left(edges, middle, first + 1, end)
        if cut == end or (
            cut > first + 1 and middle - edges[cut - 1] < edges[cut] - middle
        ):
            cut -= 1
        target = area(poly) * (edges[cut] - edges[first]) / (edges[end] - edges[first])

        # Cut across the long axis, with a little variation in the lead lines.
        cx = sum(x for x, y in poly) / len(poly)
        cy = sum(y for x, y in poly) / len(poly)
        xx = yy = xy = 0
        for x, y in poly:
            xx += (x - cx) ** 2
            yy += (y - cy) ** 2
            xy += (x - cx) * (y - cy)
        if panels:
            # Keep the large divisions close to a treemap. Taper the slant
            # at small shares so a sliver does not turn into a long spike.
            fraction = (edges[cut] - edges[first]) / (edges[end] - edges[first])
            tilt = min(0.55, 1.5 * min(fraction, 1 - fraction))
            axis = atan2(2 * xy, xx - yy) / 2
            angle = axis + tilt * rng.choice((-1, 1)) * rng.uniform(0.38, 1)
        else:
            angle = atan2(2 * xy, xx - yy) / 2 + rng.uniform(-0.53, 0.53)
        dx, dy = cos(angle), sin(angle)
        along = [x * dx + y * dy for x, y in poly]
        low, high = min(along), max(along)
        for _ in range(24):
            offset = (low + high) / 2
            left = clip(poly, dx, dy, offset)
            if area(left) < target:
                low = offset
            else:
                high = offset
        yield from divide(left, first, cut)
        yield from divide(clip(poly, -dx, -dy, -offset), cut, end)

    yield from divide(boundary, 0, len(edges) - 1)


class Pane:
    def __init__(self, poly):
        self.points = [QPointF(x, y) for x, y in poly]
        self.path = QPainterPath()
        self.path.addPolygon(QPolygonF(self.points))
        self.path.closeSubpath()
        self.box = self.path.boundingRect()
        # Area centroid, independent of the number of vertices along the rim.
        center = QPointF()
        u, v = poly[-1]
        for x, y in poly:
            center += QPointF(u + x, v + y) * (u * y - v * x)
            u, v = x, y
        self.center = center / (6 * area(poly))

    def paint(self, p, tint, rng):
        box, center = self.box, self.center
        tint = lit_tint(tint)
        # Small pieces need a finer seam and no hairline bevels.
        if min(box.width(), box.height()) < 13:
            p.fillPath(self.path, QColor(tint).darker(rng.randrange(102, 135)))
            p.setBrush(Qt.BrushStyle.NoBrush)
            p.setPen(QPen(QColor("#18121c"), 0.65))
            p.drawPath(self.path)
            return
        a, b = box.topLeft(), box.bottomRight()
        if rng.random() < 0.42:
            a, b = box.topRight(), box.bottomLeft()
        gradient = QLinearGradient(a, b)
        shade = rng.uniform(0.74, 1.0)
        for pos, light in ((0, 0.32), (0.43, 0.92), (0.75, 1), (1, 0.57)):
            gradient.setColorAt(pos, QColor(mix("#14101e", tint, shade * light)))
        p.fillPath(self.path, gradient)
        p.setPen(Qt.PenStyle.NoPen)
        for j, v in enumerate(self.points):
            u = self.points[j - 1]
            p.setBrush(alpha(rng.choice(("#ffead3", "#130821")), rng.randrange(7, 43)))
            p.drawPolygon(QPolygonF([u, center, v]))
            p.setBrush(alpha("#fff6df" if v.x() > u.x() else "#150e1e", rng.randrange(27, 94)))
            p.drawPolygon(QPolygonF([u, v, v * 0.91 + center * 0.09, u * 0.91 + center * 0.09]))
        if box.width() > 15:
            p.save()
            p.setClipPath(self.path)
            p.setBrush(Qt.BrushStyle.NoBrush)
            for k in range(9):
                top = QPointF(box.left() + rng.random() * box.width(), box.top())
                bottom = QPointF(top.x() + rng.uniform(-0.7, 0.7) * box.width(), box.bottom())
                curve = QPainterPath(top)
                curve.cubicTo(top.x(), center.y(), bottom.x(), center.y(), bottom.x(), bottom.y())
                color = alpha("#fff4dd" if k % 3 else "#21142f", rng.randrange(3, 18))
                p.setPen(QPen(color, rng.uniform(0.4, 2.6)))
                p.drawPath(curve)
            glow(p, box.topLeft() + QPointF(box.width() * 0.32, box.height() * 0.22),
                 box.width() * 0.58, "#fff6db", 49)
            p.restore()
        p.setBrush(Qt.BrushStyle.NoBrush)
        width = min(2.1, box.width() / 12, box.height() / 12)
        for color, factor in ((alpha("#eebf8f", 154), 1.4), (QColor("#18121c"), 1)):
            pen = QPen(color, width * factor)
            pen.setJoinStyle(Qt.PenJoinStyle.RoundJoin)
            p.setPen(pen)
            p.drawPath(self.path)


class Region(Pane):
    """One selectable application. Each piece of glass is one active interval."""

    def __init__(self, poly, app, seed, preview):
        super().__init__(poly)
        self.label = self.label_box()
        self.type_size = round(0.16 * sqrt(area(poly)))
        self.seed = seed ^ crc32(app.key.encode())
        amounts = app.amounts
        if preview:
            # Merge fine facets only after determining the full-size leading.
            step = max(1, (len(amounts) + 9) // 10)
            amounts = [sum(amounts[i:i + step]) for i in range(0, len(amounts), step)]
        active = {i: amount for i, amount in enumerate(amounts) if amount}
        edges = list(accumulate(active.values(), initial=0))
        pieces = partition(edges, poly, self.seed)
        self.pieces = {i: Pane(piece) for i, piece in zip(active, pieces)}

    def band(self, sx, sy, steps):
        # Sample the actual seam on both sides of each transitioning ribbon.
        points = []
        for i in range(steps + 1):
            x = self.box.left() + self.box.width() * ((i + 0.001) / (steps + 0.002))
            ys = []
            for j, b in enumerate(self.points):
                a = self.points[j - 1]
                if (a.x() < x) != (b.x() < x):
                    u = (x - a.x()) / (b.x() - a.x())
                    ys.append(a.y() + (b.y() - a.y()) * u)
            points.append((QPointF(x * sx, min(ys) * sy), QPointF(x * sx, max(ys) * sy)))
        return points

    def label_box(self):
        # Inscribe a centred rectangle within the sloping edges. Convexity
        # means fitting all four corners also fits the full text block.
        w, h = self.box.width(), self.box.height()
        if h > w * 2.8:
            h = w * 2.8
        w = min(w, h * 4)
        lo, hi = 0, 1
        for _ in range(10):
            mid = (lo + hi) / 2
            box = QRectF(0, 0, w * mid, h * mid)
            box.moveCenter(self.center)
            if self.path.contains(box):
                lo = mid
            else:
                hi = mid
        box = QRectF(0, 0, w * lo, h * lo)
        box.moveCenter(self.center)
        return box.adjusted(5, 4, -5, -4)


def regions(groups, size, seed, *, preview=False):
    # Make the leading once in a common frame so a square shelf edition
    # and a wide window keep the same neighbours. Time sets the cutting order.
    ordered = sorted(groups, key=lambda app: app.midpoint)
    frame = [(0, 0), (3, 0), (3, 2), (0, 2)]
    edges = list(accumulate((app.seconds for app in ordered), initial=0))
    regions = {}
    for app, poly in zip(ordered, partition(edges, frame, seed, panels=True)):
        scaled = [(x * size.width() / 3, y * size.height() / 2) for x, y in poly]
        regions[app.index] = Region(scaled, app, seed, preview)
    return regions


def window(size, ratio, regions, groups):
    pic = QPixmap(size * ratio)
    pic.setDevicePixelRatio(ratio)
    pic.fill(QColor("#120e1c"))
    p = QPainter(pic)
    p.setRenderHint(QPainter.RenderHint.Antialiasing)
    for app in groups:
        region = regions[app.index]
        for i, piece in region.pieces.items():
            piece.paint(p, app.tint, Random(region.seed + i))
        # Cool shadows and warm transmitted light share one source across
        # all the fragments. Keep the lettering in a quieter pool of color.
        shade = QLinearGradient(region.box.topLeft(), region.box.bottomRight())
        shade.setColorAt(0, alpha("#fff1c6", 38))
        shade.setColorAt(0.45, alpha("#221326", 5))
        shade.setColorAt(1, alpha("#110b21", 103))
        p.fillPath(region.path, shade)
        p.setBrush(Qt.BrushStyle.NoBrush)
        for color, width in ((alpha("#ffdfa7", 164), 5.5), (QColor("#18101e"), 3.6)):
            p.setPen(QPen(color, width))
            p.drawPath(region.path)
    p.end()
    return pic


def illuminate(p, pane, tint, strength):
    p.save()
    p.setOpacity(p.opacity() * strength)
    p.setClipPath(pane.path, Qt.ClipOperation.IntersectClip)
    glow(p, pane.center, max(pane.box.width(), pane.box.height()) * 0.68,
         lit_tint(tint), 95)
    p.fillPath(pane.path, alpha("#fff8e5", 26))
    p.restore()
    p.setBrush(Qt.BrushStyle.NoBrush)
    p.setPen(QPen(alpha("#fff7e5", round(235 * strength)), 2.2))
    p.drawPath(pane.path)


def sweep(p, rect, progress):
    """One broad shaft of light crosses the glass, then comes to rest."""
    width = rect.width() * 0.22
    x = -width - 0.3 * rect.height() + progress * (rect.width() + 2 * width + 0.3 * rect.height())
    light = QLinearGradient(x - width, 0, x + width, -0.6 * width)
    for offset, opacity in ((0, 0), (0.35, 18), (0.54, 52), (0.65, 21), (1, 0)):
        light.setColorAt(offset, alpha("#fff5d5", opacity))
    p.fillRect(rect, light)


def lettering(p, region, name, share, elapsed):
    """Set the inscription directly on the glass, omitting lines that cannot fit."""
    box = region.label
    w, h = box.width(), box.height()
    if min(w, h) < 15:
        return
    full = w >= 80 and h >= 84
    two = w >= 45 and h >= 42
    size = min(
        80, max(16, region.type_size), int(w * (0.35 if share == "<1%" else 0.42)),
        round(h * (0.40 if full else 0.48 if two else 0.76)),
    )
    if size < 10:
        return
    title = min(23, max(12, round(size * 0.32)))
    if not two:
        title = 0
    lines = [(share, font(size, 550, "Noto Serif"))]
    if title:
        lines.insert(0, (name, font(title, 650)))
    if full:
        lines.append((elapsed, font(min(15, max(12, round(size * 0.27))), 550, MONO)))
    gap = 4 if full else 0
    heights = [face.pixelSize() * 1.28 for _, face in lines]
    block = sum(heights) + gap * (len(lines) - 1)
    p.save()
    p.setClipPath(region.path, Qt.ClipOperation.IntersectClip)
    p.translate(region.center)
    p.save()
    p.scale(min(w * 1.15, max(65, size * 3.8)), max(43, block * 0.96))
    shade = QRadialGradient(QPointF(), 1)
    for stop, power in ((0, 190), (0.38, 150), (0.75, 43), (1, 0)):
        shade.setColorAt(stop, alpha("#0b0718", power))
    p.fillRect(QRectF(-1, -1, 2, 2), shade)
    p.restore()
    y = -block / 2
    for (word, face), height in zip(lines, heights):
        p.setFont(face)
        metrics = p.fontMetrics()
        text = metrics.elidedText(word, Qt.TextElideMode.ElideRight, int(w))
        if word == share and text != word:
            y += height + gap
            continue
        rect = QRectF(-w / 2, y, w, height)
        p.setPen(alpha("#0d0816", 205))
        p.drawText(rect.translated(0, 1.5), Qt.AlignmentFlag.AlignCenter, text)
        p.setPen(QColor("#fff9ea"))
        p.drawText(rect, Qt.AlignmentFlag.AlignCenter, text)
        if full and word == elapsed and w > metrics.horizontalAdvance(text) + 58:
            edge = metrics.horizontalAdvance(text) / 2 + 12
            p.setPen(QPen(alpha("#ffe3ae", 208), 1))
            for side in (-1, 1):
                x = side * edge
                p.drawLine(QPointF(x, rect.center().y()), QPointF(x + side * 15, rect.center().y()))
        y += height + gap
    p.restore()
