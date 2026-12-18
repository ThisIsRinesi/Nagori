# Navigation and motion in 0.4.0

Compared 0.3.1 and 0.4.0 viewer code with the same release backend, a private temporary copy of recorded history, a missing config path, the built-in palette, Qt 6.12.1 offscreen and a 1020 × 810 initial window. The Rust reporting logic was unchanged. Only aggregate timings are retained.

| Operation | 0.3.1 median / p95 (ms) | 0.4.0 median / p95 (ms) |
| --- | ---: | ---: |
| Alternate two completed days | 13.33 / 14.76 | 0.76 / 2.44 |
| Replay resize | 15.97 / 18.38 | 3.96 / 6.05 |
| Night Sky resize | 12.77 / 14.01 | 2.00 / 3.42 |
| Bloom resize | 34.29 / 37.62 | 7.56 / 8.70 |
| Replay redraw | 2.16 / 2.85 | 2.14 / 2.68 |
| Night Sky redraw | 0.15 / 0.21 | 0.17 / 0.31 |
| Bloom redraw | 0.75 / 1.09 | 0.62 / 0.90 |

With motion reduced, force 55 synchronous graph repaints per view. For resizing, perform 19 consecutive window resizes from 900 × 690 in steps of 9 × 6, processing pending Qt events once after each step. Restore the original size and settle between views. The optimized renderer reuses artwork during the resize and redraws it at full resolution after a 100 ms pause. The timings exclude that final redraw.

For navigation, allow 550 ms for prefetch and alternate 18 times between two adjacent recorded days in Replay. Time from the navigation request to report delivery and synchronous layout work. This measures warm navigation. It excludes subsequent painting and presentation and does not indicate cold database speed.

With Replay playing, count timer callbacks over 1.3 s for each requested rate. For 60, 120 and 144 Hz, the previous fixed timer delivered 41, 40 and 40 callbacks per second. The new timer delivered 59, 119 and 144. Hiding the window stopped playback timers in both builds. Offscreen callbacks do not establish frame rates on physical displays.
