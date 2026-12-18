# Digital Seasons · 0.6.0 design proposal

The [roadmap](roadmap.md) calls for a continuous landscape of changing interests across months, with chapters people can revisit, name, merge and dismiss. The recommendations here describe a proposed desktop experience. The current release is 0.5.1.

## What would make it worth opening?

Memories answers “What happened on a particular day?” Seasons should answer “What changed across those months, and where can I see it happen?” Someone who used a music editor intensely in spring and again in autumn should be able to see both periods, open a representative day, and decide whether they belong to the same project.

Imagine a six-month view with music, drawing and programming as colored bands. Drawing grows in April, overlaps with music in May, and the recorder goes offline in June. Drag across May to see both interests. Select a week to inspect the days that contributed, then press Enter on a visit to open Replay. Alt+Up should restore the original range, zoom, app, selected chapter and cursor. A visible break stays in June even if the user names the entire span “Recording the EP.”

## 1. Make the landscape useful on first launch

Start with six months of daily observations, including dates without data. Allow a three-month and a year view. Pan to earlier dates, jump to a month, and zoom around the cursor. Keep time horizontal on narrow tiles and move the detail area below the landscape. Provide keyboard movement by day and week, a text equivalent for the highlighted date, and immediate transitions under reduced motion.

| Visual choice | Meaning | Guardrail |
| --- | --- | --- |
| Horizontal width | Local calendar time | Keep missing dates in place, including around daylight saving changes. |
| Band thickness | Recorded foreground duration | Use a consistent vertical scale throughout the visible range. Offer relative share as a separate labeled mode. |
| Color | Application identity | Keep the same app color across zoom levels. Group small contributors while allowing a pinned app to remain visible. |
| Broken or hatched area | Unobserved time | Break curves at missing dates. Show observed time in the inspector and flag partial days. |
| Flat baseline | Observed day with no visible focus | Distinguish a filtered report from an empty database. |
| Chapter overlay | An accepted or proposed interpretation | Draw overlapping chapters separately. Never add chapter totals together as if they were disjoint. |

Use weekly totals at low zoom and daily amounts at high zoom. If a week has holes, retain a day-level coverage strip. Smooth only for drawing, use original amounts for hover and avoid inventing peaks. Keep motion tied to scrubbing and zoom. An overview at rest should settle.

**Why show both time and share?** A rise from 10% to 40% can happen while the app stays at one hour and total recorded use falls from ten hours to two and a half. A convincing explanation should show both denominators and the observed dates behind them.

## 2. Separate observations from suggestions

The desktop can draw the landscape directly from the [Flow report](../../crates/nagori/src/flow.rs). Its current limit is 366 local dates. For shorter spans of seven days or less, aggregate the finer bins by local day. Use daily totals for the overview and fetch one-day visits only for drill-down. Cancel outdated reads during rapid navigation and cache only a bounded set of visible ranges.

The [Seasons reader](../../crates/nagori/src/seasons.rs) works on a separate discovery store. Discovery is [disabled by default](../../crates/nagori/src/config.rs). The review command reads cached evidence and creates no storage. A viewer with years of history can legitimately have zero saved discoveries. Show the landscape in that case. Offer an explicit local analysis action with progress, cancellation, the period covered and a last-updated indicator. Explain the separate storage before enabling it. Keep the activity database read-only.

| Current behavior | Implication for the desktop |
| --- | --- |
| Established findings need valid, method-compatible evidence. An unusual day alone is excluded. | A remarkable evening can appear in Memories without becoming a season. |
| One path requires at least 24 distinct qualifying dates spanning at least 28 calendar days, with four or more qualifying dates in each seven-day block anchored at the first date. | Show the actual supporting dates. The final partial block can reject an otherwise strong run. Test 28–32 day boundaries before changing the rule. |
| An alternate interest path accepts two adjacent 14-day segments with at least 12 qualifying or eligible days each. A trajectory segment also requires a stable or continuing state, at least 15 minutes per observed day and at least 5% share. | Explain which evidence qualified. An aggregate count must not be painted as individual known dates. |
| The review reads up to 100 chapters, 100 discoveries and 20 revisions per discovery, and returns at most 20 suggestions. | Label partial results. Add pagination and safe revision retrieval before claiming to show an entire history. |
| Hidden or dismissed discoveries are excluded from new suggestions. Saved chapters can still reference earlier evidence. | Reapply current app visibility and domain rules to saved titles, evidence, searches and previews. |

These thresholds are implemented selection rules. They do not establish that an interest began, ended or disappeared. Test weekend-only hobbies, alternating projects and sparse tracking separately. A person who draws every Saturday for three months may have a clear pattern that fails both paths. Allow manual chapters immediately. Evaluate a recurring-week pattern on synthetic histories before adding another automatic rule.

## 3. Give the user the last word

Each suggestion should show a proposed title, date range, supporting apps, observed dates, compared durations and an explanation. “Audio editing appeared on 25 recorded dates across four weeks” is defensible. “You became a musician” is a claim about a person the data cannot support.

The existing [chapter model](../../crates/nagori/src/discovery/model.rs) separates generated and user-authored titles and bounds. The [CLI](../../crates/nagori/src/discovery_cli.rs) already covers creating, naming, describing, editing dates, accepting, declining, updating evidence, archiving and restoring. Preserve those semantics in the viewer.

- **Keep** pins the evidence the user reviewed. Later analysis may offer revised dates without silently replacing their choices.
- **Name or edit** allows a title, note and date boundaries. Allow overlap because several interests can coexist.
- **Dismiss** removes a suggestion from the active list and offers recovery. It should leave the underlying activity and discovery intact.
- **Merge** needs a new operation. Preview both ranges, any gaps, proposed title, notes and overlapping evidence. Create one chapter and archive the originals in one transaction. Preserve their identities and pinned revisions for undo. Deduplicate shared evidence and compute focus from the union of source intervals. Do not count gaps as activity. Reject stale edits and support retry without duplicating a merge.

## 4. Delivery order and approval checks

1. **Read-only landscape and return navigation.** A new user can explore without a discovery store. Daily totals match Flow. A selected visit matches Replay. Alt+Up restores the exact location. Empty, partial and missing dates remain distinguishable.
2. **Evidence review.** Provide an explicit analysis path and show coverage, recency, limitations and reasons for suggestions. Verify no automatic writes on open, no fabricated continuity and no hidden app or domain leakage. In presentation mode suppress authored titles and free text as well as identifiers and dates.
3. **Chapter editing.** Round-trip manual and suggested chapters across restarts, renames, archive, dismissal and evidence changes. Verify a failed or repeated merge and undo leave no lost annotations or double counting.
4. **Performance and accessibility.** Measure first paint, panning, peak memory and idle work over synthetic one-, five- and ten-year databases. Verify 320 × 345 layouts, keyboard-only use, reduced motion, high DPI and interruption during rapid navigation.

The first approval milestone should be the spring-and-autumn example above. If someone can spot the two periods, understand the recording gap, revisit an actual visit and return to the same part of the landscape, the core experience is working.
