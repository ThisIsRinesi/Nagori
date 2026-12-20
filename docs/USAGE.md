# Using Nagori

## Installation and recording

From a verified release directory, run `./install.sh` without sudo and confirm recording. Use `./install.sh --viewer-only` to install the frontend and CLI without managing a collector. For unattended setup, `./install.sh --yes` confirms the recording prompt. The installer checks dependencies and leaves system packages alone. If using a virtual environment, set `NAGORI_PYTHON` to its Python executable during setup and keep that environment available.

The app menu entry opens **Nagori**. Its desktop actions open Bloom or Replay directly. If your launcher is text-based, use `~/.local/bin/nagori-viewer`. The reporting command is `~/.local/bin/nagori-cli`. Setup copies the application into `$XDG_DATA_HOME/nagori-standalone`, separate from the history database, and places the desktop entry and icon in the XDG applications and icon directories.

The user service `nagorid.service` waits for a Hyprland session and starts the collector with the current compositor and Wayland display. With multiple Hyprland sessions it uses the user manager’s matching signature, or waits for a single unambiguous session. The viewer never starts the collector itself.

- Use `~/.local/bin/nagori-setup --status` for the installation location and service status. The service can be active while waiting for Hyprland. Open Settings to check whether the tracker is reporting. See recent service messages with `journalctl --user -u nagorid.service -n 30`.
- To stop or resume recording for this session, use `systemctl --user stop nagorid.service` or `systemctl --user start nagorid.service`. To disable or enable recording across logins, use `systemctl --user disable --now nagorid.service` or `systemctl --user enable --now nagorid.service`.
- If a database writer or an active or enabled `nagori.service` or `nagorid.service` is detected on first install, setup leaves it alone. Manage that collector with its original tools. Back up history before switching. Never run two collectors on the same database.
- Upgrade by running the new release’s installer. Setup checks the installed files against its receipt and refuses conflicting or locally edited files. It preserves the managed service’s enabled and running states.
- Use `~/.local/bin/nagori-setup --uninstall` to remove the managed service, application and shortcuts. The database, configuration and unrelated installations remain in place.

## Follow the day

Run `./nagori` to see today, or supply `--date YYYY-MM-DD` for a previous local day. Day, Week, Month and Year span 1, 7, 30 and 365 local dates respectively. Today ends at report time. Use the arrows or Alt+Left and Alt+Right to step by a whole period.

### Browse the shelf

The shelf below each graph shows up to five recorded periods, or three in a narrow window. Changing Day, Week, Month or Year changes the shelf to match. Each miniature uses that period’s activity and shows total focused time across visible apps. Hover for the full date range. The shelf checks up to eight nearby periods and skips those without visible focus. The date arrows still move one period at a time, including through gaps.

Select a miniature to open that period in the same view. The underline marks your current period. Use the clock beside the period menu to see the timeline, coverage and playback hints. Press **T** to switch between the shelf and timeline without changing your place. Memories has its own navigation. Presentation mode hides the shelf and uses the anonymous timeline.

### Travel through time

Click the date or press **Ctrl+G**. Each ring represents a day. The arcs divide focused time between applications, and a thicker ring means more focus time relative to the busiest day in the month. A dotted circle marks a day with no coverage. An empty solid disc means the tracker observed the day but there was no matching focus. Hover a date to see its duration and leading app.

- Type part of an application name to filter the rings. With Zen attribution enabled you can also search recorded domains. Press Enter in the search field to open the first match. **Surprise me** chooses a random day with matching activity in the displayed month.
- Use the arrow keys in the day grid, Enter to open a date, Page Up or Page Down to change months, and Escape to close. Scroll over the grid to change months.
- Drag or scroll over the header date to step through the current period. In a longer period, click the timeline to open a day. Double-click in Replay, Night Sky or Bloom, where a single click seeks instead. Press **Alt+Up** to return to the previous range.
- The viewer preloads nearby periods in memory. It caches up to nine raw reports within 8 MiB, with a 15-second lifetime for ranges ending today and five minutes for past ranges. F5 clears the cache and rereads the report. Switching Zen attribution clears the cache as well.

### Settings

Click the sliders at the top right, press **Ctrl+,** or start Nagori with `--settings`. Press Escape or click outside the panel to close it. **General** includes wallpaper colors, reduced motion, Zen attribution and a choice of opening view and period. Choose **Last used** to remember the selected tab. Choose Day, Week, Month or Year under **Opening period**. Flags such as `--view bloom` and `--period week` override those choices for one launch. A specific `--date` opens a day. The bottom of the panel shows tracker and browser status when there is enough room.

Scroll down in **General** to **Recording** for the last collector heartbeat and browser report in local time. Select **Check again** to refresh the status. An old browser report can mean the browser is closed. A heartbeat confirms that the collector checked in. It can arrive while you are idle.

**Apps** lists recorded applications across all dates. Search by display name, original name or window class. Choose **Rename** or press **F2** on a row. Enter a name, then press **Enter** or choose **Done**. **Reset** restores the original name. Names apply to past and future reports. Two apps with the same display name keep separate totals.

Click the eye or focus the list and press Space to change visibility. **Hidden** filters the list to hidden entries. **Show all** restores visibility for every app, including entries outside the current search. It keeps custom names. Choose **Apply changes** to save both names and visibility or **Discard** to undo pending edits. If another program changes the configuration first, reload the list and try again.

Hiding apps changes historical and future reports. The graphs, calendar, Replay, Memories and app totals omit hidden apps. A hidden visit between two visible apps does not create a switch. Hiding Zen also hides its sites. Recording continues normally, including domain capture when enabled. Showing an app again restores its recorded history. **Raw exports, backups and the database still contain hidden activity.**

Custom names use the `alias` field under each app in `[apps]`. The report filter uses normalized app classes in `[display].hidden_apps` in the selected `config.toml`. This setting follows the config path even with a custom database. Use an explicit `--config` for a separate filter. The settings writer checks for concurrent edits and replaces the config atomically. The names and visibility list contain app identities, so treat that file as private.

**About** shows the version supplied by the local Nagori binary. **Check for updates** makes a manual request to the public GitHub releases API. It sends no reports, app names or settings. **View release** opens the latest stable release in your browser. Install updates manually using the installation steps above.

### Viewer preferences

Under **General → History**, turn on **Smooth brief switches** to ignore accidental focus changes as you move the pointer across windows. After an app has focus for at least three seconds, consecutive visits under three seconds count toward that app. For example, ten seconds in an editor, two in a terminal and five back in the editor appear as one 17-second visit. A three-second visit still counts as a switch.

This option starts off. It applies to the graphs, Replay, Memories, calendar, shelf and keepsakes. It resets at local midnight, at a gap in visible focus and at a separate Zen site. Recorded website intervals, overall focus time, open time and the original database stay unchanged. Turn it off to see the original visits. The CLI accepts `--smooth-switches` on `flow` and `memories`.

The viewer stores the opening view and period, last selected tab, Mosaic layout, switch smoothing, Zen attribution, wallpaper palette mode and reduced-motion setting in `$XDG_CONFIG_HOME/nagori/viewer.json`. It writes that file atomically with owner-only permissions. It stores no dates, queries, app names or sites there. Launch flags apply to that session. A custom database or collector configuration path isolates the viewer from normal preferences. System reduced motion takes priority.

Colors follow familiar apps within the session as their rankings change, subject to the available palette. Replay, Night Sky and Bloom share previous, play and next buttons. Switching between them carries the timeline position and pause state. The dot on the timeline takes the active app’s color. In a gap Replay seeks to the next recorded visit where possible. Other graphs retain the timeline marker while you explore the same selection. Continuous motion follows the display refresh rate up to 144 Hz and pauses when the window is hidden or Qt reports it is no longer exposed.

## Choose a view

Use the selector above the graph. Keys 1–6 switch graphs while keeping the period and selected application. Key 7 opens Memories for the year ending on the last date in that period. Replay opens on first launch. Use the view name to start elsewhere, for example `./nagori --view connections`.

The tabs stay above the scrolling content. On narrow tiles they show icons, with names and shortcuts on hover. Follow an app’s color as ribbons carry it into the next view, including the panes in Mosaic and the grooves in Replay. When entering Bloom, the ribbons narrow along the growing stems before the petals open. The moving shapes illustrate the transition. Read proportions from the settled graph. Switching again blends the visible frame into your latest choice.

**1 · Connections** maps focused time to arcs. Read each app's name and duration beside its arc. On narrow tiles the labels move below the circle. The lines connecting two arcs show direct switches between the two apps.

- Hover an app to reveal its most frequent next destination. Click to isolate it. The totals change to its focus time and switches out.
- While one app is selected, hover a second. The right arrow counts switches from the selection to the hovered app. The left arrow counts switches back. Press Escape or click the selection again to clear it.

**2 · Mosaic** compares shares of focused time. Choose **Tiles** or **Stained Glass** between the totals. Nagori remembers your choice. Switching layouts keeps the period and selected app. Click an app to isolate it. Click it again or press Escape to clear the selection.

- **Tiles** sizes each tile by the app’s share before spacing. Hover a small tile to read its full name and duration. The contours inside larger tiles show when the app was active, scaled to its own peak.
- **Stained Glass** fills the window with colored panes. Each app’s share of focus time determines its area. The period and timing of activity shape the seams. In the main view, each piece represents one active timeline interval, sized by the time spent in that interval. The shelf keeps the app boundaries and combines fine pieces so they stay legible. Light moves through the pieces in time order, then settles. Hover a piece to see its time and duration, or move along the timeline to light up the matching pieces. Use **Ctrl+K** to select a tiny region by name.

**3 · Rhythm** plots each application's focus on a shared time axis and vertical scale. Move across a row to see all app durations for the same interval. A shaded stretch with dashes means there is no tracking coverage. Peak focus shows the largest bin total for all apps or for the current selection. The curves interpolate between bin centres.

**4 · Night Sky** gives each app a constellation. Each star in Day represents one foreground visit. Longer visits glow more brightly. The light and timeline needle follow the same compressed visit clock as Replay. The light flies between stars only for direct handoffs. It fades across gaps, skipped apps and the end of the loop. The fine lines connect nearby stars for the illustration. Hover over a star for its time and duration, or move along the timeline to light up the matching stars. Click a star to fill the sky with that app’s visits.

Press **P** to pause or resume. Drag the timeline to seek and use Left or Right to step. Switch between Night Sky, Replay and Bloom to follow the same moment. Reduced motion keeps the star still and lets you step manually.

When only summaries are available, including Week, Month and Year, stars in the same interval light together because the precise switch order is unknown. Double-click the timeline to open a day. Each app or group gets one star for each interval in which it had focus. The star’s duration is its total in that interval. Select an app to see its own stars. Start here with `./nagori --view night-sky`.

**5 · Bloom** grows a bouquet in the colors of your wallpaper palette. Each flower represents an app or group. The arrangement varies with the period, focus time and when each app was active. The shelf shows the bouquet in full bloom. In Day, each recorded visit adds one petal. Longer visits reach farther from the center, with length scaled logarithmically up to two hours. When only interval summaries are available, each flower adds a petal for each interval when it had focus. Petals from the same interval open together.

- Watch the stems grow and petals unfurl in recorded order. Playback skips idle gaps and compresses time. Click the play button or press P to pause, resume or grow the bouquet again.
- Drag the timeline to rewind or advance. Use Left and Right to step one petal at a time. In longer ranges, double-click the timeline to open a date.
- Hover a petal to see its time, name and duration. Click to isolate the app. Click again or press Escape to return to the bouquet.
- Reduced motion opens the full bouquet and stops all ambient movement. Scrubbing and stepping still work. P switches between the buds and the full bouquet. Start here with `./nagori --view bloom`.

**6 · Replay** plays the selected period as a silent vinyl record. The oldest visit sits at the outer edge. Wider grooves represent longer visits. The label’s color and pattern follow the current app.

- Drag across the grooves to seek, or click the center label to play or pause.
- Press **P** to play or pause. Left and Right step between visits. Press **R** or click the die for a random moment.
- Use the speed menu beside the visit count to choose **0.5×**, **1×** or **2×**. Your place stays the same. Speed applies to Replay for this session.
- When there’s room, **Moments to revisit** keeps up to three visits in place as the record plays. Nagori picks the longest visit to each app, keeps the longest of those and lists them in time order. When following one app, you see its longest visits. Click a row to return to that moment.
- Drag the progress bar to move within a visit. Press **T** to show the timeline and click it to jump to a time. A gap advances to the next available visit when possible.
- Click the current app’s name to play only its appearances. Click it again or press Escape to return to all apps.
- Reduce motion stops autoplay, rotation and transitions. Use the buttons or keyboard to step through visits.

Day follows recorded foreground visits in order and loops at the end. Adjacent intervals for the same app merge. Playback skips gaps, pauses and idle stretches without a foreground app. Captions point out first visits and returns. They describe a switch only when the two visits touch in the recording.

At **1×**, a one-second glance plays for four seconds, a minute for about eight seconds and half an hour for about 29 seconds. Longer stays always get more time. Groove widths and displayed durations use the original times. Very brief visits can be smaller than a pixel, so use the arrow keys to reach them individually.

Week, Month and Year play highlights. Each interval with activity features the app with the most recorded foreground seconds in that interval. When an app is selected, only intervals containing that app play. The displayed duration is its time within the interval. The same highlight mode works with older day reports lacking visits.

### 7 · Memories

Press **M** or **7**, or launch with `./nagori --view memories`. The date at the top is the end of the album. The date beside the artwork is the visit you can replay. To explore a different year, choose an earlier end date in the calendar.

- Use Left and Right to browse or **R** to shuffle. Press **Enter** or **Replay moment** to open the recorded visit. **Alt+Up** returns to your place in the album.
- Each bright bead represents a day with matching focus. The star marks the selected day. The moving lights illustrate the story. Hover a bar to see the date, duration and corresponding bead. Click a bar with activity to replay that day.
- Most charts show up to 29 dates around the visit. Then and now shows two groups of 28 dates, with a break between periods. The labels under the groups give their start dates and totals. The left and right loops of the illustration represent those periods. The wider loop marks the larger share of recorded focus. Replay opens a long visit from that period. Heights compare daily focus for the featured app, both apps for a pair, or all apps for a rabbit hole. A small rounded mark means zero matching focus. A dash means no coverage.

Nagori selects up to 18 memories, with at most two of each kind. When it has at least six candidate dates it shows each day once and features each name at most twice. The album covers the same date a year earlier through the selected end date. For February 29 it looks back 365 days. First visits and comparisons can reach further back into visible history. It uses only recorded observations. A gap in tracking cannot tell you whether you used an app.

| Memory | Evidence |
| --- | --- |
| The first visit · Anniversary | The first recorded visit to an app in visible history. On its anniversary, the album can take you back several years. The date must match exactly, including February 29. |
| Longest evening | The featured app’s highest recorded focus between 6 pm and midnight across completed evenings in this album. |
| Weekend record | The featured app’s highest Saturday and Sunday total, with coverage on both days. Both kinds of record require at least 30 minutes and another period with focus in the same app. |
| Then and now | An app’s share of all recorded focus changed by at least three percentage points between the first 28 days and the last 28 completed days. The periods must be separate and each needs at least seven days with coverage. |
| On this day | The longest visit on the anniversary date. |
| Old friends | Two consecutive recorded dates for an app at least 14 days apart, with a minute or more on each date. |
| In tandem | At least two direct switches in each direction in a day. Exchanges concentrated on one date get more weight. |
| Rabbit hole | At least seven consecutive visits to at least three apps or sites over 5–90 minutes, without a break or a change of date. |
| First sighting | The earliest visit in this album for an app seen on at least three dates for at least 15 minutes total. The app may have appeared before this window. |
| A brief fascination | At least 75% of an app’s recorded focus within 14 days, spanning at least three active dates and ending at least a week before the album ends. It needs an hour of focus across the album. |
| A moment in time | A single long visit, available even with a short history. |

The read-only CLI report is `nagori-cli memories --through YYYY-MM-DD`. Add `--zen-sites` to include confirmed Zen domains when permitted. Unidentified sites never headline a memory. Reports include app labels, visit times and nearby daily totals. Treat them as private. Nagori calculates the album locally on demand and does not save a separate copy.

### Save a keepsake

Choose the download icon beside Settings or press **Ctrl+E**. In Memories, this uses the day of the replayable visit. In a graph, it uses the whole visible period, even if you have selected one app. Choose **Vinyl**, **Bloom** or **Stained Glass**, review the still preview and choose **Save animation**.

The five-second loop is a 720 × 720 animated WebP. It needs Qt’s WebP image plugin. Saving happens locally. Cancelling leaves an existing file intact. The artwork shows relative activity, colors and the period type. It omits app names, domains, dates and clock times. Export is unavailable in presentation mode.


## Presentation mode

Press **Ctrl+Shift+P** from the main viewer or choose **Present** in General settings before sharing. Wait for **Presenting** to replace the date. Press the shortcut again after sharing to restore the normal view. This also restores your previous Zen display choice.

For a session that stays in presentation mode until the window closes, launch with `./nagori --presentation`. The viewer groups Zen, replaces app names and icons with numbered labels and generic badges, and hides dates and clock times. It clears old transitions and cached days when switching. Calendar and Settings are unavailable while presenting. Use the arrows to travel, **Ctrl+K** for the numbered list, and the usual view and playback keys.

Durations, relative patterns, counts and artwork remain visible. These can reveal habits. Presentation mode only changes this window. Recording continues and the database, raw exports and other windows are unaffected.

## Zen websites

Press **Z** or toggle **Show Zen as websites** in Settings. The setting starts off and applies across views, dates and future launches. Use `./nagori --zen-sites` to request site attribution for this launch. Settings explains when no sites are available for a graph. Press Ctrl+K to select a site grouped under Others.

Launch with `./nagori --no-zen-sites` to keep Zen grouped even if your saved preference shows websites. The switch and Z shortcut cannot reveal sites during this session. The saved preference and collector configuration stay unchanged. App names, dates and activity times remain visible.

With the toggle on, each recorded Zen domain becomes a separate entry. Nagori removes the leading `www.` and keeps other subdomains separate. The viewer uses the domain confirmations already recorded in Nagori and respects `privacy.browser_domains`. It never consults Zen's history files or fetches site icons.

Graphs and Memories show short names such as **Reddit**, **GitHub** and **News.example** for `reddit.com`, `github.com` and `news.example.co.uk`. The viewer drops the last suffix and recognizes common two-part endings like `.co.uk`. Two domains with the same short name still have separate totals. Hover a site in the Ctrl+K list to see its full domain, or search for the domain in the calendar.

Only the overlap with observed, unpaused Zen foreground time counts. Unconfirmed portions remain under **Zen · Unknown site**. If the period has no recorded Zen domains, Zen stays grouped. Switching directly between sites counts as a switch in this view. The total foreground time stays the same. Other browsers stay grouped.

Open time belongs to the browser window. The app menu marks open time as unavailable for individual sites. Turn off the toggle to see Zen’s open duration.

## Wallpaper colors

The viewer checks for a generated palette on launch and about every five seconds. It reads the first usable file in this order, using the standard XDG cache, state and configuration directories. The paths below show their defaults.

1. `~/.cache/skwd-wall-v2/colors.json` with additional colors from a matching `scheme.json` alongside it
2. `~/.local/state/omarchy/current/theme/colors.toml` or `~/.config/omarchy/current/theme/colors.toml` when Python provides `tomllib`
3. `~/.cache/wal/colors.json`

Nagori adjusts contrast and fills in missing or repeated accents to help distinguish applications. Missing, unreadable or invalid palettes fall through to the next source, then to Nagori's built-in colors. The viewer never changes the wallpaper or runs a theme generator.

Settings shows the current palette source. Uncheck **Wallpaper colors** to use the built-in colors, or start with `./nagori --builtin-colors`.

## Shared controls

- Click an app in a graph to focus on it. Click again or press Escape to clear the selection.
- Use **T** or the clock to switch between the shelf and the timeline. Hover an app in a graph to highlight its color on the timeline. While an app is selected, the timeline stays on that app.
- Press Ctrl+K or click the app selector where available for the full application list. Hover a menu entry for open time.
- Each tall clock tick takes the color of the leading app or group in that interval. In Day, each hour takes the same width, including gaps.
- Dots mark untracked intervals. Short grey ticks show recorded time with no focus in the current selection. The period total also counts missing time in partially recorded intervals.
- Hover to see the total and leading contributors. The readout stays on that interval while Replay continues. Select an app to isolate its ticks. In longer periods, click an interval to open its starting date. Night Sky, Bloom and Replay use a double-click and reserve dragging for seeking.
- Moving highlights indicate switch direction in Connections. Press Space or choose Reduce motion in Settings to make graph, selector and total changes immediate. This also stops any animation already in progress. Launch with `--reduce-motion` to keep motion off. All counts and comparisons remain available.
- F5 reloads. Current ranges refresh about once per minute. When a read fails, the viewer retries after 5, 10, 20, 40 and then 60 seconds while in view. A successful read resets the delay. Settings includes a shortcut back to today.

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

The viewer reads the activity database without writing to it. The viewer asks for app identities, durations, coverage, tracker state and switch counts. Single-day flow reports also include a visits list when available. Each entry contains the app index and start and exclusive end times in Unix seconds. The graph report excludes window titles and full URLs. The viewer requests Zen domains only with `--zen-sites` in Flow or Memories. Its site rows use a `zen-site:` key prefix and a null open duration. App names, domains and timing can reveal private activity. The viewer makes no model requests. Optional CLI narration is disabled by default.

The collector is a separate writer. Title capture defaults to off. Browser domain capture defaults to enabled when a compatible source is available. Browser history defaults to off. Domain information is separate from application attribution. To explicitly disable these sources in the collector configuration use

```toml
[privacy]
title_capture = "off"
browser_domains = false
browser_history = false
```

For the standalone CLI, run `./bin/nagori --help` from the release or `target/debug/nagori --help` from a built checkout. Only the viewer's reporting path is covered by its read-only guarantee. Some maintenance and configuration commands write data.
