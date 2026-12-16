# Where did my time go today?

## Three directions for a new view

**Connections** gives each app a share of a circle, with lines linking apps that directly exchanged focus. Pick an app to follow the next step. Hover another to compare both directions. This is the implemented view. It answers both where time went and what the person tended to open next. A day without switches still has time arcs and a clock strip.

**Focus blocks** would pack rectangles proportional to uninterrupted visits. Selecting an app would regroup its visits side by side and reveal whether its time came from a few long stays or many short ones. Small visits would be difficult to target on a narrow tile.

**Return times** would arrange visits by how long it took to come back to each application. Opening a return would reveal what filled the interval. Single visits have no return time, making this a partial account of a quiet day.

## Earlier implementation measurements

These figures predate the switch report and the new circle renderer. They describe the earlier optimization pass only.

These are medians of five warm runs after one warm-up on the same machine. The database was read-only. No activity data or screenshots are included. Rust timings include starting the debug binary and capturing JSON through a pipe for completed ranges ending 2026-12-14. The new code reuses the ordered timeline for coverage and audio and caches app normalization. Day, week, month and year JSON matched the earlier implementation byte for byte.

| Operation | Before | After |
| --- | ---: | ---: |
| Rust day report | 95.92 ms | 55.65 ms |
| Rust 365-day report | 1,017.59 ms | 540.60 ms |
| Qt day graph redraw | 21.03 ms | 14.59 ms |
| Qt year graph redraw | 315.88 ms | 77.45 ms |
| Qt year list preparation | 142.10 ms | 0.72 ms |

Qt measurements used the offscreen platform and a 1366 × 690 window with the current day and year. The current day can advance between runs. Quadratic paths replace sampled polylines. List preparation defers sparkline generation to first paint, so the list timing excludes that work. These timings measure individual operations and do not predict compositor frame rates.

## Motion pass

View changes match applications by report ID. The edges of each arc, tile or ridge move through separate positions in focus order before settling into their new geometry. For fast repeated switches, a short fade starts at the visible frame. Date changes hold the previous frame during a short read and dim it under a loading message during a longer read.

I measured a 1020 × 810 Qt offscreen window with the Year report, sampling 38 forced repaints per switch at animation times from 10 to 454 ms in 12 ms increments. The initial transition repainted the live destination under the animation. The revised version caches both endpoint frames, paints only the moving shapes between them, and releases the frames at completion.

| Destination | Initial median repaint | Revised median repaint |
| --- | ---: | ---: |
| Mosaic | 9.48 ms | 4.56 ms |
| Rhythm | 23.96 ms | 5.09 ms |
| Connections | 10.45 ms | 5.45 ms |

These figures exclude initial frame capture, report loading and compositor presentation. I also exercised all three views, rapid switching, reduced motion and period navigation at eight window sizes with Qt scale factors of 1 and 1.5.
