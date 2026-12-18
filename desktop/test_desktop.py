"""Offscreen tests. Never open the user's files."""

import json
from datetime import date, datetime, timedelta
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
from unittest import TestCase, main
from unittest.mock import patch

from PySide6.QtWidgets import QApplication, QWidget
from PySide6.QtTest import QTest
from PySide6.QtCore import Qt, QElapsedTimer, QPointF, QRectF, QVariantAnimation

from preferences import Preferences
from settings_panel import recording_details
from history import period, History, AppColors
from replay import Replay, tracks
from timeline import Times
from main import Window, TABS, VIEWS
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
                        label="One",
                        open=None,
                        focus=[90],
                    ),
                    dict(
                        key="zen-site:two.example",
                        label="Two",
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
            self.assertEqual(w.player.track.app.name, "Two")
            self.assertTrue(w.player.track.app.matches("two.example"))
            self.assertTrue(w.player.track.app.matches("two"))
            self.assertFalse(w.player.track.app.matches("one.example"))
            self.assertEqual(w.history.total, 300)
            w.pick(1)
            w.choose_view("Night Sky")
            self.assertIn("Open time unavailable", w.scope.toolTip())
            self.assertIn("two.example", w.scope.toolTip())
            self.assertEqual(len(w.graph.events), 1)
            w.choose_view("Bloom")
            self.assertEqual(w.graph.events[0].app.name, "Two")
            self.assertEqual(w.graph.events[0].app.key, "zen-site:two.example")
            self.assertIsNone(w.picked.opened)
            self.assertFalse(w.grab().isNull())
            inactive_player = w.player
            timeline = w.times
            w.toggle_zen(False)
            self.assertIsNot(w.player, inactive_player)
            self.assertIsNot(w.times, timeline)
            self.assertEqual(w.scope.toolTip(), "")
            self.assertFalse(w.days.cache)
            self.assertIsNone(w.transition.before)
            self.assertIsNone(w.period_change.before)
            self.wait_for_report(w)
            self.assertIsNone(w.player.history)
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

    def test_sky_flights_only_follow_direct_handoffs(self):
        h = self.focus_report(100, [90, 0, 30], [45, 0, 15], [600, 0, 600])
        h.visits = [(0, 100, 190), (1, 190, 235), (0, 1300, 1330), (1, 1330, 1345)]
        sky = NightSky()
        self.addCleanup(sky.close)
        markers = []
        sky.playhead.connect(markers.append)
        sky.display(h, None)
        self.assertTrue(sky.direct_handoff())
        sky.seek(0.075)
        self.assertAlmostEqual(sky.fraction, 0.5)
        self.assertAlmostEqual(markers[-1], 0.075)
        sky.change(1)
        self.assertAlmostEqual(markers[-1], 0.15)
        self.assertFalse(sky.direct_handoff())
        sky.seek(1.5)
        self.assertEqual(sky.index, 2)
        self.assertEqual(markers[-1], 2)
        sky.change(1)
        self.assertFalse(sky.direct_handoff())
        sky.display(h, h.by_id[0])
        self.assertFalse(sky.direct_handoff())
        h.visits = []
        sky.display(h, None)
        self.assertEqual(sky.frames, [0, 2, 4])
        self.assertFalse(sky.direct_handoff())
        sky.change(1)
        self.assertEqual(markers[-1], 2)

    def test_sky_needle_tracks_playback_and_paused_seek(self):
        w = self.viewer()
        w.change_motion(False)
        w.choose_view("Night Sky")
        sky = w.graph
        self.assertTrue(w.times.seekable)
        self.assertTrue(sky.clock.isActive())
        head = w.times.head
        QTest.qWait(100)
        self.assertGreater(w.times.head, head)
        QTest.keyClick(w, Qt.Key.Key_P)
        self.assertFalse(sky.clock.isActive())
        w.times.seek.emit(0.75)
        self.assertEqual(sky.index, 1)
        self.assertAlmostEqual(sky.fraction, 0.5)
        self.assertAlmostEqual(w.times.head, 0.75)
        QTest.keyClick(w, Qt.Key.Key_Left)
        self.assertEqual(w.times.head, 0)
        w.times.seek.emit(0.25)
        w.choose_view("Replay")
        self.assertFalse(w.player.playing)
        self.assertAlmostEqual(w.times.head, 0.25)
        w.choose_view("Night Sky")
        w.change_motion(True)
        self.assertFalse(sky.clock.isActive())
        QTest.keyClick(w, Qt.Key.Key_Right)
        self.assertAlmostEqual(w.times.head, 0.5)
        self.assertFalse(sky.clock.isActive())

    def test_sky_uses_actual_bin_lengths_across_boundaries(self):
        h = self.focus_report(100, [300, 90], [0, 0], [600, 180])
        h.bins[-1]["end"] = 880
        h.visits = [(0, 400, 790)]
        sky = NightSky()
        self.addCleanup(sky.close)
        sky.display(h, None)
        sky.seek(1.25)
        self.assertAlmostEqual(sky.fraction, 345 / 390)
        self.assertAlmostEqual(sky.position(), 1.25)
        sky.display(h, None, False)
        self.assertAlmostEqual(sky.position(), 1.25)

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

    def test_preferences_merge_and_recover(self):
        with TemporaryDirectory() as folder:
            path = Path(folder) / "viewer.json"
            prefs = Preferences(path, VIEWS)
            self.assertEqual(prefs.read(), {})
            self.assertFalse(path.exists())
            self.assertTrue(prefs.save("view", "Bloom"))
            self.assertTrue(Preferences(path, VIEWS).save("zen_sites", True))
            self.assertEqual(prefs.read(), {"view": "Bloom", "zen_sites": True})
            self.assertEqual(path.stat().st_mode & 0o777, 0o600)
            self.assertFalse(prefs.save("database", "example"))
            self.assertFalse(prefs.save("view", "unknown"))
            path.write_text("{")
            self.assertEqual(prefs.read(), {})
            self.assertTrue(prefs.save("reduce_motion", True))
            self.assertEqual(prefs.read(), {"reduce_motion": True})

    def test_app_colors_follow_identity(self):
        colors = AppColors()
        first = self.focus_report(100, [300], [10], [600])
        second = self.focus_report(100, [10], [300], [600])
        colors.apply(first)
        colors.apply(second)
        self.assertNotEqual(first.apps[0].key, second.apps[0].key)
        self.assertEqual(first.apps[0].tint, second.apps[1].tint)
        self.assertNotEqual(second.apps[0].tint, second.apps[1].tint)

    def viewer(self):
        directory = TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        root = Path(directory.name)
        args = SimpleNamespace(
            period="Day",
            view=None,
            date=date(2024, 2, 29),
            builtin_colors=True,
            zen_sites=False,
            reduce_motion=False,
            backend=root / "reader",
            database=root / "history.db",
            config=root / "config.toml",
            preferences=Preferences(root / "viewer.json", TABS),
        )
        args.database.touch()
        start = int(datetime(2024, 2, 29, 0, 0).timestamp())
        report = dict(
            tracker="reporting",
            background_audio=0,
            switches=[[0, 1, 1]],
            bins=[dict(start=start, end=start + 600, observed=600)],
            apps=[
                dict(key=str(i), label=f"App {i}", open=300, focus=[300])
                for i in range(2)
            ],
            visits=[[0, start, start + 300], [1, start + 300, start + 600]],
        )
        args.backend.write_text("#!/bin/sh\necho '" + json.dumps(report) + "'\n")
        args.backend.chmod(0o700)
        w = Window(args)
        self.addCleanup(w.close)
        w.show()
        self.wait_for_report(w)
        return w

    def album_viewer(self, kinds):
        w = self.viewer()
        start = int(datetime(2024, 2, 29).timestamp())
        source = w.args.backend.read_text()
        stories = [
            dict(
                kind=kind,
                day="2024-02-29",
                at=start + 300,
                names=["Application one", "Application two"],
                trace=[None, 0, 300],
                trace_from="2024-02-27",
                marker=2,
                seconds=300,
                days=4,
                apps=3,
                previous="2023-12-01",
                first="2024-02-23",
                last="2024-02-29",
                switches=9,
                visits=7,
            )
            for kind in kinds
        ]
        w.args.backend.write_text(
            '#!/bin/sh\nif [ "$5" = memories ] && [ "$7" = 2024-02-29 ]; then\necho \''
            + json.dumps(dict(stories=stories))
            + "'\nelse\n"
            + source
            + "fi\n"
        )
        QTest.keyClick(w, Qt.Key.Key_7)
        self.wait_for_report(w)
        self.assertEqual(w.view, "Memories")
        return w

    def test_memories_replay_and_return(self):
        w = self.album_viewer(["moment", "duet"])
        self.assertTrue(w.album.isVisible())
        self.assertIsNone(w.history)
        self.assertEqual(w.preferences.read()["view"], "Memories")
        self.assertTrue(w.album.art.clock.isActive())
        QTest.keyClick(w, Qt.Key.Key_Left)
        self.assertEqual(w.album.index, 1)
        QTest.keyClick(w, Qt.Key.Key_R)
        self.assertEqual(w.album.index, 0)
        QTest.keyClick(w, Qt.Key.Key_Right)
        stamp = w.album.stories[1]["at"]
        QTest.keyClick(w, Qt.Key.Key_Return)
        self.wait_for_report(w)
        self.assertEqual(w.view, "Replay")
        self.assertEqual(w.player.track.start, stamp)
        self.assertFalse(w.album.art.clock.isActive())
        self.assertFalse(w.album.stories)
        self.assertFalse(w.album.name)
        QTest.keyClick(w, Qt.Key.Key_Up, Qt.KeyboardModifier.AltModifier)
        self.wait_for_report(w)
        self.assertEqual(w.album.index, 1)
        w.toggle_zen(True)
        self.wait_for_report(w)
        self.assertEqual(w.album.index, 0)
        self.assertFalse(w.memory_return)

    def test_memory_return_survives_reordering_and_removal(self):
        w = self.album_viewer(["moment", "duet"])
        w.album.step(1)
        stories = w.album.stories
        w.album.play_current()
        self.wait_for_report(w)
        w.args.backend.write_text(
            "#!/bin/sh\necho '" + json.dumps({"stories": stories[::-1]}) + "'\n"
        )
        w.back()
        self.wait_for_report(w)
        self.assertEqual(w.album.index, 0)
        self.assertEqual(w.album.stories[0]["kind"], "duet")
        w.args.backend.write_text(
            "#!/bin/sh\necho '" + json.dumps({"stories": stories[:1]}) + "'\n"
        )
        w.reload()
        self.wait_for_report(w)
        self.assertEqual(w.album.stories[w.album.index]["kind"], "moment")

    def test_current_album_refresh_and_rollover(self):
        w = self.album_viewer(["moment", "duet"])
        self.assertFalse(w.refresh.isActive())
        stories = w.album.stories

        def publish(rows):
            w.args.backend.write_text(
                "#!/bin/sh\necho '" + json.dumps({"stories": rows}) + "'\n"
            )

        publish([])
        w.go_day(date.today())
        self.wait_for_report(w)
        self.assertTrue(w.refresh.isActive())
        self.assertFalse(w.album.isVisible())
        publish(stories)
        w.refresh.timeout.emit()
        self.wait_for_report(w)
        self.assertTrue(w.album.isVisible())
        self.assertTrue(w.refresh.isActive())
        w.album.step(1)
        publish(stories[::-1])
        w.refresh.timeout.emit()
        self.wait_for_report(w)
        self.assertEqual(w.album.index, 0)
        w.anchor -= timedelta(days=1)
        w.refresh.timeout.emit()
        self.wait_for_report(w)
        self.assertEqual(w.anchor, date.today())
        self.assertEqual(w.album.index, 0)
        publish([])
        w.refresh.timeout.emit()
        self.wait_for_report(w)
        self.assertFalse(w.album.stories)
        self.assertFalse(w.album.isVisible())
        self.assertTrue(w.refresh.isActive())

    def test_memory_shapes_controls_and_reduced_motion(self):
        kinds = ["duet", "first", "reunion", "anniversary", "trail", "spell", "moment"]
        w = self.album_viewer(kinds)
        w.change_motion(True)
        panel = w.album
        for width, height in [(320, 460), (360, 600), (1100, 590)]:
            w.resize(width, height)
            QTest.qWait(20)
            for _ in kinds:
                panel.step(1)
                self.app.processEvents()
                self.assertFalse(panel.grab().isNull())
                self.assertFalse(panel.art.clock.isActive())
                self.assertFalse(panel.transition.isVisible())
                self.assertGreaterEqual(
                    panel.detail.height(),
                    panel.detail.heightForWidth(panel.detail.width()),
                )
                buttons = [
                    panel.previous,
                    panel.number,
                    panel.next,
                    panel.shuffle,
                    panel.play,
                ]
                for a, b in zip(buttons, buttons[1:]):
                    self.assertLess(a.geometry().right(), b.x())
                self.assertLess(panel.play.geometry().right(), panel.width())
                if panel.index == 0:
                    self.assertIn("one", panel.heading.text())
                    self.assertIn("two", panel.heading.text())
        trace = panel.trace
        QTest.mouseClick(trace, Qt.MouseButton.LeftButton, pos=trace.rect().center())
        self.assertEqual(w.view, "Memories")
        QTest.mouseClick(trace, Qt.MouseButton.LeftButton, pos=trace.rect().topRight())
        self.wait_for_report(w)
        self.assertEqual(w.view, "Replay")
        self.assertFalse(w.player.playing)

    def test_empty_memories(self):
        w = self.album_viewer([])
        self.assertTrue(w.notice.isVisible())
        self.assertIn("No recorded visits", w.notice.text())
        self.assertFalse(w.album.isVisible())
        self.assertFalse(w.album.art.clock.isActive())
        w.choose_view("Bloom")
        self.wait_for_report(w)
        self.assertTrue(w.history.total)

    def settings_viewer(self):
        w = self.viewer()
        original = w.args.backend.read_text()
        info = dict(
            ok=True,
            revision="a",
            hidden_apps=[],
            apps={"editor": "Editor", "zen": "Zen Browser"},
            status=dict(tracker="reporting", browser="reporting"),
        )
        w.args.backend.write_text(
            '#!/bin/sh\nif [ "$5" = settings ]; then\n'
            'if [ "$6" = update ]; then\ncat > "$2.patch"\n'
            'echo \'{"ok":true,"revision":"b"}\'\nelse\necho \''
            + json.dumps(info)
            + "'\nfi\nelse\n"
            + original
            + "fi\n"
        )
        QTest.keyClick(w, Qt.Key.Key_Comma, Qt.KeyboardModifier.ControlModifier)
        self.wait_panel(w)
        return w

    def wait_panel(self, w):
        clock = QElapsedTimer()
        clock.start()
        while w.panel.process and clock.elapsed() < 5000:
            QTest.qWait(10)
        self.assertIsNone(w.panel.process)
        self.wait_for_report(w)
        self.assertTrue(w.panel.isVisible())
        self.assertTrue(w.panel.retry.isHidden())

    def test_recording_diagnostics_and_recheck(self):
        self.assertIn("No activity database", recording_details(None))
        status = dict(
            tracker="stale", last_heartbeat_at=1700000000,
            browser="disabled", last_browser_report_at=1700000120,
        )
        details = recording_details(status)
        self.assertIn("systemctl", details)
        self.assertIn("Last heartbeat", details)
        self.assertIn("disabled", details)
        self.assertNotIn("Last browser report", details)
        w = self.settings_viewer()
        p = w.panel
        self.assertIn("collector is reporting", p.diagnostics.text())
        backend = w.args.backend
        backend.write_text(backend.read_text().replace('"reporting"', '"stale"'))
        p.check_status.click()
        self.wait_panel(w)
        self.assertIn("missed", p.diagnostics.text())
        self.assertIn("No recent browser reports", p.diagnostics.text())
        p.toggle(p.apps.item(0))
        self.assertFalse(p.check_status.isEnabled())
        p.discard()
        self.assertTrue(p.check_status.isEnabled())

    def test_no_zen_sites_overrides_saved_choice_for_one_session(self):
        w = self.viewer()
        args = w.args
        w.close()
        args.preferences.save("zen_sites", True)
        args.no_zen_sites = True
        window = Window(args)
        self.addCleanup(window.close)
        window.show()
        self.wait_for_report(window)
        QTest.keyClick(window, Qt.Key.Key_Z)
        self.assertFalse(window.zen_sites)
        self.assertNotIn("--zen-sites", window.flow_args(args.date, args.date))
        window.panel.sync()
        self.assertFalse(window.panel.sites.isEnabled())
        self.assertIn("--no-zen-sites", window.panel.site_text.text())
        self.assertTrue(args.preferences.read()["zen_sites"])

    def test_settings_tabs_keyboard_and_drafts(self):
        w = self.settings_viewer()
        p = w.panel
        self.assertTrue(p.slide.state() == p.slide.State.Running or p.progress == 1)
        p.group.button(1).click()
        QTest.keyClicks(p.search, "zen")
        self.assertEqual(w.view, "Replay")
        self.assertEqual(p.search.text(), "zen")
        self.assertTrue(p.apps.item(0).isHidden())
        p.apps.setFocus()
        QTest.keyClick(p.apps, Qt.Key.Key_Space)
        self.assertEqual(p.pending, {"zen"})
        self.assertTrue(p.apply.isEnabled())
        p.dismiss_panel()
        self.assertTrue(p.opened)
        p.undo.click()
        self.assertFalse(p.pending)
        self.assertFalse(w.args.config.exists())
        p.toggle(p.apps.item(1))
        p.apply.click()
        self.wait_panel(w)
        self.assertEqual(p.saved, {"zen"})
        patch = json.loads(Path(str(w.args.config) + ".patch").read_text())
        self.assertEqual(patch, {"revision": "a", "hidden_apps": ["zen"]})
        p.search.clear()
        p.only.click()
        self.assertTrue(p.apps.item(0).isHidden())
        self.assertFalse(p.apps.item(1).isHidden())
        p.restore.click()
        p.apply.click()
        self.wait_panel(w)
        self.assertEqual(p.saved, set())
        self.assertFalse(p.apply.isEnabled())

    def test_settings_resize_interrupt_and_preferences(self):
        w = self.settings_viewer()
        p = w.panel
        p.dismiss_panel()
        QTest.qWait(25)
        w.menu()
        self.wait_panel(w)
        p.motion.click()
        self.assertTrue(w.reduced)
        p.start.click()
        p.start_menu_popup.actions()[2].trigger()
        p.start_menu_popup.close()
        self.assertEqual(w.preferences.read()["start_view"], "Mosaic")
        for width, height in [(320, 345), (360, 635), (890, 660), (1600, 1200)]:
            w.resize(width, height)
            p.select(1)
            QTest.qWait(15)
            self.assertEqual(p.sheet.geometry().right(), w.rect().right())
            self.assertGreater(p.apps.height(), 50)
            self.assertTrue(
                p.rect().contains(p.apply.mapTo(p, p.apply.rect().bottomRight()))
            )
            self.assertFalse(p.cross.isVisible())
            self.assertFalse(p.grab().isNull())
        QTest.keyClick(p.search, Qt.Key.Key_Escape)
        self.assertFalse(p.isVisible())
        self.assertTrue(all(s.isEnabled() for s in w.shortcuts))
        w.close()
        again = Window(w.args)
        self.addCleanup(again.close)
        self.assertEqual(again.view, "Mosaic")

    def test_settings_invalid_backend_never_saves(self):
        w = self.viewer()
        w.menu()
        w.panel.select(1)
        QTest.qWait(180)
        self.assertTrue(w.panel.retry.isVisible())
        self.assertFalse(w.panel.apply.isEnabled())
        self.assertFalse(w.args.config.exists())

    def test_presentation_masks_navigation_and_interrupted_transitions(self):
        w = self.viewer()
        w.toggle_zen(True)
        self.wait_for_report(w)
        w.choose_view("Bloom")
        w.choose_view("Rhythm")
        QTest.keyClick(w, Qt.Key.Key_P, Qt.KeyboardModifier.ControlModifier | Qt.KeyboardModifier.ShiftModifier)
        self.assertTrue(w.presentation)
        self.assertIsNone(w.transition.before)
        self.assertIsNone(w.period_change.before)
        self.wait_for_report(w)
        self.assertFalse(w.zen_sites)
        w.browse_dates()
        w.menu()
        w.toggle_zen(True)
        self.assertFalse(w.month.isVisible() or w.panel.isVisible() or w.zen_sites)
        self.assertEqual(w.date_text.text(), "Presenting")
        for name in VIEWS:
            w.choose_view(name)
            w.pick(0)
            self.assertEqual(w.history.apps[0].name, "App 01")
            self.assertTrue(w.history.apps[0].key.startswith("presentation:"))
            self.assertNotIn("2024", w.date_text.toolTip())
            self.assertNotIn(":", w.history.tick(0, True))
            self.assertFalse(w.grab().isNull())
        self.assertNotIn(":", w.player.track.stamp(w.history))
        w.move_period(-1)
        self.wait_for_report(w)
        self.assertTrue(w.history.presentation)
        self.assertFalse(w.days.cache or w.days.pending)
        w.toggle_presentation()
        self.wait_for_report(w)
        self.assertTrue(w.zen_sites)
        self.assertFalse(w.history.presentation)
        self.assertEqual(w.history.apps[0].name, "App 0")

    def test_presentation_memories_and_locked_launch(self):
        w = self.album_viewer(["reunion", "spell", "duet", "trail", "first", "anniversary", "moment"])
        w.toggle_presentation()
        self.wait_for_report(w)
        for _ in w.album.stories:
            for label in (w.album.stamp, w.album.heading, w.album.detail, w.album.context):
                text = label.text() + label.toolTip()
                self.assertNotRegex(text, r"Application|202[34]|[0-9]:[0-9]")
            w.album.step(1)
        w.album.play_current()
        self.wait_for_report(w)
        self.assertTrue(w.history.presentation)
        w.back()
        self.wait_for_report(w)
        self.assertTrue(w.album.stories[0]["presentation"])
        w.close()
        w.args.presentation = True
        w.args.zen_sites = True
        locked = Window(w.args)
        self.addCleanup(locked.close)
        locked.show()
        locked.toggle_presentation()
        self.wait_for_report(locked)
        self.assertTrue(locked.presentation)
        self.assertFalse(locked.zen_sites or locked.options.isVisible())

    def test_settings_presentation_action(self):
        w = self.settings_viewer()
        w.change_motion(True)
        w.panel.present.click()
        self.wait_for_report(w)
        self.assertTrue(w.presentation)
        self.assertFalse(w.panel.isVisible())

    def test_background_retry_backoff_and_recovery(self):
        w = self.viewer()
        w.go_day(date.today())
        self.wait_for_report(w)
        before = w.history
        backend = w.args.backend
        valid = backend.read_text()
        backend.write_text("#!/bin/sh\nexit 1\n")
        for seconds in (5, 10, 20, 40, 60, 60):
            w.refresh.timeout.emit()
            self.wait_for_report(w)
            self.assertIs(w.history, before)
            self.assertTrue(w.refresh.isActive())
            self.assertEqual(w.refresh.interval(), seconds * 1000)
        w.hide()
        w.refresh.timeout.emit()
        self.assertIsNone(w.reader)
        w.show()
        backend.write_text(valid)
        w.refresh.timeout.emit()
        self.wait_for_report(w)
        self.assertFalse(w.notice.isVisible())
        self.assertEqual(w.retry_delay, 0)
        self.assertIsNot(w.history, before)
        backend.write_text("#!/bin/sh\necho broken\n")
        w.anchor -= timedelta(days=1)
        w.refresh.timeout.emit()
        self.wait_for_report(w)
        self.assertIsNone(w.history)
        self.assertEqual(w.retry_delay, 5)
        backend.write_text(valid)
        w.refresh.timeout.emit()
        self.wait_for_report(w)
        self.assertTrue(w.history.total)
        self.assertEqual(w.retry_delay, 0)

    def test_album_retries_after_failed_refresh(self):
        w = self.album_viewer(["moment", "duet"])
        stories = w.album.stories
        valid = "#!/bin/sh\necho '" + json.dumps({"stories": stories}) + "'\n"
        w.args.backend.write_text(valid)
        w.go_day(date.today())
        self.wait_for_report(w)
        w.album.step(1)
        w.args.backend.write_text("#!/bin/sh\nexit 1\n")
        w.refresh.timeout.emit()
        self.wait_for_report(w)
        self.assertEqual(w.retry_delay, 5)
        w.args.backend.write_text(valid)
        w.refresh.timeout.emit()
        self.wait_for_report(w)
        self.assertEqual(w.album.index, 1)
        self.assertEqual(w.retry_delay, 0)
        self.assertFalse(w.notice.isVisible())

    def test_saved_choices_and_launch_overrides(self):
        w = self.viewer()
        w.choose_view("Mosaic")
        w.change_motion(True)
        w.toggle_zen(True)
        self.wait_for_report(w)
        w.close()
        args = w.args
        next_window = Window(args)
        self.addCleanup(next_window.close)
        self.assertEqual(next_window.view, "Mosaic")
        self.assertTrue(next_window.reduced)
        self.assertTrue(next_window.zen_sites)
        next_window.close()
        args.view = "Connections"
        override = Window(args)
        self.addCleanup(override.close)
        self.assertEqual(override.view, "Connections")
        self.assertEqual(args.preferences.read()["view"], "Mosaic")

    def test_calendar_keyboard_search_and_back(self):
        w = self.viewer()
        w.change_motion(True)
        QTest.mouseClick(w.date_text, Qt.MouseButton.LeftButton)
        m = w.month
        self.assertTrue(m.isVisible())
        for _ in range(100):
            if not m.loading:
                break
            QTest.qWait(10)
        self.assertEqual(m.last, date(2024, 2, 29))
        self.assertTrue(m.random.isEnabled())
        m.search.setText("never")
        self.assertFalse(m.random.isEnabled())
        m.search.setText("App 1")
        self.assertEqual(m.days[m.last][0], 300)
        QTest.keyClick(m.grid, Qt.Key.Key_Right)
        self.assertEqual(m.selected, date(2024, 3, 1))
        QTest.keyClick(m.grid, Qt.Key.Key_Return)
        self.wait_for_report(w)
        self.assertFalse(m.isVisible())
        self.assertEqual(w.anchor + timedelta(days=w.offset), date(2024, 3, 1))
        w.choose("Week")
        self.wait_for_report(w)
        w.open_day(0)
        self.wait_for_report(w)
        self.assertEqual(w.lens, "Day")
        w.back()
        self.wait_for_report(w)
        self.assertEqual(w.lens, "Week")

    def test_cache_prefetch_invalidation_and_limits(self):
        w = self.viewer()
        day = w.args.date
        cached = w.days.get(day)
        self.assertIsNotNone(cached)
        w.days.prefetch()
        for _ in range(100):
            if not w.days.request.running:
                break
            QTest.qWait(10)
        w.move_period(-1)
        self.assertIsNone(w.reader)
        self.assertEqual(w.history.total, 600)
        w.move_period(1)
        self.assertIsNone(w.reader)
        w.args.config.write_text("# changed")
        self.assertIsNone(w.days.get(day))
        for i in range(16):
            w.days.put(day - timedelta(days=i), cached)
        self.assertLessEqual(len(w.days.cache), 9)
        w.days.clear()
        w.days.LIMIT = len(cached)
        w.days.put(day, cached)
        w.days.put(day - timedelta(days=1), cached)
        self.assertIsNone(w.days.get(day))
        w.toggle_zen(True)
        self.assertFalse(w.days.cache)
        self.wait_for_report(w)
        w.reload()
        self.assertIsNotNone(w.reader)
        w.close()
        self.assertFalse(w.days.cache)
        self.assertIsNone(w.days.request.running)

    def test_carry_paused_time_across_graphs(self):
        w = self.viewer()
        w.change_motion(False)
        w.player.playing = False
        w.player.seek(0.65)
        w.choose_view("Rhythm")
        self.assertAlmostEqual(w.times.head, 0.65)
        w.choose_view("Bloom")
        self.assertFalse(w.graph.playing)
        self.assertEqual(w.graph.shown, 2)
        self.assertAlmostEqual(w.times.head, 0.65)
        w.graph.seek(0.27)
        w.choose_view("Night Sky")
        w.choose_view("Replay")
        self.assertFalse(w.player.playing)
        self.assertAlmostEqual(w.times.head, 0.27)
        w.move_period(-1)
        self.assertIsNone(w.moment)

    def test_frame_pacing_suspends_and_resumes(self):
        w = self.viewer()
        w.change_motion(False)
        clock = w.player.clock
        for rate in (60, 120, 144):
            clock.set_rate(rate)
            self.assertAlmostEqual(clock.period, 1000 / rate)
        clock.obscured = True
        clock.sync()
        self.assertFalse(clock.isActive())
        clock.obscured = False
        clock.sync()
        self.assertTrue(clock.isActive())
        w.hide()
        self.assertFalse(clock.isActive())


if __name__ == "__main__":
    main()
