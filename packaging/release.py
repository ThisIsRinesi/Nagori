"""Build, unpack and smoke-test the Linux release without accessing activity data."""

import hashlib
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
import sys
import tarfile
from tempfile import TemporaryDirectory

from install import PAYLOAD

ROOT = Path(__file__).resolve().parents[1]
DIST = ROOT / "dist"
TARGET = "x86_64-unknown-linux-gnu"


def check(*args, **kwargs):
    return subprocess.run(
        args, check=True, text=True, stdout=subprocess.PIPE, **kwargs
    ).stdout


def build():
    if platform.system() != "Linux" or platform.machine() != "x86_64":
        raise SystemExit("Build this package on x86-64 Linux")
    env = os.environ.copy()
    cargo_home = Path(env.get("CARGO_HOME", Path.home() / ".cargo"))
    env["RUSTFLAGS"] = (
        f"--remap-path-prefix={cargo_home}=/cargo --remap-path-prefix={ROOT}=/nagori"
    )
    check("cargo", "build", "--release", "--locked", "--bins", cwd=ROOT, env=env)
    return json.loads(
        check(
            "cargo",
            "metadata",
            "--locked",
            "--format-version=1",
            "--filter-platform",
            TARGET,
            cwd=ROOT,
        )
    )


def notices(packages, path):
    with path.open("w", encoding="utf-8") as out:
        out.write(
            "Rust dependencies from the locked build, including build and test tools.\n"
        )
        for package in packages:
            if package["source"] is None:
                continue
            name, version = package["name"], package["version"]
            out.write(f"\n{'=' * 72}\n{name} {version} ({package['license']})\n")
            out.write(f"https://crates.io/crates/{name}/{version}\n")
            base = Path(package["manifest_path"]).parent
            files = [
                f
                for f in base.iterdir()
                if f.is_file()
                and f.name.startswith(
                    ("LICENSE", "LICENCE", "COPYING", "NOTICE", "COPYRIGHT")
                )
            ]
            if not files:
                raise ValueError(f"Review missing license text for {name}")
            for f in sorted(files):
                out.write(f"\n{f.name}\n{f.read_text(encoding='utf-8')}\n")


def assemble(metadata, root):
    binaries = Path(metadata["target_directory"]) / "release"
    for name in PAYLOAD:
        if name == "THIRD-PARTY.txt":
            continue
        source = binaries / Path(name).name if name.startswith("bin/") else ROOT / name
        if source.is_symlink() or not source.is_file():
            raise ValueError(f"Expected regular release file {name}")
        (root / name).parent.mkdir(parents=True, exist_ok=True)
        shutil.copy(source, root / name)
    notices(metadata["packages"], root / "THIRD-PARTY.txt")


def verify(root, version, home):
    if not os.access(root / "install.sh", os.X_OK):
        raise ValueError("Installer is not executable")
    for name in ("install.sh", "nagori"):
        check("sh", "-n", root / name)
    for name in ("packaging/install.py", "packaging/linux/session.py"):
        compile((root / name).read_bytes(), name, "exec")
    env = dict(
        os.environ,
        HOME=str(home),
        QT_QPA_PLATFORM="offscreen",
        XDG_DATA_HOME=str(home / "data"),
        XDG_CONFIG_HOME=str(home / "config"),
        XDG_CACHE_HOME=str(home / "cache"),
        XDG_STATE_HOME=str(home / "state"),
        NAGORI_PYTHON=sys.executable,
    )
    for name in ("nagori", "bin/nagori", "bin/nagorid"):
        result = check(root / name, "--version", cwd=home, env=env).strip()
        if result != f"{Path(name).name} {version}":
            raise RuntimeError(f"Unexpected {name} version {result}")
    if "Bloom" not in check(root / "nagori", "--help", cwd=home, env=env):
        raise RuntimeError("Viewer launcher failed")
    # Exercise the packaged Qt window and backend together on an absent database.
    check(
        sys.executable,
        "-B",
        "-c",
        """
from pathlib import Path
import sys
sys.path.insert(0, str(Path(sys.argv[1]) / "desktop"))
from main import QApplication, Window, arguments
from PySide6.QtTest import QTest
root = Path(sys.argv.pop(1))
app = QApplication([])
args = arguments()
window = Window(args)
window.show()
for _ in range(500):
    if not window.reader:
        break
    QTest.qWait(10)
if window.reader or 'No activity database' not in window.notice.text():
    raise RuntimeError(window.notice.text())
if args.database.exists() or args.config.exists():
    raise RuntimeError("Unexpected writes from the viewer")
window.close()
""",
        root,
        "--backend",
        root / "bin/nagori",
        "--view",
        "bloom",
        "--builtin-colors",
        "--database",
        home / "missing.db",
        "--config",
        home / "absent.toml",
        cwd=home,
        env=env,
        timeout=15,
    )

    check(
        sys.executable,
        "-B",
        ROOT / "packaging/check_viewer.py",
        root,
        cwd=home,
        env=env,
        timeout=30,
    )


def check_archive(tar, name):
    expected = {f"{name}/{path}" for path in PAYLOAD}
    directories = {
        str(parent) for path in expected for parent in Path(path).parents
    } - {"."}
    private = [os.fsencode(p) for p in (ROOT, Path.home()) if len(str(p)) > 1]
    for entry in tar:
        if entry.uid or entry.gid or entry.uname or entry.gname or entry.mode & 0o7022:
            raise ValueError(f"Unsafe metadata for {entry.name}")
        if entry.isdir() and entry.name in directories:
            directories.remove(entry.name)
            continue
        if not entry.isfile() or entry.name not in expected:
            raise ValueError(f"Unexpected archive member {entry.name}")
        expected.remove(entry.name)
        content = tar.extractfile(entry).read()
        if any(marker in content for marker in private):
            raise ValueError(f"Build-machine path in {entry.name}")
    if expected:
        raise ValueError(f"Missing release files {sorted(expected)}")


def main():
    metadata = build()
    version = next(p["version"] for p in metadata["packages"] if p["name"] == "nagori")
    name = f"nagori-{version}-linux-x86_64"
    DIST.mkdir(exist_ok=True)
    with TemporaryDirectory(dir=DIST) as tmp:
        folder = Path(tmp)
        root = folder / name
        assemble(metadata, root)
        archive = folder / f"{name}.tar.gz"
        with tarfile.open(archive, "w:gz") as tar:
            for f in sorted(root.rglob("*")):
                entry = tar.gettarinfo(str(f), str(f.relative_to(folder)))
                entry.uid = entry.gid = 0
                entry.uname = entry.gname = ""
                entry.mtime = 0
                entry.mode = 0o755 if f.is_dir() or os.access(f, os.X_OK) else 0o644
                if f.is_dir():
                    tar.addfile(entry)
                else:
                    with f.open("rb") as stream:
                        tar.addfile(entry, stream)
        unpack = folder / "unpack test"
        with tarfile.open(archive) as tar:
            check_archive(tar, name)
            tar.extractall(unpack, filter="data")
        verify(unpack / name, version, folder)
        checksum = hashlib.sha256(archive.read_bytes()).hexdigest()
        archive.replace(DIST / archive.name)
        (DIST / "SHA256SUMS").write_text(f"{checksum}  {archive.name}\n")
        print(f"Verified {archive.name}  {checksum}")


if __name__ == "__main__":
    main()
