# Nagori release plan

Nagori is a private time capsule. A view should help someone recognize a day, notice a detail they had forgotten and find their way back to that moment.

Give a brief visit time to register and let a long stay feel long. Keep landmarks still while the playhead moves. Use color to follow an app across views and motion to show how the same history fits together. Describe what was recorded and leave the meaning to the person who was there.

Keep the viewer local and read-only, distinguish gaps from inactivity, and make every interaction work in a narrow tile or with reduced motion.

## 0.4.0 · Moving through time

1. Measure day navigation, frame pacing, resizing and idle work on a private copy of a real history. Publish only aggregate timings.
2. Save viewer preferences separately from collector configuration. Remember the chosen visualization, palette mode, Zen attribution and motion preference. Respect system accessibility and temporary launch flags.
3. Make the date a starting point for exploration. Add a month overview with activity colors, day selection, random recorded days, scrubbing, and a way back from a day. Keep app colors recognizable as rankings change.
4. Prefetch adjacent days into bounded memory. Cancel stale reads, refresh current data, and avoid retaining browser details when site attribution is disabled.
5. Carry the selected moment through graph changes. Pace continuous motion to the display, stop background work when hidden, and reduce unnecessary repainting during playback and resizing.
6. Check navigation, interrupted transitions, short and narrow tiles, preference recovery, and reduced motion. Run the full suite and verify the packaged archive. Back up and upgrade the local installation for hands-on review. Publish only after user sign-off.

## 0.5.0 · Memories

1. Find rediscoveries, first sightings, unusual app pairings, continuous paths, brief fascinations and anniversaries from the same observed visits as Replay. Provide a single-visit fallback for short histories. Never infer absence from gaps in coverage.
2. Give each kind of memory its own animated illustration. Connect its points to nearby dates and show daily focus on hover. Keep keyboard, narrow tiles and reduced motion usable.
3. Open the source visit in Replay and return to the same memory. Keep Zen attribution optional and compute stories locally without storing another history.
4. Test the combined 0.4.0 and 0.5.0 changes in the installed app. Wait for hands-on approval before publishing 0.5.0.

## 0.5.1 · Privacy and reliability

1. Show collector and browser diagnostics, including last report times, in the scrollable General settings. Support rechecking without losing visibility edits.
2. Allow a single launch with Zen attribution locked off, leaving saved preferences and recording unchanged.
3. Extend presentation privacy to application names, exact times, tooltips and captured frames. Test across all views, navigation and transitions.
4. Exercise recovery from failed background refreshes and long sessions before release.

## 0.7.0 · Personal artwork

Export stills, wallpapers and short loops. Preview locally and default to hiding application names, sites and timestamps.

## 1.0 · Everyday reliability

Polish fresh installs, updates and rollback. Improve collector status, pause controls, exclusions and backups. Automate dependency and archive audits and plan migration away from unmaintained dependencies.

## Release checks

Check calendar boundaries and time zones, interruption and resize behavior, keyboard navigation and reduced motion. Keep benchmarks comparable and separate rendering time from compositor presentation. Never ship activity data or private machine details.
