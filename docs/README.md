# Nagori documentation

- [Using Nagori](USAGE.md) covers recording, report semantics, navigation and privacy.
- [Standalone design review and measurements](reviews/2026-12-15-standalone.md) records the first design study and local timings.

Run `packaging/dev/check.sh` from a checkout with Cargo, rustfmt, Clippy and PySide6. It builds both binaries, runs workspace tests including the simulated Hyprland sessions, and exercises Qt offscreen with temporary paths. Some tests use local sockets. The checks do not start a persistent service.

## Build a release

On Linux x86-64, run `/usr/bin/python3 packaging/release.py` with Python 3.12 or newer and PySide6. The packager builds the locked release binaries, collects dependency notices and produces a tarball and `SHA256SUMS` in `dist/`. It extracts the archive into a temporary directory and checks the launcher, binary versions and viewer with a missing database and config. The binary runtime depends on the build host’s glibc. Check the required symbol versions before publishing to a new distribution.
