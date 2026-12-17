"""Offscreen tests. Never open the user's files."""

import json
from datetime import date, timedelta
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
from unittest import TestCase, main
from unittest.mock import patch

from PySide6.QtWidgets import QApplication, QWidget
from PySide6.QtTest import QTest
from PySide6.QtCore import Qt, QElapsedTimer, QPointF, QRectF, QVariantAnimation

from history import period, History
from replay import Replay, tracks
from timeline import Times
from main import Window, VIEWS
from connections import ports, layout
from bloom import Bloom
from sky import NightSky
from views import split_tiles, ridge, share
from motion import Changeover, Selector, Metric
from theme import DEFAULT, contrast, detect, font, ink, tomllib


class DesktopTests(TestCase):
    @classmethod
    def setUpClass(cls):
        cls.app = QApplication([])
        cls.app.setStyle("Fusion")

    def test_navigation(self):
        last = date(2024, 3, 1)
        for name, days in (("Day", 1), ("Week", 7), ("Month", 30), ("Year", 365)):
            start, end = period(name, 0, last)
            prev, through = period(name, -1, last)
            self.assertEqual(through + timedelta(days=1), start)
            self.assertEqual(end, last)
            self.assertEqual((end - prev).days + 1, days * 2)

    @staticmethod
    def focus_report(start, a, b, observed):
        bins = [
            dict(start=start + i * 600, end=start + (i + 1) * 600, observed=n)
            for i, n in enumerate(observed)
        ]
        return History(
            dict(
                tracker="unknown",
                background_audio=0,
                bins=bins,
                apps=[
                    dict(key=str(j), label=str(j), focus=row, open=sum(row))
                    for j, row in enumerate((a, b))
                ],
                switches=[],
            ),
            "Day",
        )

    def test_visit_order_and_highlights(self):
        h = self.focus_report(1737460800, [30, 0, 200], [0, 500, 0], [600, 600, 600])
        self.assertEqual([t.app.index for t in tracks(h, None)], [0, 1, 0])
        h.visits = [
            (0, 1737460800, 1737460830),
            (1, 1737461400, 1737461900),
            (0, 1737462000, 1737462200),
        ]
        self.assertEqual([t.seconds for t in tracks(h, h.by_id[0])], [30, 200])
        player = Replay()
        self.addCleanup(player.close)
        player.motion(True)
        player.display(h, None)
        player.resize(740, 400)
        player.show()
        QTest.qWait(20)
        self.assertFalse(player.clock.isActive())
        start = (player.center - QPointF(player.r * 0.91, 0)).toPoint()
        end = (player.center - QPointF(player.r * 0.42, 0)).toPoint()
        QTest.mousePress(player, Qt.MouseButton.LeftButton, pos=start)
        QTest.mouseMove(player, end)
        QTest.mouseRelease(player, Qt.MouseButton.LeftButton, pos=end)
        self.assertEqual(player.index, 2)
        self.assertIsNone(player.drag)
        player.seek(0.25)
        self.assertEqual(player.index, 1)
        player.change(-1)
        self.assertEqual(player.index, 0)
        player.motion(False)
        self.assertTrue(player.clock.isActive())
        player.jump(2)
        player.display(h, None, False)
        self.assertEqual(player.index, 2)
        player.hide()
        self.assertFalse(player.clock.isActive())

    def test_stream_retargeting(self):
        h = self.focus_report(1737460800, [0, 120, 60], [120, 0, 60], [600, 600, 600])
        timeline = Times()
        timeline.display(h, None)
        self.assertEqual(
            [sum(column) for column in zip(*timeline.heights().values())], [1, 1, 1]
        )
        timeline.display(h, h.apps[0], True)
        timeline.grow.setCurrentTime(125)
        before = timeline.heights()
        timeline.display(h, None, True)
        self.assertEqual(before, timeline.heights())
        timeline.grow.setCurrentTime(timeline.grow.duration())
        self.assertFalse(timeline.prior)
        self.assertFalse(timeline.grab().isNull())
        timeline.settle()

    def test_each_view_morphs_and_can_be_interrupted(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            args = SimpleNamespace(
                period="Day",
                view="Replay",
                builtin_colors=True,
                zen_sites=False,
                date=None,
                reduce_motion=False,
                backend=root / "report",
                database=root / "missing.db",
                config=root / "absent.toml",
            )
            report = dict(
                tracker="unknown",
                background_audio=0,
                switches=[[0, 1, 1]],
                bins=[dict(start=100, end=700, observed=600)],
                apps=[
                    dict(key=str(i), label=str(i), open=400, focus=[100])
                    for i in range(2)
                ],
                visits=[[0, 100, 200], [1, 200, 300]],
            )
            args.backend.write_text("#!/bin/sh\necho '" + json.dumps(report) + "'\n")
            args.backend.chmod(0o700)
            w = Window(args)
            self.addCleanup(w.close)
            w.show()
            self.wait_for_report(w)
            w.change_motion(False)
            for size in [(360, 620), (1200, 710)]:
                w.resize(*size)
                QTest.qWait(25)
                position = w.selector.geometry()
                for name in VIEWS:
                    w.choose_view(name)
                    self.assertEqual(w.selector.geometry(), position)
                    self.assertEqual(len(w.transition.shapes), 2)
                    w.transition.run.setCurrentTime(275)
                    self.assertFalse(w.transition.grab().isNull())
                    w.transition.run.setCurrentTime(w.transition.run.duration())
                    self.assertIsNone(w.transition.after)
                    self.assertFalse(w.transition.isVisible())
                w.choose_view("Connections")
                w.choose_view("Mosaic")
                self.assertTrue(w.transition.isVisible())
                self.assertFalse(w.transition.shapes)
                w.change_motion(True)
                self.assertFalse(w.transition.isVisible())
                self.assertFalse(w.player.clock.isActive())
                self.assertEqual(
                    w.caption.shift.state(), QVariantAnimation.State.Stopped
                )
                w.graph.highlight(1)
                self.assertEqual(w.times.spot, 1)
                self.assertEqual(w.times.focus.state(), QVariantAnimation.State.Stopped)
                w.choose_view("Replay")
                self.assertFalse(w.player.clock.isActive())
                w.change_motion(False)

            # A cached picture of the empty garden used to flash just before
            # the overlay vanished. Freeze ambient movement to compare pixels.
            for source in VIEWS:
                if source == "Bloom":
                    continue
                with (
                    self.subTest(source=source),
                    patch("bloom.monotonic", return_value=100),
                ):
                    w.choose_view(source)
                    w.transition.finish()
                    w.choose_view("Bloom")
                    overlay = w.transition
                    overlay.run.pause()
                    last = overlay.run.duration() - 1
                    self.assertFalse(
                        overlay.testAttribute(Qt.WidgetAttribute.WA_OpaquePaintEvent)
                    )
                    self.assertIsNone(overlay.after)
                    w.graph.elapsed = last / 1000
                    overlay.run.setCurrentTime(last)
                    before = w.stage.grab().toImage()
                    overlay.finish()
                    self.assertEqual(before, w.stage.grab().toImage())
                    self.assertIsNone(overlay.growth)
            w.choose_view("Replay")
            w.transition.finish()
            w.choose_view("Bloom")
            QTest.keyClick(w, Qt.Key.Key_Right)
            self.assertEqual(w.graph.shown, 1)
            w.change_motion(True)
            self.assertEqual(w.graph.shown, 1)
            w.transition.finish()
            self.assertFalse(w.graph.clock.isActive())
            right = QPointF(w.times.width() * 0.9, 20).toPoint()
            left = QPointF(w.times.width() * 0.08, 20).toPoint()
            QTest.mousePress(w.times, Qt.MouseButton.LeftButton, pos=right)
            self.assertEqual(w.graph.shown, 2)
            QTest.mouseMove(w.times, left)
            QTest.mouseRelease(w.times, Qt.MouseButton.LeftButton, pos=left)
            self.assertEqual(w.graph.shown, 1)
            w.graph.highlight(1)
            w.anchor = date.today() - timedelta(days=1)
            w.refresh_current()
            self.wait_for_report(w)
            self.assertEqual(w.anchor, date.today())

    def test_zen_site_toggle_and_unknown_open_duration(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            args = SimpleNamespace(
                period="Day",
                view="Replay",
                builtin_colors=True,
                zen_sites=False,
                date=None,
                reduce_motion=True,
                backend=root / "report",
                database=root / "missing.db",
                config=root / "absent.toml",
            )
            base = dict(
                tracker="unknown",
                background_audio=0,
                switches=[],
                bins=[dict(start=100, end=700, observed=600)],
            )
            grouped = dict(
                base,
                apps=[dict(key="zen", label="Zen Browser", open=500, focus=[300])],
                visits=[[0, 100, 400]],
            )
            split = dict(
                base,
                zen_sites="split",
                apps=[
                    dict(
                        key="zen-site:one.example",
                        label="one.example",
                        open=None,
                        focus=[90],
                    ),
                    dict(
                        key="zen-site:two.example",
                        label="two.example",
                        open=None,
                        focus=[210],
                    ),
                ],
                switches=[[0, 1, 1]],
                visits=[[0, 100, 190], [1, 190, 400]],
            )
            args.backend.write_text(
                '#!/bin/sh\ncase " $* " in\n'
                f"  *' --zen-sites '*) echo '{json.dumps(split)}' ;;\n"
                f"  *) echo '{json.dumps(grouped)}' ;;\nesac\n"
            )
            args.backend.chmod(0o700)
            w = Window(args)
            self.addCleanup(w.close)
            w.show()
            self.wait_for_report(w)
            self.assertEqual(w.player.track.app.key, "zen")
            w.player.jump(0, 0.5)
            QTest.keyClick(w, Qt.Key.Key_Z)
            self.wait_for_report(w)
            self.assertEqual(w.player.track.app.name, "two.example")
            self.assertEqual(w.history.total, 300)
            w.pick(1)
            w.choose_view("Night Sky")
            self.assertIn("Open time unavailable", w.scope.toolTip())
            self.assertEqual(len(w.graph.events), 1)
            w.choose_view("Bloom")
            self.assertEqual(w.graph.events[0].app.name, "two.example")
            self.assertIsNone(w.picked.opened)
            self.assertFalse(w.grab().isNull())
            w.toggle_zen(False)
            self.wait_for_report(w)
            self.assertIsNone(w.picked)
            self.assertEqual(w.history.apps[0].opened, 500)

    def test_palette_sources_and_fallback(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            wall = root / "colors.json"
            theme = root / "colors.toml"
            wal = root / "wal.json"
            paths = [("Wallpaper", wall), ("Omarchy", theme), ("Pywal", wal)]
            self.assertEqual(detect(paths), DEFAULT)
            wall.write_text("{")
            theme.write_text('background = "bad"\naccent = "#aaaaaa"')
            wal.write_text(
                json.dumps(
                    {
                        "special": {"background": "#ffffff", "foreground": "#eeeeee"},
                        "colors": {"color4": "#aaaaaa", "color2": "#aaaaaa"},
                    }
                )
            )
            source, base, text, muted, colors = detect(paths)
            self.assertEqual(source, "Pywal")
            self.assertEqual(len(set(colors)), 8)
            for color in (text, muted, *colors):
                self.assertGreaterEqual(contrast(base, color), 4.5)
            theme.write_text('background = "#18120d"\naccent = "#feb95f"')
            if tomllib:
                self.assertEqual(detect(paths)[0], "Omarchy")
            wall.write_text('{"background":"#18120d","primary":"#feb95f"}')
            (root / "scheme.json").write_text('{"base16":null}')
            palette = detect(paths)
            self.assertEqual(palette[0], "Wallpaper")
            self.assertEqual(palette[-1][0], "#feb95f")
            wall.write_bytes(b"\xff")
            theme.write_text("invalid")
            wal.write_text('{"colors":[]}')
            self.assertEqual(detect(paths), DEFAULT)

    def test_constellations_follow_visits_and_intervals(self):
        h = self.focus_report(100, [90, 0, 30], [45, 0, 15], [600, 0, 600])
        h.visits = [(0, 100, 190), (1, 190, 235), (0, 1300, 1330), (1, 1330, 1345)]
        sky = NightSky()
        self.addCleanup(sky.close)
        sky.display(h, None, False)
        sky.show()
        self.assertTrue(sky.clock.isActive())
        for width in (320, 1000):
            sky.resize(width, 360)
            self.assertFalse(sky.grab().isNull())
            self.assertEqual(len(sky.positions), len(h.visits))
            for i, point in enumerate(sky.positions):
                sky.point_at(point)
                self.assertEqual(sky.hover, h.visits[i][0])
                self.assertEqual(sky.bin, 0 if i < 2 else 2)
                self.assertFalse(sky.clock.isActive())
            sky.point_at(None)
            self.assertTrue(sky.clock.isActive())
        sky.motion(True)
        self.assertFalse(sky.clock.isActive())
        sky.display(h, h.by_id[1])
        self.assertEqual([t.seconds for t in sky.events], [45, 15])
        self.assertFalse(sky.grab().isNull())
        h.visits = []
        h.lens = "Week"
        sky.display(h, None)
        self.assertEqual([t.index for t in sky.events], [0, 0, 2, 2])
        self.assertEqual(sum(t.seconds for t in sky.events), h.total)

    def test_bloom_seek_selection_and_summary(self):
        h = self.focus_report(100, [90, 0, 30], [45, 0, 0], [600, 0, 600])
        h.visits = [(0, 100, 190), (1, 190, 235), (0, 1300, 1330)]
        bloom = Bloom()
        self.addCleanup(bloom.close)
        bloom.resize(800, 420)
        bloom.motion(True)
        bloom.display(h, None)
        bloom.show()
        self.assertFalse(bloom.clock.isActive())
        self.assertEqual(bloom.shown, 3)
        self.assertFalse(bloom.grab().isNull())
        self.assertEqual(bloom.open_counts, {0: 2, 1: 1})
        long, short = bloom.flowers[0].spec
        self.assertGreater(long[1], short[1])
        f = bloom.flowers[0]
        point = bloom.transforms[0].map(f.paths[0].boundingRect().center())
        self.assertEqual(bloom.find(point), (0, 0))
        selected = []
        bloom.pick.connect(selected.append)
        QTest.mouseClick(bloom, Qt.MouseButton.LeftButton, pos=point.toPoint())
        self.assertEqual(selected, [0])
        markers = []
        bloom.playhead.connect(markers.append)
        bloom.seek(1.5)
        self.assertEqual(bloom.shown, 2)
        self.assertEqual(markers[-1], 1.5)
        bloom.seek(0.12)
        self.assertFalse(bloom.grab().isNull())
        self.assertEqual(bloom.open_counts, {0: 1, 1: 0})
        bloom.change(1)
        self.assertAlmostEqual(markers[-1], 90 / 600)
        bloom.display(h, h.by_id[0], False)
        self.assertEqual(len(bloom.flowers), 1)
        self.assertEqual(bloom.shown, 1)
        h.visits = []
        h.lens = "Week"
        bloom.display(h, None)
        self.assertEqual([t.index for t in bloom.events], [0, 0, 2])
        self.assertEqual(bloom.starts[0], bloom.starts[1])
        self.assertEqual(sum(t.seconds for t in bloom.events), h.total)
        self.assertFalse(bloom.grab().isNull())

    def test_bloom_growth_pauses_and_stops(self):
        h = self.focus_report(100, [90, 0, 30], [45, 0, 0], [600, 0, 600])
        bloom = Bloom()
        self.addCleanup(bloom.close)
        bloom.display(h, None)
        bloom.show()
        self.assertTrue(bloom.clock.isActive())
        self.assertTrue(bloom.playing)
        bloom.elapsed = bloom.starts[0] + 0.3
        bloom.tick()
        self.assertEqual(bloom.shown, 2)
        self.assertFalse(bloom.grab().isNull())
        bloom.toggle()
        elapsed = bloom.elapsed
        bloom.tick()
        self.assertEqual(elapsed, bloom.elapsed)
        bloom.toggle()
        self.assertEqual(elapsed, bloom.elapsed)
        bloom.motion(True)
        self.assertFalse(bloom.clock.isActive())
        self.assertFalse(bloom.playing)
        self.assertEqual(bloom.shown, len(bloom.events))
        bloom.motion(False)
        bloom.toggle()
        self.assertEqual(bloom.shown, 0)
        bloom.hide()
        self.assertFalse(bloom.clock.isActive())

    def test_interrupted_changeover_releases_frames(self):
        page = QWidget()
        page.resize(360, 240)
        self.addCleanup(page.close)
        overlay = Changeover(page)
        page.show()
        QTest.qWait(10)

        def band(y):
            return {
                1: (
                    "#ff8053",
                    [(QPointF(x, y), QPointF(x, y + 20)) for x in (10, 180, 350)],
                )
            }

        overlay.capture()
        overlay.morph(band(10), band(150))
        overlay.run.setCurrentTime(220)
        self.assertTrue(overlay.isVisible())
        self.assertFalse(overlay.grab().isNull())
        overlay.capture()
        overlay.fade(180)
        overlay.run.setCurrentTime(180)
        self.assertFalse(overlay.isVisible())
        self.assertIsNone(overlay.before)
        self.assertIsNone(overlay.after)
        self.assertFalse(overlay.shapes)
        overlay.hold()
        overlay.finish()
        self.assertFalse(overlay.waiting)
        self.assertEqual(overlay.wake.state(), QVariantAnimation.State.Stopped)

    def test_selector_retargets_from_its_visible_position(self):
        selector = Selector()
        first, second = QWidget(selector), QWidget(selector)
        first.setGeometry(0, 0, 90, 30)
        second.setGeometry(90, 0, 65, 30)
        selector.select(first, False)
        selector.select(second, True)
        selector.glide.setCurrentTime(85)
        midway = selector.position()
        self.assertTrue(0 < midway.x() < 90)
        selector.select(first, True)
        self.assertEqual(selector.position(), midway)
        selector.select(second, False)
        self.assertEqual(selector.position(), QRectF(second.geometry()))

    def test_metric_publishes_final_value_immediately(self):
        metric = Metric()
        metric.setFont(font(34))
        metric.resize(160, 48)
        metric.set_value("2h 14m", False)
        metric.set_value("58m", True)
        metric.roll.setCurrentTime(110)
        self.assertEqual(metric.text(), "58m")
        self.assertFalse(metric.grab().isNull())
        metric.set_value("59m", False)
        self.assertEqual(metric.roll.state(), QVariantAnimation.State.Stopped)

    def test_mosaic_partitions_the_canvas_by_time(self):
        weights = [1000, 120, 75, 3, 1]
        items = [SimpleNamespace(seconds=v) for v in weights]
        for w, h in ((320, 620), (1366, 480)):
            bounds = QRectF(0, 0, w, h)
            tiles = list(split_tiles(items, bounds))
            self.assertEqual([item for item, _ in tiles], items)
            for i, (item, rect) in enumerate(tiles):
                self.assertAlmostEqual(
                    rect.width() * rect.height() / (w * h), item.seconds / sum(weights)
                )
                for _, other in tiles[:i]:
                    self.assertFalse(rect.intersects(other))
        self.assertEqual(share(1, 1000), "<1%")
        self.assertEqual(share(999, 1000), ">99%")
        self.assertEqual(share(1000, 1000), "100%")

    def test_rhythm_preserves_bin_centres(self):
        heights = [120, 0, 42, 78]
        line = ridge(heights, 40, 12)
        for i, height in enumerate(heights):
            centre = line.elementAt(3 * (i + 1))
            self.assertEqual((centre.x, centre.y), (46 + 12 * i, -height))

    def test_arcs_and_handoffs(self):
        groups = [
            SimpleNamespace(index=i, seconds=value)
            for i, value in enumerate([120, 60, 20])
        ]
        angles = layout(groups)
        spans, counts = ports(angles, {(0, 1): 3, (1, 0): 1, (0, 2): 2})

        def length(span):
            return span[1] - span[0]

        self.assertAlmostEqual(length(angles[0]), 2 * length(angles[1]))
        self.assertEqual(counts, {(0, 1): 4, (0, 2): 2})
        self.assertAlmostEqual(length(spans[0, 1]), 2 * length(spans[0, 2]))
        self.assertAlmostEqual(
            length(spans[0, 1]) + length(spans[0, 2]), length(angles[0])
        )

    def wait_for_report(self, window):
        clock = QElapsedTimer()
        clock.start()
        while window.reader and clock.elapsed() < 5000:
            QTest.qWait(10)
        self.assertIsNone(window.reader)
        QTest.qWait(30)

    def test_missing_database_and_empty_history(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            args = SimpleNamespace(
                period="Day",
                view="Connections",
                builtin_colors=True,
                zen_sites=False,
                date=None,
                reduce_motion=True,
                backend=Path(__file__).resolve().parents[1] / "target/debug/nagori",
                database=root / "missing.db",
                config=root / "absent.toml",
            )
            self.assertTrue(args.backend.is_file())
            window = Window(args)
            self.addCleanup(window.close)
            window.show()
            self.wait_for_report(window)
            self.assertIn("No activity database", window.notice.text())
            self.assertTrue(window.refresh.isActive())
            window.refresh_current()
            self.assertIsNone(window.reader)
            self.assertFalse(args.database.exists())
            self.assertFalse(args.config.exists())
            wall = root / "colors.json"
            with patch("theme.sources", return_value=[("Wallpaper", wall)]):
                window.toggle_colors(True)
                self.assertEqual(ink.current, DEFAULT)
                wall.write_text('{"background":"#121410","primary":"#add193"}')
                window.check_palette()
                self.assertEqual(ink.colors[0], "#add193")
                wall.unlink()
                window.check_palette()
                self.assertEqual(ink.current, DEFAULT)
                window.toggle_colors(False)
                self.assertFalse(window.color_timer.isActive())
            # Exercise the empty report state over the same process boundary.
            args.backend = root / "empty"
            report = dict(
                tracker="unknown", background_audio=0, apps=[], switches=[], bins=[]
            )
            args.backend.write_text("#!/bin/sh\necho '" + json.dumps(report) + "'\n")
            args.backend.chmod(0o700)
            args.database.touch()
            window.refresh_current()
            self.wait_for_report(window)
            self.assertFalse(window.waiting_for_database)
            self.assertEqual(window.notice.text(), "No tracking coverage")
            self.assertFalse(window.content.isVisible())
            self.assertFalse(window.graph.clock.isActive())
            for width, height in [(320, 220), (385, 580), (840, 480), (1366, 730)]:
                window.resize(width, height)
                QTest.qWait(20)
                self.assertLessEqual(
                    window.page.width(), window.scroll.viewport().width()
                )
                self.assertLess(
                    window.date_text.geometry().right(), window.next.geometry().left()
                )
                self.assertLess(
                    window.next.geometry().right(), window.lenses.geometry().left()
                )
                self.assertFalse(window.grab().isNull())


if __name__ == "__main__":
    main()
