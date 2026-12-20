# Nagori

Nagori is a private time capsule for ordinary days on your computer. A minute in a browser, a long stretch in a game, the editor you kept coming back to. Your history stays on your machine.

[![Watch Nagori move between Replay, Connections, Mosaic, Night Sky and Bloom](docs/media/nagori-preview.webp)](https://github.com/ThisIsRinesi/Nagori/releases/download/v0.5.4/nagori.mp4)

[Watch the 27-second trailer with sound](https://github.com/ThisIsRinesi/Nagori/releases/download/v0.5.4/nagori.mp4) · [Silent MP4](https://github.com/ThisIsRinesi/Nagori/releases/download/v0.5.4/nagori-silent.mp4)

## One day, six views

Replay turns a day into a silent vinyl record. The needle lingers where you did. Drag across the grooves to seek, jump to one of the day's longest visits, or roll the die for a random moment.

Press 1–6 to explore the same history in six ways. Connections maps switches, Mosaic compares time shares in **Tiles** or **Stained Glass**, and Rhythm shows when each app was active. In Night Sky, a moving star follows direct switches. Bloom grows a bouquet from your history, one petal per visit. Press **P** to pause Replay, Night Sky or Bloom.

| [Connections](docs/media/connections.png) | [Stained Glass](docs/media/glass.png) | [Bloom](docs/media/bloom.png) |
| --- | --- | --- |
| [![Connections showing app switches as curved threads](docs/media/connections.png)](docs/media/connections.png) | [![Mosaic divided into colored panes by focus time](docs/media/glass.png)](docs/media/glass.png) | [![A bouquet with one petal per visit](docs/media/bloom.png)](docs/media/bloom.png) |

The trailer and screenshots use fictional activity. Click a screenshot to see the full window.

The shelf below each graph shows nearby recorded days, weeks, months or years. Choose a miniature to revisit that period in the same view. Use the clock beside the period menu or press **T** to open the timeline and drag to seek. Press **T** again to return to the shelf.

Press **M** or **7** for **Memories**. Revisit your first recorded visit to an app, find your longest evening or compare your first four weeks with the latest four. Follow the lights, hover a day to find it in the artwork, then press **Enter** to replay the visit. **Alt+Up** takes you back to your place.

Press **Ctrl+E** to save a [five-second animated keepsake](docs/USAGE.md#save-a-keepsake) of a memory’s day or a whole period. Choose Vinyl, Bloom or Stained Glass. App names, sites and dates stay out of the artwork.

If your desktop follows the mouse, turn on **Settings → General → History → Smooth brief switches** to count visits under three seconds toward the previous app. Switch it off to see the original visits again.

Click the date or press **Ctrl+G** to browse a month of miniature rings. Search for an app, choose **Surprise me** to revisit a recorded day, or drag the date left and right to move through time. Pause Replay and switch to Bloom to see the same moment in petals.

## Install on Linux

Download the **Linux x86-64 archive** and `SHA256SUMS` from [GitHub Releases](https://github.com/ThisIsRinesi/Nagori/releases/latest). The archive includes the desktop viewer, the compiled reporting CLI and the optional collector. It needs glibc 2.39 or newer, Python 3.10 or newer and PySide6 with Qt 6.8 or newer. On Arch Linux the Python bindings are packaged as `pyside6`. Adwaita Sans and Adwaita Mono are optional.

Recording needs Hyprland, `hyprctl`, systemd user services and `loginctl`. Install `pactl` for background audio detection. Run the following commands from the download directory **as your desktop user, without sudo**.

```sh
sha256sum -c SHA256SUMS
tar -xzf nagori-0.5.4-linux-x86_64.tar.gz
cd nagori-0.5.4-linux-x86_64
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

Click the sliders in the upper right or press **Ctrl+,** to open Settings. Pick an opening view and period. Under **Apps**, choose **Rename** or click the eye to hide an app. Select **Apply changes** to save both together. Recording continues. Choose **Show all** and apply to bring back the full history. Raw exports still contain hidden apps.

Press **Ctrl+Shift+P** before sharing your screen. When the header says **Presenting**, app names, site details, dates and clock times are hidden. Counts, durations and patterns remain visible. Press the shortcut again to exit. Launch with `--presentation` to keep it on until you close the window. For just Zen, `--no-zen-sites` keeps websites grouped for one session.

Open **Settings → About** for your version. **Check for updates** asks GitHub for the latest release only when you click it. Your activity stays local.

Open **Settings → General → Recording** to see the latest collector heartbeat and browser report. **Check again** refreshes their status.

The viewer remembers your last chosen view, palette mode, Zen setting and reduced-motion preference. Launch options override them for one session.

Nagori follows local wallpaper colors when a supported palette is available. It falls back to its built-in colors automatically. Turn off **Wallpaper colors** in Settings or launch with `--builtin-colors` to keep the original palette.

Press **Z** or choose **Show Zen as websites** in Settings to see recorded Zen sites individually. This starts off. Nagori remembers your choice across launches, so turn it off before sharing your screen if you want sites hidden. Use `./nagori --zen-sites` to launch with sites visible.

```sh
./nagori --period week
./nagori --view mosaic
./nagori --view rhythm --period month
./nagori --view night-sky
./nagori --view bloom
./nagori --view replay
./nagori --view memories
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
