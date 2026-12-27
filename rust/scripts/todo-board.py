#!/usr/bin/env python3
"""Render rust/TODO.md as a status board (one static HTML file, no dependencies).

Status comes from the checkbox markers the port loop already maintains:

  [ ] todo            [~] implementation     [x] finished
  [!] blocked         [?] needs a decision   [-] won't do

Usage:
  python3 rust/scripts/todo-board.py                 # writes rust/TODO-BOARD.html
  python3 rust/scripts/todo-board.py --watch         # rebuild whenever TODO.md changes
  python3 rust/scripts/todo-board.py --input X --output Y
  python3 rust/scripts/todo-board.py --no-scan       # skip reading the session logs

The board also shows progress over time (one snapshot per commit of TODO.md, read from git)
and a timeline of when agents were running and when todos were finished. Agent activity is
read from the local Claude Code session logs and kept in TODO-BOARD-activity.json.
"""

import argparse
import html
import json
import os
import re
import subprocess
import time
from datetime import datetime, timedelta, timezone
from pathlib import Path

RUST_DIR = Path(__file__).resolve().parent.parent

STATUS_BY_MARK = {
    " ": "todo",
    "~": "implementation",
    "x": "finished",
    "!": "blocked",
    "?": "decision",
    "-": "wont-do",
}
LABELS = {
    "todo": "Todo",
    "implementation": "Implementation",
    "finished": "Finished",
    "blocked": "Blocked",
    "decision": "Needs decision",
    "wont-do": "Won't do",
}
# Board columns. Blocked, needs-decision and won't-do cards all land in "Parked".
COLUMNS = [
    ("todo", "Todo"),
    ("implementation", "Implementation"),
    ("finished", "Finished"),
    ("parked", "Parked"),
]
PARKED = {"blocked", "decision", "wont-do"}

SECTION_RE = re.compile(r"^## (?:(\d+[A-Z]?)\. )?(.*)$")
ITEM_RE = re.compile(r"^(\s*)- \[([ x~!?-])\] (.*)$")
ID_RE = re.compile(r"^\*\*([^*]+)\*\*\s*(.*)$")
DONE_RE = re.compile(r"done (\d{4}-\d{2}-\d{2})")
TITLE_CUT_RE = re.compile(r"[.:](\s|$)| — ")
# A decision item's answer lines, written as sub-bullets under it in TODO.md:
#   - Question: Should we ...?
#   - (a) First option
#   - Recommended: a, because ...
QUESTION_RE = re.compile(r"^- Question:\s*(.*)$")
OPTION_RE = re.compile(r"^- \(([a-z])\)\s+(.*)$")
RECOMMENDED_RE = re.compile(r"^- Recommended:\s*(.*)$")


def clean(text):
    text = re.sub(r"`([^`]*)`", r"\1", text)
    return text.replace("**", "").strip()


def short_title(text, limit=110):
    m = TITLE_CUT_RE.search(text)
    title = text[: m.start()] if m and m.start() >= 12 else text
    if title.count("(") > title.count(")"):  # cut before an unclosed "(...)"
        title = title[: title.rfind("(")] or text
    title = title.strip().rstrip(":;,").strip()
    if len(title) > limit:
        title = title[: limit - 1].rstrip() + "…"
    return title


def parse(markdown):
    """Return a list of sections: {key, title, items: [item]}, in file order."""
    sections = []
    current = None
    lines = markdown.splitlines()
    i = 0
    while i < len(lines):
        line = lines[i]
        if line.startswith("## "):
            m = SECTION_RE.match(line)
            key, title = m.group(1), m.group(2)
            if key is None:
                current = None  # un-numbered prose sections hold no todos
            else:
                current = {
                    "key": key,
                    "title": re.sub(r"\s*\(.*$", "", title).strip(),
                    "items": [],
                }
                sections.append(current)
            i += 1
            continue

        m = ITEM_RE.match(line)
        if not m or current is None:
            i += 1
            continue

        mark, body = m.group(2), m.group(3)
        parts = [body]
        j = i + 1
        while j < len(lines):
            nxt = lines[j]
            if (
                not nxt.strip()
                or nxt.startswith("#")
                or nxt.strip() == "---"
                or ITEM_RE.match(nxt)
            ):
                break
            parts.append(nxt.strip())
            j += 1

        full = " ".join(parts)
        id_match = ID_RE.match(body)
        item_id = id_match.group(1) if id_match else ""
        head = id_match.group(2) if id_match else body
        question, options, recommended, rest = "", [], "", []
        for part in parts[1:]:
            if q := QUESTION_RE.match(part):
                question = clean(q.group(1))
            elif o := OPTION_RE.match(part):
                options.append((o.group(1), clean(o.group(2))))
            elif r := RECOMMENDED_RE.match(part):
                recommended = clean(r.group(1))
            else:
                rest.append(part)
        text = clean(" ".join([head] + rest))
        date = DONE_RE.search(full)

        current["items"].append(
            {
                "id": item_id,
                "title": short_title(clean(head)) or item_id,
                "text": text,
                "status": STATUS_BY_MARK[mark],
                "done": date.group(1) if date else "",
                "question": question,
                "options": options,
                "recommended": recommended,
                "section": f'{current["key"]}. {current["title"]}',
            }
        )
        i = j
    return sections


def git_history(src):
    """Read every commit of the TODO file, oldest first.

    Returns (info, snapshots). info maps an item id to the date it first went into progress
    and the date and time it last became finished. snapshots holds one entry per commit:
    {"at": datetime, "counts": {...}}, the board's totals at that commit. Items that only
    exist in uncommitted edits have no entry. Returns ({}, []) outside a git checkout.
    """
    cwd = str(src.parent)
    try:
        log = subprocess.run(
            ["git", "-C", cwd, "log", "--reverse", "--format=%H %cI", "--", src.name],
            capture_output=True, text=True, check=True,
        ).stdout
    except (OSError, subprocess.CalledProcessError):
        return {}, []

    info = {}
    snapshots = []
    for idx, line in enumerate(log.splitlines()):
        if not line.strip():
            continue
        sha, stamp = line.split()
        at = datetime.fromisoformat(stamp).astimezone()
        day = stamp[:10]
        # The oldest commit is the file's first snapshot: whatever it shows was already
        # in that state before git tracked it, so it gives no start or finish date.
        baseline = idx == 0
        try:
            text = subprocess.run(
                ["git", "-C", cwd, "show", f"{sha}:./{src.name}"],
                capture_output=True, text=True, check=True,
            ).stdout
        except subprocess.CalledProcessError:
            continue
        seen = {}
        items = []
        for sec in parse(text):
            for it in sec["items"]:
                items.append(it)
                if it["id"]:
                    seen.setdefault(it["id"], it["status"])
        snapshots.append({"at": at, "counts": count(items)})
        for iid, status in seen.items():
            rec = info.setdefault(
                iid, {"started": "", "finished": "", "finished_at": None, "_status": "", "_pre": False}
            )
            if baseline:
                # Progress that began before git tracked the file has no start date.
                rec["_status"] = status
                rec["_pre"] = status in ("implementation", "finished")
                continue
            if status in ("implementation", "finished") and not rec["started"] and not rec["_pre"]:
                rec["started"] = day
            if status == "finished" and rec["_status"] != "finished":
                rec["finished"] = day
                rec["finished_at"] = at
            if status != "finished":
                rec["finished"] = ""
                rec["finished_at"] = None
            rec["_status"] = status
    return info, snapshots


# ---- agent activity -------------------------------------------------------------------
#
# "When was an agent running" comes from the Claude Code session logs of this checkout.
# Those logs are local and get cleaned up after a while, so what is read from them is kept
# in a small file next to the board (TODO-BOARD-activity.json) and only ever added to.

STORE_GAP = timedelta(minutes=5)  # log lines this close together are stored as one stretch
RUN_GAP = timedelta(minutes=15)  # a pause this short still counts as "running" on the timeline
STAMP_RE = re.compile(rb'"timestamp":"(\d{4}-\d\d-\d\dT\d\d:\d\d):\d\d[^"]*Z"')
BRANCH_RE = re.compile(rb'"gitBranch":"([^"]*)"')
CWD_RE = re.compile(rb'"cwd":"([^"]*)"')
STAMP_FMT = "%Y-%m-%dT%H:%M"


def merge_spans(spans, gap):
    """Merge [start, end] datetime pairs that overlap or sit within `gap` of each other."""
    out = []
    for start, end in sorted(spans):
        if out and start - out[-1][1] <= gap:
            if end > out[-1][1]:
                out[-1][1] = end
        else:
            out.append([start, end])
    return out


def session_log_dirs():
    """The session-log folders of this checkout (and of clones under rust/)."""
    repo = RUST_DIR.parent
    encoded = re.sub(r"[^A-Za-z0-9]", "-", str(repo))
    roots = [Path.home() / ".claude" / "projects"]
    if os.environ.get("CLAUDE_CONFIG_DIR"):
        roots.append(Path(os.environ["CLAUDE_CONFIG_DIR"]) / "projects")
    found = {}
    for root in roots:
        for d in [root / encoded, *root.glob(encoded + "-rust-*")]:
            if d.is_dir():
                found[d.resolve()] = True
    return list(found)


def scan_session_logs(since):
    """Minutes with agent activity on the port, per session id, from logs changed after `since`.

    A log line counts when it was written on a rust-port branch or from a folder under rust/.
    Sub-agent logs count toward the session that started them.
    """
    rust_prefix = str(RUST_DIR).encode()
    minutes = {}
    for d in session_log_dirs():
        for f in [*d.glob("*.jsonl"), *d.glob("*/subagents/*.jsonl")]:
            try:
                if f.stat().st_mtime < since:
                    continue
                sid = f.relative_to(d).parts[0].removesuffix(".jsonl")
                with open(f, "rb") as fh:
                    for line in fh:
                        # The fields sit at either end of a line; lines can be megabytes long.
                        head, tail = line[:4000], line[-4000:] if len(line) > 4000 else b""
                        m = STAMP_RE.search(head) or STAMP_RE.search(tail)
                        if not m:
                            continue
                        b = BRANCH_RE.search(head) or BRANCH_RE.search(tail)
                        w = CWD_RE.search(head) or CWD_RE.search(tail)
                        if (b and b"rust-port" in b.group(1)) or (w and w.group(1).startswith(rust_prefix)):
                            minutes.setdefault(sid, set()).add(m.group(1).decode())
            except OSError:
                continue
    return minutes


def load_activity(path, scan):
    """Return the stored activity as {session id: [[start, end], ...]} (aware datetimes, UTC).

    With `scan`, first read the session logs changed since the last scan, add what they show
    and write the file back. Stored stretches are never dropped, so the history outlives the logs.
    """
    data = {"sessions": {}}
    if path.exists():
        try:
            data = json.loads(path.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            pass

    def stamp(s):
        return datetime.strptime(s, STAMP_FMT).replace(tzinfo=timezone.utc)

    sessions = {
        sid: [[stamp(a), stamp(b)] for a, b in spans]
        for sid, spans in data.get("sessions", {}).items()
    }
    if scan:
        started = time.time()
        since = 0
        if data.get("scanned"):
            since = stamp(data["scanned"]).timestamp() - 120
        for sid, mins in scan_session_logs(since).items():
            new = [[stamp(m), stamp(m) + timedelta(minutes=1)] for m in mins]
            sessions[sid] = merge_spans(sessions.get(sid, []) + new, STORE_GAP)
        out = {
            "note": "Written by rust/scripts/todo-board.py. When agents were working on the port, "
            "read from the local Claude Code session logs (UTC, to the minute). Only added to, "
            "because the logs themselves are cleaned up after a while.",
            "scanned": datetime.fromtimestamp(started, timezone.utc).strftime(STAMP_FMT),
            "sessions": {
                sid: [[a.strftime(STAMP_FMT), b.strftime(STAMP_FMT)] for a, b in spans]
                for sid, spans in sorted(sessions.items(), key=lambda kv: kv[1][0][0])
            },
        }
        text = json.dumps(out, indent=0, separators=(",", ":")).replace('[\n"', '["').replace('",\n"', '","').replace('"\n]', '"]')
        if not path.exists() or out["sessions"] != data.get("sessions"):
            path.write_text(text + "\n", encoding="utf-8")
    return sessions


def finish_events(sections, history, uncommitted_at):
    """One entry per finished item that has a time: {"at", "id", "title", "uncommitted"}."""
    events = []
    for sec in sections:
        for it in sec["items"]:
            if it["status"] != "finished" or not it["id"]:
                continue
            h = history.get(it["id"])
            if h and h.get("finished_at"):
                events.append({"at": h["finished_at"], "id": it["id"], "title": it["title"], "uncommitted": False})
            elif not h or h.get("_status") != "finished":
                # Marked finished in the working tree only: the file's save time is the best guess.
                events.append({"at": uncommitted_at, "id": it["id"], "title": it["title"], "uncommitted": True})
    return sorted(events, key=lambda e: e["at"])


def fmt_duration(delta):
    minutes = int(delta.total_seconds() // 60)
    return f"{minutes // 60}h {minutes % 60:02d}m" if minutes >= 60 else f"{minutes}m"


def render_progress(snapshots):
    """A step line of "finished %" over time, one point per commit of the TODO file."""
    if len(snapshots) < 2:
        return ""
    W, H, L, R, T, B = 1000, 240, 44, 56, 14, 28
    t0, t1 = snapshots[0]["at"].timestamp(), snapshots[-1]["at"].timestamp()
    values = [percent_exact(s["counts"]) for s in snapshots]
    lo = max(0, int(min(values) // 10) * 10)
    hi = min(100, int(-(-max(values) // 10)) * 10)
    if hi == lo:
        hi = lo + 10

    def x(ts):
        return L + (W - L - R) * (ts - t0) / ((t1 - t0) or 1)

    def y(v):
        return T + (H - T - B) * (1 - (v - lo) / (hi - lo))

    grid = []
    for v in range(lo, hi + 1, 10 if hi - lo > 20 else 5):
        grid.append(
            f'<line class="grid" x1="{L}" x2="{W - R}" y1="{y(v):.1f}" y2="{y(v):.1f}"/>'
            f'<text class="axis" x="{L - 8}" y="{y(v) + 4:.1f}" text-anchor="end">{v}%</text>'
        )
    # One date label a week, on Mondays.
    day = snapshots[0]["at"].replace(hour=0, minute=0, second=0, microsecond=0)
    while day.timestamp() <= t1:
        if day.weekday() == 0 and day.timestamp() >= t0:
            grid.append(
                f'<line class="tick" x1="{x(day.timestamp()):.1f}" x2="{x(day.timestamp()):.1f}" y1="{H - B}" y2="{H - B + 4}"/>'
                f'<text class="axis" x="{x(day.timestamp()):.1f}" y="{H - 8}" text-anchor="middle">{day.strftime("%-d %b")}</text>'
            )
        day += timedelta(days=1)
        day = day.replace(hour=0)

    path = []
    for i, s in enumerate(snapshots):
        px, py = x(s["at"].timestamp()), y(values[i])
        path.append(f"M{px:.1f},{py:.1f}" if i == 0 else f"H{px:.1f}V{py:.1f}")
    last_x, last_y = x(t1), y(values[-1])
    points = [
        {
            "x": round(x(s["at"].timestamp()), 1),
            "y": round(y(values[i]), 1),
            "t": s["at"].strftime("%a %-d %b %H:%M") + (" (not committed yet)" if s.get("uncommitted") else ""),
            "p": f"{values[i]:.1f}",
            "f": s["counts"]["finished"],
            "a": s["counts"]["total"] - s["counts"]["wont-do"],
        }
        for i, s in enumerate(snapshots)
    ]
    return f"""<section class="panel" id="progress">
<h2>Progress over time</h2>
<p class="sub">Finished % at each commit of the todo file ({len(snapshots)} snapshots). It can dip when new todos are added.</p>
<div class="chart"><svg viewBox="0 0 {W} {H}" role="img" aria-label="Finished percent over time, now {values[-1]:.1f}%">
{"".join(grid)}
<path class="line" d="{"".join(path)}"/>
<line class="cross" id="cross" y1="{T}" y2="{H - B}" style="display:none"/>
<circle class="dot" id="cross-dot" r="4.5" style="display:none"/>
<circle class="dot" cx="{last_x:.1f}" cy="{last_y:.1f}" r="4.5"/>
<text class="end" x="{last_x + 8:.1f}" y="{last_y + 4:.1f}">{values[-1]:.1f}%</text>
<rect id="chart-hit" x="{L}" y="{T}" width="{W - L - R}" height="{H - T - B}" fill="transparent"/>
</svg></div>
<script type="application/json" id="chart-points">{json.dumps(points, separators=(",", ":"))}</script>
</section>"""


def render_timeline(snapshots, sessions, events, now):
    """One row per day: when an agent was running, when todos were finished, where the day ended."""
    tz = now.tzinfo
    runs = merge_spans([s for spans in sessions.values() for s in spans], RUN_GAP)
    runs = [[a.astimezone(tz), min(b.astimezone(tz), now)] for a, b in runs]

    days = {}

    def row(d):
        return days.setdefault(d, {"runs": [], "events": [], "active": timedelta()})

    for a, b in runs:
        while a < b:
            midnight = (a + timedelta(days=1)).replace(hour=0, minute=0, second=0, microsecond=0)
            end = min(b, midnight)
            r = row(a.date())
            r["runs"].append((a, end))
            r["active"] += end - a
            a = end
    for e in events:
        row(e["at"].date())["events"].append(e)
    for s in snapshots:
        row(s["at"].date())
    if not days:
        return ""

    def frac(t):
        return (t.hour * 3600 + t.minute * 60 + t.second) / 864.0

    rows = []
    prev_finished = None
    snap_i = 0
    last = None
    total_active = timedelta()
    for d in sorted(days):
        r = days[d]
        while snap_i < len(snapshots) and snapshots[snap_i]["at"].date() <= d:
            last = snapshots[snap_i]
            snap_i += 1
        marks = []
        for a, b in r["runs"]:
            left, width = frac(a), max((b - a).total_seconds() / 864.0, 0.15)
            tip = f"Agent running {a:%H:%M}–{'24:00' if b.date() != a.date() else format(b, '%H:%M')} · {fmt_duration(b - a)}"
            marks.append(f'<span class="tl-run" style="left:{left:.2f}%;width:{width:.2f}%" data-tip="{esc(tip)}"></span>')
        # Finishes within half an hour share one marker, so the markers stay readable.
        groups = []
        for e in r["events"]:
            if groups and e["at"] - groups[-1][0]["at"] <= timedelta(minutes=30):
                groups[-1].append(e)
            else:
                groups.append([e])
        for g in groups:
            first, lastev = g[0]["at"], g[-1]["at"]
            when = f"{first:%H:%M}" if first.strftime("%H:%M") == lastev.strftime("%H:%M") else f"{first:%H:%M}–{lastev:%H:%M}"
            shown = [f"{e['id']} {e['title']}" for e in g[:12]]
            if len(g) > 12:
                shown.append(f"… and {len(g) - 12} more")
            pending = " (not committed yet)" if any(e["uncommitted"] for e in g) else ""
            tip = f"{len(g)} finished · {when}{pending}\n" + "\n".join(shown)
            cls = "tl-done tl-open" if pending else "tl-done"
            marks.append(
                f'<span class="{cls}" style="left:{frac(first):.2f}%" data-tip="{esc(tip)}">{len(g)}</span>'
            )
        total_active += r["active"]
        snap = ""
        if last:
            c = last["counts"]
            delta = "" if prev_finished is None else f' <small>{c["finished"] - prev_finished:+d}</small>'
            snap = f'{percent_exact(c):.1f}% <small>{c["finished"]}/{c["total"] - c["wont-do"]}</small>'
            snap_delta = delta
            prev_finished = c["finished"]
        else:
            snap_delta = ""
        active = fmt_duration(r["active"]) if r["active"] else "–"
        rows.append(
            f'<div class="tl-row" role="row"><div class="tl-day" role="cell">{d:%a %-d %b}</div>'
            f'<div class="tl-track" role="cell">{"".join(marks)}</div>'
            f'<div class="tl-num" role="cell">{active}</div>'
            f'<div class="tl-num" role="cell">{len(r["events"]) or "–"}</div>'
            f'<div class="tl-num" role="cell">{snap}</div>'
            f'<div class="tl-num" role="cell">{snap_delta}</div></div>'
        )
    hours = "".join(f'<span style="left:{h / 24 * 100:.2f}%">{h:02d}</span>' for h in range(0, 25, 3))
    first_log = min((spans[0][0] for spans in sessions.values() if spans), default=None)
    log_note = (
        f" Session logs go back to {first_log.astimezone(tz):%-d %b}; a day with finished todos but no band means its logs were not on this machine."
        if first_log
        else " No session logs were found, so only the finished todos are shown."
    )
    return f"""<section class="panel" id="timeline">
<h2>Timeline</h2>
<p class="sub">One row per day, {now.strftime("%Z")} time. Total agent time {fmt_duration(total_active)}.{log_note}</p>
<div class="legend"><span><i class="k-run"></i>Agent running (pauses under {int(RUN_GAP.total_seconds() // 60)} min bridged)</span>
<span><i class="k-done">n</i>Todos finished (commit time, grouped per half hour)</span>
<span><i class="k-done k-open">n</i>Finished, not committed yet</span></div>
<div class="tl-wrap"><div class="tl" role="table" aria-label="Agent activity and finished todos per day">
<div class="tl-row tl-head" role="row"><div role="columnheader">Day</div><div class="tl-hours" role="columnheader">{hours}</div>
<div class="tl-num" role="columnheader">Agent time</div><div class="tl-num" role="columnheader">Finished</div>
<div class="tl-num" role="columnheader">End of day</div><div class="tl-num" role="columnheader">Change</div></div>
{"".join(rows)}
</div></div>
<div id="tip" hidden></div>
</section>"""


def attach_dates(sections, history):
    for sec in sections:
        for it in sec["items"]:
            h = history.get(it["id"], {}) if it["id"] else {}
            it["started"] = h.get("started", "")
            it["finished"] = h.get("finished", "")
            if it["status"] == "finished" and not it["finished"]:
                # No commit records the finish: use the text date, else say why it is missing.
                if h.get("_status") == "finished":
                    it["finished"] = it["done"] or "before git history"
                else:
                    it["finished"] = it["done"] or "uncommitted"
            if it["started"] and it["finished"] and it["finished"] < it["started"]:
                it["started"] = ""  # the git start contradicts the finish date: drop the start


def dates_html(item):
    parts = []
    if item["status"] == "finished":
        if item["started"]:
            parts.append(f"started {esc(item['started'])}")
        if item["finished"]:
            parts.append(f"finished {esc(item['finished'])}")
    elif item["status"] == "implementation":
        if item["started"]:
            parts.append(f"started {esc(item['started'])}")
        else:
            parts.append("in progress, not committed yet")
    return f'<p class="dates">{" · ".join(parts)}</p>' if parts else ""


def count(items):
    counts = {k: 0 for k in LABELS}
    for it in items:
        counts[it["status"]] += 1
    counts["total"] = len(items)
    return counts


def percent(c):
    active = c["total"] - c["wont-do"]
    return round(100 * c["finished"] / active) if active else 100


def percent_exact(c):
    active = c["total"] - c["wont-do"]
    return 100 * c["finished"] / active if active else 100.0


def esc(s):
    return html.escape(s, quote=True)


def render_card(item):
    status = item["status"]
    details = ""
    if item["text"] and item["text"] != item["title"]:
        details = (
            '<details><summary>details</summary>'
            f'<p>{esc(item["text"])}</p></details>'
        )
    return (
        f'<article class="card st-{status}">'
        f'<div class="card-head"><span class="id">{esc(item["id"])}</span>'
        f'<span class="badge">{esc(LABELS[status])}</span></div>'
        f'<p class="title">{esc(item["title"])}</p>{dates_html(item)}{details}</article>'
    )


def strip_lead_note(text):
    """Drop a leading "(filed ... by ...)" note so the context starts with the point."""
    if not text.startswith("("):
        return text
    depth = 0
    for i, ch in enumerate(text):
        depth += {"(": 1, ")": -1}.get(ch, 0)
        if depth == 0:
            return text[i + 1 :].strip()
    return text


def render_questions(sections):
    """The answer form: every open decision item that lists its options."""
    asks = [
        it for s in sections for it in s["items"]
        if it["status"] == "decision" and it["options"]
    ]
    if not asks:
        return ""
    cards = []
    for it in asks:
        rec = (it["recommended"][:1] if re.match(r"[a-z]\b", it["recommended"]) else "")
        name = f'q-{it["id"]}'
        opts = []
        for letter, label in it["options"] + [("other", "Something else (say in the note)")]:
            star = '<span class="rec">recommended</span>' if letter == rec else ""
            tag = f"({letter})" if letter != "other" else ""
            opts.append(
                f'<label class="opt"><input type="radio" name="{esc(name)}" value="{esc(letter)}" '
                f'data-label="{esc(label)}"><span><b>{esc(tag)}</b> {esc(label)} {star}</span></label>'
            )
        rec_html = (
            f'<p class="q-rec"><b>My recommendation:</b> {esc(it["recommended"])}</p>'
            if it["recommended"] else ""
        )
        context = strip_lead_note(it["text"])
        cards.append(
            f'<article class="q" data-id="{esc(it["id"])}">'
            f'<div class="q-top"><span class="id">{esc(it["id"])}</span>'
            f'<span class="q-sec">{esc(it["section"])}</span>'
            f'<span class="q-done" aria-hidden="true">answered</span></div>'
            f'<p class="q-title">{esc(it["question"] or it["title"])}</p>'
            f'<details><summary>context</summary><p>{esc(context)}</p></details>'
            f'{rec_html}'
            f'<fieldset><legend>Your answer to {esc(it["id"])}</legend>{"".join(opts)}</fieldset>'
            f'<textarea rows="2" aria-label="Note for {esc(it["id"])}" '
            f'placeholder="Note (optional)"></textarea></article>'
        )
    return (
        '<section class="questions" id="questions" aria-labelledby="q-heading">'
        '<div class="q-head"><h2 id="q-heading">Questions for you</h2>'
        f'<output id="q-count">0 of {len(asks)} answered</output>'
        '<div class="q-actions"><button type="button" id="q-copy">Copy answers</button>'
        '<button type="button" id="q-save">Save answers file</button>'
        '<button type="button" id="q-clear" class="quiet">Clear</button></div></div>'
        '<p class="q-help">Pick an option for each question and add a note if you like. '
        'Your picks are kept in this browser, even when the board is regenerated. '
        'When you are done, press <b>Copy answers</b> and paste them into the chat, '
        'or <b>Save answers file</b> (it goes to Downloads as <code>claudius-answers.json</code>) '
        'and say so in the chat.</p>'
        f'<div class="qgrid">{"".join(cards)}</div>'
        '<textarea id="q-out" readonly rows="6" hidden aria-label="Your answers as text"></textarea>'
        '</section>'
    )


def stat_chips(c):
    return (
        f'<span class="chip">{c["total"]} total</span>'
        f'<span class="chip c-fin">{c["finished"]} finished</span>'
        f'<span class="chip c-impl">{c["implementation"]} implementation</span>'
        f'<span class="chip c-todo">{c["todo"]} todo</span>'
        f'<span class="chip c-park">{c["blocked"] + c["decision"] + c["wont-do"]} parked</span>'
        f'<span class="chip">{percent(c)}% finished</span>'
    )


CSS = """
:root { color-scheme: light dark; --bg:#f6f7f9; --panel:#fff; --line:#dfe3ea; --ink:#1d2330;
  --muted:#6b7385; --todo:#6b7385; --impl:#2f6fed; --fin:#1f9d55; --park:#b7791f;
  --run:#2f6fed; --done:#1f9d55; }
@media (prefers-color-scheme: dark) { :root { --bg:#12151c; --panel:#1a1f29; --line:#2b3240;
  --ink:#e6e9f0; --muted:#9aa3b5; --todo:#9aa3b5; --impl:#6ea2ff; --fin:#4cc37f; --park:#e0a64a;
  --run:#5b93f5; --done:#3fb573; } }
* { box-sizing: border-box; }
body { margin: 0; font: 14px/1.45 -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif;
  background: var(--bg); color: var(--ink); }
main { max-width: 1400px; margin: 0 auto; padding: 24px; }
h1 { margin: 0 0 4px; font-size: 22px; }
.sub { color: var(--muted); margin: 0 0 16px; }
.chip { display: inline-block; padding: 2px 8px; margin: 2px 4px 2px 0; border-radius: 999px;
  background: var(--panel); border: 1px solid var(--line); font-size: 12px; white-space: nowrap; }
.c-fin { color: var(--fin); } .c-impl { color: var(--impl); } .c-todo { color: var(--todo); }
.c-park { color: var(--park); }
.overall { background: var(--panel); border: 1px solid var(--line); border-radius: 10px;
  padding: 14px 16px; margin-bottom: 20px; }
.table-wrap { overflow-x: auto; }
.filters { display: flex; align-items: center; flex-wrap: wrap; gap: 10px; margin-bottom: 16px; }
.filters select { font: inherit; color: inherit; background: var(--panel); padding: 6px 10px;
  border: 1px solid var(--line); border-radius: 6px; }
.filters output { color: var(--muted); }
.card { overflow-wrap: anywhere; }
.overall .big { font-size: 26px; font-weight: 650; margin-right: 10px; }
table { width: 100%; border-collapse: collapse; margin-top: 12px; font-size: 13px; }
th, td { text-align: right; padding: 4px 8px; border-bottom: 1px solid var(--line); }
th:first-child, td:first-child { text-align: left; }
.bar { height: 6px; background: var(--line); border-radius: 3px; overflow: hidden; margin-top: 8px; }
.bar i { display: block; height: 100%; background: var(--fin); }
.section { background: var(--panel); border: 1px solid var(--line); border-radius: 10px;
  padding: 14px 16px; margin-bottom: 18px; }
.section > summary { padding-bottom: 0; }
.section[open] > summary { margin-bottom: 0; }
.section > summary { cursor: pointer; list-style: none; display: flex; align-items: flex-start; gap: 8px; }
.section > summary::-webkit-details-marker { display: none; }
.section > summary::before { content: "▸"; flex: none; width: 12px; color: var(--muted); font-size: 14px;
  line-height: 20px; transition: transform .15s; }
.section[open] > summary::before { transform: rotate(90deg); }
.sec-head { flex: 1; min-width: 0; }
.sec-head h2 { margin: 0; font-size: 16px; }
.sec-head .num { color: var(--muted); margin-right: 6px; }
.sec-head .chips { margin-top: 6px; }
.cols { display: grid; grid-template-columns: repeat(4, minmax(0, 1fr)); gap: 12px; margin-top: 12px; }
.col { background: var(--bg); border-radius: 8px; padding: 8px; min-width: 0; }
.col h3 { margin: 0 0 8px; font-size: 12px; text-transform: uppercase; letter-spacing: .04em;
  color: var(--muted); display: flex; justify-content: space-between; }
.card { background: var(--panel); border: 1px solid var(--line); border-left: 3px solid var(--todo);
  border-radius: 6px; padding: 8px 10px; margin-bottom: 8px; }
.card.st-implementation { border-left-color: var(--impl); }
.card.st-finished { border-left-color: var(--fin); }
.card.st-blocked, .card.st-decision, .card.st-wont-do { border-left-color: var(--park); }
.card.st-wont-do { opacity: .7; }
.card-head { display: flex; align-items: center; gap: 6px; flex-wrap: wrap; font-size: 11px; color: var(--muted); }
.card .id { font-weight: 650; color: var(--ink); font-family: ui-monospace, Menlo, monospace; }
.card .badge { border: 1px solid var(--line); border-radius: 4px; padding: 0 5px; }
.card .dates { margin: 4px 0 0; font-size: 11px; color: var(--muted); }
.card .title { margin: 4px 0 0; }
.card details { margin-top: 4px; font-size: 12px; color: var(--muted); }
.card details p { margin: 4px 0 0; white-space: pre-wrap; }
td a { color: inherit; text-decoration: underline dotted var(--muted); }
td a:hover { color: var(--impl); }
.section:target > summary { outline: 2px solid var(--impl); outline-offset: 4px; border-radius: 6px; }
.empty { color: var(--muted); font-size: 12px; font-style: italic; }
.panel { background: var(--panel); border: 1px solid var(--line); border-radius: 10px;
  padding: 14px 16px; margin-bottom: 20px; }
.panel h2 { margin: 0 0 2px; font-size: 16px; }
.panel .sub { margin-bottom: 10px; }
.chart svg { display: block; width: 100%; height: auto; }
.chart .grid { stroke: var(--line); stroke-width: 1; }
.chart .tick { stroke: var(--muted); stroke-width: 1; }
.chart .axis { fill: var(--muted); font-size: 11px; }
.chart .line { fill: none; stroke: var(--done); stroke-width: 2; stroke-linejoin: round; }
.chart .dot { fill: var(--done); stroke: var(--panel); stroke-width: 2; }
.chart .end { fill: var(--ink); font-size: 12px; font-weight: 650; }
.chart .cross { stroke: var(--muted); stroke-width: 1; stroke-dasharray: 3 3; }
.legend { display: flex; flex-wrap: wrap; gap: 6px 18px; font-size: 12px; color: var(--muted); margin-bottom: 10px; }
.legend span { display: inline-flex; align-items: center; gap: 6px; }
.k-run { width: 22px; height: 8px; border-radius: 4px; background: var(--run); }
.k-done, .tl-done { min-width: 18px; height: 16px; padding: 0 4px; border-radius: 8px; background: var(--panel);
  border: 2px solid var(--done); color: var(--ink); font: 650 10px/12px ui-monospace, Menlo, monospace;
  font-style: normal; text-align: center; }
.k-open, .tl-open { border-style: dashed; }
.tl-wrap { overflow-x: auto; }
.tl { min-width: 760px; }
.tl-row { display: grid; grid-template-columns: 84px minmax(0, 1fr) 78px 62px 120px 52px; gap: 10px;
  align-items: center; border-bottom: 1px solid var(--line); }
.tl-head { color: var(--muted); font-size: 12px; padding-bottom: 4px; }
.tl-day { font-size: 12px; white-space: nowrap; }
.tl-num { text-align: right; font-size: 12px; white-space: nowrap; font-variant-numeric: tabular-nums; }
.tl-num small { color: var(--muted); }
.tl-hours { position: relative; height: 16px; }
.tl-hours span { position: absolute; transform: translateX(-50%); font-size: 11px; }
.tl-hours span:first-child { transform: none; } .tl-hours span:last-child { transform: translateX(-100%); }
.tl-track { position: relative; height: 34px;
  background: repeating-linear-gradient(to right, var(--line) 0 1px, transparent 1px 12.5%); }
.tl-run { position: absolute; bottom: 5px; height: 8px; min-width: 2px; border-radius: 4px; background: var(--run); }
.tl-done { position: absolute; top: 3px; transform: translateX(-50%); box-shadow: 0 0 0 2px var(--panel); cursor: default; }
.tl-run:hover, .tl-done:hover { filter: brightness(1.15); z-index: 2; }
#tip { position: fixed; z-index: 10; max-width: 420px; padding: 6px 9px; border-radius: 6px; font-size: 12px;
  background: var(--ink); color: var(--bg); white-space: pre-line; pointer-events: none; }
main.single .cols { grid-template-columns: 1fr; }
main.single .col { display: grid; gap: 8px; grid-template-columns: repeat(auto-fit, minmax(min(100%, 290px), 1fr)); }
main.single .col h3 { grid-column: 1 / -1; }
main.single .col[hidden] { display: none; }
.questions { background: var(--panel); border: 2px solid var(--park); border-radius: 10px;
  padding: 14px 16px; margin: 14px 0 18px; }
.q-head { display: flex; flex-wrap: wrap; align-items: center; gap: 10px 16px; }
.q-head h2 { margin: 0; font-size: 18px; }
#q-count { color: var(--muted); font-size: 13px; }
.q-actions { margin-left: auto; display: flex; gap: 8px; flex-wrap: wrap; }
.q-actions button { font: inherit; font-size: 13px; padding: 6px 12px; border-radius: 6px;
  border: 1px solid var(--impl); background: var(--impl); color: var(--panel); cursor: pointer; }
.q-actions button.quiet { background: transparent; color: var(--muted); border-color: var(--line); }
.q-actions button:focus-visible, .opt input:focus-visible, .q textarea:focus-visible {
  outline: 2px solid var(--impl); outline-offset: 2px; }
.q-help { color: var(--muted); font-size: 13px; margin: 8px 0 12px; max-width: 900px; }
.qgrid { display: grid; grid-template-columns: repeat(auto-fill, minmax(340px, 1fr)); gap: 12px; }
.q { border: 1px solid var(--line); border-radius: 8px; padding: 10px 12px; background: var(--bg);
  display: flex; flex-direction: column; gap: 6px; }
.q.answered { border-color: var(--fin); }
.q-top { display: flex; gap: 8px; align-items: center; font-size: 12px; }
.q-top .id { font-weight: 700; }
.q-sec { color: var(--muted); }
.q-done { margin-left: auto; color: var(--fin); font-weight: 600; visibility: hidden; }
.q.answered .q-done { visibility: visible; }
.q-title { margin: 0; font-weight: 600; font-size: 14px; line-height: 1.35; }
.q details { font-size: 12.5px; color: var(--muted); }
.q details p { margin: 6px 0 0; line-height: 1.45; }
.q-rec { margin: 0; font-size: 12.5px; }
.q fieldset { border: 0; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 4px; }
.q legend { position: absolute; width: 1px; height: 1px; overflow: hidden; clip: rect(0 0 0 0); }
.opt { display: flex; gap: 8px; align-items: flex-start; font-size: 13px; line-height: 1.35;
  padding: 4px 6px; border-radius: 6px; cursor: pointer; }
.opt:hover { background: color-mix(in srgb, var(--impl) 8%, transparent); }
.opt input { margin-top: 2px; accent-color: var(--impl); }
.opt .rec { display: inline-block; font-size: 11px; font-weight: 600; color: var(--fin);
  border: 1px solid var(--fin); border-radius: 999px; padding: 0 6px; margin-left: 4px; }
.q textarea, #q-out { font: inherit; font-size: 13px; width: 100%; box-sizing: border-box;
  border: 1px solid var(--line); border-radius: 6px; padding: 6px 8px; background: var(--panel);
  color: var(--ink); resize: vertical; }
#q-out { margin-top: 12px; font-family: ui-monospace, SFMono-Regular, Menlo, monospace; }
@media (max-width: 900px) { .cols { grid-template-columns: 1fr 1fr; } }
@media (max-width: 560px) { main { padding: 10px; } .cols { grid-template-columns: 1fr; } }
"""


QUESTIONS_SCRIPT = """<script>
(function () {
  var box = document.getElementById("questions");
  if (!box) return;
  var KEY = "todo-board:answers";
  var cards = Array.prototype.slice.call(box.querySelectorAll(".q"));
  function load() { try { return JSON.parse(localStorage.getItem(KEY)) || {}; } catch (e) { return {}; } }
  function save(all) { try { localStorage.setItem(KEY, JSON.stringify(all)); } catch (e) {} }
  function read(card) {
    var picked = card.querySelector("input:checked");
    return { choice: picked ? picked.value : "", label: picked ? picked.dataset.label : "",
             note: card.querySelector("textarea").value.trim() };
  }
  function refresh() {
    var done = 0;
    cards.forEach(function (card) {
      var a = read(card), on = !!(a.choice || a.note);
      card.classList.toggle("answered", on);
      if (on) done++;
    });
    document.getElementById("q-count").textContent = done + " of " + cards.length + " answered";
  }
  var saved = load();
  cards.forEach(function (card) {
    var id = card.dataset.id, a = saved[id];
    if (a) {
      var input = a.choice && card.querySelector('input[value="' + a.choice + '"]');
      if (input) input.checked = true;
      card.querySelector("textarea").value = a.note || "";
    }
    card.addEventListener("input", function () {
      var all = load(), cur = read(card);
      if (cur.choice || cur.note) all[id] = { choice: cur.choice, note: cur.note, at: new Date().toISOString() };
      else delete all[id];
      save(all);
      refresh();
    });
  });
  refresh();
  function answers() {
    return cards.map(function (card) {
      var a = read(card);
      return { id: card.dataset.id, question: card.querySelector(".q-title").textContent,
               choice: a.choice, option: a.label, note: a.note };
    });
  }
  function asText() {
    var list = answers(), lines = ["Answers from the TODO board:"], open = [];
    list.forEach(function (a) {
      if (!a.choice && !a.note) { open.push(a.id); return; }
      var pick = a.choice === "other" ? "other" : a.choice ? "(" + a.choice + ") " + a.option : "no pick";
      lines.push(a.id + ": " + pick + (a.note ? " -- note: " + a.note : ""));
    });
    if (open.length) lines.push("Not answered yet: " + open.join(", "));
    return lines.join("\\n");
  }
  var out = document.getElementById("q-out");
  function say(msg) { document.getElementById("q-count").textContent = msg; setTimeout(refresh, 2500); }
  document.getElementById("q-copy").addEventListener("click", function () {
    var text = asText();
    out.value = text; out.hidden = false;
    function fallback() {
      out.focus(); out.select();
      var ok = false; try { ok = document.execCommand("copy"); } catch (e) {}
      say(ok ? "Copied. Paste it into the chat." : "Select the text below and copy it.");
    }
    if (navigator.clipboard && window.isSecureContext) {
      navigator.clipboard.writeText(text).then(function () { say("Copied. Paste it into the chat."); }, fallback);
    } else fallback();
  });
  document.getElementById("q-save").addEventListener("click", function () {
    var blob = new Blob([JSON.stringify({ saved: new Date().toISOString(), answers: answers() }, null, 2) + "\\n"],
                        { type: "application/json" });
    var a = document.createElement("a");
    a.href = URL.createObjectURL(blob); a.download = "claudius-answers.json";
    document.body.appendChild(a); a.click(); a.remove();
    setTimeout(function () { URL.revokeObjectURL(a.href); }, 1000);
    say("Saved to Downloads as claudius-answers.json");
  });
  document.getElementById("q-clear").addEventListener("click", function () {
    if (!confirm("Clear all your answers on this board?")) return;
    save({});
    cards.forEach(function (card) {
      card.querySelectorAll("input").forEach(function (i) { i.checked = false; });
      card.querySelector("textarea").value = "";
    });
    out.hidden = true;
    refresh();
  });
})();
</script>"""


JUMP_SCRIPT = """<script>
const filter = document.getElementById("status");
function filterCards() {
  const mode = filter.value;
  let visible = 0;
  document.querySelectorAll("details.section").forEach(section => {
    let matches = 0;
    section.querySelectorAll(".col").forEach(column => {
      let count = 0;
      column.querySelectorAll(".card").forEach(card => {
        const closed = card.matches(".st-finished, .st-wont-do");
        card.hidden = mode === "open" ? closed : mode !== "all" && !card.classList.contains("st-" + mode);
        if (!card.hidden) count++;
      });
      column.hidden = mode !== "all" && count === 0;
      column.querySelector("h3 span:last-child").textContent = count;
      matches += count;
    });
    section.hidden = mode !== "all" && matches === 0;
    visible += matches;
  });
  document.querySelector("main").classList.toggle("single", !["all", "open"].includes(mode));
  document.getElementById("matches").textContent = visible + " matching entries";
}
filter.addEventListener("change", filterCards);
filterCards();
// Clicking a section link in the summary: open that section first, then bring it into view.
function openTarget() {
  var el = location.hash && document.getElementById(location.hash.slice(1));
  if (el && el.tagName === "DETAILS") {
    if (el.hidden) { filter.value = "all"; filterCards(); }
    el.open = true;
    el.scrollIntoView({ block: "start" });
  }
}
// Remember which sections are open, so a refresh keeps the same layout.
var STATE_KEY = "todo-board:open";
function savedState() {
  try { return JSON.parse(localStorage.getItem(STATE_KEY)) || {}; } catch (e) { return {}; }
}
document.querySelectorAll("details.section").forEach(function (d) {
  var saved = savedState();
  if (d.id in saved) d.open = saved[d.id];
  d.addEventListener("toggle", function () {
    var state = savedState();
    state[d.id] = d.open;
    try { localStorage.setItem(STATE_KEY, JSON.stringify(state)); } catch (e) {}
  });
});
document.querySelectorAll("td a").forEach(link => link.addEventListener("click", () => {
  if (link.hash === location.hash) openTarget();
}));
window.addEventListener("hashchange", openTarget);
openTarget();
// Hover text for the timeline marks and the progress chart.
var tip = document.getElementById("tip");
function showTip(text, x, y) {
  tip.textContent = text;
  tip.hidden = false;
  var w = tip.offsetWidth, h = tip.offsetHeight;
  tip.style.left = Math.max(6, Math.min(x + 12, innerWidth - w - 6)) + "px";
  tip.style.top = (y + 16 + h > innerHeight ? y - h - 10 : y + 16) + "px";
}
if (tip) {
  document.querySelectorAll("[data-tip]").forEach(function (el) {
    el.addEventListener("pointermove", function (e) { showTip(el.dataset.tip, e.clientX, e.clientY); });
    el.addEventListener("pointerleave", function () { tip.hidden = true; });
  });
  var hit = document.getElementById("chart-hit");
  if (hit) {
    var pts = JSON.parse(document.getElementById("chart-points").textContent);
    var cross = document.getElementById("cross"), dot = document.getElementById("cross-dot");
    hit.addEventListener("pointermove", function (e) {
      var box = hit.ownerSVGElement.getBoundingClientRect();
      var x = (e.clientX - box.left) * 1000 / box.width, p = pts[0];
      for (var i = 0; i < pts.length && pts[i].x <= x; i++) p = pts[i];
      cross.setAttribute("x1", p.x); cross.setAttribute("x2", p.x);
      dot.setAttribute("cx", p.x); dot.setAttribute("cy", p.y);
      cross.style.display = dot.style.display = "";
      showTip(p.t + "\\n" + p.p + "% finished · " + p.f + " of " + p.a + " todos", e.clientX, e.clientY);
    });
    hit.addEventListener("pointerleave", function () {
      tip.hidden = true; cross.style.display = dot.style.display = "none";
    });
  }
}
</script>"""


def render(sections, source_name, watch, progress_html="", timeline_html=""):
    all_items = [it for s in sections for it in s["items"]]
    overall = count(all_items)
    remaining = overall["total"] - overall["finished"] - overall["wont-do"]
    options = "".join(
        f'<option value="{key}">{esc(label)} ({overall[key]})</option>'
        for key, label in LABELS.items()
    )

    rows = []
    for s in sections:
        c = count(s["items"])
        rows.append(
            f'<tr><td><a href="#sec-{esc(s["key"])}">{esc(s["key"])}. {esc(s["title"])}</a></td><td>{c["total"]}</td>'
            f'<td class="c-fin">{c["finished"]}</td><td class="c-impl">{c["implementation"]}</td>'
            f'<td class="c-todo">{c["todo"]}</td><td class="c-park">'
            f'{c["blocked"] + c["decision"] + c["wont-do"]}</td><td>{percent(c)}%</td></tr>'
        )

    blocks = []
    for s in sections:
        c = count(s["items"])
        cols_html = []
        for key, label in COLUMNS:
            if key == "parked":
                cards = [it for it in s["items"] if it["status"] in PARKED]
            else:
                cards = [it for it in s["items"] if it["status"] == key]
            body = "".join(render_card(it) for it in cards) or '<p class="empty">none</p>'
            cols_html.append(
                f'<div class="col"><h3><span>{label}</span><span>{len(cards)}</span></h3>{body}</div>'
            )
        # Fully finished sections start collapsed so the page shows what's still open.
        open_attr = "" if c["total"] and c["finished"] == c["total"] else " open"
        blocks.append(
            f'<details class="section" id="sec-{esc(s["key"])}"{open_attr}><summary><div class="sec-head">'
            f'<h2><span class="num">{esc(s["key"])}</span>{esc(s["title"])}</h2>'
            f'<div class="chips">{stat_chips(c)}</div>'
            f'<div class="bar"><i style="width:{percent(c)}%"></i></div></div></summary>'
            f'<div class="cols">{"".join(cols_html)}</div></details>'
        )

    refresh = '<meta http-equiv="refresh" content="2">' if watch else ""
    return f"""<!doctype html>
<html lang="en"><head><meta charset="utf-8">{refresh}
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Claudius → Rust · todo board</title><style>{CSS}</style></head>
<body><main>
<h1>Claudius → Rust · todo board</h1>
<p class="sub">Generated {datetime.now().astimezone().strftime("%Y-%m-%d %H:%M %Z")} from {esc(source_name)} · {len(all_items)} todos in {len(sections)} sections · "finished %" excludes won't-do</p>
{render_questions(sections)}
<div class="overall">
  <span class="big">{percent(overall)}%</span>{stat_chips(overall)}
  <div class="bar"><i style="width:{percent(overall)}%"></i></div>
  <div class="table-wrap"><table>
    <thead><tr><th>Section</th><th>Total</th><th>Finished</th><th>Implementation</th><th>Todo</th><th>Parked</th><th>Finished %</th></tr></thead>
    <tbody>{"".join(rows)}
      <tr><td><strong>Overall</strong></td><td><strong>{overall["total"]}</strong></td>
      <td class="c-fin"><strong>{overall["finished"]}</strong></td>
      <td class="c-impl"><strong>{overall["implementation"]}</strong></td>
      <td class="c-todo"><strong>{overall["todo"]}</strong></td>
      <td class="c-park"><strong>{overall["blocked"] + overall["decision"] + overall["wont-do"]}</strong></td>
      <td><strong>{percent(overall)}%</strong></td></tr>
    </tbody>
  </table></div>
</div>
{progress_html}
{timeline_html}
<div class="filters">
  <strong>{remaining} remaining</strong>
  <span>{overall["blocked"]} blocked · {overall["decision"]} need a decision · {overall["wont-do"]} excluded</span>
  <label for="status">Show</label>
  <select id="status"><option value="all">All entries ({overall["total"]})</option>
    <option value="open">Remaining ({remaining})</option>{options}</select>
  <output id="matches" for="status"></output>
</div>
{"".join(blocks)}
</main>
{JUMP_SCRIPT}
{QUESTIONS_SCRIPT}
</body></html>
"""


def build(src, out, watch, scan=True):
    sections = parse(src.read_text(encoding="utf-8"))
    history, snapshots = git_history(src)
    attach_dates(sections, history)

    now = datetime.now().astimezone()
    saved = datetime.fromtimestamp(src.stat().st_mtime).astimezone()
    current = count([it for s in sections for it in s["items"]])
    if not snapshots or snapshots[-1]["counts"] != current:
        # The working tree is ahead of the last commit: show it as one more snapshot.
        snapshots.append({"at": saved, "counts": current, "uncommitted": True})
    sessions = load_activity(out.with_name(out.stem + "-activity.json"), scan)
    events = finish_events(sections, history, saved)
    page = render(
        sections, src.name, watch,
        render_progress(snapshots), render_timeline(snapshots, sessions, events, now),
    )
    out.write_text(page, encoding="utf-8")
    total = sum(len(s["items"]) for s in sections)
    print(f"wrote {out} ({total} todos, {len(sections)} sections)")


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--input", type=Path, default=RUST_DIR / "TODO.md")
    ap.add_argument("--output", type=Path, default=RUST_DIR / "TODO-BOARD.html")
    ap.add_argument("--watch", action="store_true", help="rebuild on every change to the input file")
    ap.add_argument("--no-scan", action="store_true", help="do not read the session logs; use the saved activity")
    args = ap.parse_args()

    build(args.input, args.output, args.watch, scan=not args.no_scan)
    if not args.watch:
        return
    last = args.input.stat().st_mtime_ns
    try:
        while True:
            time.sleep(1)
            now = args.input.stat().st_mtime_ns
            if now != last:
                last = now
                build(args.input, args.output, True, scan=False)
    except KeyboardInterrupt:
        pass


if __name__ == "__main__":
    main()
