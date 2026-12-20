#!/usr/bin/env python3
"""
Generate the release-analytics pages from release_data.json
Run from claudius/scripts/releases/:
    python3 generate_dashboard.py                        # multi-repo dashboard
    FOCUS_REPO="Claude Code" python3 generate_dashboard.py   # focus page
Reads:  scripts/releases/release_data.json
        scripts/releases/model_releases.json  (Claude model launch dates —
            hand-maintained; append a row when Anthropic ships a model)
Writes: site/releases.html            (default)
        site/releases-claude-code.html (FOCUS_REPO="Claude Code")

Both pages are regenerated and committed by .github/workflows/releases.yml;
adding a new focus page means adding another FOCUS_REPO run there too.
"""

import json
import os
import re
import calendar
import pathlib
import urllib.request
from collections import defaultdict
from datetime import (
    date as date_cls,
    datetime as datetime_cls,
    timedelta as td_cls,
    timezone as tz_cls,
)

# ─── Paths (always relative to this script) ──────────────────────────────────
SCRIPT_DIR  = pathlib.Path(__file__).resolve().parent
DATA_FILE   = SCRIPT_DIR / "release_data.json"
SITE_DIR    = SCRIPT_DIR.parent.parent / "site"
OUTPUT_FILE = SITE_DIR / "releases.html"

with open(DATA_FILE) as f:
    repos = json.load(f)

# ─── Optional single-repo focus ──────────────────────────────────────────────
# Set FOCUS_REPO to a repo name (substring match on the label, e.g. "Claude Code")
# to emit a dedicated single-repo analytics page that reuses every chart and the
# same styling. Unset → the full multi-repo dashboard (default, unchanged).
FOCUS   = os.environ.get("FOCUS_REPO", "").strip()
FOCUSED = False
if FOCUS:
    _sel = [r for r in repos if FOCUS.lower() in r["label"].lower()]
    if not _sel:
        raise SystemExit(
            f"FOCUS_REPO={FOCUS!r} matched no repo. "
            f"Available: {', '.join(r['label'] for r in repos)}"
        )
    repos   = _sel
    FOCUSED = True

# Anchors the time-axis (heatmap "today", predictor countdowns, spline window).
# Uses the real current date so the daily CI refresh actually advances the calendar.
TODAY = date_cls.today()

# When this snapshot was generated. Surfaced two ways:
#   - GENERATED_AT (UTC string) in the stale-data note, and
#   - GENERATED_AT_MS (epoch ms) embedded for the JS, so the Release
#     Predictor can recompute "overdue / due soon / days ago" against the
#     viewer's real clock (Date.now()) instead of freezing the status at
#     build time. The release DATA is still a snapshot, but the time-axis
#     advances as the page ages.
GENERATED_AT_DT = datetime_cls.now(tz_cls.utc)
GENERATED_AT    = GENERATED_AT_DT.strftime("%Y-%m-%d %H:%M UTC")
GENERATED_AT_MS = int(GENERATED_AT_DT.timestamp() * 1000)

# ─── Helpers ──────────────────────────────────────────────────────────────────

def pct(arr, p):
    if not arr: return 0
    s = sorted(arr)
    idx = (p / 100) * (len(s) - 1)
    lo, hi = int(idx), min(int(idx) + 1, len(s) - 1)
    return s[lo] + (idx - lo) * (s[hi] - s[lo])

def fmt_h(h):
    if h < 1:   return f"{h*60:.0f}m"
    if h < 24:  return f"{h:.1f}h"
    if h < 168: return f"{h/24:.1f}d"
    return f"{h/168:.1f}wk"

def fmt_month(ym):
    y, m = ym.split("-")
    return f"{calendar.month_abbr[int(m)]} '{y[2:]}"

# ─── Augment gaps ─────────────────────────────────────────────────────────────

for r in repos:
    gh = [g["hours"] for g in r.get("gaps", [])]
    r["_gh"] = gh
    r["gap_min_d"]  = min(gh) / 24 if gh else 0
    r["gap_p25_d"]  = pct(gh, 25)  / 24 if gh else 0
    r["gap_med_d"]  = pct(gh, 50)  / 24 if gh else 0
    r["gap_p75_d"]  = pct(gh, 75)  / 24 if gh else 0
    r["gap_max_d"]  = min(max(gh) / 24, 95) if gh else 0

# ─── Monthly timeline ─────────────────────────────────────────────────────────

all_months   = sorted(set(m for r in repos for m in r.get("months", {})))
month_labels = [fmt_month(m) for m in all_months]

def cumulative(repo):
    total, out = 0, []
    for m in all_months:
        total += repo.get("months", {}).get(m, 0)
        out.append(total)
    return out

# ─── Daily timeline ───────────────────────────────────────────────────────────
# Reconstruct exact per-day release counts (accurate, incl. same-day duplicates)
# so the cumulative chart can advance one day at a time. The first release of a
# repo is the from_date of its first gap; every later release is a gap's to_date.

def _release_days(repo):
    days, gaps = [], repo.get("gaps", [])
    if gaps:
        days.append(gaps[0]["from_date"][:10])
        days.extend(g["to_date"][:10] for g in gaps)
    else:
        fd = repo.get("first_date", "")[:10]
        if fd:
            days.append(fd)
    return days

_repo_day_counts = []
_min_day = None
for r in repos:
    dc = defaultdict(int)
    for d in _release_days(r):
        dc[d] += 1
        if _min_day is None or d < _min_day:
            _min_day = d
    _repo_day_counts.append(dc)

day_labels = []
if _min_day:
    _d = date_cls.fromisoformat(_min_day)
    while _d <= TODAY:
        day_labels.append(_d.isoformat())
        _d += td_cls(days=1)

def cumulative_daily(idx):
    total, out, dc = 0, [], _repo_day_counts[idx]
    for d in day_labels:
        total += dc.get(d, 0)
        out.append(total)
    return out

# ─── Claude model launches ────────────────────────────────────────────────────
# Overlaid on the Activity Pulse and the cumulative-releases chart (multi-repo
# dashboard only): one lane per model family above the plot, each launch a dot +
# version label, with a faint guide line down through the repo data so you can
# see what shipped around it. Dates live in model_releases.json (hand-maintained
# — the release feeds above don't carry model launches).
#
# Family colors are the dark categorical steps of the dataviz reference palette,
# ordered so every adjacent lane clears CVD ΔE ≥ 8 and normal-vision ΔE ≥ 15 on
# the #131316 card surface (dataviz validate_palette.js, --mode dark). The
# pre-Claude-3 era is neutral gray on purpose: it's history, not a live family.
MODEL_FAMILIES = [
    {"key": "fable",  "label": "Fable",      "color": "#d28e05"},
    {"key": "mythos", "label": "Mythos",     "color": "#9887ef"},
    {"key": "opus",   "label": "Opus",       "color": "#e76624"},
    {"key": "sonnet", "label": "Sonnet",     "color": "#338ced"},
    {"key": "haiku",  "label": "Haiku",      "color": "#0aac23"},
    {"key": "legacy", "label": "Claude 1–2", "color": "#9a9aa3"},
]
MODELS_FILE = SCRIPT_DIR / "model_releases.json"

model_releases = []
if not FOCUSED:
    _fam_keys = {f["key"] for f in MODEL_FAMILIES}
    with open(MODELS_FILE) as f:
        _model_rows = json.load(f)["models"]
    for _m in _model_rows:
        # Fail the build loudly on a malformed row rather than silently
        # dropping a launch from the chart.
        if _m.get("family") not in _fam_keys:
            raise SystemExit(f"model_releases.json: unknown family {_m.get('family')!r} "
                             f"for {_m.get('name')!r} (known: {', '.join(sorted(_fam_keys))})")
        for _k in ("name", "version", "date"):
            if not _m.get(_k):
                raise SystemExit(f"model_releases.json: {_m!r} is missing {_k!r}")
        _d = date_cls.fromisoformat(_m["date"])   # raises on a bad date
        if _d > TODAY:
            continue                               # announced, not yet out
        model_releases.append({
            "name":    _m["name"],
            "family":  _m["family"],
            "version": _m["version"],
            "date":    _m["date"],
            "url":     _m.get("url", ""),
        })
    model_releases.sort(key=lambda m: (m["date"], m["name"]))

def fmt_day(iso):
    d = date_cls.fromisoformat(iso)
    return f"{calendar.month_abbr[d.month]} {d.day}, {d.year}"

# Table view of the same dates (the charts' accessible fallback), one column per
# family, newest first.
model_table_html = ""
if model_releases:
    _cols = []
    for fam in MODEL_FAMILIES:
        rows = [m for m in model_releases if m["family"] == fam["key"]]
        if not rows:
            continue
        items = "".join(
            f'<li><span class="mt-name">'
            + (f'<a href="{m["url"]}" target="_blank" rel="noopener">{m["name"]}</a>'
               if m["url"] else m["name"])
            + f'</span><span class="mt-date">{fmt_day(m["date"])}</span></li>'
            for m in reversed(rows)
        )
        _cols.append(
            f'<div class="mt-col"><h4><span class="mt-dot" style="background:{fam["color"]}"></span>'
            f'{fam["label"]}</h4><ul>{items}</ul></div>'
        )
    model_table_html = (
        f'<details class="model-table">'
        f'<summary>Claude model launches ({len(model_releases)}) — the dates marked on the charts</summary>'
        f'<div class="mt-grid">{"".join(_cols)}</div></details>'
    )

# ─── Labels, colors, URLs ────────────────────────────────────────────────────

SHORT = {
    "🐍 Python SDK":     "Python",
    "📘 TypeScript SDK": "TypeScript",
    "☕ Java SDK":       "Java",
    "🐹 Go SDK":         "Go",
    "💎 Ruby SDK":       "Ruby",
    "🔷 C# SDK":         "C#",
    "🐘 PHP SDK":        "PHP",
    "⚡ Claude Code":    "Claude Code",
    "🤖 Agent SDK":      "Agent SDK",
    "📘 TS SDK [npm]":   "TS (npm)",
}
short = [SHORT.get(r["label"], r["label"]) for r in repos]

REPO_URLS = {
    "🐍 Python SDK":     ("https://github.com/anthropics/anthropic-sdk-python",    "github"),
    "📘 TypeScript SDK": ("https://github.com/anthropics/anthropic-sdk-typescript", "github"),
    "☕ Java SDK":       ("https://github.com/anthropics/anthropic-sdk-java",       "github"),
    "🐹 Go SDK":         ("https://github.com/anthropics/anthropic-sdk-go",         "github"),
    "💎 Ruby SDK":       ("https://github.com/anthropics/anthropic-sdk-ruby",       "github"),
    "🔷 C# SDK":         ("https://github.com/anthropics/anthropic-sdk-csharp",     "github"),
    "🐘 PHP SDK":        ("https://github.com/anthropics/anthropic-sdk-php",        "github"),
    "⚡ Claude Code":    ("https://github.com/anthropics/claude-code",              "github"),
    "🤖 Agent SDK":      ("https://github.com/anthropics/claude-agent-sdk-typescript", "github"),
    "📘 TS SDK [npm]":   ("https://www.npmjs.com/package/@anthropic-ai/sdk",        "npm"),
}

repo_links_html = " ".join(
    f'<a class="repo-link repo-link--{kind}" href="{url}" target="_blank" rel="noopener">'
    f'{SHORT.get(label, label)}</a>'
    for label, (url, kind) in REPO_URLS.items()
    if label in {r["label"] for r in repos}
)

# Claudius palette for multi-repo charts (varied, readable on dark bg)
PALETTE = [
    "#f0f0f3",  # off-white (Python — kept distinct from Claude Code's orange)
    "#60a5fa",  # blue
    "#34d399",  # emerald
    "#c084fc",  # purple
    "#f472b6",  # pink
    "#22d3ee",  # cyan
    "#fbbf24",  # amber
    "#d97757",  # terracotta orange (Claude Code hero line)
    "#86efac",  # light green
    "#a78bfa",  # violet (Agent SDK / 10th series)
]

def rgba(hex_c, a=1.0):
    h = hex_c.lstrip("#")
    r2, g2, b2 = int(h[0:2], 16), int(h[2:4], 16), int(h[4:6], 16)
    return f"rgba({r2},{g2},{b2},{a})"

# Canonical per-repo colors (keyed by SHORT name) so a single-repo focus page
# keeps each project's brand color instead of falling back to palette slot 0.
# For the default (unfiltered) dashboard this maps 1:1 onto PALETTE order, so
# the multi-repo page is byte-for-byte unchanged.
REPO_COLOR = {
    "Python":     "#f0f0f3",
    "TypeScript": "#60a5fa",
    "Java":       "#34d399",
    "Go":         "#c084fc",
    "Ruby":       "#f472b6",
    "C#":         "#22d3ee",
    "PHP":        "#fbbf24",
    "Claude Code":"#d97757",
    "Agent SDK":  "#86efac",
    "TS (npm)":   "#a78bfa",
}

def repo_color(repo, i):
    return REPO_COLOR.get(SHORT.get(repo["label"], repo["label"]), PALETTE[i % len(PALETTE)])

colors_solid = [repo_color(r, i) for i, r in enumerate(repos)]
colors_mid   = [rgba(c, 0.75) for c in colors_solid]
colors_soft  = [rgba(c, 0.35) for c in colors_solid]

# ─── Daily data ───────────────────────────────────────────────────────────────
# Reconstruct every release date from gaps (from_date of first gap + all to_dates)

all_daily  = defaultdict(int)
repo_daily = {}

for r in repos:
    lbl   = SHORT.get(r["label"], r["label"])
    gaps  = r.get("gaps", [])
    dates = set()
    for i, g in enumerate(gaps):
        if i == 0:
            dates.add(g["from_date"][:10])
        dates.add(g["to_date"][:10])
    latest = r.get("latest_date", "")[:10]
    if latest:
        dates.add(latest)
    rd = defaultdict(int)
    for d in dates:
        rd[d] += 1
        all_daily[d] += 1
    repo_daily[lbl] = dict(rd)

# ─── 7-day rolling sum for spline ─────────────────────────────────────────────

spline_start = (TODAY - td_cls(days=545)).isoformat()
spline_days  = sorted(d for d in all_daily if d >= spline_start)

if spline_days:
    sd = date_cls.fromisoformat(spline_days[0])
    ed = TODAY
    full_range = []
    d = sd
    while d <= ed:
        full_range.append(d.isoformat())
        d += td_cls(days=1)
else:
    full_range = []

raw_counts = [all_daily.get(d, 0) for d in full_range]

def rolling(data, w=7):
    out = []
    for i in range(len(data)):
        out.append(sum(data[max(0, i-w+1):i+1]))
    return out

smoothed_counts = rolling(raw_counts, 7)

js_spline_dates  = json.dumps(full_range)
js_spline_counts = json.dumps(smoothed_counts)

# ─── Contribution calendar (GitHub-style, last 2 years) ──────────────────────

cal_end   = TODAY
cal_start = cal_end - td_cls(days=364*2)
while cal_start.weekday() != 0:
    cal_start -= td_cls(days=1)

cal_weeks = []
d = cal_start
while d <= cal_end + td_cls(days=6):
    week = []
    for _ in range(7):
        ds = d.isoformat()
        count = all_daily.get(ds, 0)
        week.append((ds, count, d > cal_end))
        d += td_cls(days=1)
    cal_weeks.append(week)

# GitHub-standard orientation: oldest week on the left, most recent on the right.

CELL  = 17   # px — slightly wider so single-digit counts fit comfortably
GAP   = 3
DOW_W = 30

# Terracotta-scale contribution colours
def cal_color(n):
    if n == 0: return "#111114"
    if n == 1: return "#3a1a0b"
    if n == 2: return "#6b2e14"
    if n <= 4: return "#a84830"
    return "#d97757"

DOW_LABELS = ["Mon", "", "Wed", "", "Fri", "", "Sun"]

prev_month = None
month_bar_parts = [f'<div style="flex:0 0 {DOW_W}px;"></div>']
for week in cal_weeks:
    iso = week[0][0]
    m   = iso[5:7]
    if m != prev_month:
        label = calendar.month_abbr[int(m)]
        month_bar_parts.append(
            f'<div style="flex:0 0 {CELL}px;color:#6b6b75;font-size:10px;'
            f'font-weight:600;white-space:nowrap;overflow:visible;">{label}</div>'
        )
        prev_month = m
    else:
        month_bar_parts.append(f'<div style="flex:0 0 {CELL}px;"></div>')

dow_col_parts = []
for i in range(7):
    dow_col_parts.append(
        f'<div style="flex:0 0 {CELL}px;height:{CELL}px;line-height:{CELL}px;'
        f'font-size:10px;color:#6b6b75;text-align:right;padding-right:5px;">'
        f'{DOW_LABELS[i]}</div>'
    )

week_col_parts = []
for week in cal_weeks:
    day_parts = []
    for iso, count, is_future in week:
        if is_future:
            day_parts.append(
                f'<div style="width:{CELL}px;height:{CELL}px;flex:0 0 {CELL}px;"></div>'
            )
        else:
            bg   = cal_color(count)
            tip  = f"{iso}: {count} release{'s' if count != 1 else ''}" if count else iso
            text = str(count) if count > 0 else ""
            # Lighter text on the brighter top-level cell, slightly dimmer on dark ones
            tc   = "rgba(255,255,255,0.9)" if count >= 5 else "rgba(255,255,255,0.7)"
            day_parts.append(
                f'<div title="{tip}" style="width:{CELL}px;height:{CELL}px;'
                f'flex:0 0 {CELL}px;background:{bg};border-radius:2px;'
                f'cursor:default;box-sizing:content-box;'
                f'display:flex;align-items:center;justify-content:center;'
                f'font-size:9px;font-weight:700;color:{tc};line-height:1;">'
                f'{text}</div>'
            )
    week_col_parts.append(
        f'<div style="display:flex;flex-direction:column;gap:{GAP}px;flex:0 0 {CELL}px;">'
        f'{"".join(day_parts)}</div>'
    )

contrib_html = f"""
<div style="display:inline-flex;flex-direction:column;gap:5px;">
  <div style="display:flex;flex-direction:row;gap:{GAP}px;">
    {"".join(month_bar_parts)}
  </div>
  <div style="display:flex;flex-direction:row;gap:{GAP}px;">
    <div style="display:flex;flex-direction:column;gap:{GAP}px;flex:0 0 {DOW_W}px;">
      {"".join(dow_col_parts)}
    </div>
    {"".join(week_col_parts)}
  </div>
</div>
"""

# ─── Release predictor data ───────────────────────────────────────────────────

pred_data = []
for i, r in enumerate(repos):
    gaps   = r.get("gaps", [])
    latest = r.get("latest_date", "")[:10]
    if not latest or not gaps:
        continue

    last_date  = date_cls.fromisoformat(latest)
    days_since = (TODAY - last_date).days

    cutoff_30  = (TODAY - td_cls(days=30)).isoformat()
    cutoff_90  = (TODAY - td_cls(days=90)).isoformat()
    recent_30  = sum(1 for g in gaps if g["to_date"][:10] >= cutoff_30)
    recent_90  = sum(1 for g in gaps if g["to_date"][:10] >= cutoff_90)

    if recent_30 >= 2:
        release_rate_per_day = recent_30 / 30
    elif recent_90 >= 3:
        release_rate_per_day = recent_90 / 90
    else:
        release_rate_per_day = r.get("per_week", 1) / 7

    avg_gap_days   = 1 / release_rate_per_day if release_rate_per_day > 0 else 30
    pressure       = days_since / avg_gap_days
    predicted_next = last_date + td_cls(days=int(avg_gap_days))
    days_until_next = (predicted_next - TODAY).days

    spark = []
    for k in range(13, -1, -1):
        ds = (TODAY - td_cls(days=k)).isoformat()
        spark.append(repo_daily.get(SHORT.get(r["label"], r["label"]), {}).get(ds, 0))

    pred_data.append({
        "label":           SHORT.get(r["label"], r["label"]),
        "color":           repo_color(r, i),
        "latest_date":     latest,
        "days_since":      days_since,
        "avg_gap_days":    round(avg_gap_days, 1),
        "recent_30":       recent_30,
        "pressure":        round(min(pressure, 3.0), 3),
        "predicted_next":  predicted_next.isoformat(),
        "days_until_next": days_until_next,
        "total":           r["total"],
        "spark":           spark,
    })

pred_data.sort(key=lambda x: -x["pressure"])
js_pred = json.dumps(pred_data)

# ─── Monthly heatmap (pure flexbox) ──────────────────────────────────────────

MH_CELL  = 36   # legacy fixed width — cells now flex to fill the container
MH_H     = 28
MH_GAP   = 2
MH_LABEL = 90

max_monthly = max(
    (r.get("months", {}).get(m, 0) for r in repos for m in all_months),
    default=1,
)

# Terracotta monthly heat scale
def heat_bg(n):
    if n == 0: return "#131316"
    ratio = n / max_monthly
    if ratio <= 0.15: return "#2a1309"
    if ratio <= 0.35: return "#5c2b14"
    if ratio <= 0.60: return "#9d4220"
    if ratio <= 0.80: return "#bf5a2f"
    return "#d97757"

def heat_fg(n):
    if n == 0: return "#2a2a31"
    ratio = n / max_monthly
    return "#fff" if ratio > 0.3 else "#e8c4b3"

# ─── Stat cards ──────────────────────────────────────────────────────────────

total_all = sum(r["total"] for r in repos)
fastest   = max(repos, key=lambda r: r["per_week"])
prolific  = max(repos, key=lambda r: r["total"])
oldest    = min(repos, key=lambda r: r["first_date"])

all_gaps_flat = [(SHORT.get(r["label"], r["label"]), g)
                 for r in repos for g in r.get("gaps", [])]
slowest_ever  = max(all_gaps_flat, key=lambda x: x[1]["hours"]) if all_gaps_flat else None

repos_with_cl = [r for r in repos if r.get("cl_present")]
biggest_cl    = max(repos_with_cl, key=lambda r: r["cl_max"]) if repos_with_cl else None

if FOCUSED:
    r0 = repos[0]
    slow = r0.get("slowest_gap")
    fast = r0.get("fastest_gap")
    cards = [
        ("Total Releases", f"{r0['total']:,}",
         f"{r0['stable_count']} stable · {r0['pre_count']} pre-release"),
        ("Release Cadence", f"{r0['per_week']:.1f}/wk",
         f"over {r0['span_days']} days"),
        ("First Release", r0["first_date"][:10],
         f"latest {r0['latest_date'][:10]}"),
        ("Median Gap", fmt_h(r0.get("median_gap_h", 0)),
         "typical time between releases"),
        ("Longest Drought", fmt_h(slow["hours"]) if slow else "—",
         f"{slow['from_tag']} → {slow['to_tag']}" if slow else ""),
        ("Biggest Changelog",
         f"{r0['cl_max']:,} chars" if r0.get("cl_present") else "—",
         (r0.get("cl_max_rel") or {}).get("tag", "") if r0.get("cl_present") else ""),
    ]
else:
    cards = [
        ("Total Releases", f"{total_all:,}", "across all tracked repos"),
        ("Fastest Cadence",
         SHORT.get(fastest["label"], fastest["label"]),
         f"{fastest['per_week']:.1f} releases / week"),
        ("Most Prolific",
         SHORT.get(prolific["label"], prolific["label"]),
         f"{prolific['total']} total releases"),
        ("Oldest Project",
         SHORT.get(oldest["label"], oldest["label"]),
         f"since {oldest['first_date'][:10]}"),
        ("Biggest Changelog",
         SHORT.get(biggest_cl["label"], biggest_cl["label"]) if biggest_cl else "—",
         f"{biggest_cl['cl_max']:,} chars" if biggest_cl else ""),
        ("Longest Drought",
         SHORT.get(slowest_ever[0], slowest_ever[0]) if slowest_ever else "—",
         f"{fmt_h(slowest_ever[1]['hours'])}" if slowest_ever else ""),
    ]

cards_html = "\n".join(
    f"""<div class="stat-card">
  <div class="stat-body">
    <div class="stat-value">{value}</div>
    <div class="stat-title">{title}</div>
    <div class="stat-sub">{sub}</div>
  </div>
</div>"""
    for title, value, sub in cards
)

# ─── Monthly heatmap HTML ────────────────────────────────────────────────────

# Cells flex to share the available width so the whole grid fits on screen
# without a horizontal scrollbar.
def mh_cell(bg, fg, text, tip=""):
    tip_attr = f' title="{tip}"' if tip else ""
    return (
        f'<div{tip_attr} style="flex:1 1 0;min-width:0;height:{MH_H}px;'
        f'background:{bg};color:{fg};border-radius:4px;font-size:11px;font-weight:600;'
        f'display:flex;align-items:center;justify-content:center;cursor:default;">'
        f'{text}</div>'
    )

# Label every 3rd month so the headers stay legible at narrow cell widths.
LABEL_EVERY = 3
month_header_parts = [
    f'<div style="flex:0 0 {MH_LABEL}px;min-width:{MH_LABEL}px;"></div>'
]
for idx, m in enumerate(all_months):
    label = fmt_month(m) if idx % LABEL_EVERY == 0 else ""
    month_header_parts.append(
        f'<div style="flex:1 1 0;min-width:0;font-size:10px;'
        f'font-weight:600;color:#6b6b75;white-space:nowrap;overflow:visible;'
        f'text-align:center;padding-bottom:4px;">{label}</div>'
    )

data_row_parts = []
for i, r in enumerate(repos):
    row_cells = [
        f'<div style="flex:0 0 {MH_LABEL}px;min-width:{MH_LABEL}px;height:{MH_H}px;'
        f'display:flex;align-items:center;justify-content:flex-end;'
        f'padding-right:10px;font-size:12px;font-weight:600;color:#9a9aa3;">'
        f'{short[i]}</div>'
    ]
    for m in all_months:
        n   = r.get("months", {}).get(m, 0)
        bg  = heat_bg(n)
        fg  = heat_fg(n)
        tip = f"{short[i]} {fmt_month(m)}: {n} release{'s' if n != 1 else ''}"
        row_cells.append(mh_cell(bg, fg, str(n) if n else "", tip))
    data_row_parts.append(
        f'<div style="display:flex;flex-direction:row;gap:{MH_GAP}px;">{"".join(row_cells)}</div>'
    )

heatmap_html = f"""
<div style="display:flex;flex-direction:column;gap:{MH_GAP}px;width:100%;">
  <div style="display:flex;flex-direction:row;gap:{MH_GAP}px;">{"".join(month_header_parts)}</div>
  {"".join(data_row_parts)}
</div>
"""

# ─── JS data ─────────────────────────────────────────────────────────────────

js_short    = json.dumps(short)
js_colors   = json.dumps(colors_solid)
js_colors_m = json.dumps(colors_mid)
js_colors_s = json.dumps(colors_soft)
js_totals      = json.dumps([r["total"] for r in repos])
js_per_week    = json.dumps([round(r["per_week"], 2) for r in repos])
js_stable      = json.dumps([r["stable_count"] for r in repos])
js_pre         = json.dumps([r["pre_count"] for r in repos])
js_cl_avg      = json.dumps([round(r.get("cl_avg", 0)) for r in repos])
js_cl_max      = json.dumps([r.get("cl_max", 0) for r in repos])
js_gap_min     = json.dumps([round(r["gap_min_d"], 2) for r in repos])
js_gap_p25     = json.dumps([round(r["gap_p25_d"], 2) for r in repos])
js_gap_med     = json.dumps([round(r["gap_med_d"], 2) for r in repos])
js_gap_p75     = json.dumps([round(r["gap_p75_d"], 2) for r in repos])
js_gap_max     = json.dumps([round(r["gap_max_d"], 2) for r in repos])
js_gap_avg     = json.dumps([round(r.get("avg_gap_h", 0) / 24, 2) for r in repos])
js_vel_first   = json.dumps([round(r.get("vel_first", 0), 2) for r in repos])
js_vel_second  = json.dumps([round(r.get("vel_second", 0), 2) for r in repos])
js_vtype_major = json.dumps([r.get("vtypes", {}).get("major", 0) for r in repos])
js_vtype_minor = json.dumps([r.get("vtypes", {}).get("minor", 0) for r in repos])
js_vtype_patch = json.dumps([r.get("vtypes", {}).get("patch", 0) for r in repos])
js_vtype_pre   = json.dumps([r.get("vtypes", {}).get("pre", 0) for r in repos])
DAYS_ORDER = ["Monday","Tuesday","Wednesday","Thursday","Friday","Saturday","Sunday"]
all_dow    = {d: sum(r.get("dow", {}).get(d, 0) for r in repos) for d in DAYS_ORDER}
js_dow_labels  = json.dumps([d[:3] for d in DAYS_ORDER])
js_dow_vals    = json.dumps([all_dow[d] for d in DAYS_ORDER])
js_months      = json.dumps(month_labels)
js_cum         = json.dumps([cumulative(r) for r in repos])
js_day_dates   = json.dumps(day_labels)
js_cum_daily   = json.dumps([cumulative_daily(i) for i in range(len(repos))])
js_streaks     = json.dumps([r.get("streak", 0) for r in repos])
js_model_fams  = json.dumps(MODEL_FAMILIES, ensure_ascii=False)
js_models      = json.dumps(model_releases, ensure_ascii=False)

# ─── Page-scope copy (single-repo focus vs full dashboard) ───────────────────

if FOCUSED:
    FOCUS_NAME = SHORT.get(repos[0]["label"], repos[0]["label"])
    _slug = FOCUS_NAME.lower().replace("#", "sharp").replace(" ", "-")
    _slug = "".join(c for c in _slug if c.isalnum() or c == "-") or "repo"
    # URL overrides for specific focus pages: the Claude Code page lives at
    # /releases-claude-code.html (rather than /claude-code.html) for SEO.
    # Drives both OUTPUT_FILE and the breadcrumb below, which use _slug.
    _slug = {"Claude Code": "releases-claude-code"}.get(FOCUS_NAME, _slug)
    OUTPUT_FILE = SITE_DIR / f"{_slug}.html"
    PAGE_TITLE  = f"{FOCUS_NAME} Release Analytics — Claudius"
    HERO_TITLE  = f"{FOCUS_NAME} Release Analytics"
    HERO_DESC   = (f"Release cadence, changelog depth, velocity trends &amp; "
                   f"version breakdown for {FOCUS_NAME}")
    SCOPE_LABEL = FOCUS_NAME
    BREADCRUMB  = (f'<a href="/releases.html">Anthropic Releases</a>\n'
                   f'      <span>/</span>\n'
                   f'      <a href="/{_slug}.html">{FOCUS_NAME}</a>')
    MONTHLY_SUB = f"Releases per month — {FOCUS_NAME}"
    TOTALS_SUB  = "Total releases — stable vs pre-release"
else:
    PAGE_TITLE  = "Anthropic Release Analytics — Claudius"
    HERO_TITLE  = "Anthropic Release Analytics"
    HERO_DESC   = ("Release cadence, changelog depth, velocity trends &amp; "
                   "version breakdown across all Anthropic SDKs and Claude Code")
    SCOPE_LABEL = "all repos"
    # The Claude Code focus page is generated by a second FOCUS_REPO run (see
    # .github/workflows/releases.yml). Link to it so the dashboard is the entry
    # point rather than the focus page being an orphan only reachable by URL.
    BREADCRUMB  = ('<a href="/releases.html">Anthropic Releases</a>\n'
                   '      <span>&middot;</span>\n'
                   '      <a class="nav-focus" href="/releases-claude-code.html">'
                   'Claude Code deep dive &rarr;</a>')
    MONTHLY_SUB = "Releases per month — per repo"
    TOTALS_SUB  = "Total releases by repo"

# Model lanes take ~70–100px above each plot; grow those canvases to match.
if model_releases:
    PULSE_H, TIMELINE_H = 108, 120
    MODEL_SUB = " · Claude model launches above"
else:
    PULSE_H, TIMELINE_H = 90, 100
    MODEL_SUB = ""

# ─── Volume & Cadence section (hidden on the Claude Code page) ─────────────────
# Stable-vs-pre-release totals and lifetime releases/week are low-signal for a
# single repo, so the Claude Code focus page omits the whole section (markup +
# its two chart inits). The multi-repo dashboard keeps it.
HIDE_VOLUME_CADENCE = FOCUSED and SHORT.get(repos[0]["label"], repos[0]["label"]) == "Claude Code"

VOLUME_CADENCE_SECTION = f"""
  <!-- ── Volume + velocity ── -->
  <div class="section-title" id="volume-cadence">Volume &amp; Cadence</div>
  <div class="chart-grid cols-2">
    <div class="chart-card">
      <h3>{TOTALS_SUB}</h3>
      <canvas id="totals" height="220"></canvas>
    </div>
    <div class="chart-card">
      <h3>Releases per week (lifetime avg)</h3>
      <canvas id="velocity" height="220"></canvas>
    </div>
  </div>
"""

VOLUME_CADENCE_JS = r"""
// ── 3. Total releases ───────────────────────────────────────────────────────
(function() {
  const order = totals.map((v, i) => i).sort((a, b) => totals[b] - totals[a]);
  new Chart(document.getElementById('totals'), {
    type: 'bar',
    data: {
      labels: order.map(i => LABELS[i]),
      datasets: [
        { label: 'Stable',      data: order.map(i => stable[i]), backgroundColor: order.map(i => COLORS_MID[i]), borderColor: order.map(i => COLORS[i]), borderWidth: 1, borderRadius: 4 },
        { label: 'Pre-release', data: order.map(i => pre[i]),    backgroundColor: 'rgba(154,154,163,0.25)', borderColor: 'rgba(154,154,163,0.45)', borderWidth: 1, borderRadius: 4 },
      ]
    },
    options: {
      responsive: true, plugins: { legend: { position: 'top' } },
      scales: {
        x: { stacked: true, grid: GRID, ticks: { ...TICKS, maxRotation: 30 } },
        y: { stacked: true, grid: GRID, ticks: TICKS },
      }
    }
  });
})();

// ── 4. Per-week velocity ────────────────────────────────────────────────────
(function() {
  const order = perWeek.map((v, i) => i).sort((a, b) => perWeek[b] - perWeek[a]);
  new Chart(document.getElementById('velocity'), {
    type: 'bar',
    data: {
      labels: order.map(i => LABELS[i]),
      datasets: [{ label: 'Releases / week', data: order.map(i => perWeek[i]), backgroundColor: order.map(i => COLORS_MID[i]), borderColor: order.map(i => COLORS[i]), borderWidth: 1, borderRadius: 4 }]
    },
    options: {
      responsive: true, plugins: { legend: { display: false } },
      scales: {
        x: { grid: GRID, ticks: { ...TICKS, maxRotation: 30 } },
        y: { grid: GRID, ticks: TICKS, title: { display: true, text: 'releases / week', color: '#6b6b75' } },
      }
    }
  });
})();
"""

# ─── Release-pause bands (Claude Code focus page only) ────────────────────────
# Instead of one busy "today" callout, shade every notable pause across history so
# recurring stalls (e.g. the ~17-day Christmas/New-Year freeze) are visible at a
# glance, with the current gap marked in the same language. Each band spans the
# flat stretch between two consecutive releases; the ongoing gap runs to "today".
_PAUSE_MIN_DAYS  = 5    # shade gaps at least this long
_PAUSE_LABEL_MIN = 10   # gaps this long get the stronger "major" emphasis
js_proj = "null"
if HIDE_VOLUME_CADENCE and pred_data:
    _pr    = pred_data[0]
    _rdays = sorted(set(_release_days(repos[0])))
    _idx   = {d: i for i, d in enumerate(day_labels)}
    # Map each (last-day, next-day) boundary to its gap so we can link a pause to
    # the changelog of the release that ended it (gap.to_tag).
    #
    # Link to CHANGELOG.md (not /releases/tag/): it covers the full history —
    # GitHub only cut releases from the "v2.1.x" era, older versions are npm-only
    # and 404 as release tags. Use GitHub's rendered heading anchor (dots stripped
    # from the version, no "v": "2.1.83" → "#2183"). It's content-based, so it
    # stays valid as the changelog grows — unlike a ?plain=1#L<line> anchor, which
    # would rot because new versions are prepended and shift every line down.
    # Two wrinkles handled via a one-off changelog fetch (Claude-Code build only):
    #   • some versions have no heading (e.g. 2.0.77) → link the nearest documented
    #     version at/below it, so the anchor actually exists;
    #   • offline builds skip the fetch and fall back to the exact version's slug.
    _base_url, _kind = REPO_URLS.get(repos[0]["label"], ("", ""))
    _changelog = f"{_base_url}/blob/main/CHANGELOG.md" if _kind == "github" else ""
    _cl_versions = set()   # version headings present in CHANGELOG.md
    if _changelog:
        try:
            _cl_raw = urllib.request.urlopen(
                "https://raw.githubusercontent.com/anthropics/claude-code/main/CHANGELOG.md",
                timeout=10).read().decode()
            _cl_versions = {m.group(1) for m in
                            re.finditer(r"^##\s+(\S+)\s*$", _cl_raw, re.M)}
        except Exception as _e:
            print(f"   ⚠ changelog fetch failed ({_e}); using exact-version anchors")

    def _semver(v):
        return tuple(int("".join(c for c in p if c.isdigit()) or 0)
                     for p in v.split("."))

    def _changelog_url(tag):
        if not tag or not _changelog:
            return ""
        ver  = tag.lstrip("v")
        best = ver
        if _cl_versions and ver not in _cl_versions:
            below = [v for v in _cl_versions if _semver(v) <= _semver(ver)]
            best  = max(below, key=_semver) if below else ver
        return f"{_changelog}#{best.replace('.', '').lower()}"

    _gap_by_days = {(g["from_date"][:10], g["to_date"][:10]): g
                    for g in repos[0].get("gaps", [])}
    _pauses = []
    for _a, _b in zip(_rdays, _rdays[1:]):
        _g = (date_cls.fromisoformat(_b) - date_cls.fromisoformat(_a)).days
        if _g >= _PAUSE_MIN_DAYS and _a in _idx and _b in _idx:
            _g_entry = _gap_by_days.get((_a, _b))
            _tag = _g_entry.get("to_tag", "") if _g_entry else ""
            _url = _changelog_url(_tag)
            _pauses.append({
                "from":  _idx[_a],
                "to":    _idx[_b],
                "days":  _g,
                "label": date_cls.fromisoformat(_a).strftime("%b %Y"),
                "tag":   _tag,
                "url":   _url,
            })
    _last = _rdays[-1] if _rdays else None

    # ── Pace vs average: rolling local slope (releases/day) minus the average
    #    slope. Positive → shipping faster than usual (green), negative → slower
    #    (red). Plotted on a hidden secondary axis and coloured per-segment; the
    #    axis range is tightened so the wiggle is exaggerated and legible. ──
    _PACE_WIN = 14
    _cumc     = cumulative_daily(0)
    _normal   = (1.0 / _pr["avg_gap_days"]) if _pr["avg_gap_days"] else 0.0
    _slope_dev = []
    for _i in range(len(day_labels)):
        if _i < _PACE_WIN:
            _slope_dev.append(None)               # need a full window first
        else:
            _s = (_cumc[_i] - _cumc[_i - _PACE_WIN]) / _PACE_WIN
            _slope_dev.append(round(_s - _normal, 4))
    _slope_max = max((abs(d) for d in _slope_dev if d is not None), default=1.0) or 1.0

    js_proj = json.dumps({
        "pauses":       _pauses,
        "today":        len(day_labels) - 1,
        "ongoingFrom":  _idx.get(_last, len(day_labels) - 1),
        "labelMinDays": _PAUSE_LABEL_MIN,
        "avgGapDays":   _pr["avg_gap_days"],
        "daysSince":    _pr["days_since"],
        "slopeDev":     _slope_dev,
        "slopeMax":     round(_slope_max, 4),
        "paceWin":      _PACE_WIN,
    })

# ─── Claude model launch lanes (shared by the pulse + cumulative charts) ───────
# Kept out of the big f-string so the JS uses normal braces. Reads the globals
# MODEL_FAMILIES / MODEL_RELEASES (empty on focus pages → modelLanes() is null).
MODEL_LANES_JS = r"""
// One lane per model family above the plot area. Each launch is a dot plus its
// version label in its family's lane, with a faint dashed guide line down
// through the data. Hover a dot for the full name + date; click opens its page.
// `dates` is the chart's x labels (one ISO day per point); launches outside
// that window are skipped, and only families with a launch in it get a lane.
const MODEL_LANE_H = 14, MODEL_LANE_GAP = 12, MODEL_GUTTER = 84;
const MODEL_FONT = "ui-sans-serif, system-ui, -apple-system, 'Segoe UI', sans-serif";

function hexA(hex, a) {
  const h = hex.replace('#', '');
  return `rgba(${parseInt(h.slice(0, 2), 16)},${parseInt(h.slice(2, 4), 16)},${parseInt(h.slice(4, 6), 16)},${a})`;
}

function modelLanes(dates, surface) {
  if (!MODEL_RELEASES.length || !dates.length) return null;
  const dayIdx = new Map(dates.map((d, i) => [d, i]));
  const famOf  = new Map(MODEL_FAMILIES.map(f => [f.key, f]));

  // Same-day launches in one family (Claude 1 + Instant 1) share one marker.
  const groups = new Map();
  MODEL_RELEASES.forEach(m => {
    if (!dayIdx.has(m.date)) return;
    const k = m.family + '|' + m.date;
    if (!groups.has(k)) groups.set(k, { family: m.family, date: m.date, i: dayIdx.get(m.date), models: [] });
    groups.get(k).models.push(m);
  });
  const fams = MODEL_FAMILIES.filter(f => [...groups.values()].some(g => g.family === f.key));
  if (!fams.length) return null;
  const laneOf  = new Map(fams.map((f, i) => [f.key, i]));
  const markers = [...groups.values()].sort((a, b) => a.i - b.i).map(g => ({
    ...g,
    lane:  laneOf.get(g.family),
    color: famOf.get(g.family).color,
    label: g.models.map(m => m.version).join(' · '),
    url:   (g.models.find(m => m.url) || {}).url || '',
  }));
  const padTop = fams.length * MODEL_LANE_H + MODEL_LANE_GAP;
  const laneY  = (area, l) => area.top - MODEL_LANE_GAP - (fams.length - l - 0.5) * MODEL_LANE_H;

  let tip = null;
  function showTip(chart, m) {
    const host = chart.canvas.parentNode;
    if (!tip) {
      tip = document.createElement('div');
      tip.className = 'model-tip';
      host.appendChild(tip);
    }
    if (!m) { tip.style.display = 'none'; return; }
    const when = new Date(m.date + 'T00:00:00');
    const ago  = Math.floor((Date.now() - when.getTime()) / 86400000);
    tip.innerHTML = m.models.map(x =>
      `<div class="mt-row"><span class="mt-dot" style="background:${m.color}"></span><strong>${x.name}</strong></div>`
    ).join('') +
      `<div class="mt-when">${when.toLocaleDateString('en-US', { month: 'short', day: 'numeric', year: 'numeric' })}` +
      ` · ${ago === 0 ? 'today' : ago === 1 ? '1 day ago' : ago + ' days ago'}</div>` +
      (m.url ? '<div class="mt-hint">Click for details ↗</div>' : '');
    tip.style.display = 'block';
    const x = chart.scales.x.getPixelForValue(m.i);
    const w = tip.offsetWidth;
    const left = Math.min(Math.max(chart.canvas.offsetLeft + x - w / 2, 4), host.clientWidth - w - 4);
    tip.style.left = left + 'px';
    // Above the dot when it fits; below it for the top lanes, where "above"
    // would leave the card (the pulse card clips overflow).
    const dotY = chart.canvas.offsetTop + laneY(chart.chartArea, m.lane);
    const above = dotY - 10 - tip.offsetHeight >= 4;
    tip.style.top       = (above ? dotY - 10 : dotY + 10) + 'px';
    tip.style.transform = above ? 'translateY(-100%)' : 'none';
  }

  const plugin = {
    id: 'modelLanes',
    // Guide lines go under the data so the repo curves stay on top.
    beforeDatasetsDraw(chart) {
      const { ctx, chartArea: area, scales } = chart;
      ctx.save();
      markers.forEach(m => {
        const x   = Math.round(scales.x.getPixelForValue(m.i)) + 0.5;
        const hot = chart.$modelHover === m;
        ctx.strokeStyle = hexA(m.color, hot ? 0.9 : 0.3);
        ctx.lineWidth   = hot ? 1.5 : 1;
        ctx.setLineDash(hot ? [] : [2, 3]);
        ctx.beginPath(); ctx.moveTo(x, laneY(area, m.lane) + 4); ctx.lineTo(x, area.bottom); ctx.stroke();
      });
      ctx.restore();
    },
    afterDatasetsDraw(chart) {
      const { ctx, chartArea: area, scales } = chart;
      const hits = [];
      ctx.save();
      ctx.textBaseline = 'middle';
      fams.forEach((f, l) => {
        const y = Math.round(laneY(area, l)) + 0.5;
        ctx.strokeStyle = 'rgba(255,255,255,0.05)'; ctx.lineWidth = 1; ctx.setLineDash([]);
        ctx.beginPath(); ctx.moveTo(area.left, y); ctx.lineTo(area.right, y); ctx.stroke();
        // Family name in the y-axis gutter, its colour carried by the dot.
        ctx.fillStyle = f.color;
        ctx.beginPath(); ctx.arc(area.left - 9, y, 3.5, 0, 2 * Math.PI); ctx.fill();
        ctx.fillStyle = '#9a9aa3';
        ctx.font = `600 10px ${MODEL_FONT}`;
        ctx.textAlign = 'right';
        ctx.fillText(f.label, area.left - 17, y);
      });
      ctx.font = `600 9.5px ${MODEL_FONT}`;
      fams.forEach((f, l) => {
        const y = laneY(area, l);
        const row = markers.filter(m => m.lane === l);
        let lastEnd = -Infinity;
        row.forEach((m, k) => {
          const x     = scales.x.getPixelForValue(m.i);
          const nextX = k + 1 < row.length ? scales.x.getPixelForValue(row[k + 1].i) : Infinity;
          const w     = ctx.measureText(m.label).width;
          // Version label to the right of the dot; flip left near a neighbour or
          // the edge; drop it (dot + hover remain) when neither side has room.
          let lx = null, align = 'left';
          if (x + 6 + w <= Math.min(nextX - 6, area.right)) { lx = x + 6; }
          else if (x - 6 - w >= Math.max(lastEnd + 4, area.left)) { lx = x - 6; align = 'right'; }
          const hot = chart.$modelHover === m;
          ctx.fillStyle = m.color; ctx.strokeStyle = surface; ctx.lineWidth = 1.5;
          ctx.beginPath(); ctx.arc(x, y, hot ? 5 : 3.5, 0, 2 * Math.PI); ctx.fill(); ctx.stroke();
          let x0 = x - 7, x1 = x + 7;
          if (lx !== null) {
            ctx.textAlign = align;
            ctx.strokeStyle = surface; ctx.lineWidth = 3; ctx.lineJoin = 'round';
            ctx.strokeText(m.label, lx, y);
            ctx.fillStyle = hot ? '#e7e7ea' : '#b4b4bc';
            ctx.fillText(m.label, lx, y);
            if (align === 'left') { x1 = lx + w; lastEnd = lx + w; }
            else { x0 = lx - w; lastEnd = x + 4; }
          } else {
            lastEnd = x + 4;
          }
          hits.push({ x0, x1, y0: y - MODEL_LANE_H / 2, y1: y + MODEL_LANE_H / 2, m });
        });
      });
      ctx.restore();
      chart.$modelHits = hits;
    },
    // Runs after options.onHover, so the cursor set here wins.
    afterEvent(chart, args) {
      const e = args.event;
      if (e.type === 'mouseout') {
        if (chart.$modelHover) { chart.$modelHover = null; showTip(chart, null); args.changed = true; }
        return;
      }
      const hit = (chart.$modelHits || []).find(h => e.x >= h.x0 && e.x <= h.x1 && e.y >= h.y0 && e.y <= h.y1);
      if (e.type === 'click') {
        if (hit && hit.m.url) window.open(hit.m.url, '_blank', 'noopener');
        return;
      }
      const m = hit ? hit.m : null;
      if (m) chart.canvas.style.cursor = m.url ? 'pointer' : 'default';
      if (m !== (chart.$modelHover || null)) {
        if (!m) chart.canvas.style.cursor = 'default';
        chart.$modelHover = m;
        showTip(chart, m);
        args.changed = true;
      }
    },
  };
  // Widen the y-axis gutter so the lane names fit beside the plot.
  const fitGutter = axis => { axis.width = Math.max(axis.width, MODEL_GUTTER); };
  return { plugin, padTop, fitGutter };
}
"""

# ─── Cumulative timeline chart JS (pause-band aware; single-brace JS) ──────────
# Kept out of the big f-string below so the JS uses normal braces. It reads the
# JS globals defined in that script (dayDates, cumDataDaily, LABELS, COLORS,
# GRID, TICKS, GENERATED_AT_MS, timelineLabels, PROJ) — PROJ is null except on
# the Claude Code focus page, where it carries the historical + ongoing pauses.
TIMELINE_JS = r"""
// Pause overlay: shade every notable release gap across history, plus the
// current (ongoing) gap in its live pressure colour, and a "today" marker.
const pauseOverlay = {
  id: 'pauseOverlay',
  afterDatasetsDraw(chart) {
    if (!PROJ) return;
    const { ctx, chartArea: area, scales } = chart;
    const xAt = i => scales.x.getPixelForValue(i);
    const top = area.top, bot = area.bottom;
    const hits = [];
    ctx.save();

    // ── historical pause bands ──
    (PROJ.pauses || []).forEach(p => {
      const x0 = xAt(p.from), x1 = xAt(p.to);
      if (x0 == null || x1 == null) return;
      const w = Math.max(x1 - x0, 2);
      const cx = (x0 + x1) / 2;
      const major = p.days >= PROJ.labelMinDays;
      // fill + dashed border (brighter for the longer, "major" pauses)
      ctx.fillStyle = major ? 'rgba(245,158,11,0.16)' : 'rgba(245,158,11,0.10)';
      ctx.fillRect(x0, top, w, bot - top);
      ctx.strokeStyle = major ? 'rgba(245,158,11,0.55)' : 'rgba(245,158,11,0.30)';
      ctx.setLineDash([3, 3]); ctx.lineWidth = 1;
      ctx.strokeRect(x0 + 0.5, top, w, bot - top);
      ctx.setLineDash([]);
      // labels on every band: "Nd pause" above the plot, month just inside the
      // top. Clickable bands (linking to the release that ended the pause) get
      // a "↗" affordance and a recorded hit-rect (padded for easy clicking).
      ctx.fillStyle = '#f59e0b';
      ctx.font = (major ? '700 10px ' : '600 9.5px ') +
                 "ui-sans-serif, system-ui, -apple-system, 'Segoe UI', sans-serif";
      ctx.textAlign = 'center'; ctx.textBaseline = 'bottom';
      ctx.fillText(p.days + 'd pause', cx, top - 3);
      if (p.label) {
        ctx.fillStyle = '#8a6d3b';
        ctx.font = "500 9px ui-sans-serif, system-ui, -apple-system, 'Segoe UI', sans-serif";
        ctx.textBaseline = 'top';
        ctx.fillText(p.label + (p.url ? '  ↗' : ''), cx, top + 3);
      }
      if (p.url) hits.push({ x0: x0 - 6, x1: x1 + 6, url: p.url, tag: p.tag });
    });
    chart.$pauseHits = hits;

    // ── ongoing gap (last release → today), coloured by live pressure ──
    const elapsed  = Math.max(0, (Date.now() - GENERATED_AT_MS) / 86400000);
    const idle     = PROJ.daysSince + elapsed;
    const pressure = idle / PROJ.avgGapDays;
    const rgb = pressure >= 1.5 ? '239,68,68' : pressure >= 1.0 ? '245,158,11' : '34,197,94';
    const xo = xAt(PROJ.ongoingFrom), xt = xAt(PROJ.today);
    if (xo != null && xt != null) {
      ctx.fillStyle = `rgba(${rgb},0.18)`;
      ctx.fillRect(xo, top, Math.max(xt - xo, 2), bot - top);
      // "today" marker
      ctx.strokeStyle = 'rgba(154,154,163,0.5)';
      ctx.setLineDash([4, 4]); ctx.lineWidth = 1;
      ctx.beginPath(); ctx.moveTo(xt, top); ctx.lineTo(xt, bot); ctx.stroke();
      ctx.setLineDash([]);
      ctx.fillStyle = '#9a9aa3';
      ctx.font = "600 10px ui-sans-serif, system-ui, -apple-system, 'Segoe UI', sans-serif";
      ctx.textAlign = 'center'; ctx.textBaseline = 'bottom';
      ctx.fillText('today', xt, top - 3);
      if (pressure >= 1.0) {
        ctx.fillStyle = `rgb(${rgb})`;
        ctx.font = "700 10px ui-sans-serif, system-ui, -apple-system, 'Segoe UI', sans-serif";
        ctx.textAlign = 'right'; ctx.textBaseline = 'top';
        ctx.fillText(Math.round(idle) + 'd idle', xt - 4, top + 4);
      }
    }

    // ── "avg pace" baseline for the Pace-vs-average line (y2 == 0) ──
    const y2 = chart.scales.y2;
    if (y2) {
      const yb = y2.getPixelForValue(0);
      ctx.strokeStyle = 'rgba(154,154,163,0.35)';
      ctx.setLineDash([2, 3]); ctx.lineWidth = 1;
      ctx.beginPath(); ctx.moveTo(area.left, yb); ctx.lineTo(area.right, yb); ctx.stroke();
      ctx.setLineDash([]);
      ctx.fillStyle = 'rgba(154,154,163,0.7)';
      ctx.font = "600 9px ui-sans-serif, system-ui, -apple-system, 'Segoe UI', sans-serif";
      ctx.textAlign = 'left'; ctx.textBaseline = 'bottom';
      ctx.fillText('avg pace', area.left + 4, yb - 2);
    }

    ctx.restore();
  }
};

const tlPlugins = [timelineLabels];
if (PROJ) tlPlugins.push(pauseOverlay);
// Claude model launch lanes (multi-repo dashboard only; null on focus pages).
const tlLanes = modelLanes(dayDates, '#131316');
if (tlLanes) tlPlugins.push(tlLanes.plugin);

const tlDatasets = LABELS.map((lbl, i) => ({
  label: lbl, data: cumDataDaily[i], borderColor: COLORS[i],
  backgroundColor: 'transparent', borderWidth: 2, pointRadius: 0,
  pointHoverRadius: 5, tension: 0,
}));
const tlScales = {
  x: { grid: GRID, ticks: {
    ...TICKS, maxRotation: 0, autoSkip: true, maxTicksLimit: 16,
    callback: function(value) {
      const d = this.getLabelForValue(value);
      if (!d) return '';
      const dt = new Date(d + 'T00:00:00');
      return dt.toLocaleDateString('en-US', { month: 'short' }) +
        " '" + String(dt.getFullYear()).slice(2);
    },
  } },
  y: { grid: GRID, ticks: TICKS, title: { display: true, text: 'Cumulative releases', color: '#6b6b75' },
       afterFit: tlLanes ? tlLanes.fitGutter : undefined },
};

// Pace-vs-average line: rolling slope minus the average, green above / red below
// the "avg pace" baseline, on a hidden secondary axis tightened for legibility.
if (PROJ && PROJ.slopeDev) {
  tlDatasets.push({
    label: 'Pace vs avg', data: PROJ.slopeDev, yAxisID: 'y2', order: 5,
    borderColor: 'rgba(154,154,163,0.9)', borderWidth: 2,
    pointRadius: 0, pointHoverRadius: 4, tension: 0.35, spanGaps: false,
    segment: {
      borderColor: c => ((c.p0.parsed.y + c.p1.parsed.y) / 2) >= 0 ? '#34d399' : '#f87171',
    },
  });
  // Tighten the axis so the wiggle is exaggerated; keep 0 (avg) centred.
  tlScales.y2 = { display: false, position: 'right',
                  min: -PROJ.slopeMax / 0.6, max: PROJ.slopeMax / 0.6 };
}

new Chart(document.getElementById('timeline'), {
  type: 'line',
  plugins: tlPlugins,
  data: { labels: dayDates, datasets: tlDatasets },
  options: {
    responsive: true,
    layout: { padding: { top: tlLanes ? tlLanes.padTop + 4 : 16 } },
    interaction: { mode: 'index', intersect: false },
    // Click a pause band to open the release that ended it; pointer cursor on hover.
    onClick: (e, els, chart) => {
      const hits = chart.$pauseHits || [];
      const area = chart.chartArea;
      if (e.y < area.top - 14 || e.y > area.bottom) return;
      const hit = hits.find(h => e.x >= h.x0 && e.x <= h.x1);
      if (hit && hit.url) window.open(hit.url, '_blank', 'noopener');
    },
    onHover: (e, els, chart) => {
      const hits = chart.$pauseHits || [];
      const area = chart.chartArea;
      const over = e.y >= area.top - 14 && e.y <= area.bottom &&
                   hits.some(h => e.x >= h.x0 && e.x <= h.x1);
      chart.canvas.style.cursor = over ? 'pointer' : 'default';
    },
    plugins: {
      legend: { position: 'right', labels: { font: { size: 11 } } },
      tooltip: {
        filter: item => item.raw != null,
        callbacks: {
          title: ctx => 'Through ' + new Date(ctx[0].label + 'T00:00:00')
            .toLocaleDateString('en-US', { month: 'short', day: 'numeric', year: 'numeric' }),
          label: ctx => {
            if (ctx.dataset.label === 'Pace vs avg') {
              const d = ctx.raw;
              const pct = PROJ && PROJ.avgGapDays ? Math.round((d / (1 / PROJ.avgGapDays)) * 100) : 0;
              return ` Pace: ${d >= 0 ? '+' : ''}${d.toFixed(2)}/day vs avg (${d >= 0 ? '+' : ''}${pct}%, ${d >= 0 ? 'faster' : 'slower'})`;
            }
            return ` ${ctx.dataset.label}: ${ctx.raw} total`;
          },
        }
      }
    },
    scales: tlScales,
  }
});
"""

# ─── Write HTML ───────────────────────────────────────────────────────────────

html = f"""<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="UTF-8"/>
<meta name="viewport" content="width=device-width, initial-scale=1.0"/>
<title>{PAGE_TITLE}</title>
<link rel="icon" href="favicon.ico" sizes="32x32"/>
<link rel="icon" type="image/png" sizes="48x48" href="favicon-48.png"/>
<link rel="icon" type="image/svg+xml" href="icon.svg"/>
<link rel="apple-touch-icon" href="apple-icon.png"/>
<script src="https://cdn.jsdelivr.net/npm/chart.js@4.4.4/dist/chart.umd.min.js"></script>
<style>
  *, *::before, *::after {{ box-sizing: border-box; margin: 0; padding: 0; }}
  :root {{
    --bg:      #0b0b0c;
    --surface: #0e0e10;
    --card:    #131316;
    --card2:   #1a1a1f;
    --border:  #2a2a31;
    --text:    #e7e7ea;
    --muted:   #9a9aa3;
    --accent:  #d97757;
  }}
  html {{ scroll-behavior: smooth; background: var(--bg); }}
  body {{
    background: var(--bg);
    color: var(--text);
    font-family: ui-sans-serif, system-ui, -apple-system, "Segoe UI", Inter, sans-serif;
    font-size: 14px;
    line-height: 1.5;
    padding: 0 0 80px;
  }}

  /* ── Header ── */
  header {{
    background: linear-gradient(135deg, #0b0b0c 0%, #1c0f08 50%, #0b0b0c 100%);
    border-bottom: 1px solid #2a2a31;
    padding: 36px 40px 28px;
    position: relative;
    overflow: hidden;
  }}
  header::before {{
    content: "";
    position: absolute; inset: 0;
    background: radial-gradient(ellipse at 60% 40%, rgba(217,119,87,0.12) 0%, transparent 65%);
    pointer-events: none;
  }}
  .header-inner {{ position: relative; z-index: 1; }}
  .header-nav {{
    display: flex; align-items: center; gap: 6px; margin-bottom: 24px;
  }}
  .header-nav a {{
    font-size: 0.8rem; color: var(--muted); text-decoration: none;
    transition: color 0.15s;
  }}
  .header-nav a:hover {{ color: var(--text); }}
  .header-nav span {{ color: #3a3a42; font-size: 0.8rem; }}
  /* Cross-link out of the multi-repo dashboard into a focus page. Not a
     breadcrumb ancestor, so it gets the accent colour and its own separator. */
  .header-nav a.nav-focus {{ color: #d97757; }}
  .header-nav a.nav-focus:hover {{ color: #e8a98d; }}
  header h1 {{
    font-size: 2rem; font-weight: 700; letter-spacing: -0.025em;
    background: linear-gradient(90deg, #e7e7ea 30%, #d97757 70%, #e8a98d 100%);
    -webkit-background-clip: text; -webkit-text-fill-color: transparent; background-clip: text;
  }}
  header p {{ color: var(--muted); margin-top: 6px; font-size: 0.9rem; }}
  .stale-note {{
    color: #e8a98d; margin-top: 8px; font-size: 0.8rem;
    background: rgba(217,119,87,0.08); border: 1px solid rgba(217,119,87,0.22);
    border-radius: 8px; padding: 6px 12px; display: inline-block;
  }}
  .badge {{
    display: inline-block; background: rgba(217,119,87,0.15);
    border: 1px solid rgba(217,119,87,0.35); color: #d97757;
    border-radius: 999px; padding: 2px 10px; font-size: 0.72rem;
    margin-left: 10px; vertical-align: middle; font-weight: 600; letter-spacing: 0.05em;
  }}
  .repo-links {{ display: flex; flex-wrap: wrap; gap: 7px; margin-top: 18px; }}
  .repo-link {{
    display: inline-flex; align-items: center; gap: 4px;
    border-radius: 6px; padding: 4px 11px; font-size: 0.78rem; font-weight: 500;
    text-decoration: none; transition: opacity 0.15s, transform 0.15s;
  }}
  .repo-link:hover {{ opacity: 0.8; transform: translateY(-1px); }}
  .repo-link--github {{
    background: rgba(255,255,255,0.05); border: 1px solid rgba(255,255,255,0.10); color: #c0c0c8;
  }}
  .repo-link--github::before {{ content: "⎇"; margin-right: 2px; opacity: 0.5; }}
  .repo-link--npm {{
    background: rgba(217,119,87,0.10); border: 1px solid rgba(217,119,87,0.25); color: #d97757;
  }}
  .repo-link--npm::before {{ content: "⬡"; margin-right: 2px; opacity: 0.65; }}

  /* ── Layout ── */
  .page {{ max-width: 100%; margin: 0 auto; padding: 0 24px; }}
  .section-title {{
    font-size: 0.7rem; font-weight: 700; text-transform: uppercase;
    letter-spacing: 0.09em; color: var(--muted); margin: 36px 0 14px;
    display: flex; align-items: center; gap: 8px;
    scroll-margin-top: 24px; /* breathing room when deep-linked via #anchor */
  }}
  .section-title::after {{
    content: ""; flex: 1; height: 1px; background: var(--border);
  }}

  /* ── Stat cards ── */
  .stat-grid {{
    display: grid; grid-template-columns: repeat(auto-fit, minmax(200px, 1fr));
    gap: 12px; margin: 24px 0;
  }}
  .stat-card {{
    background: var(--card); border: 1px solid var(--border); border-radius: 10px;
    padding: 16px 18px; display: flex; gap: 13px; align-items: flex-start;
    transition: border-color 0.2s, transform 0.15s;
  }}
  .stat-card:hover {{ border-color: var(--accent); transform: translateY(-2px); }}
  .stat-icon {{ font-size: 1.5rem; line-height: 1; padding-top: 2px; }}
  .stat-value {{ font-size: 1.1rem; font-weight: 700; color: var(--text); }}
  .stat-title {{
    font-size: 0.75rem; color: var(--muted); text-transform: uppercase;
    letter-spacing: 0.05em; margin-top: 2px;
  }}
  .stat-sub {{ font-size: 0.82rem; color: var(--accent); margin-top: 3px; opacity: 0.85; }}

  /* ── Chart grid ── */
  .chart-grid {{ display: grid; gap: 14px; }}
  .chart-grid.cols-2 {{ grid-template-columns: 1fr 1fr; }}
  .chart-grid.cols-1 {{ grid-template-columns: 1fr; }}
  .chart-card {{
    background: var(--card); border: 1px solid var(--border); border-radius: 10px;
    padding: 18px 20px 14px; position: relative;
  }}
  .chart-card.wide {{ grid-column: 1 / -1; }}
  .chart-card h3 {{
    font-size: 0.78rem; font-weight: 600; color: var(--muted);
    text-transform: uppercase; letter-spacing: 0.06em; margin-bottom: 14px;
  }}
  .chart-card canvas {{ display: block; }}

  /* ── Activity Pulse (spline) ── */
  .pulse-card {{
    background: var(--surface);
    border: 1px solid var(--border);
    border-radius: 10px;
    padding: 0;
    overflow: hidden;
    position: relative;
  }}
  .pulse-header {{
    display: flex; justify-content: space-between; align-items: center;
    padding: 14px 20px 10px;
  }}
  .pulse-header h3 {{
    font-size: 0.78rem; font-weight: 600; color: var(--muted);
    text-transform: uppercase; letter-spacing: 0.06em;
  }}
  .pulse-stat {{
    font-size: 0.78rem; color: var(--accent); font-weight: 600;
  }}

  /* ── Release predictor ── */
  .pred-top-row {{
    display: flex;
    justify-content: center;
    flex-wrap: wrap;
    gap: 11px;
    margin-bottom: 11px;
  }}
  .pred-top-row .pred-card {{
    width: 320px;
    max-width: 100%;
  }}
  .pred-grid {{
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(280px, 1fr));
    gap: 11px;
  }}
  .pred-card {{
    background: var(--card); border: 1px solid var(--border);
    border-radius: 10px; padding: 14px 16px;
    transition: border-color 0.2s;
  }}
  .pred-card:hover {{ border-color: var(--accent); }}
  .pred-top {{
    display: flex; justify-content: space-between; align-items: center;
    margin-bottom: 10px;
  }}
  .pred-name {{ font-weight: 700; font-size: 0.95rem; }}
  .pred-badge {{
    font-size: 0.68rem; font-weight: 700; border-radius: 999px;
    padding: 2px 9px; letter-spacing: 0.03em;
  }}
  .pred-badge.green  {{ background: rgba(34,197,94,0.12);  color: #4ade80; border: 1px solid rgba(34,197,94,0.25);  }}
  .pred-badge.yellow {{ background: rgba(234,179,8,0.12);  color: #fbbf24; border: 1px solid rgba(234,179,8,0.25);  }}
  .pred-badge.orange {{ background: rgba(217,119,87,0.15); color: #d97757; border: 1px solid rgba(217,119,87,0.3);  }}
  .pred-badge.red    {{ background: rgba(239,68,68,0.12);  color: #f87171; border: 1px solid rgba(239,68,68,0.25);  }}
  .pred-meta {{ font-size: 0.77rem; color: var(--muted); margin-bottom: 8px; line-height: 1.65; }}
  .pred-meta strong {{ color: var(--text); }}
  .pred-bar-bg {{
    background: var(--bg); border-radius: 999px; height: 5px;
    overflow: hidden; margin: 6px 0 4px;
  }}
  .pred-bar-fill {{ height: 100%; border-radius: 999px; transition: width 0.3s; }}
  .pred-pressure {{
    font-size: 0.7rem; color: var(--muted);
    display: flex; justify-content: space-between;
  }}
  .pred-spark {{ margin-top: 10px; }}

  /* ── Contribution calendar ── */
  .cal-wrap {{ overflow-x: auto; padding-bottom: 4px; }}

  /* ── Monthly heatmap ── */
  .hm-wrap {{ padding-bottom: 4px; }}
  .hm-legend {{
    display: flex; align-items: center; gap: 8px; margin-top: 14px;
    font-size: 0.74rem; color: var(--muted);
  }}
  .hm-legend span {{ width: 20px; height: 15px; border-radius: 3px; display: inline-block; }}

  /* ── Claude model launch lanes (tooltip + table view) ── */
  .model-tip {{
    position: absolute; display: none; pointer-events: none; z-index: 5;
    transform: translateY(-100%);
    background: rgba(11,11,12,0.96); border: 1px solid var(--border); border-radius: 6px;
    padding: 7px 10px; font-size: 0.76rem; color: var(--text); white-space: nowrap;
    box-shadow: 0 6px 20px rgba(0,0,0,0.45);
  }}
  .model-tip .mt-row {{ display: flex; align-items: center; gap: 6px; }}
  .model-tip .mt-when {{ color: var(--muted); margin-top: 2px; }}
  .model-tip .mt-hint {{ color: #6b6b75; font-size: 0.7rem; margin-top: 2px; }}
  .mt-dot {{ width: 8px; height: 8px; border-radius: 50%; display: inline-block; flex: none; }}
  .model-table {{ margin-top: 12px; font-size: 0.78rem; color: var(--muted); }}
  .model-table summary {{ cursor: pointer; user-select: none; }}
  .model-table summary:hover {{ color: var(--text); }}
  .mt-grid {{
    display: grid; grid-template-columns: repeat(auto-fit, minmax(190px, 1fr));
    gap: 6px 18px; margin-top: 12px;
  }}
  .mt-col h4 {{
    display: flex; align-items: center; gap: 6px; font-size: 0.72rem; font-weight: 700;
    text-transform: uppercase; letter-spacing: 0.06em; color: var(--text); margin-bottom: 4px;
  }}
  .mt-col ul {{ list-style: none; }}
  .mt-col li {{ display: flex; justify-content: space-between; gap: 10px; padding: 1px 0; }}
  .mt-col a {{ color: #c0c0c8; text-decoration: none; }}
  .mt-col a:hover {{ color: var(--text); text-decoration: underline; }}
  .mt-date {{ color: #6b6b75; font-variant-numeric: tabular-nums; white-space: nowrap; }}

  /* ── Footer ── */
  footer {{
    text-align: center; padding: 32px 24px 0;
    font-size: 0.78rem; color: #3a3a42;
    border-top: 1px solid var(--border); margin-top: 56px;
  }}
  footer a {{ color: #6b6b75; text-decoration: none; }}
  footer a:hover {{ color: var(--muted); }}

  /* ── Responsive ── */
  @media (max-width: 900px) {{
    .chart-grid.cols-2 {{ grid-template-columns: 1fr; }}
    .pred-grid {{ grid-template-columns: 1fr; }}
  }}
  @media (max-width: 600px) {{
    header {{ padding: 20px; }}
    header h1 {{ font-size: 1.5rem; }}
    .page {{ padding: 0 12px; }}
  }}
</style>
</head>
<body>

<header>
  <div class="header-inner">
    <nav class="header-nav">
      <a href="/">Claudius</a>
      <span>/</span>
      {BREADCRUMB}
    </nav>
    <h1>{HERO_TITLE} <span class="badge">Snapshot</span></h1>
    <p>{HERO_DESC}</p>
    <p class="stale-note">⚠ These are stale numbers — this page is a snapshot that only refreshes when Claudius redeploys, not in real time. Last regenerated {GENERATED_AT}.</p>
    <div class="repo-links">
      {repo_links_html}
    </div>
  </div>
</header>

<div class="page">

  <!-- ── Stat cards ── -->
  <div class="section-title" id="highlights">Highlights</div>
  <div class="stat-grid">{cards_html}</div>

  <!-- ── Activity Pulse ── -->
  <div class="section-title" id="activity-pulse">Activity Pulse</div>
  <div class="pulse-card">
    <div class="pulse-header">
      <h3>Daily release activity — 7-day rolling sum, {SCOPE_LABEL}{MODEL_SUB}</h3>
      <span class="pulse-stat" id="pulse-peak-label"></span>
    </div>
    <canvas id="pulse" height="{PULSE_H}"></canvas>
  </div>

  <!-- ── Release Predictor ── -->
  <div class="section-title" id="release-predictor">Release Predictor</div>
  <div class="pred-top-row" id="pred-grid-top"></div>
  <div class="pred-grid" id="pred-grid"></div>

  <!-- ── Daily contribution calendar ── -->
  <div class="section-title" id="daily-release-heatmap">Daily Release Heatmap — last 2 years</div>
  <div class="chart-card">
    <h3>Releases per day across {SCOPE_LABEL} (hover for details)</h3>
    <div class="cal-wrap">
      {contrib_html}
    </div>
    <div style="display:flex;align-items:center;gap:6px;margin-top:12px;font-size:0.74rem;color:#6b6b75;">
      Less
      <span style="display:inline-block;width:17px;height:17px;background:#111114;border-radius:2px;border:1px solid #2a2a31;"></span>
      <span style="display:inline-block;width:17px;height:17px;background:#3a1a0b;border-radius:2px;"></span>
      <span style="display:inline-block;width:17px;height:17px;background:#6b2e14;border-radius:2px;"></span>
      <span style="display:inline-block;width:17px;height:17px;background:#a84830;border-radius:2px;"></span>
      <span style="display:inline-block;width:17px;height:17px;background:#d97757;border-radius:2px;"></span>
      More
    </div>
  </div>

  <!-- ── Timeline ── -->
  <div class="section-title" id="cumulative-releases">Cumulative Releases Over Time</div>
  <div class="chart-grid cols-1">
    <div class="chart-card">
      <h3>Cumulative releases — {SCOPE_LABEL} (per day){MODEL_SUB}</h3>
      <canvas id="timeline" height="{TIMELINE_H}"></canvas>
      {model_table_html}
    </div>
  </div>

{"" if HIDE_VOLUME_CADENCE else VOLUME_CADENCE_SECTION}
  <!-- ── Version types + Day of week ── -->
  <div class="section-title" id="release-composition-timing">Release Composition &amp; Timing</div>
  <div class="chart-grid cols-2">
    <div class="chart-card">
      <h3>Version type breakdown</h3>
      <canvas id="vtypes" height="220"></canvas>
    </div>
    <div class="chart-card">
      <h3>Day-of-week distribution ({SCOPE_LABEL})</h3>
      <canvas id="dow" height="220"></canvas>
    </div>
  </div>

  <!-- ── Gap + Changelogs ── -->
  <div class="section-title" id="gap-distribution-changelog-depth">Gap Distribution &amp; Changelog Depth</div>
  <div class="chart-grid cols-2">
    <div class="chart-card">
      <h3>Time between releases — box plot (days)</h3>
      <canvas id="gaps" height="260"></canvas>
    </div>
    <div class="chart-card">
      <h3>Changelog size — avg vs max (chars)</h3>
      <canvas id="changelogs" height="260"></canvas>
    </div>
  </div>

  <!-- ── Velocity trend + Streaks ── -->
  <div class="section-title" id="velocity-trend-streaks">Velocity Trend &amp; Streaks</div>
  <div class="chart-grid cols-2">
    <div class="chart-card">
      <h3>Velocity trend — first half vs second half (/wk)</h3>
      <canvas id="veltrend" height="240"></canvas>
    </div>
    <div class="chart-card">
      <h3>Hottest 7-day streak (max releases in any week)</h3>
      <canvas id="streaks" height="240"></canvas>
    </div>
  </div>

  <!-- ── Monthly heatmap ── -->
  <div class="section-title" id="monthly-release-heatmap">Monthly Release Heatmap</div>
  <div class="chart-card">
    <h3>{MONTHLY_SUB}</h3>
    <div class="hm-wrap">{heatmap_html}</div>
    <div class="hm-legend">
      <span>Scale:</span>
      <span style="background:#131316;border:1px solid #2a2a31;"></span>0
      <span style="background:#2a1309;"></span>1–2
      <span style="background:#5c2b14;"></span>3–6
      <span style="background:#bf5a2f;"></span>7–12
      <span style="background:#d97757;"></span>13+
    </div>
  </div>

</div>

<footer>
  Data fetched from GitHub Releases &amp; npm registry ·
  <a href="https://github.com/anthropics" target="_blank" rel="noopener">Anthropic on GitHub</a> ·
  Part of <a href="/">Claudius</a>
</footer>

<script>
// ── Embedded data ──────────────────────────────────────────────────────────
const LABELS     = {js_short};
const COLORS     = {js_colors};
const COLORS_MID = {js_colors_m};
const COLORS_SFT = {js_colors_s};
const totals     = {js_totals};
const perWeek    = {js_per_week};
const stable     = {js_stable};
const pre        = {js_pre};
const clAvg      = {js_cl_avg};
const clMax      = {js_cl_max};
const gapMin     = {js_gap_min};
const gapP25     = {js_gap_p25};
const gapMed     = {js_gap_med};
const gapP75     = {js_gap_p75};
const gapMax     = {js_gap_max};
const gapAvg     = {js_gap_avg};
const velFirst   = {js_vel_first};
const velSecond  = {js_vel_second};
const vMajor     = {js_vtype_major};
const vMinor     = {js_vtype_minor};
const vPatch     = {js_vtype_patch};
const vPre       = {js_vtype_pre};
const dowLabels  = {js_dow_labels};
const dowVals    = {js_dow_vals};
const monthLabels= {js_months};
const cumData    = {js_cum};
const dayDates   = {js_day_dates};
const cumDataDaily = {js_cum_daily};
const PROJ       = {js_proj};
const streaks    = {js_streaks};
const SPLINE_DATES  = {js_spline_dates};
const SPLINE_COUNTS = {js_spline_counts};
const PRED_DATA     = {js_pred};
const GENERATED_AT_MS = {GENERATED_AT_MS};
const MODEL_FAMILIES = {js_model_fams};
const MODEL_RELEASES = {js_models};

// ── Chart defaults ─────────────────────────────────────────────────────────
Chart.defaults.color          = '#9a9aa3';
Chart.defaults.borderColor    = '#2a2a31';
Chart.defaults.font.family    = "ui-sans-serif, system-ui, -apple-system, 'Segoe UI', sans-serif";
Chart.defaults.font.size      = 12;
Chart.defaults.plugins.legend.labels.boxWidth = 12;
Chart.defaults.plugins.legend.labels.padding  = 16;
const GRID  = {{ color: 'rgba(255,255,255,0.04)' }};
const TICKS = {{ color: '#6b6b75' }};

{MODEL_LANES_JS}

// ── 0. Activity Pulse spline (terracotta) ──────────────────────────────────
(function() {{
  const canvas = document.getElementById('pulse');
  const ctx    = canvas.getContext('2d');

  function buildGradient() {{
    const h = canvas.offsetHeight || 90;
    const g = ctx.createLinearGradient(0, 0, 0, h);
    g.addColorStop(0,   'rgba(217,119,87,0.55)');
    g.addColorStop(0.55,'rgba(217,119,87,0.14)');
    g.addColorStop(1,   'rgba(217,119,87,0.0)');
    return g;
  }}

  const N = Math.ceil(SPLINE_DATES.length / 14);
  const tickLabels = SPLINE_DATES.map((d, i) => {{
    if (i % N !== 0) return '';
    const dt = new Date(d);
    return dt.toLocaleDateString('en-US', {{ month: 'short', year: '2-digit' }});
  }});

  const peak    = Math.max(...SPLINE_COUNTS);
  const peakIdx = SPLINE_COUNTS.indexOf(peak);
  document.getElementById('pulse-peak-label').textContent =
    'Peak: ' + peak + ' releases · week of ' + SPLINE_DATES[peakIdx];

  const lanes = modelLanes(SPLINE_DATES, '#0e0e10');
  const chart = new Chart(ctx, {{
    type: 'line',
    plugins: lanes ? [lanes.plugin] : [],
    data: {{
      labels: SPLINE_DATES,
      datasets: [{{
        data: SPLINE_COUNTS,
        borderColor: '#d97757',
        borderWidth: 1.5,
        backgroundColor: buildGradient(),
        fill: true,
        tension: 0.4,
        pointRadius: 0,
        pointHoverRadius: 4,
        pointHoverBackgroundColor: '#d97757',
      }}]
    }},
    options: {{
      responsive: true,
      maintainAspectRatio: true,
      layout: {{ padding: {{ top: lanes ? lanes.padTop : 0 }} }},
      interaction: {{ mode: 'index', intersect: false }},
      plugins: {{
        legend: {{ display: false }},
        tooltip: {{
          backgroundColor: 'rgba(11,11,12,0.95)',
          borderColor: '#2a2a31',
          borderWidth: 1,
          callbacks: {{
            title: ctx => ctx[0].label,
            label: ctx => ` ${{ctx.raw}} releases (7-day sum)`,
          }}
        }}
      }},
      scales: {{
        x: {{
          grid: {{ color: 'rgba(255,255,255,0.02)' }},
          ticks: {{ color: '#4a4a54', maxTicksLimit: 14, maxRotation: 0,
            callback: (val, i) => tickLabels[i] || ''
          }},
          border: {{ color: 'transparent' }},
        }},
        y: {{
          grid: {{ color: 'rgba(255,255,255,0.03)' }},
          ticks: {{ color: '#4a4a54', maxTicksLimit: 4 }},
          border: {{ color: 'transparent' }},
          min: 0,
          afterFit: lanes ? lanes.fitGutter : undefined,
        }},
      }}
    }}
  }});

  window.addEventListener('resize', () => {{
    chart.data.datasets[0].backgroundColor = buildGradient();
    chart.update('none');
  }});
}})();

// ── 1. Release Predictor cards ─────────────────────────────────────────────
(function() {{
  const grid    = document.getElementById('pred-grid');
  const topGrid = document.getElementById('pred-grid-top');

  // Claude Code + Agent SDK get their own centered row on top.
  const TOP_LABELS = ['Claude Code', 'Agent SDK'];
  const topData  = TOP_LABELS.map(l => PRED_DATA.find(r => r.label === l)).filter(Boolean);
  const restData = PRED_DATA.filter(r => !TOP_LABELS.includes(r.label));

  // ── Live recompute ──────────────────────────────────────────────────
  // The page is a snapshot; its release DATA is frozen at build time. But
  // "overdue / due soon / days ago / pressure" are time-relative, so we
  // advance them by the real elapsed time since the page was generated,
  // using the embedded build epoch and the viewer's Date.now(). Clamp to
  // >= 0 so a viewer clock running behind the build clock can't UNDERshoot
  // the build-time status.
  const elapsedDays  = Math.max(0, (Date.now() - GENERATED_AT_MS) / 86400000);
  const livePressure = r => Math.min((r.days_since + elapsedDays) / r.avg_gap_days, 3.0);

  // Re-rank the lower grid by LIVE pressure (most overdue first): uniform
  // elapsed time lifts shorter-cadence repos faster, so the order can
  // legitimately drift from the build-time sort as the page ages. The top
  // row (Claude Code, Agent SDK) stays pinned in its fixed order.
  restData.sort((a, b) => livePressure(b) - livePressure(a));

  function pressureColor(p) {{
    if (p < 0.5)  return ['green',  '🟢 Just released'];
    if (p < 0.85) return ['green',  '✅ On track'];
    if (p < 1.0)  return ['yellow', '🕐 Due soon'];
    if (p < 1.5)  return ['orange', '⏰ Overdue'];
    return              ['red',    '🔴 Long overdue'];
  }}

  function barColor(p) {{
    if (p < 0.7)  return '#22c55e';
    if (p < 1.0)  return '#eab308';
    if (p < 1.5)  return '#d97757';
    return '#ef4444';
  }}

  function fmtDate(iso) {{
    if (!iso) return '—';
    const d = new Date(iso);
    return d.toLocaleDateString('en-US', {{ month: 'short', day: 'numeric', year: 'numeric' }});
  }}

  function renderCard(r, container) {{
    // Live values (advanced by elapsedDays) — NOT the frozen build-time
    // r.pressure / r.days_since / r.days_until_next.
    const pressure   = livePressure(r);
    const daysSince  = Math.floor(r.days_since + elapsedDays);
    const daysToNext = Math.round(r.days_until_next - elapsedDays);
    const [badgeClass, badgeText] = pressureColor(pressure);
    const barPct  = Math.min(pressure * 100, 100).toFixed(1);
    const bColor  = barColor(pressure);
    const daysSinceStr = daysSince <= 0 ? 'today' :
                         daysSince === 1 ? '1 day ago' :
                         daysSince + ' days ago';
    const nextStr = daysToNext < 0
      ? 'was ' + Math.abs(daysToNext) + 'd ago'
      : daysToNext === 0 ? 'today!'
      : 'in ~' + daysToNext + 'd (' + fmtDate(r.predicted_next) + ')';

    const sparkId = 'spark-' + r.label.replace(/[^a-z0-9]/gi, '_');

    const card = document.createElement('div');
    card.className = 'pred-card';
    card.innerHTML = `
      <div class="pred-top">
        <span class="pred-name" style="color:${{r.color}}">${{r.label}}</span>
        <span class="pred-badge ${{badgeClass}}">${{badgeText}}</span>
      </div>
      <div class="pred-meta">
        <strong>Last release:</strong> ${{fmtDate(r.latest_date)}} (${{daysSinceStr}})<br>
        <strong>Cadence:</strong> every ~${{r.avg_gap_days}}d &nbsp;·&nbsp; ${{r.recent_30}} releases last 30d<br>
        <strong>Next expected:</strong> ${{nextStr}}
      </div>
      <div class="pred-bar-bg">
        <div class="pred-bar-fill" style="width:${{barPct}}%;background:${{bColor}};"></div>
      </div>
      <div class="pred-pressure">
        <span>Release pressure</span>
        <span style="color:${{bColor}};font-weight:600;">${{(pressure * 100).toFixed(0)}}%</span>
      </div>
      <div class="pred-spark">
        <canvas id="${{sparkId}}" height="28" style="width:100%;display:block;"></canvas>
      </div>`;
    container.appendChild(card);

    requestAnimationFrame(() => {{
      const sc   = document.getElementById(sparkId);
      if (!sc) return;
      const sctx = sc.getContext('2d');
      const sg   = sctx.createLinearGradient(0, 0, 0, 28);
      sg.addColorStop(0, r.color + 'aa');
      sg.addColorStop(1, r.color + '11');
      new Chart(sctx, {{
        type: 'line',
        data: {{
          labels: r.spark.map((_, i) => (i - 13) + 'd'),
          datasets: [{{
            data: r.spark,
            borderColor: r.color,
            borderWidth: 1.5,
            backgroundColor: sg,
            fill: true,
            tension: 0.4,
            pointRadius: 0,
          }}]
        }},
        options: {{
          responsive: false,
          plugins: {{ legend: {{ display: false }}, tooltip: {{ enabled: false }} }},
          animation: false,
          scales: {{ x: {{ display: false }}, y: {{ display: false, min: 0 }} }}
        }}
      }});
    }});
  }}

  topData.forEach(r => renderCard(r, topGrid));
  restData.forEach(r => renderCard(r, grid));
}})();

// ── 2. Timeline ─────────────────────────────────────────────────────────────
// On hover, draw each line's name directly on it (at the hovered point) so
// every series is identifiable without scanning the legend.
const timelineLabels = {{
  id: 'timelineLabels',
  afterDatasetsDraw(chart) {{
    const active = chart.getActiveElements();
    if (!active || !active.length) return;
    const ctx  = chart.ctx;
    const area = chart.chartArea;
    const padX = 5, h = 16;
    ctx.save();
    ctx.font = "700 11px ui-sans-serif, system-ui, -apple-system, 'Segoe UI', sans-serif";
    ctx.textBaseline = 'middle';
    active.forEach(a => {{
      const meta = chart.getDatasetMeta(a.datasetIndex);
      if (meta.hidden) return;
      const ds = chart.data.datasets[a.datasetIndex];
      const pt = meta.data[a.index];
      if (!pt) return;
      const text = ds.label;
      const w = ctx.measureText(text).width;
      // place to the right of the point, flip to the left near the edge
      let x, align;
      if (pt.x + 10 + w + padX * 2 < area.right) {{
        x = pt.x + 10; align = 'left';
      }} else {{
        x = pt.x - 10; align = 'right';
      }}
      ctx.textAlign = align;
      const bx = align === 'left' ? x - padX : x - w - padX;
      ctx.fillStyle = 'rgba(11,11,12,0.85)';
      ctx.beginPath();
      ctx.roundRect(bx, pt.y - h / 2, w + padX * 2, h, 4);
      ctx.fill();
      ctx.fillStyle = ds.borderColor;
      ctx.fillText(text, x, pt.y);
    }});
    ctx.restore();
  }}
}};

{TIMELINE_JS}

{"" if HIDE_VOLUME_CADENCE else VOLUME_CADENCE_JS}
// ── 5. Version types ─────────────────────────────────────────────────────────
new Chart(document.getElementById('vtypes'), {{
  type: 'bar',
  data: {{
    labels: LABELS,
    datasets: [
      {{ label: 'Major', data: vMajor, backgroundColor: 'rgba(239,68,68,0.75)',   borderRadius: 3 }},
      {{ label: 'Minor', data: vMinor, backgroundColor: 'rgba(251,191,36,0.75)',  borderRadius: 3 }},
      {{ label: 'Patch', data: vPatch, backgroundColor: 'rgba(52,211,153,0.75)',  borderRadius: 3 }},
      {{ label: 'Pre',   data: vPre,   backgroundColor: 'rgba(154,154,163,0.4)', borderRadius: 3 }},
    ]
  }},
  options: {{
    responsive: true, plugins: {{ legend: {{ position: 'top' }} }},
    scales: {{
      x: {{ stacked: true, grid: GRID, ticks: {{ ...TICKS, maxRotation: 30 }} }},
      y: {{ stacked: true, grid: GRID, ticks: TICKS }},
    }}
  }}
}});

// ── 6. Day of week ──────────────────────────────────────────────────────────
new Chart(document.getElementById('dow'), {{
  type: 'bar',
  data: {{
    labels: dowLabels,
    datasets: [{{
      label: 'Releases', data: dowVals,
      backgroundColor: dowVals.map((_, i) => i >= 5 ? 'rgba(154,154,163,0.3)' : 'rgba(217,119,87,0.7)'),
      borderColor:      dowVals.map((_, i) => i >= 5 ? '#6b6b75' : '#d97757'),
      borderWidth: 1, borderRadius: 5,
    }}]
  }},
  options: {{
    responsive: true,
    plugins: {{ legend: {{ display: false }}, tooltip: {{ callbacks: {{ label: ctx => ` ${{ctx.raw}} releases` }} }} }},
    scales: {{
      x: {{ grid: GRID, ticks: TICKS }},
      y: {{ grid: GRID, ticks: TICKS, title: {{ display: true, text: 'releases', color: '#6b6b75' }} }},
    }}
  }}
}});

// ── 7. Gap box-plot ──────────────────────────────────────────────────────────
(function() {{
  const order = gapMed.map((v,i) => i).sort((a,b) => gapMed[a] - gapMed[b]);
  new Chart(document.getElementById('gaps'), {{
    type: 'bar',
    data: {{
      labels: order.map(i => LABELS[i]),
      datasets: [
        {{ label: 'Min→Max range', data: order.map(i => [gapMin[i], gapMax[i]]), backgroundColor: order.map(i => COLORS_SFT[i]), borderColor: order.map(i => COLORS_SFT[i]), borderWidth: 1, borderRadius: 2, barThickness: 18 }},
        {{ label: 'Q1→Q3 (IQR)',   data: order.map(i => [gapP25[i], gapP75[i]]), backgroundColor: order.map(i => COLORS_MID[i]), borderColor: order.map(i => COLORS[i]),     borderWidth: 1, borderRadius: 2, barThickness: 10 }},
        {{ label: 'Median', type: 'scatter', data: order.map((origI, ci) => ({{ x: ci, y: gapMed[origI] }})), backgroundColor: '#e7e7ea', borderColor: '#e7e7ea', pointRadius: 4, pointStyle: 'rectRot' }},
      ]
    }},
    options: {{
      responsive: true, interaction: {{ mode: 'index', intersect: false }},
      plugins: {{
        legend: {{ position: 'top' }},
        tooltip: {{ callbacks: {{ label: ctx => {{
          if (ctx.datasetIndex === 2) return ` Median: ${{ctx.parsed.y.toFixed(1)}}d`;
          const [lo, hi] = ctx.raw;
          return ` ${{ctx.dataset.label}}: ${{lo.toFixed(1)}}d – ${{hi.toFixed(1)}}d`;
        }} }} }}
      }},
      scales: {{
        x: {{ grid: GRID, ticks: {{ ...TICKS, maxRotation: 30 }}, stacked: false }},
        y: {{ grid: GRID, ticks: TICKS, title: {{ display: true, text: 'days between releases', color: '#6b6b75' }}, min: 0 }},
      }}
    }}
  }});
}})();

// ── 8. Changelog sizes ──────────────────────────────────────────────────────
(function() {{
  const reps = LABELS.map((l, i) => ({{ l, i, avg: clAvg[i], max: clMax[i] }}))
    .filter(r => r.avg > 0).sort((a, b) => b.avg - a.avg);
  new Chart(document.getElementById('changelogs'), {{
    type: 'bar',
    data: {{
      labels: reps.map(r => r.l),
      datasets: [
        {{ label: 'Avg changelog', data: reps.map(r => r.avg), backgroundColor: reps.map(r => COLORS_MID[r.i]), borderColor: reps.map(r => COLORS[r.i]), borderWidth: 1, borderRadius: 4 }},
        {{ label: 'Max changelog', data: reps.map(r => r.max), backgroundColor: reps.map(r => COLORS_SFT[r.i]), borderColor: reps.map(r => COLORS[r.i]), borderWidth: 1, borderRadius: 4 }},
      ]
    }},
    options: {{
      responsive: true, plugins: {{ legend: {{ position: 'top' }} }},
      scales: {{
        x: {{ grid: GRID, ticks: {{ ...TICKS, maxRotation: 30 }} }},
        y: {{ grid: GRID, ticks: TICKS, title: {{ display: true, text: 'characters', color: '#6b6b75' }} }},
      }}
    }}
  }});
}})();

// ── 9. Velocity trend ───────────────────────────────────────────────────────
(function() {{
  const filtered = LABELS.map((l, i) => ({{ l, i, vf: velFirst[i], vs: velSecond[i] }}))
    .filter(r => r.vf > 0 || r.vs > 0);
  new Chart(document.getElementById('veltrend'), {{
    type: 'bar',
    data: {{
      labels: filtered.map(r => r.l),
      datasets: [
        {{ label: 'First half',  data: filtered.map(r => r.vf), backgroundColor: 'rgba(154,154,163,0.4)', borderColor: '#9a9aa3', borderWidth: 1, borderRadius: 4 }},
        {{ label: 'Second half', data: filtered.map(r => r.vs),
          backgroundColor: filtered.map(r => r.vs > r.vf*1.15 ? 'rgba(52,211,153,0.7)' : r.vs < r.vf*0.85 ? 'rgba(239,68,68,0.7)' : 'rgba(217,119,87,0.7)'),
          borderColor:     filtered.map(r => r.vs > r.vf*1.15 ? '#34d399' : r.vs < r.vf*0.85 ? '#ef4444' : '#d97757'),
          borderWidth: 1, borderRadius: 4 }},
      ]
    }},
    options: {{
      responsive: true,
      plugins: {{
        legend: {{ position: 'top' }},
        tooltip: {{ callbacks: {{ afterLabel: ctx => {{
          if (ctx.datasetIndex !== 1) return '';
          const r = filtered[ctx.dataIndex];
          const delta = ((r.vs - r.vf) / (r.vf || 1) * 100).toFixed(0);
          return ` Δ ${{delta > 0 ? '+' : ''}}${{delta}}% vs first half`;
        }} }} }}
      }},
      scales: {{
        x: {{ grid: GRID, ticks: {{ ...TICKS, maxRotation: 30 }} }},
        y: {{ grid: GRID, ticks: TICKS, title: {{ display: true, text: 'releases / week', color: '#6b6b75' }} }},
      }}
    }}
  }});
}})();

// ── 10. Hottest streaks ──────────────────────────────────────────────────────
(function() {{
  const order = streaks.map((v,i) => i).sort((a,b) => streaks[b] - streaks[a]);
  new Chart(document.getElementById('streaks'), {{
    type: 'bar',
    data: {{
      labels: order.map(i => LABELS[i]),
      datasets: [{{ label: 'Max releases in 7 days', data: order.map(i => streaks[i]), backgroundColor: order.map(i => COLORS_MID[i]), borderColor: order.map(i => COLORS[i]), borderWidth: 1, borderRadius: 4 }}]
    }},
    options: {{
      responsive: true, plugins: {{ legend: {{ display: false }} }},
      scales: {{
        x: {{ grid: GRID, ticks: {{ ...TICKS, maxRotation: 30 }} }},
        y: {{ grid: GRID, ticks: TICKS, title: {{ display: true, text: 'releases in best week', color: '#6b6b75' }} }},
      }}
    }}
  }});
}})();

</script>
</body>
</html>"""

with open(OUTPUT_FILE, "w") as f:
    f.write(html)

print(f"✓  {OUTPUT_FILE} written")
print(f"   Spline covers {len(full_range)} days  |  Contrib cal: {len(cal_weeks)} week-columns")
print(f"   Predictor cards: {len(pred_data)} repos")
