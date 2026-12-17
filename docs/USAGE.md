# Using Nagori

## Installation and recording

From a verified release directory, run `./install.sh` without sudo and confirm recording. Use `./install.sh --viewer-only` to install the frontend and CLI without managing a collector. For unattended setup, `./install.sh --yes` confirms the recording prompt. The installer checks dependencies and leaves system packages alone. If using a virtual environment, set `NAGORI_PYTHON` to its Python executable during setup and keep that environment available.

The app menu entry opens **Nagori**. Its desktop actions open Bloom or Replay directly. If your launcher is text-based, use `~/.local/bin/nagori-viewer`. The reporting command is `~/.local/bin/nagori-cli`. Setup copies the application into `$XDG_DATA_HOME/nagori-standalone`, separate from the history database, and places the desktop entry and icon in the XDG applications and icon directories.

The user service `nagorid.service` waits for a Hyprland session and starts the collector with the current compositor and Wayland display. With multiple Hyprland sessions it uses the user manager’s matching signature, or waits for a single unambiguous session. The viewer never starts the collector itself.

- Use `~/.local/bin/nagori-setup --status` for the installation location and service status. The service can be active while waiting for Hyprland. Open the viewer menu to check whether the tracker is reporting. See recent service messages with `journalctl --user -u nagorid.service -n 30`.
- To stop or resume recording for this session, use `systemctl --user stop nagorid.service` or `systemctl --user start nagorid.service`. To disable or enable recording across logins, use `systemctl --user disable --now nagorid.service` or `systemctl --user enable --now nagorid.service`.
- If a database writer or an active or enabled `nagori.service` or `nagorid.service` is detected on first install, setup leaves it alone. Manage that collector with its original tools. Back up history before switching. Never run two collectors on the same database.
- Upgrade by running the new release’s installer. Setup checks the installed files against its receipt and refuses conflicting or locally edited files. It preserves the managed service’s enabled and running states.
- Use `~/.local/bin/nagori-setup --uninstall` to remove the managed service, application and shortcuts. The database, configuration and unrelated installations remain in place.

## Follow the day

Run `./nagori` to see today, or supply `--date YYYY-MM-DD` for a previous local day. Day, Week, Month and Year span 1, 7, 30 and 365 local dates respectively. Today ends at report time. Use the arrows or Alt+Left and Alt+Right to step by a whole period.

## Choose a view

Use the selector above the graph, or press 1–6. Changing views keeps the period and selected application. Replay opens by default. Use the view name to start elsewhere, for example `./nagori --view connections`.

The tabs stay above the scrolling content. On narrow tiles they show icons, with names and shortcuts on hover. Follow an app’s color as ribbons carry it into the next view, including the rings of Replay. When entering Bloom, the ribbons narrow along the growing stems before the petals open. The moving shapes illustrate the transition. Read proportions from the settled graph. Switching again blends the visible frame into your latest choice.

**1 · Connections** maps focused time to arcs. Read each app's name and duration beside its arc. On narrow tiles the labels move below the circle. The lines connecting two arcs show direct switches between the two apps.

- Hover an app to reveal its most frequent next destination. Click to isolate it. The totals change to its focus time and switches out.
- While one app is selected, hover a second. The right arrow counts switches from the selection to the hovered app. The left arrow counts switches back. Press Escape or click the selection again to clear it.

**2 · Mosaic** gives each application a tile proportional to its share of focused time, before spacing. Hover a small tile to see its full name and duration. The contours inside larger tiles show when the app was active, scaled to its own peak. When several intervals share one point it displays their maximum.

**3 · Rhythm** plots each application's focus on a shared time axis and vertical scale. Move across a row to see all app durations for the same interval. A shaded stretch with dashes means there is no tracking coverage. Peak focus shows the largest bin total for all apps or for the current selection. The curves interpolate between bin centres.

**4 · Night Sky** gives each app a constellation. Each star in Day represents one foreground visit. Longer visits glow more brightly. A moving light follows the visits in order and fades across gaps. The fine lines connect nearby stars for the illustration. Hover over a star for its time and duration, or move along the timeline to light up the matching stars. Click a star to fill the sky with that app’s visits.

When only summaries are available, including Week, Month and Year, each app or group gets one star for each interval in which it had focus. The star’s duration is its total in that interval. Select an app to see its own stars. Start here with `./nagori --view night-sky`.

**5 · Bloom** grows a bouquet in the colors of your wallpaper palette. Each flower represents an app or group. In Day, each recorded visit adds one petal. Longer visits reach farther from the center, with length scaled logarithmically up to two hours. When only interval summaries are available, each flower adds a petal for each interval when it had focus. Petals from the same interval open together.

- Watch the stems grow and petals unfurl in recorded order. Playback skips idle gaps and compresses time. Click the play button or press P to pause, resume or grow the bouquet again.
- Drag the timeline to rewind or advance. Use Left and Right to step one petal at a time. In longer ranges, double-click the timeline to open a date.
- Hover a petal to see its time, name and duration. Click to isolate the app. Click again or press Escape to return to the bouquet.
- Reduced motion opens the full bouquet and stops all ambient movement. Scrubbing and stepping still work. P switches between the buds and the full bouquet. Start here with `./nagori --view bloom`.

**6 · Replay** turns the selected period into a silent record. The oldest visit sits at the outer edge. The needle moves inward, then loops back to the beginning. Each app gives the centre label its pattern and color. The icon comes from the desktop theme when available, with the app’s initial as a fallback.

- Click the label or press P to play or pause. Left and Right step between visits. Press R or click the die to surprise yourself.
- Drag across the grooves to move through the queue. Drag the progress bar to move within a visit. Click the ribbon timeline below to jump to a time. A gap advances to the next available visit when possible.
- Click the current app's name to play only its appearances. Click it again or press Escape to return to all apps. On larger tiles, select a row in Up next to skip ahead.
- Reduce motion stops rotation and autoplay. The controls still let you step through the record.

Day follows recorded foreground visits in order. Adjacent intervals for the same app merge. Gaps, pauses and idle stretches without a foreground app are skipped. Playback compresses each visit to roughly 1.5–7 seconds. Each visit gets an equal share of the record radius. Read the displayed timestamps and the timeline for actual time.

Week, Month and Year play highlights. Each interval with activity features the app with the most recorded foreground seconds in that interval. When an app is selected, only intervals containing that app play. The displayed duration is its time within the interval. The same highlight mode works with older day reports lacking visits.

## Zen websites

Press **Z** or toggle **Show Zen as websites** in the three-dot menu. The setting applies across views and date ranges until you close the viewer. It starts off unless you launch with `./nagori --zen-sites`. The menu shows the number of sites found or explains why sites are unavailable. Press Ctrl+K to select a site grouped under Others.

With the toggle on, each recorded Zen domain becomes a separate entry. Nagori removes the leading `www.` and keeps other subdomains separate. The viewer uses the domain confirmations already recorded in Nagori and respects `privacy.browser_domains`. It never consults Zen's history files or fetches site icons.

Only the overlap with observed, unpaused Zen foreground time counts. Unconfirmed portions remain under **Zen · Unknown site**. If the period has no recorded Zen domains, Zen stays grouped. Switching directly between sites counts as a switch in this view. The total foreground time stays the same. Other browsers stay grouped.

Open time belongs to the browser window. The app menu marks open time as unavailable for individual sites. Turn off the toggle to see Zen’s open duration.

## Wallpaper colors

The viewer checks for a generated palette on launch and about every five seconds. It reads the first usable file in this order, using the standard XDG cache, state and configuration directories. The paths below show their defaults.

1. `~/.cache/skwd-wall-v2/colors.json` with additional colors from a matching `scheme.json` alongside it
2. `~/.local/state/omarchy/current/theme/colors.toml` or `~/.config/omarchy/current/theme/colors.toml` when Python provides `tomllib`
3. `~/.cache/wal/colors.json`

Nagori adjusts contrast and fills in missing or repeated accents to help distinguish applications. Missing, unreadable or invalid palettes fall through to the next source, then to Nagori's built-in colors. The viewer never changes the wallpaper or runs a theme generator.

The three-dot menu shows the current palette source. Uncheck **Use wallpaper colors** to use the built-in colors for this session, or start with `./nagori --builtin-colors`.

## Shared controls

- Click an app in any view to focus on it. Click again or press Escape to clear the selection.
- Hover an app in a graph to highlight its color on the timeline. While an app is selected, the timeline stays on that app.
- Press Ctrl+K or click the app selector where available for the full application list. Hover a menu entry for open time.
- The timeline below the graph stacks colored ribbons by application. Their combined thickness at each interval's centre shows focus relative to the busiest interval. A solid grey line marks missing coverage. Hover to see the total and leading contributors. Select an app to isolate its ribbon. In longer periods, click an interval to open its starting date. Bloom uses a double-click and Replay uses the timeline for seeking.
- Moving highlights indicate switch direction in Connections. Press Space or choose Reduce motion in the menu to make graph, selector and total changes immediate. This also stops any animation already in progress. Launch with `--reduce-motion` to keep motion off. All counts and comparisons remain available.
- F5 reloads. Current ranges refresh about once per minute. The three-dot menu shows tracker status and provides a shortcut back to today.

## Counting

The Rust `flow` report reads one SQLite snapshot for an inclusive local date range of up to 366 dates. Day uses ten-minute bins, week uses three-hour bins, and longer periods use local days. Local clock changes can shorten or extend a date. The day graph trims quiet edges while keeping gaps between activities. The totals cover the full requested period.

Arc length is proportional to focus after allowing for equal gaps between arcs. Where there are more than eight apps, the graph shows seven individual apps and groups the remainder as Others. Selecting a smaller app gives it its own arc.

Each arc is divided among its neighbours by their share of switches in both directions. The strokes inside a bundle illustrate the connection. Use the displayed counts for exact numbers. Switches within Others contribute to the total and become visible individually when you choose an app from that group.

- Focus counts foreground intervals during observed time, excluding pauses. Conflicting overlapping foreground records produce an error.
- Untracked time means missing coverage. Observed periods may include breaks and sleep. The footer reports both across the whole period.
- Open time can overlap across applications. Background audio measures overlap of confirmed system audio with focus in another app. Neither adds to focused seconds.
- A direct switch requires a different canonical app to take focus at the exact second the first app loses it. A pause, gap or period of no focus breaks the chain. The report groups counts by ordered app pair. Motion indicates direction and has no event timestamps.

## Data and privacy

The viewer uses `$XDG_DATA_HOME/nagori/nagori.db` and `$XDG_CONFIG_HOME/nagori/config.toml`. Defaults are `~/.local/share` and `~/.config` for the respective roots. Explicit paths override them. Missing configuration uses built-in defaults. Missing or incompatible activity data produces a message.

The installer runs as your user and asks before enabling a new collector. The managed service uses a private file creation mask and runs without gaining new privileges. The collector restricts database permissions to the owner. History is stored locally in SQLite without application-level encryption. Treat backups, reports and screenshots as private. Uninstalling leaves your history on disk.

The viewer asks for app identities, durations, coverage, tracker state and switch counts. Single-day flow reports also include a visits list when available. Each entry contains the app index and start and exclusive end times in Unix seconds. The graph report excludes window titles and full URLs. Only `flow --zen-sites` requests Zen domains. Its site rows use a `zen-site:` key prefix and a null open duration. App names, domains and timing can reveal private activity. The viewer makes no model requests. Optional CLI narration is disabled by default.

The collector is a separate writer. Title capture defaults to off. Browser domain capture defaults to enabled when a compatible source is available. Browser history defaults to off. Domain information is separate from application attribution. To explicitly disable these sources in the collector configuration use

```toml
[privacy]
title_capture = "off"
browser_domains = false
browser_history = false
```

For the standalone CLI, run `./bin/nagori --help` from the release or `target/debug/nagori --help` from a built checkout. Only the viewer's reporting path is covered by its read-only guarantee. Some maintenance and configuration commands write data.
