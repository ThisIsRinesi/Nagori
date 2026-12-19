"""Exercise an unpacked or installed viewer with disposable synthetic history."""

from datetime import date, datetime, time, timedelta
from pathlib import Path
import sqlite3
import subprocess
import sys
from tempfile import TemporaryDirectory

from PySide6.QtTest import QTest
from PySide6.QtWidgets import QApplication


def require(ok, message):
    if not ok:
        raise RuntimeError(message)


def ready(window):
    for _ in range(500):
        QTest.qWait(10)
        if not window.reader:
            break
    require(not window.reader and not window.notice.isVisible(), window.notice.text())


def seed(backend, db, config, day):
    # The maintenance command opens and initializes a new database. The viewer
    # itself must never migrate it or change a single byte.
    subprocess.run(
        [backend, "--database", db, "--config", config, "repair-titles", "--dry-run"],
        check=True, capture_output=True, timeout=10,
    )
    start = int(datetime.combine(day, time(12)).timestamp())
    with sqlite3.connect(db) as conn:
        apps = ["editor", "paint", "editor", "paint", "editor", "music", "zen"]
        end = start + len(apps) * 120
        conn.execute(
            "INSERT INTO daemon_runs(started_at,last_heartbeat_at,stopped_at,stop_kind)"
            " VALUES(?,?,?,'clean')", (start, end, end)
        )
        for i, name in enumerate(apps):
            at = start + i * 120
            conn.execute(
                "INSERT INTO intervals(kind,app_class,started_at,ended_at)"
                " VALUES('focused',?,?,?)", (name, at, at + 120)
            )
        conn.execute(
            "INSERT INTO browser_domain_intervals(source,app_class,domain,"
            "started_at,ended_at,last_confirmed_at)"
            " VALUES('extension','zen','example.org',?,?,?)", (end - 120, end, end - 1)
        )
    conn.close()


def exercise(root, folder):
    sys.path.insert(0, str(root / "desktop"))
    from main import Window, arguments, VIEWS

    day = date.today() - timedelta(days=1)
    backend = root / "bin/nagori"
    db, config = folder / "synthetic.db", folder / "absent.toml"
    seed(backend, db, config, day)
    before = db.read_bytes()
    sys.argv[1:] = [
        "--backend", str(backend), "--database", str(db), "--config", str(config),
        "--view", "memories", "--date", day.isoformat(), "--builtin-colors",
    ]
    app = QApplication([])
    w = Window(arguments())
    w.setWindowTitle("Nagori synthetic playback test")
    w.show()
    try:
        ready(w)
        require(w.album.stories, "Expected a populated album")
        position = w.album.position()
        stamp = w.album.stories[w.album.index]["at"]
        w.album.play_current()
        ready(w)
        require(w.view == "Replay" and w.player.track.start == stamp, "Wrong visit")
        require(w.history.total == 840, "Invalid foreground time")
        w.back()
        ready(w)
        require(w.view == "Memories" and w.album.position() == position, "Wrong story")
        w.choose_view("Mosaic")
        ready(w)
        w.mosaic_buttons["Stained Glass"].click()
        w.grab()
        require(w.mosaic.window_art is not None, "Stained Glass did not render")
        require(set(w.mosaic.regions) == set(w.mosaic.by_id), "Missing glass region")
        w.toggle_zen(True)
        ready(w)
        require(any(a.domain == "example.org" for a in w.history.apps), "No site")
        w.choose_view("Rhythm")
        w.toggle_zen(False)
        ready(w)
        for i in range(w.charts.count()):
            history = w.charts.widget(i).history
            require(not history or not any(a.domain for a in history.apps), "Site retained")
        for view in VIEWS:
            w.choose_view(view)
            ready(w)
            require(not w.grab().isNull(), f"Failed to render {view}")
        w.toggle_presentation()
        ready(w)
        for view in (*VIEWS, "Memories"):
            w.choose_view(view)
            ready(w)
            require(w.date_text.text() == "Presenting", "Date exposed")
            if w.history:
                require(all(a.name.startswith("App ") and not a.domain for a in w.history.apps),
                        "Identifying label")
            else:
                require(w.album.stamp.text() == "Recorded moment", "Memory time exposed")
            require(not w.grab().isNull(), f"Failed to present {view}")
        w.album.play_current()
        ready(w)
        require(w.history.presentation and not w.days.cache, "Unmasked replay")
        w.toggle_presentation()
        ready(w)
        w.choose_view("Replay")
        # Exercise playback even on a release builder with reduced motion.
        # Only the disposable test window is affected.
        if w.reduced:
            w.system_reduced = False
            w.change_motion(False)
        require(w.view == "Replay", "Expected Replay")
        require(QTest.qWaitForWindowExposed(w, 3000), "Viewer was not exposed")
        w.choose_view("Night Sky")
        w.graph.seek(0)
        require(w.graph.direct_handoff(), "Missing direct switch")
        head = w.times.head
        QTest.qWait(200)
        require(w.times.head > head, "Night Sky needle stalled")
        w.toggle_playback()
        w.step(1)
        require(w.graph.index == 1 and not w.graph.playing, "Sky step failed")
        head = w.times.head
        w.choose_view("Replay")
        require(abs(w.times.head - head) < 1e-6, "Playback position changed")
        w.toggle_playback()
        QTest.qWait(500)
        require(w.player.disc is not None, "Vinyl did not render")
        progress = w.player.index, w.player.elapsed
        sizes = set()
        for width, height in [(320, 345), (620, 460), (1040, 810), (430, 660)]:
            w.resize(width, height)
            QTest.qWait(200)
            sizes.add((w.width(), w.height()))
            require(not w.grab().isNull(), "Empty playback frame")
        require(len(sizes) >= 2, f"Window did not resize {sizes}")
        require(
            w.player.clock.isActive() and progress != (w.player.index, w.player.elapsed),
            "Playback stalled while resizing",
        )
        print(app.platformName(), "playback advanced across", sorted(sizes))
    finally:
        w.close()
        app.processEvents()
    require(db.read_bytes() == before and not config.exists(), "Unexpected viewer writes")


if __name__ == "__main__":
    with TemporaryDirectory() as tmp:
        exercise(Path(sys.argv[1]).resolve(), Path(tmp))
