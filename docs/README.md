# Nagori documentation

- [Using Nagori](USAGE.md) covers recording, report semantics, navigation and privacy.
- [Release plan](reviews/roadmap.md) outlines the milestones and acceptance checks.
- [Digital Seasons proposal](reviews/digital-seasons.md) maps the 0.6.0 experience to the existing evidence and chapter code.
- [Project review and feature backlog](reviews/2026-12-17-project.md) records the pre-release findings and proposed priorities.
- [0.5.0 release verification](reviews/2026-12-17-release.md) records fixes, upgrade tests and live playback checks.
- [Navigation and motion measurements](reviews/2026-12-16-navigation.md) compares 0.3.1 and 0.4.0 offscreen.
- [Memories measurements](reviews/2026-12-16-memories.md) covers annual report time and source visit checks in 0.5.0.
- [Standalone design review and measurements](reviews/2026-12-15-standalone.md) records the first design study and local timings.

Run `packaging/dev/check.sh` from a checkout with Cargo, rustfmt, Clippy and PySide6. It builds both binaries, runs workspace tests including the simulated Hyprland sessions, and exercises Qt offscreen with temporary paths. Some tests use local sockets. Setup tests use a temporary desktop layout and a mocked service manager. The checks do not start a persistent service.

## Build a release

On Linux x86-64, run `/usr/bin/python3 packaging/release.py` with Python 3.12 or newer and PySide6. The packager builds the locked release binaries, collects dependency notices and produces a tarball and `SHA256SUMS` in `dist/`. It extracts the archive into a temporary directory and checks the launcher, binary versions and viewer with a missing database and config. It then runs `packaging/check_viewer.py` on synthetic history to check all seven views, source visit navigation, site removal, playback while resizing and database integrity. The binary runtime depends on the build host’s glibc. Check the required symbol versions before publishing to a new distribution.

Keep the runtime file list in `packaging/install.py` explicit. The packager checks the archive against that list, strips local file ownership and timestamps from the entries, and rejects links, unsafe permissions and embedded build paths. Before publishing, run `cargo audit` against the lockfile, scan the release commit and unpacked archive with Gitleaks, and review the release metadata for private identifiers. Verify the published download against the local checksum.

To exercise a longer session, run `QT_QPA_PLATFORM=offscreen /usr/bin/python3 -B packaging/dev/refresh_check.py PATH_TO_UNPACKED_RELEASE`. This accelerates 1,440 timer ticks using temporary synthetic activity. It checks failure recovery, presentation switching, widget counts and disposal of backend processes. It does not measure a full day of elapsed time or total memory use.
