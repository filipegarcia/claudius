//! SpendOverview's rules (components/cost/SpendOverview.tsx), without GPUI:
//! the groups the chart stacks (`buildGroups`), the daily series and the
//! range totals (`Overview`'s memo, `rangeTotalsFor`), the breakdown tables'
//! order, the stacked segments' geometry (`segmentShape`), the tooltip's
//! rows (`ChartTooltip`) and the axes (recharts' ticks and interval).

use chrono::TimeZone;

use crate::format::{nice_ticks, trailing_days};
use crate::types::{CostOverview, OverviewDay, UNPINNED_ACCOUNT_KEY};

/// `Mode`: what the chart stacks by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Project,
    Account,
}

impl Mode {
    /// `mode` as the heading writes it.
    pub fn name(self) -> &'static str {
        match self {
            Mode::Project => "project",
            Mode::Account => "account",
        }
    }
}

/// `RANGES`.
pub const RANGES: [u32; 3] = [30, 60, 90];

/// `MAX_NAMED`.
pub const MAX_NAMED: usize = 6;

/// The breakdown tables' rows before "Show all".
pub const TABLE_ROWS: usize = 8;

/// `ACCOUNT_USAGE_URL`.
pub const ACCOUNT_USAGE_URL: &str = "https://claude.ai/settings/usage";

/// The value axis' `tickCount` (recharts' YAxis default).
pub const TICK_COUNT: usize = 5;

/// `Entity`: a project or an account, as the chart and the tables read it.
#[derive(Clone, Debug, PartialEq)]
pub struct Entity {
    pub key: String,
    pub label: String,
    pub usd: f64,
    pub sessions: f64,
}

/// A group's color: `var(--series-N)` (0-based here) or `--series-other`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hue {
    Series(usize),
    Other,
}

/// `Group`: one stacked series.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    /// `g0`…`g5`, or `rest`.
    pub id: String,
    pub label: String,
    pub hue: Hue,
    pub members: Vec<String>,
}

/// `mode === "project" ? data.projects : data.accounts`.
pub fn entities(data: &CostOverview, mode: Mode) -> Vec<Entity> {
    match mode {
        Mode::Project => data
            .projects
            .iter()
            .map(|p| Entity {
                key: p.key.clone(),
                label: p.label.clone(),
                usd: p.usd,
                sessions: p.sessions,
            })
            .collect(),
        Mode::Account => data
            .accounts
            .iter()
            .map(|a| Entity {
                key: a.key.clone(),
                label: a.label.clone(),
                usd: a.usd,
                sessions: a.sessions,
            })
            .collect(),
    }
}

/// `buildGroups`: the top six entities by all-time spend get series slots
/// 1–6 in order; the rest share one gray group. In account mode the
/// unpinned bucket is never a named series.
pub fn build_groups(entities: &[Entity], mode: Mode) -> Vec<Group> {
    let named: Vec<&Entity> = entities
        .iter()
        .filter(|e| mode != Mode::Account || e.key != UNPINNED_ACCOUNT_KEY)
        .collect();
    let top: Vec<&Entity> = named.into_iter().take(MAX_NAMED).collect();
    let mut groups: Vec<Group> = top
        .iter()
        .enumerate()
        .map(|(i, e)| Group {
            id: format!("g{i}"),
            label: e.label.clone(),
            hue: Hue::Series(i),
            members: vec![e.key.clone()],
        })
        .collect();
    let rest: Vec<&Entity> = entities
        .iter()
        .filter(|e| !top.iter().any(|t| t.key == e.key))
        .collect();
    if !rest.is_empty() {
        let only_unpinned = rest.len() == 1 && rest[0].key == UNPINNED_ACCOUNT_KEY;
        let label = if only_unpinned {
            rest[0].label.clone()
        } else {
            format!(
                "Other ({} {}{})",
                rest.len(),
                if mode == Mode::Project {
                    "project"
                } else {
                    "account"
                },
                if rest.len() == 1 { "" } else { "s" }
            )
        };
        groups.push(Group {
            id: "rest".into(),
            label,
            hue: Hue::Other,
            members: rest.iter().map(|e| e.key.clone()).collect(),
        });
    }
    groups
}

/// The group a key stacks into (`groupOf`; the last group naming it wins,
/// as the `Map` is filled in order).
pub fn group_of(groups: &[Group], key: &str) -> Option<usize> {
    groups
        .iter()
        .rposition(|g| g.members.iter().any(|m| m == key))
}

/// A `Map<string, number>` in insertion order.
pub type Totals = Vec<(String, f64)>;

/// `totals.get(key) ?? 0`.
pub fn total_of(totals: &Totals, key: &str) -> f64 {
    totals
        .iter()
        .find(|(k, _)| k == key)
        .map_or(0.0, |(_, v)| *v)
}

fn add_to(totals: &mut Totals, key: &str, usd: f64) {
    match totals.iter_mut().find(|(k, _)| k == key) {
        Some((_, v)) => *v += usd,
        None => totals.push((key.to_owned(), usd)),
    }
}

fn split_of(day: &OverviewDay, mode: Mode) -> &[(String, f64)] {
    match mode {
        Mode::Project => &day.by_project,
        Mode::Account => &day.by_account,
    }
}

/// One bar of the chart: the day, its total and each group's spend.
#[derive(Clone, Debug, PartialEq)]
pub struct SeriesRow {
    pub date: String,
    pub total: f64,
    /// Per group, in the groups' order.
    pub values: Vec<f64>,
}

/// `Overview`'s memo: the bars of the range, the range's totals per key and
/// their sum.
#[derive(Clone, Debug, PartialEq)]
pub struct Series {
    pub rows: Vec<SeriesRow>,
    pub range_totals: Totals,
    pub range_usd: f64,
}

/// The day `date` in `days` (`new Map(days.map(...))`: the last wins).
fn day_of<'a>(days: &'a [OverviewDay], date: &str) -> Option<&'a OverviewDay> {
    days.iter().rev().find(|d| d.date == date)
}

/// `Overview`'s `series`, `rangeTotals` and `rangeUsd`.
pub fn series<Tz: TimeZone>(
    data: &CostOverview,
    today_ms: f64,
    range: u32,
    mode: Mode,
    groups: &[Group],
    tz: &Tz,
) -> Series {
    let mut totals: Totals = Vec::new();
    let rows = trailing_days(tz, today_ms, range)
        .into_iter()
        .map(|date| {
            let mut row = SeriesRow {
                total: 0.0,
                values: vec![0.0; groups.len()],
                date,
            };
            if let Some(day) = day_of(&data.days, &row.date) {
                for (key, usd) in split_of(day, mode) {
                    if let Some(g) = group_of(groups, key) {
                        row.values[g] += usd;
                    }
                    row.total += usd;
                    add_to(&mut totals, key, *usd);
                }
            }
            row
        })
        .collect();
    let range_usd = totals.iter().fold(0.0, |a, (_, v)| a + v);
    Series {
        rows,
        range_totals: totals,
        range_usd,
    }
}

/// `rangeTotalsFor`: the other dimension's totals over the range.
pub fn range_totals_for<Tz: TimeZone>(
    data: &CostOverview,
    today_ms: f64,
    range: u32,
    mode: Mode,
    tz: &Tz,
) -> Totals {
    let in_range = trailing_days(tz, today_ms, range);
    let mut out: Totals = Vec::new();
    for d in &data.days {
        if !in_range.contains(&d.date) {
            continue;
        }
        for (k, v) in split_of(d, mode) {
            add_to(&mut out, k, *v);
        }
    }
    out
}

/// `(a, b) => (range(b) - range(a)) || b.usd - a.usd`, as a comparator.
fn by_range_then_usd(totals: &Totals) -> impl Fn(&Entity, &Entity) -> std::cmp::Ordering + '_ {
    move |a, b| {
        let d = total_of(totals, &b.key) - total_of(totals, &a.key);
        // `||`: a 0 (or NaN) difference falls through.
        let d = if d == 0.0 || d.is_nan() {
            b.usd - a.usd
        } else {
            d
        };
        d.partial_cmp(&0.0).unwrap_or(std::cmp::Ordering::Equal)
    }
}

/// BreakdownTable's `sorted` (stable, as `Array.prototype.sort`): the
/// indices of `rows` in the table's order.
pub fn breakdown_order(rows: &[Entity], totals: &Totals) -> Vec<usize> {
    let mut idx: Vec<usize> = (0..rows.len()).collect();
    let cmp = by_range_then_usd(totals);
    idx.sort_by(|&a, &b| cmp(&rows[a], &rows[b]));
    idx
}

/// BreakdownTable's `max`: the largest range total (0 for none).
pub fn breakdown_max(rows: &[Entity], totals: &Totals) -> f64 {
    rows.iter()
        .map(|r| total_of(totals, &r.key))
        .fold(0.0, |a: f64, v| if v > a { v } else { a })
}

/// A row's bar: `max > 0 ? (inRange / max) * 100 : 0`, as a fraction.
pub fn bar_fraction(in_range: f64, max: f64) -> f64 {
    if max > 0.0 { in_range / max } else { 0.0 }
}

/// The table's footer button: none for eight rows or fewer.
pub fn show_all_label(len: usize, show_all: bool) -> Option<String> {
    (len > TABLE_ROWS).then(|| {
        if show_all {
            "Show fewer".to_owned()
        } else {
            format!("Show all {len}")
        }
    })
}

// ---- the chart ----------------------------------------------------------------------

/// The value axis: recharts' ticks over `[0, the tallest stack]`.
pub fn value_ticks(rows: &[SeriesRow]) -> Vec<f64> {
    let max = rows
        .iter()
        .map(|r| stack_height(&r.values))
        .fold(0.0, |a: f64, v| if v > a { v } else { a });
    nice_ticks(max, TICK_COUNT)
}

/// A bar's stacked height: the positive values (recharts stacks a series'
/// value from the last one's top).
pub fn stack_height(values: &[f64]) -> f64 {
    values.iter().copied().filter(|v| *v > 0.0).sum()
}

/// The XAxis' `interval`: `Math.max(0, Math.ceil(len / 8) - 1)`.
pub fn x_interval(len: usize) -> usize {
    len.div_ceil(8).saturating_sub(1)
}

/// Whether recharts labels the `i`th band with `interval`.
pub fn x_labelled(i: usize, interval: usize) -> bool {
    i.is_multiple_of(interval + 1)
}

/// The tick's text: `v.slice(5)`, the `MM-DD`.
pub fn x_tick(date: &str) -> String {
    date.chars().skip(5).collect()
}

/// One painted segment of a bar, in px from the plot's bottom.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Segment {
    pub group: usize,
    pub bottom: f32,
    pub height: f32,
    /// The data-end's rounding (the topmost non-empty segment).
    pub radius: f32,
}

/// `segmentShape` over a bar `plot_height` px tall for `domain_max`: every
/// non-empty segment from the bottom; one with a non-empty segment below
/// gives up its bottom 2 px (the gap), the topmost gets the 4 px rounded
/// end. A segment left with no height draws nothing.
pub fn segments(values: &[f64], domain_max: f64, plot_height: f32) -> Vec<Segment> {
    if domain_max <= 0.0 {
        return Vec::new();
    }
    let px = |v: f64| (v / domain_max * f64::from(plot_height)) as f32;
    let mut out = Vec::new();
    let mut below = 0.0;
    for (i, &v) in values.iter().enumerate() {
        if v <= 0.0 {
            continue;
        }
        let bottom = px(below);
        let height = px(below + v) - bottom;
        below += v;
        if height <= 0.0 {
            continue;
        }
        let is_top = values[i + 1..].iter().all(|w| *w <= 0.0);
        let has_below = values[..i].iter().any(|w| *w > 0.0);
        let h = if has_below { height - 2.0 } else { height };
        if h <= 0.0 {
            continue;
        }
        out.push(Segment {
            group: i,
            bottom: if has_below { bottom + 2.0 } else { bottom },
            height: h,
            radius: if is_top { 4f32.min(h) } else { 0.0 },
        });
    }
    out
}

/// ChartTooltip's rows: the groups with spend that day, most first, and
/// their total.
pub fn tooltip_rows(row: &SeriesRow) -> (f64, Vec<(usize, f64)>) {
    let mut rows: Vec<(usize, f64)> = row
        .values
        .iter()
        .enumerate()
        .filter(|(_, v)| **v > 0.0)
        .map(|(i, v)| (i, *v))
        .collect();
    rows.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    let total = rows.iter().fold(0.0, |a, (_, v)| a + v);
    (total, rows)
}
