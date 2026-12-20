"""Local calendar navigation and graph data for the Nagori desktop."""

from dataclasses import dataclass
from datetime import datetime, timedelta

from theme import ink

PERIODS = {"Day": 1, "Week": 7, "Month": 30, "Year": 365}


def period(lens, offset, today):
    days = PERIODS[lens]
    end = today + timedelta(days=offset * days)
    return end - timedelta(days=days - 1), end


def date_label(first, last):
    if first == last:
        return first.strftime("%a, %b %-d, %Y")
    left = first.strftime("%b %-d" if first.year == last.year else "%b %-d, %Y")
    return left + " – " + last.strftime("%b %-d, %Y")


def duration(seconds):
    hours, rest = divmod(seconds, 3600)
    if hours:
        return f"{hours}h {rest // 60:02}m"
    if rest >= 60:
        return f"{rest // 60}m"
    return f"{seconds}s"


def open_label(seconds):
    return (
        duration(seconds) + " open" if seconds is not None else "Open time unavailable"
    )


@dataclass
class App:
    index: int
    name: str
    key: str
    opened: int | None
    seconds: int
    amounts: list
    tint: str

    @property
    def midpoint(self):
        """Time-weighted centre of activity within this report, from 0 to 1."""
        return sum((i + 0.5) * n for i, n in enumerate(self.amounts)) / (
            self.seconds * len(self.amounts)
        )

    @property
    def domain(self):
        return (
            self.key.removeprefix("zen-site:")
            if self.key.startswith("zen-site:")
            else ""
        )

    def matches(self, query):
        return query in self.name.casefold() or query in self.domain.casefold()


class History:
    def __init__(self, report, lens, presentation=False):
        self.presentation = presentation
        self.lens = lens
        self.tracker = report["tracker"]
        self.audio = report["background_audio"]
        self.bins = report["bins"]
        self.switches = {(a, b): count for a, b, count in report["switches"]}
        self.visits = report.get("visits", [])
        self.zen_sites = report.get("zen_sites")
        self.observed = sum(b["observed"] for b in self.bins)
        self.missing = sum(b["end"] - b["start"] for b in self.bins) - self.observed
        self.apps = []
        for index, row in enumerate(report["apps"]):
            seconds = sum(row["focus"])
            if seconds:
                self.apps.append(
                    App(
                        index,
                        row["label"],
                        row["key"],
                        row["open"],
                        seconds,
                        row["focus"],
                        "",
                    )
                )
        self.apps.sort(key=lambda a: (-a.seconds, a.name, a.key))
        for rank, app in enumerate(self.apps):
            app.tint = ink.colors[min(rank, len(ink.colors) - 1)]
        self.by_id = {a.index: a for a in self.apps}
        self.total = sum(a.seconds for a in self.apps)
        self.totals = [
            sum(a.amounts[i] for a in self.apps) for i in range(len(self.bins))
        ]
        self.low, self.high = 0, len(self.bins)
        if self.total and lens == "Day":
            # Keep quiet stretches within the day visible, with a little context at either edge.
            used = [i for i, n in enumerate(self.totals) if n]
            self.low = max(0, used[0] - 3)
            self.high = min(self.high, used[-1] + 4)

    def tick(self, i, detail=False):
        if self.presentation:
            return f"Interval {i - self.low + 1}" if detail else ""
        b = self.bins[i]
        at = datetime.fromtimestamp(b["start"]).astimezone()
        end = datetime.fromtimestamp(b["end"]).astimezone()
        if self.lens == "Day":
            return at.strftime("%H:%M") + (
                end.strftime(" – %H:%M %Z") if detail else ""
            )
        if self.lens == "Week" and detail:
            return at.strftime("%a %H:%M") + end.strftime(" – %H:%M")
        return at.strftime("%a %-d %b" if detail else "%b %-d")

    def groups(self, picked):
        """Keep a selected app visible, even when it would normally be grouped."""
        if len(self.apps) <= len(ink.colors):
            return self.apps
        shown = self.apps[: len(ink.colors) - 1]
        if picked and picked not in shown:
            shown[-1] = picked
        rest = [a for a in self.apps if a not in shown]
        return shown + [
            App(
                -1,
                "Others",
                "",
                sum(a.opened for a in rest)
                if all(a.opened is not None for a in rest)
                else None,
                sum(a.seconds for a in rest),
                [sum(values) for values in zip(*(a.amounts for a in rest))],
                ink.colors[-1],
            )
        ]

    def routes(self, groups):
        visible = {a.index for a in groups}
        routes = {}
        for (a, b), count in self.switches.items():
            pair = (a if a in visible else -1, b if b in visible else -1)
            routes[pair] = routes.get(pair, 0) + count
        return routes


class AppColors:
    """Keep familiar colors as rankings change without storing any app IDs on disk."""

    def __init__(self):
        self.slots = {}

    def apply(self, h, picked=None):
        palette = ink.colors[:-1]
        shown = h.apps[: len(palette)]
        if picked and picked not in shown:
            shown[-1] = picked
        free = list(range(len(palette)))
        assigned = {}
        for app in shown:
            slot = self.slots.get(app.key)
            if slot in free:
                assigned[app.key] = slot
                free.remove(slot)
        for app in shown:
            if app.key not in assigned and app.index != -1 and free:
                assigned[app.key] = free.pop(0)
        if len(self.slots) > 512:
            self.slots.clear()
        self.slots.update(assigned)
        for app in h.apps:
            app.tint = ink.colors[assigned.get(app.key, -1)]
