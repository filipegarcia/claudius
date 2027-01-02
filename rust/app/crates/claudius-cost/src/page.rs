//! [`CostPage`]: the Cost page's state and rules, without GPUI. It mirrors
//! `app/[workspaceId]/cost/page.tsx` and the hooks and components it
//! mounts, each method citing what it ports; the requests it wants go out
//! as [`Req`]s, and their answers come back through [`CostPage::reply`].
//!
//! What lives where, as React mounts it:
//! - the page: `useCost` (data, loading, error, the 30 s poll the view
//!   drives), the Spend / Limits and Workspace / Account toggles, the price
//!   status and the Refresh prices button;
//! - the spend body ([`SpendBody`], shown on Spend + Workspace): the
//!   chart's pinned "today", SessionCostTable's sort and page, and
//!   LoopsBreakdown's own fetch. Switching away unmounts it (its state goes;
//!   coming back fetches the loops again);
//! - the limits panel ([`LimitsPanel`], shown on Limits): `useLimits` and
//!   the four inputs. Switching away unmounts it too.

use claudius_core::caps;

use crate::data::Saved;
use crate::format::to_input_str;
use crate::types::{BySession, CostReport, LimitsInput, LimitsState, LoopRow, PricingStatus};

/// page.tsx's `view`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    Spend,
    Limits,
}

/// `ScopeToggle`'s value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Workspace,
    Account,
}

/// SessionCostTable's sortable columns (`COLUMNS`), in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortKey {
    LastSeenMs,
    FirstSeenMs,
    NumTurns,
    TotalUsd,
}

impl SortKey {
    /// `COLUMNS`: the key, its label and whether it aligns right.
    pub const COLUMNS: [(SortKey, &'static str, bool); 4] = [
        (SortKey::LastSeenMs, "Last activity", false),
        (SortKey::FirstSeenMs, "First seen", false),
        (SortKey::NumTurns, "Turns", true),
        (SortKey::TotalUsd, "Cost", true),
    ];

    fn of(self, s: &BySession) -> f64 {
        match self {
            SortKey::LastSeenMs => s.last_seen_ms,
            SortKey::FirstSeenMs => s.first_seen_ms,
            SortKey::NumTurns => s.num_turns,
            SortKey::TotalUsd => s.total_usd,
        }
    }

    /// The column's id in the view (`cost-sort-<id>`).
    pub fn id(self) -> &'static str {
        match self {
            SortKey::LastSeenMs => "lastSeenMs",
            SortKey::FirstSeenMs => "firstSeenMs",
            SortKey::NumTurns => "numTurns",
            SortKey::TotalUsd => "totalUsd",
        }
    }
}

/// SessionCostTable's `PAGE`.
pub const PAGE_SIZE: usize = 25;

/// SessionCostTable's state: the sort (cost, descending, to start) and the
/// page.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionTable {
    pub sort_key: SortKey,
    /// `-1` descending, `1` ascending.
    pub dir: i8,
    pub page: usize,
}

impl Default for SessionTable {
    fn default() -> Self {
        SessionTable {
            sort_key: SortKey::TotalUsd,
            dir: -1,
            page: 0,
        }
    }
}

impl SessionTable {
    /// `sorted`: `(a[sortKey] - b[sortKey]) * dir`, stable.
    pub fn sorted<'a>(&self, sessions: &'a [BySession]) -> Vec<&'a BySession> {
        let mut arr: Vec<&BySession> = sessions.iter().collect();
        let (k, dir) = (self.sort_key, f64::from(self.dir));
        arr.sort_by(|a, b| {
            let d = (k.of(a) - k.of(b)) * dir;
            d.partial_cmp(&0.0).unwrap_or(std::cmp::Ordering::Equal)
        });
        arr
    }

    /// `totalPages`: `Math.max(1, Math.ceil(n / PAGE))`.
    pub fn total_pages(n: usize) -> usize {
        n.div_ceil(PAGE_SIZE).max(1)
    }

    /// `slice`: the shown page of the sorted rows.
    pub fn slice<'a>(&self, sessions: &'a [BySession]) -> Vec<&'a BySession> {
        self.sorted(sessions)
            .into_iter()
            .skip(self.page * PAGE_SIZE)
            .take(PAGE_SIZE)
            .collect()
    }

    /// `toggle(k)`: the same column flips the direction, another sorts by
    /// it descending. The page stays.
    pub fn toggle(&mut self, k: SortKey) {
        if k == self.sort_key {
            self.dir = if self.dir == 1 { -1 } else { 1 };
        } else {
            self.sort_key = k;
            self.dir = -1;
        }
    }

    /// Prev (disabled on the first page).
    pub fn prev(&mut self) {
        if self.page > 0 {
            self.page -= 1;
        }
    }

    /// Next (disabled on the last page).
    pub fn next(&mut self, n: usize) {
        if self.page + 1 < Self::total_pages(n) {
            self.page += 1;
        }
    }
}

/// LoopsBreakdown's state.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Loops {
    /// `null` until the first answer: "Loading…".
    pub rows: Option<Vec<LoopRow>>,
    pub error: Option<String>,
}

/// What shows on Spend + Workspace, mounted with it.
#[derive(Clone, Debug, PartialEq)]
pub struct SpendBody {
    /// CostChart's `today`, pinned the first time the chart draws.
    pub chart_today: Option<f64>,
    pub table: SessionTable,
    pub loops: Loops,
    ticket: u64,
}

/// A save before the caps were read.
const NOT_READ: &str =
    "The saved limits haven't been read, so nothing was saved. Open Limits again.";

/// The four inputs, in LimitsPanel's order.
pub const LIMIT_FIELDS: usize = 4;

/// LimitsPanel and its `useLimits`.
#[derive(Clone, Debug, PartialEq)]
pub struct LimitsPanel {
    pub state: Option<LimitsState>,
    /// Whether the saved caps have been read: nothing is saved over what
    /// wasn't (GF220).
    pub read: bool,
    pub loading: bool,
    pub error: Option<String>,
    /// projectDailyUsd, sessionUsd, maxWebSearches, maxSubagents.
    pub inputs: [String; LIMIT_FIELDS],
    pub saving: bool,
    pub saved_tick: u32,
    /// Bumped each time the inputs are filled from a new state, so the view
    /// writes them into its text fields.
    pub hydrated: u64,
    ticket: u64,
}

impl LimitsPanel {
    fn new(ticket: u64) -> Self {
        LimitsPanel {
            state: None,
            read: false,
            loading: true,
            error: None,
            inputs: Default::default(),
            saving: false,
            saved_tick: 0,
            hydrated: 0,
            ticket,
        }
    }

    /// The "store previous props" hydration: a new state fills the inputs.
    fn take_state(&mut self, state: Option<LimitsState>) {
        if let Some(s) = &state {
            let l = &s.limits;
            self.inputs = [
                to_input_str(l.project_daily_usd),
                to_input_str(l.session_usd),
                to_input_str(l.max_web_searches),
                to_input_str(l.max_subagents),
            ];
            self.hydrated += 1;
        }
        self.state = state;
    }

    /// Which mount of the panel this is (a new one starts empty).
    pub fn mount_id(&self) -> u64 {
        self.ticket
    }

    /// `onSave`'s body: the inputs read, an empty one as 0 (no cap). `Err`
    /// says which isn't an amount.
    pub fn parsed(&self) -> Result<LimitsInput, String> {
        let read = |i: usize, label: &str, counts: bool| {
            let n = caps::parse(&self.inputs[i], counts);
            let n = n.map_err(|why| format!("{label} {why}. Nothing was saved."))?;
            Ok::<f64, String>(n.unwrap_or(0.0))
        };
        Ok(LimitsInput {
            project_daily_usd: read(0, "The project's daily cap", false)?,
            session_usd: read(1, "The session cap", false)?,
            max_web_searches: read(2, "The cap on web searches", true)?,
            max_subagents: read(3, "The cap on subagents", true)?,
            base: self.state.as_ref().map(|s| {
                let l = &s.limits;
                [
                    l.project_daily_usd,
                    l.session_usd,
                    l.max_web_searches,
                    l.max_subagents,
                ]
                .map(Option::unwrap_or_default)
            }),
        })
    }

    /// `projectCap`: `state?.limits.projectDailyUsd ?? 0`.
    pub fn project_cap(&self) -> f64 {
        self.state
            .as_ref()
            .and_then(|s| s.limits.project_daily_usd)
            .unwrap_or(0.0)
    }

    /// `projectBreached`.
    pub fn project_breached(&self, today_usd: f64) -> bool {
        let cap = self.project_cap();
        cap > 0.0 && today_usd >= cap
    }

    /// The audit log's rows: the newest 25, newest first.
    pub fn audit_rows(&self) -> Vec<&crate::types::AuditEvent> {
        self.state
            .as_ref()
            .map(|s| s.audit.iter().rev().take(25).collect())
            .unwrap_or_default()
    }
}

/// A request the page wants sent; its answer comes back as the [`Reply`]
/// of the same name, with the ticket.
#[derive(Clone, Debug, PartialEq)]
pub enum Req {
    Cost {
        ticket: u64,
        cwd: String,
    },
    Loops {
        ticket: u64,
        cwd: String,
    },
    PriceStatus,
    RefreshPrices,
    Limits {
        ticket: u64,
        cwd: String,
    },
    SaveLimits {
        ticket: u64,
        cwd: String,
        limits: LimitsInput,
    },
}

/// An answer to a [`Req`].
#[derive(Clone, Debug, PartialEq)]
pub enum Reply {
    Cost(u64, Result<CostReport, String>),
    Loops(u64, Result<Option<Vec<LoopRow>>, String>),
    PriceStatus(Option<PricingStatus>),
    RefreshPrices(Result<serde_json::Value, String>),
    Limits(u64, Result<Option<LimitsState>, String>),
    SaveLimits(u64, Result<Saved, String>),
}

/// The Cost page.
#[derive(Clone, Debug, PartialEq)]
pub struct CostPage {
    /// `useActiveCwd()`: none while the workspaces load (nothing is asked).
    pub cwd: Option<String>,
    pub view: View,
    pub scope: Scope,
    /// `useCost`'s `data`, `loading` and `error`.
    pub data: Option<CostReport>,
    pub loading: bool,
    pub error: Option<String>,
    pub price_status: Option<PricingStatus>,
    pub price_busy: bool,
    pub price_msg: Option<String>,
    /// Shown on Spend + Workspace.
    pub spend: Option<SpendBody>,
    /// Shown on Limits.
    pub limits: Option<LimitsPanel>,
    /// The latest `useCost` request: an older answer is dropped (the
    /// effect's abort).
    cost_ticket: u64,
    /// The mount count of the spend body and the limits panel.
    mounts: u64,
}

impl CostPage {
    /// The page mounted over `cwd`: `useCost`'s fetch, the price status and
    /// LoopsBreakdown's fetch.
    pub fn new(cwd: Option<String>) -> (CostPage, Vec<Req>) {
        let mut page = CostPage {
            cwd,
            view: View::Spend,
            scope: Scope::Workspace,
            data: None,
            loading: true,
            error: None,
            price_status: None,
            price_busy: false,
            price_msg: None,
            spend: None,
            limits: None,
            cost_ticket: 0,
            mounts: 0,
        };
        let mut out = page.fetch_cost();
        out.push(Req::PriceStatus);
        out.extend(page.mount_body());
        (page, out)
    }

    /// `useCost`'s effect: a request over the cwd (none while it's null).
    fn fetch_cost(&mut self) -> Vec<Req> {
        self.cost_ticket += 1;
        match &self.cwd {
            Some(cwd) => vec![Req::Cost {
                ticket: self.cost_ticket,
                cwd: cwd.clone(),
            }],
            None => Vec::new(),
        }
    }

    /// Mounts what the view and scope show (unmounting the rest).
    fn mount_body(&mut self) -> Vec<Req> {
        let spend = self.view == View::Spend && self.scope == Scope::Workspace;
        let limits = self.view == View::Limits;
        let mut out = Vec::new();
        if !spend {
            self.spend = None;
        } else if self.spend.is_none() {
            self.mounts += 1;
            self.spend = Some(SpendBody {
                chart_today: None,
                table: SessionTable::default(),
                loops: Loops::default(),
                ticket: self.mounts,
            });
            out.extend(self.fetch_loops());
        }
        if !limits {
            self.limits = None;
        } else if self.limits.is_none() {
            self.mounts += 1;
            self.limits = Some(LimitsPanel::new(self.mounts));
            out.extend(self.fetch_limits());
        }
        out
    }

    fn fetch_loops(&self) -> Vec<Req> {
        match (&self.spend, &self.cwd) {
            (Some(b), Some(cwd)) => vec![Req::Loops {
                ticket: b.ticket,
                cwd: cwd.clone(),
            }],
            _ => Vec::new(),
        }
    }

    fn fetch_limits(&self) -> Vec<Req> {
        match (&self.limits, &self.cwd) {
            (Some(l), Some(cwd)) => vec![Req::Limits {
                ticket: l.ticket,
                cwd: cwd.clone(),
            }],
            _ => Vec::new(),
        }
    }

    /// The active cwd changed (the hooks' effects re-run on `[cwd]`). The
    /// spend stays until its answers land; the limits start empty (not TS,
    /// GF205), so the old folder's caps are neither shown nor saved for the
    /// new one. An answer about the old folder changes nothing.
    pub fn set_cwd(&mut self, cwd: Option<String>) -> Vec<Req> {
        if self.cwd == cwd {
            return Vec::new();
        }
        self.cwd = cwd;
        self.mounts += 2;
        if let Some(b) = self.spend.as_mut() {
            b.ticket = self.mounts - 1;
        }
        if let Some(l) = self.limits.as_mut() {
            *l = LimitsPanel::new(self.mounts);
        }
        let mut out = self.fetch_cost();
        out.extend(self.fetch_loops());
        out.extend(self.fetch_limits());
        out
    }

    /// The header's Refresh, and the 30 s poll: `loading` on, then a new
    /// request.
    pub fn refresh(&mut self) -> Vec<Req> {
        self.loading = true;
        self.fetch_cost()
    }

    /// The Spend / Limits toggle.
    pub fn set_view(&mut self, view: View) -> Vec<Req> {
        if self.view == view {
            return Vec::new();
        }
        self.view = view;
        self.mount_body()
    }

    /// The Workspace / Account toggle (shown on Spend).
    pub fn set_scope(&mut self, scope: Scope) -> Vec<Req> {
        if self.scope == scope {
            return Vec::new();
        }
        self.scope = scope;
        self.mount_body()
    }

    /// The footer's Refresh prices (disabled while busy).
    pub fn refresh_prices(&mut self) -> Vec<Req> {
        if self.price_busy {
            return Vec::new();
        }
        self.price_busy = true;
        self.price_msg = None;
        vec![Req::RefreshPrices]
    }

    /// The limits panel's input `i` changed.
    pub fn set_input(&mut self, i: usize, text: &str) {
        if let Some(l) = self.limits.as_mut()
            && let Some(slot) = l.inputs.get_mut(i)
        {
            *slot = text.to_owned();
        }
    }

    /// The limits panel's Save (disabled while saving or loading).
    pub fn save_limits(&mut self) -> Vec<Req> {
        let Some(cwd) = self.cwd.clone() else {
            return Vec::new();
        };
        let Some(l) = self.limits.as_mut() else {
            return Vec::new();
        };
        if l.saving || l.loading {
            return Vec::new();
        }
        if !l.read {
            l.error = Some(NOT_READ.to_owned());
            return Vec::new();
        }
        let limits = match l.parsed() {
            Ok(limits) => limits,
            Err(why) => {
                l.error = Some(why);
                l.saved_tick = 0;
                return Vec::new();
            }
        };
        l.saving = true;
        vec![Req::SaveLimits {
            ticket: l.ticket,
            cwd,
            limits,
        }]
    }

    /// A table action on the spend body's sessions table.
    pub fn table(&mut self, f: impl FnOnce(&mut SessionTable, usize)) {
        let n = self.data.as_ref().map_or(0, |d| d.by_session.len());
        if let Some(b) = self.spend.as_mut() {
            f(&mut b.table, n);
        }
    }

    /// `todaySpendUsd={data?.todayUsd ?? 0}`.
    pub fn today_usd(&self) -> f64 {
        self.data.as_ref().map_or(0.0, |d| d.today_usd)
    }

    /// An answer came back.
    pub fn reply(&mut self, reply: Reply) -> Vec<Req> {
        match reply {
            Reply::Cost(ticket, r) => {
                if ticket != self.cost_ticket {
                    return Vec::new();
                }
                match r {
                    Ok(d) => {
                        self.data = Some(d);
                        self.error = None;
                    }
                    Err(e) => self.error = Some(e),
                }
                self.loading = false;
                Vec::new()
            }
            Reply::Loops(ticket, r) => {
                if let Some(b) = self.spend.as_mut().filter(|b| b.ticket == ticket) {
                    match r {
                        Ok(rows) => {
                            b.loops.rows = rows;
                            b.loops.error = None;
                        }
                        Err(e) => b.loops.error = Some(e),
                    }
                }
                Vec::new()
            }
            Reply::PriceStatus(s) => {
                if s.is_some() {
                    self.price_status = s;
                }
                Vec::new()
            }
            Reply::RefreshPrices(r) => {
                let mut out = Vec::new();
                match r.and_then(|v| crate::data::refresh_outcome(&v)) {
                    Ok(msg) => {
                        self.price_msg = Some(msg);
                        out.push(Req::PriceStatus);
                        out.extend(self.refresh());
                    }
                    Err(msg) => self.price_msg = Some(msg),
                }
                self.price_busy = false;
                out
            }
            Reply::Limits(ticket, r) => {
                if let Some(l) = self.limits.as_mut().filter(|l| l.ticket == ticket) {
                    match r {
                        Ok(state) => {
                            l.take_state(state);
                            l.read = true;
                            l.error = None;
                        }
                        Err(e) => l.error = Some(e),
                    }
                    l.loading = false;
                }
                Vec::new()
            }
            Reply::SaveLimits(ticket, r) => {
                if let Some(l) = self.limits.as_mut().filter(|l| l.ticket == ticket) {
                    // CC 2.1.327 (`7f30ba2a`): a refused save surfaces its
                    // reason, keeps the edited inputs (does not call
                    // `take_state`), and hides any earlier "Saved.".
                    match r {
                        Ok(Saved::Ok(state)) => {
                            l.take_state(state);
                            l.error = None;
                            l.saved_tick += 1;
                        }
                        Ok(Saved::NotOk) => {
                            l.saved_tick = 0;
                        }
                        Err(e) => {
                            l.error = Some(e);
                            l.saved_tick = 0;
                        }
                    }
                    l.saving = false;
                }
                Vec::new()
            }
        }
    }
}
