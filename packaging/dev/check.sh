#!/bin/sh
set -eu
cd "$(dirname "$0")/../.."
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo build --locked --bins
cargo test --locked --workspace
QT_QPA_PLATFORM=offscreen "${NAGORI_PYTHON:-/usr/bin/python3}" desktop/test_desktop.py
"${NAGORI_PYTHON:-/usr/bin/python3}" -B packaging/test_setup.py
