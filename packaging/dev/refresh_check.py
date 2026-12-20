"""Accelerate a day of timer ticks on a packaged viewer and temporary history."""

from datetime import date, timedelta
from pathlib import Path
import sys
from tempfile import TemporaryDirectory

from PySide6.QtCore import QProcess
from PySide6.QtTest import QTest
from PySide6.QtWidgets import QApplication, QWidget

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from check_viewer import ready, require, seed


def exercise(root, folder):
    sys.path.insert(0, str(root / "desktop"))
    from main import Window, arguments, TABS

    db, cfg = folder / "history.db", folder / "config.toml"
    backend = root / "bin/nagori"
    seed(backend, db, cfg, date.today() - timedelta(days=1))
    before = db.read_bytes()
    sys.argv[1:] = ["--backend", str(backend), "--database", str(db),
                    "--config", str(cfg), "--period", "week", "--builtin-colors"]
    app = QApplication([])
    w = Window(arguments())
    w.show()
    ready(w)
    counts = []
    memory = []
    try:
        for minute in range(1440):
            if minute % 60 == 0:
                w.choose_view(TABS[(minute // 60) % len(TABS)])
                ready(w)
                w.toggle_presentation()
                ready(w)
            if minute % 180 == 0:
                w.args.backend = folder / "unavailable"
                w.refresh.timeout.emit()
                QTest.qWait(25)
                require(w.retry_delay and w.refresh.isActive(), "Retry timer stopped")
                w.args.backend = backend
            w.refresh.timeout.emit()
            require(w.reader is not None, "Skipped scheduled read")
            ready(w)
            require(w.refresh.isActive() and w.retry_delay == 0, "Refresh stalled")
            if minute % 60 == 59:
                QTest.qWait(20)
                counts.append(len(w.findChildren(QWidget)))
                # Settings owns a persistent, dormant reader for About. Every
                # temporary report process must still have been destroyed.
                for process in w.findChildren(QProcess):
                    require(process is w.panel.version_reader
                            and process.state() == QProcess.ProcessState.NotRunning,
                            "Retained backend process")
                status = Path("/proc/self/status").read_text()
                memory.append(int(status.split("VmRSS:")[1].split()[0]) // 1024)
        require(max(counts) - min(counts) < 10, f"Widget growth {counts}")
        print("1440 accelerated refreshes, widget counts", counts)
        print("Hourly resident memory in MiB", memory)
    finally:
        w.close()
        app.processEvents()
    require(db.read_bytes() == before and not cfg.exists(), "Unexpected write")


if __name__ == "__main__":
    with TemporaryDirectory() as tmp:
        exercise(Path(sys.argv[1]).resolve(), Path(tmp))
