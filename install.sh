#!/bin/sh
set -eu
root=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
python=${NAGORI_PYTHON:-/usr/bin/python3}
if ! command -v "$python" >/dev/null; then
    echo "Nagori needs Python 3.10+ and PySide6. Set NAGORI_PYTHON to your Python executable." >&2
    exit 1
fi
exec "$python" -B "$root/packaging/install.py" "$@"
