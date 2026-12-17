# Nagori

Nagori turns your PC history into a record you can play. Drag across the grooves to jump between apps, roll the dice for a random moment, or watch the needle follow your day. The turntable is silent.

Press 1–6 to explore the same history in six ways. Connections maps switches, Mosaic compares time shares, and Rhythm shows when each app was active. Night Sky turns visits into constellations. Bloom grows a bouquet from your history, one petal per visit. Replay brings you back to the turntable.

## Install on Linux

Download the **Linux x86-64 archive** and `SHA256SUMS` from [GitHub Releases](https://github.com/ThisIsRinesi/Nagori/releases/latest). The archive includes the desktop viewer, the compiled reporting CLI and the optional collector. It needs glibc 2.39 or newer, Python 3.10 or newer and PySide6 with Qt 6.8 or newer. On Arch Linux the Python bindings are packaged as `pyside6`. Adwaita Sans and Adwaita Mono are optional.

Recording needs Hyprland, `hyprctl`, systemd user services and `loginctl`. Install `pactl` for background audio detection. Run the following commands from the download directory **as your desktop user, without sudo**.

```sh
sha256sum -c SHA256SUMS
tar -xzf nagori-0.3.1-linux-x86_64.tar.gz
cd nagori-0.3.1-linux-x86_64
./install.sh
```

Confirm recording to start the collector now and at future logins. Open **Nagori** from the application menu or run `~/.local/bin/nagori-viewer`. The window refreshes automatically when the first activity arrives. You can remove the extracted archive directory after installation.

Already running a collector? The installer keeps an active or enabled Nagori service and installs the viewer alongside it. Use `./install.sh --viewer-only` to explicitly skip collector setup. You can also run `./nagori` directly from an intact archive. The viewer reads existing data in read-only mode and works independently of Hyprland, Omarchy and Quickshell.

**Privacy** — The collector writes local history and can migrate an existing database. Back up your history before changing collectors. Browser domain capture defaults to on when available. Read [Data and privacy](docs/USAGE.md#data-and-privacy) for controls.

### Manage the installation

Run `./install.sh` from a newer release to upgrade. Use the commands below to inspect or remove an installation. Removal keeps your history, preferences and any independently managed collector.

```sh
~/.local/bin/nagori-setup --status
~/.local/bin/nagori-setup --uninstall
```

See [Installation and recording](docs/USAGE.md#installation-and-recording) for service controls and troubleshooting.

## Build from source

Run `./install.sh` to build and install from source or `./nagori` to try the viewer from the checkout. The launcher builds both Rust binaries with Cargo and opens the viewer. Building needs a current stable Rust toolchain and a C toolchain for bundled SQLite. Both launchers use `/usr/bin/python3` by default. Set `NAGORI_PYTHON` to the path of another interpreter with PySide6 if needed.

## Explore your history

Use `~/.local/bin/nagori-viewer` in place of `./nagori` after installation.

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

## Run the collector manually

The separate Rust collector uses Hyprland's window events and `hyprctl`, Wayland idle notifications, logind and `loginctl`. Audio detection uses `pactl`. If a collector already maintains your history, open the viewer directly.

To start recording from the downloaded release in a Hyprland session, run `./bin/nagorid`. The collector **writes** to the selected database and can migrate its schema. Back up existing data before changing collectors. Browser domain capture defaults to on when a compatible source is available. See [Data and privacy](docs/USAGE.md#data-and-privacy) before starting.

From a source checkout, use

```sh
cargo build --locked --bins
target/debug/nagorid
```

Stop this foreground process with Ctrl+C. Skip this step if a service is already recording.

See the [usage guide](docs/USAGE.md) for controls, privacy and counting rules. The [documentation index](https://github.com/ThisIsRinesi/Nagori/blob/main/docs/README.md) covers checks and design review.
