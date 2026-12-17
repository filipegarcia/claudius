#!/usr/bin/env python3
"""Render rust/TODO.md as a status board (one static HTML file, no dependencies).

Status comes from the checkbox markers the port loop already maintains:

  [ ] todo            [~] implementation     [x] finished
  [!] blocked         [?] needs a decision   [-] won't do

Usage:
  python3 rust/scripts/todo-board.py                 # writes rust/TODO-BOARD.html
  python3 rust/scripts/todo-board.py --watch         # rebuild whenever TODO.md changes
  python3 rust/scripts/todo-board.py --input X --output Y
"""

import argparse
import html
import re
import subprocess
import time
from datetime import date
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
        text = clean(" ".join([head] + parts[1:]))
        date = DONE_RE.search(full)

        current["items"].append(
            {
                "id": item_id,
                "title": short_title(clean(head)) or item_id,
                "text": text,
                "status": STATUS_BY_MARK[mark],
                "done": date.group(1) if date else "",
            }
        )
        i = j
    return sections


def git_history(src):
    """Per item id: the date it first went into progress and the date it last became finished.

    Reads every commit of the TODO file, oldest first, and uses the commit date. Items that
    only exist in uncommitted edits have no entry. Returns {} outside a git checkout.
    """
    cwd = str(src.parent)
    try:
        log = subprocess.run(
            ["git", "-C", cwd, "log", "--reverse", "--format=%H %cs", "--", src.name],
            capture_output=True, text=True, check=True,
        ).stdout
    except (OSError, subprocess.CalledProcessError):
        return {}

    info = {}
    for idx, line in enumerate(log.splitlines()):
        if not line.strip():
            continue
        sha, day = line.split()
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
        for sec in parse(text):
            for it in sec["items"]:
                if it["id"]:
                    seen.setdefault(it["id"], it["status"])
        for iid, status in seen.items():
            rec = info.setdefault(iid, {"started": "", "finished": "", "_status": "", "_pre": False})
            if baseline:
                # Progress that began before git tracked the file has no start date.
                rec["_status"] = status
                rec["_pre"] = status in ("implementation", "finished")
                continue
            if status in ("implementation", "finished") and not rec["started"] and not rec["_pre"]:
                rec["started"] = day
            if status == "finished" and rec["_status"] != "finished":
                rec["finished"] = day
            if status != "finished":
                rec["finished"] = ""
            rec["_status"] = status
    return info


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
  --muted:#6b7385; --todo:#6b7385; --impl:#2f6fed; --fin:#1f9d55; --park:#b7791f; }
@media (prefers-color-scheme: dark) { :root { --bg:#12151c; --panel:#1a1f29; --line:#2b3240;
  --ink:#e6e9f0; --muted:#9aa3b5; --todo:#9aa3b5; --impl:#6ea2ff; --fin:#4cc37f; --park:#e0a64a; } }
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
main.single .cols { grid-template-columns: 1fr; }
main.single .col { display: grid; gap: 8px; grid-template-columns: repeat(auto-fit, minmax(min(100%, 290px), 1fr)); }
main.single .col h3 { grid-column: 1 / -1; }
main.single .col[hidden] { display: none; }
@media (max-width: 900px) { .cols { grid-template-columns: 1fr 1fr; } }
@media (max-width: 560px) { main { padding: 10px; } .cols { grid-template-columns: 1fr; } }
"""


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
</script>"""


def render(sections, source_name, watch):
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
<p class="sub">Generated from {esc(source_name)} · {len(all_items)} todos in {len(sections)} sections · "finished %" excludes won't-do</p>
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
</body></html>
"""


def build(src, out, watch):
    sections = parse(src.read_text(encoding="utf-8"))
    attach_dates(sections, git_history(src))
    out.write_text(render(sections, src.name, watch), encoding="utf-8")
    total = sum(len(s["items"]) for s in sections)
    print(f"wrote {out} ({total} todos, {len(sections)} sections)")


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--input", type=Path, default=RUST_DIR / "TODO.md")
    ap.add_argument("--output", type=Path, default=RUST_DIR / "TODO-BOARD.html")
    ap.add_argument("--watch", action="store_true", help="rebuild on every change to the input file")
    args = ap.parse_args()

    build(args.input, args.output, args.watch)
    if not args.watch:
        return
    last = args.input.stat().st_mtime_ns
    try:
        while True:
            time.sleep(1)
            now = args.input.stat().st_mtime_ns
            if now != last:
                last = now
                build(args.input, args.output, True)
    except KeyboardInterrupt:
        pass


if __name__ == "__main__":
    main()
