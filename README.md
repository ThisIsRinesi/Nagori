# Nagori

Nagori turns your PC history into a record you can play. Drag across the grooves to jump between apps, roll the dice for a random moment, or watch the needle follow your day. The turntable is silent.

Press 1–6 to explore the same history in six ways. Connections maps switches, Mosaic compares time shares, and Rhythm shows when each app was active. Night Sky turns visits into constellations. Bloom grows a bouquet from your history, one petal per visit. Replay brings you back to the turntable.

## Run the Linux release

Download the **Linux x86-64 archive** and `SHA256SUMS` from [GitHub Releases](https://github.com/ThisIsRinesi/Nagori/releases/latest). The archive includes the desktop viewer, the compiled reporting CLI and the optional collector. It needs glibc 2.39 or newer, Python 3.10 or newer and PySide6 with Qt 6.8 or newer. On Arch Linux the Python bindings are packaged as `pyside6`. Adwaita Sans and Adwaita Mono are optional.

From the download directory, verify and unpack the archive, then open the viewer.

```sh
sha256sum -c SHA256SUMS
tar -xzf nagori-0.3.0-linux-x86_64.tar.gz
cd nagori-0.3.0-linux-x86_64
./nagori
```

Keep the extracted directory together. The viewer opens an existing Nagori database in read-only mode. It works independently of Hyprland, Omarchy, Quickshell and desktop plugins. It never starts a collector. If you have no history yet, see [Record activity](#record-activity).

## Build from source

Run `./nagori` from the checkout. The launcher builds both Rust binaries with Cargo and opens the viewer. Building needs a current stable Rust toolchain and a C toolchain for bundled SQLite. Both launchers use `/usr/bin/python3` by default. Set `NAGORI_PYTHON` to the path of another interpreter with PySide6 if needed.

## Explore your history

Nagori follows local wallpaper colors when a supported palette is available. It falls back to its built-in colors automatically. Turn off **Use wallpaper colors** in the three-dot menu or launch with `--builtin-colors` to keep the original palette.

Press **Z** or choose **Show Zen as websites** in the three-dot menu to see recorded Zen sites individually. This is off by default and lasts for the current session. Use `./nagori --zen-sites` to launch with sites visible.

```sh
./nagori --period week
./nagori --view mosaic
./nagori --view rhythm --period month
./nagori --view night-sky
./nagori --view bloom
./nagori --view replay
./nagori --reduce-motion
./nagori --config /path/to/config.toml --database /path/to/nagori.db
```

## Record activity

The separate Rust collector uses Hyprland's window events and `hyprctl`, Wayland idle notifications, logind and `loginctl`. Audio detection uses `pactl`. If a collector already maintains your history, open the viewer directly.

To start recording from the downloaded release in a Hyprland session, run `./bin/nagorid`. The collector **writes** to the selected database and can migrate its schema. Back up existing data before changing collectors. Browser domain capture defaults to on when a compatible source is available. See [Data and privacy](docs/USAGE.md#data-and-privacy) before starting.

From a source checkout, use

```sh
cargo build --locked --bins
target/debug/nagorid
```

Stop this foreground process with Ctrl+C. There is no installation step, system service or shell integration required by this checkout.

See the [usage guide](docs/USAGE.md) for controls, privacy and counting rules. The [documentation index](https://github.com/ThisIsRinesi/Nagori/blob/main/docs/README.md) covers checks and design review.
