//! A workspace's session-tab strip: `ChatSurface.tsx`'s open-tabs state and
//! the pure helpers of `SessionTabs.tsx`.
//!
//! The strip holds the open ids (pinned first), the pinned set, and the
//! *bound* session: the one the chat shows (`useSession`'s `sessionId`),
//! which is usually the active tab but lingers on a closed id after the last
//! tab (or, with "Close all", the active unpinned tab) is closed, as in the
//! React app. Binding a new id adds it to the strip (the render-time
//! auto-add); every change after hydration is persisted ([`TabStrip::persist`]).

use std::collections::HashMap;

use serde_json::Value;

use crate::data::{
    ActiveSessionState, OpenTabs, OpenTabsPut, SessionSummary, TAB_LABEL_DEFAULT, TabStatus,
    active_tab_status,
};

/// How often the user picked a tab: a click on the bound one counts too, as
/// the chat may have left it (GF392). No part of what a strip is.
#[derive(Clone, Copy, Debug, Default)]
struct Picks(u64);

impl PartialEq for Picks {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

/// The closed-tab stack's cap (`closedTabsRef`).
const CLOSED_CAP: usize = 64;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TabStrip {
    tabs: Vec<String>,
    pinned: Vec<String>,
    bound: Option<String>,
    /// The last id the auto-add saw (`lastAddedKey`).
    last_added: Option<String>,
    closed: Vec<(String, usize)>,
    hydrated: bool,
    label_max_width: Option<f64>,
    /// The persisted titles (`openTabTitles`), for tabs with no session row.
    titles: Vec<(String, String)>,
    picks: Picks,
}

impl TabStrip {
    /// How often the user picked a tab ([`Self::select`]).
    pub fn picks(&self) -> u64 {
        self.picks.0
    }

    /// A chat mounts on the strip: a new `ChatSurface` remembers no added
    /// tab, so that the session it boots gets its tab back (GF326).
    pub fn mounted(&mut self) {
        self.last_added = self.active().map(str::to_owned);
    }

    pub fn tabs(&self) -> &[String] {
        &self.tabs
    }

    pub fn pinned(&self) -> &[String] {
        &self.pinned
    }

    pub fn is_pinned(&self, id: &str) -> bool {
        self.pinned.iter().any(|p| p == id)
    }

    /// The session the chat shows (`session.sessionId`).
    pub fn bound(&self) -> Option<&str> {
        self.bound.as_deref()
    }

    /// The highlighted tab: the bound session, while it's in the strip.
    pub fn active(&self) -> Option<&str> {
        self.bound
            .as_deref()
            .filter(|b| self.tabs.iter().any(|t| t == b))
    }

    /// The session the chat page draws: the bound one, its tab closed or not
    /// ("Close all" with pinned tabs, GF328). None with no tabs left
    /// (ChatSurface's `openTabs.length === 0`).
    pub fn shown(&self) -> Option<&str> {
        self.bound().filter(|_| !self.tabs.is_empty())
    }

    pub fn is_hydrated(&self) -> bool {
        self.hydrated
    }

    /// Every tab label's max width (px), the user's or 180.
    pub fn label_max_width(&self) -> f64 {
        self.label_max_width.unwrap_or(TAB_LABEL_DEFAULT)
    }

    /// The persisted title of a tab, if the route had one.
    pub fn saved_title(&self, id: &str) -> Option<&str> {
        self.titles
            .iter()
            .find(|(t, _)| t == id)
            .map(|(_, s)| s.as_str())
    }

    /// The first `GET /api/sessions/open-tabs`: the saved strip, then any id
    /// bound before it answered; the saved pins, width and titles (a title
    /// that trims to nothing is dropped).
    pub fn hydrate(&mut self, saved: &OpenTabs) {
        let mut merged = saved.tabs.clone();
        for id in &self.tabs {
            if !merged.contains(id) {
                merged.push(id.clone());
            }
        }
        self.tabs = merged;
        self.pinned = saved.pinned.clone();
        self.label_max_width = Some(saved.label_max_width).filter(|w| w.is_finite());
        self.titles = saved
            .titles
            .iter()
            .filter_map(|(id, t)| match t {
                Value::String(s) if !s.trim().is_empty() => Some((id.clone(), s.clone())),
                _ => None,
            })
            .collect();
        self.hydrated = true;
        self.normalize();
    }

    /// A later read of the saved strip: it replaces this one, with the tabs
    /// and pins added since `known` (what the strip held when it was last
    /// the saved one) after its own. The bound tab stays bound if it is
    /// still there and the saved active one, or added since. Whether
    /// anything added isn't saved yet.
    pub fn refresh(&mut self, saved: &OpenTabs, known: &TabStrip) -> bool {
        let added = |now: &[String], then: &[String]| -> Vec<String> {
            now.iter().filter(|t| !then.contains(t)).cloned().collect()
        };
        self.tabs = added(&self.tabs, &known.tabs);
        let pins = added(&self.pinned, &known.pinned);
        let mut saved = saved.clone();
        let mut unsaved = self.tabs.iter().any(|t| !saved.tabs.contains(t));
        for id in pins {
            if !saved.pinned.contains(&id) {
                saved.pinned.push(id);
                unsaved = true;
            }
        }
        let active = saved.active_id.as_deref().filter(|a| !a.is_empty());
        self.bound = self.bound.take().filter(|b| {
            self.tabs.contains(b)
                || (saved.tabs.contains(b) && active.is_none_or(|a| a == b.as_str()))
        });
        self.last_added = self.bound.clone();
        self.hydrate(&saved);
        unsaved
    }

    /// The strip without the tab the chat is on, so that a
    /// [`Self::refresh`] over it keeps that tab.
    pub fn without_bound(&self, bound: Option<&str>) -> TabStrip {
        let mut strip = self.clone();
        strip.tabs.retain(|t| Some(t.as_str()) != bound);
        strip
    }

    /// Binds the chat to a session (`switchSession`, a boot resume, a new
    /// session); a newly bound id joins the strip at the end.
    pub fn bind(&mut self, id: &str) {
        self.bound = Some(id.to_owned());
        if self.last_added.as_deref() != Some(id) {
            self.last_added = Some(id.to_owned());
            if !self.tabs.iter().any(|t| t == id) {
                self.tabs.push(id.to_owned());
            }
        }
        self.normalize();
    }

    /// A tab click (`onSelect`), or a link to the session: binds it unless
    /// it's already bound. A tab the user closed is back (GF326), which
    /// [`Self::bind`] alone, the chat's echo, doesn't do.
    pub fn select(&mut self, id: &str) {
        self.picks.0 += 1;
        if self.active() != Some(id) {
            self.last_added = None;
            self.bind(id);
        }
    }

    /// Adds `id` to the strip without changing the primary bound session
    /// (used when the split pane boots a fresh session, U40).
    pub fn add_tab(&mut self, id: &str) {
        if !self.tabs.iter().any(|t| t == id) {
            self.tabs.push(id.to_owned());
            self.normalize();
        }
    }

    /// `closeTab`: drops the pin, removes the tab and remembers where it
    /// was; closing the bound tab binds its left neighbour (else the new
    /// first tab). The last tab leaves the bound id as it was.
    pub fn close(&mut self, id: &str) {
        self.close_skipping(id, None);
    }

    /// Like [`Self::close`], but when choosing a neighbor after closing the
    /// bound tab, prefers tabs other than `skip` (the split pane's session,
    /// so closing the main tab doesn't needlessly collapse the split; if only
    /// `skip` remains, it moves to the main pane).
    pub fn close_skipping(&mut self, id: &str, skip: Option<&str>) {
        self.pinned.retain(|p| p != id);
        let Some(idx) = self.tabs.iter().position(|t| t == id) else {
            return;
        };
        self.tabs.remove(idx);
        self.closed.push((id.to_owned(), idx));
        if self.closed.len() > CLOSED_CAP {
            self.closed.remove(0);
        }
        if self.bound.as_deref() == Some(id) {
            let left = self.tabs[..idx.min(self.tabs.len())]
                .iter()
                .rev()
                .find(|x| skip != Some(x.as_str()));
            let right = self.tabs[idx.min(self.tabs.len())..]
                .iter()
                .find(|x| skip != Some(x.as_str()));
            let fallback = skip.and_then(|s| self.tabs.iter().find(|x| x.as_str() == s));
            if let Some(t) = left.or(right).or(fallback).cloned() {
                self.bind(&t);
            }
        }
    }

    /// The header Clear's `setOpenTabs((prev) => prev.filter((x) => x !==
    /// oldId))` (ChatSurface.tsx:2511): the tab goes and nothing else
    /// changes: the bound session stays until the new one binds, nothing
    /// is remembered for ⌘⇧T, and a pin stays (the save drops it).
    pub fn drop_tab(&mut self, id: &str) {
        self.tabs.retain(|t| t != id);
    }

    /// `closeActiveTab` (⌘W): closes the bound session's tab.
    pub fn close_active(&mut self) {
        if let Some(id) = self.bound.clone() {
            self.close(&id);
        }
    }

    /// `reopenClosedTab` (⌘⇧T): back where it was (clamped), and bound.
    pub fn reopen(&mut self) {
        let Some((id, index)) = self.closed.pop() else {
            return;
        };
        if !self.tabs.contains(&id) {
            let at = index.min(self.tabs.len());
            self.tabs.insert(at, id.clone());
        }
        self.normalize();
        self.select(&id);
    }

    /// The unpinned tabs "Close all" would close (it asks first).
    pub fn closable(&self) -> Vec<String> {
        self.tabs
            .iter()
            .filter(|t| !self.is_pinned(t))
            .cloned()
            .collect()
    }

    /// `closeAllTabs` once confirmed: only the pinned tabs stay. The bound
    /// session doesn't change.
    pub fn close_all(&mut self) -> Vec<String> {
        let closed = self.closable();
        self.close_these(&closed);
        closed
    }

    /// [`Self::close_all`] of `ids`, but for the pinned ones.
    pub fn close_these(&mut self, ids: &[String]) {
        let pinned = &self.pinned;
        self.tabs.retain(|t| pinned.contains(t) || !ids.contains(t));
    }

    /// `togglePin`: the strip re-sorts pinned-first.
    pub fn toggle_pin(&mut self, id: &str) {
        if self.is_pinned(id) {
            self.pinned.retain(|p| p != id);
        } else {
            self.pinned.push(id.to_owned());
        }
        self.normalize();
    }

    /// `reorderTab`: a drag, kept within its group (pinned or not).
    pub fn reorder(&mut self, from: usize, to: usize) {
        let pinned_count = self.tabs.iter().take_while(|t| self.is_pinned(t)).count();
        let to = clamp_reorder_target(from, to, pinned_count, self.tabs.len());
        reorder(&mut self.tabs, from, to);
    }

    /// The tab at a 0-based position, for the cycle and number shortcuts.
    fn tab_at(&self, idx: usize) -> Option<String> {
        self.tabs.get(idx).cloned()
    }

    /// ⌘⌥→ / ⌘⌥←: the next / previous tab, wrapping; with no active tab,
    /// the first / last.
    pub fn cycle(&mut self, forward: bool) {
        let len = self.tabs.len() as isize;
        if len == 0 {
            return;
        }
        let cur = self
            .active()
            .and_then(|a| self.tabs.iter().position(|t| t == a))
            .map(|i| i as isize);
        let dir = if forward { 1 } else { -1 };
        let baseline = cur.unwrap_or(if forward { -1 } else { 0 });
        let idx = (baseline + dir + len).rem_euclid(len) as usize;
        if let Some(t) = self.tab_at(idx) {
            self.select(&t);
        }
    }

    /// ⌘1 … ⌘8 (`tab.go<n>`, `n` 1-based).
    pub fn go_to(&mut self, n: usize) {
        if let Some(t) = n.checked_sub(1).and_then(|i| self.tab_at(i)) {
            self.select(&t);
        }
    }

    /// ⌘9 (`tab.last`).
    pub fn go_to_last(&mut self) {
        if let Some(t) = self.tabs.last().cloned() {
            self.select(&t);
        }
    }

    /// ⌘⇧1 … ⌘⇧9 (`tab.selectByNumber`): tab `n`, but 9 is the last tab
    /// once there are 9 or more (iTerm's rule), and nothing below that.
    pub fn select_by_number(&mut self, n: usize) {
        let target = if n == 9 {
            (self.tabs.len() >= 9)
                .then(|| self.tabs.last().cloned())
                .flatten()
        } else {
            n.checked_sub(1).and_then(|i| self.tab_at(i))
        };
        if let Some(t) = target {
            self.select(&t);
        }
    }

    /// Sets the labels' max width (`onLabelWidthChange`, clamped 60–600).
    pub fn set_label_max_width(&mut self, width: f64) -> f64 {
        let w = width.clamp(TAB_LABEL_MIN, TAB_LABEL_MAX);
        self.label_max_width = Some(w);
        w
    }

    /// Pinned first, each group in its order (`normalizePinnedOrder`).
    fn normalize(&mut self) {
        let (pin, rest): (Vec<String>, Vec<String>) =
            self.tabs.drain(..).partition(|t| self.pinned.contains(t));
        self.tabs = pin.into_iter().chain(rest).collect();
    }

    /// What the chat `PUT`s after a change, `None` before hydration (the
    /// empty boot strip would clobber the saved one). A tab whose session
    /// lives in another workspace ([`SessionSummary::is_of`]) is left out, as
    /// is its pin; one with no session row yet is kept. An empty `root`
    /// (no `contextRoot`: the list doesn't hold the workspace) leaves
    /// nothing out (`root ? openTabs.filter(…) : openTabs`,
    /// ChatSurface.tsx:775-783; U21p6i8). `activeId` is the bound session
    /// when it's in what is saved.
    pub fn persist(&self, root: &str, sessions: &[SessionSummary]) -> Option<OpenTabsPut> {
        if !self.hydrated {
            return None;
        }
        let tabs: Vec<String> = self
            .tabs
            .iter()
            .filter(|id| {
                root.is_empty()
                    || sessions
                        .iter()
                        .find(|s| &s.id == *id)
                        .is_none_or(|s| s.is_of(root))
            })
            .cloned()
            .collect();
        let active = self.bound.clone().filter(|b| tabs.contains(b));
        let pinned = self
            .pinned
            .iter()
            .filter(|p| tabs.contains(p))
            .cloned()
            .collect();
        Some(OpenTabsPut {
            tabs: Some(tabs),
            active_id: Some(active),
            pinned: Some(pinned),
            label_max_width: None,
        })
    }

    /// One tab as the strip draws it, labelled from the session list alone
    /// ([`Self::view_titled`] without a live title).
    pub fn view(
        &self,
        id: &str,
        sessions: &[SessionSummary],
        bound_state: Option<ActiveSessionState>,
        now_year: i32,
    ) -> TabView {
        self.view_titled(id, sessions, bound_state, None, now_year)
    }

    /// One tab as the strip draws it. `live_title` is the chat's session
    /// and its live title (`session.sessionId`, `session.sessionTitle`):
    /// that session's tab is labelled by it, so a rename shows at once,
    /// before the session list is read again (ChatSurface.tsx:2355-2358,
    /// `id === session.sessionId ? tabLabelFor(id, sessionsForTabs,
    /// session.sessionTitle) : tabLabelFor(id, sessionsForTabs)`).
    pub fn view_titled(
        &self,
        id: &str,
        sessions: &[SessionSummary],
        bound_state: Option<ActiveSessionState>,
        live_title: Option<(&str, &str)>,
        now_year: i32,
    ) -> TabView {
        SESSION_PASSES.with(|n| n.set(n.get() + 1));
        let known = sessions.iter().find(|s| s.id == id);
        self.view_of(id, known, bound_state, live_title, now_year)
    }

    /// [`Self::view_titled`] of every tab, which goes through `sessions` once
    /// (GP05: at every draw).
    pub fn views_titled(
        &self,
        sessions: &[SessionSummary],
        bound_state: Option<ActiveSessionState>,
        live_title: Option<(&str, &str)>,
        now_year: i32,
    ) -> Vec<TabView> {
        SESSION_PASSES.with(|n| n.set(n.get() + 1));
        let mut known: HashMap<&str, Option<&SessionSummary>> =
            self.tabs().iter().map(|id| (id.as_str(), None)).collect();
        let mut left = known.len();
        for s in sessions {
            if left == 0 {
                break;
            }
            if let Some(row) = known.get_mut(s.id.as_str())
                && row.is_none()
            {
                *row = Some(s);
                left -= 1;
            }
        }
        let view = |id: &String| {
            let known = known.get(id.as_str()).copied().flatten();
            self.view_of(id, known, bound_state, live_title, now_year)
        };
        self.tabs().iter().map(view).collect()
    }

    fn view_of(
        &self,
        id: &str,
        known: Option<&SessionSummary>,
        bound_state: Option<ActiveSessionState>,
        live_title: Option<(&str, &str)>,
        now_year: i32,
    ) -> TabView {
        let title_override = live_title.filter(|(sid, _)| *sid == id).map(|(_, t)| t);
        let status = if self.bound.as_deref() == Some(id)
            && let Some(state) = bound_state
        {
            active_tab_status(state)
        } else {
            known
                .and_then(|s| s.status)
                .map_or(TabStatus::Background, Into::into)
        };
        TabView {
            id: id.to_owned(),
            label: label_of(id, known, self.saved_title(id), title_override, now_year),
            status,
            pinned: self.is_pinned(id),
            active: self.active() == Some(id),
            split: false,
        }
    }
}

thread_local! {
    static SESSION_PASSES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// How often this thread went through the sessions for tabs' views (tests).
#[doc(hidden)]
pub fn session_passes() -> u64 {
    SESSION_PASSES.with(std::cell::Cell::get)
}

/// A tab's drawing state.
#[derive(Clone, Debug, PartialEq)]
pub struct TabView {
    pub id: String,
    pub label: String,
    pub status: TabStatus,
    pub pinned: bool,
    pub active: bool,
    /// Shown in the split view's right-hand pane (`Tab.split`, U40).
    pub split: bool,
}

impl TabView {
    /// A pinned tab that isn't active or shown in split draws as its pin and number only.
    pub fn compact(&self) -> bool {
        self.pinned && !self.active && !self.split
    }
}

// ---- what VoiceOver reads (U22d) -------------------------------------------

impl TabView {
    /// The tab's accessible name: its label (`t.label ?? t.id.slice(0, 8)`,
    /// the select button's text, SessionTabs.tsx:822), the id's first 8
    /// characters while it has none.
    pub fn a11y_name(&self) -> String {
        if self.label.is_empty() {
            short_id(&self.id)
        } else {
            self.label.clone()
        }
    }

    /// The tab's accessible name in the strip (U40a): [`Self::a11y_name`],
    /// after "In split view" on the split pane's tab. Chromium names the
    /// select button from its content, and the split indicator before the
    /// label is a `Columns2` icon with that `aria-label` (lucide-react
    /// leaves it in the tree, SessionTabs.tsx:1420-1426): Chromium 147
    /// reads "In split view Second pane". The pane header, the close
    /// button and the hidden-tabs menu row name the tab by its label.
    pub fn strip_a11y_name(&self) -> String {
        if self.split {
            format!("{SPLIT_TAB_NOTE} {}", self.a11y_name())
        } else {
            self.a11y_name()
        }
    }
}

/// The split pane's tab's note: its indicator's `aria-label`, and a line
/// of its tooltip (`t.split ? "\nIn split view" : ""`, SessionTabs.tsx).
pub const SPLIT_TAB_NOTE: &str = "In split view";

/// What a tab says after its name: its status (the `title`'s second line,
/// SessionTabs.tsx:782), and its unread count (the badge's `aria-label`,
/// :835).
pub fn tab_description(status: TabStatus, unread: u32) -> String {
    if unread == 0 {
        return status.as_str().to_owned();
    }
    let s = if unread == 1 { "" } else { "s" };
    format!("{}, {unread} unread notification{s}", status.as_str())
}

/// A tab's close button's name. The TS button's `title` is "Close tab" on
/// every tab (SessionTabs.tsx:877, :1010); here it names the tab, so
/// VoiceOver's list of buttons tells them apart.
pub fn close_tab_label(name: &str) -> String {
    format!("Close tab {name}")
}

/// The select-by-number chord of the tab numbered `n` (`${modHint}${n}`:
/// `tab.selectByNumber`'s modifiers, then the digit, SessionTabs.tsx:440,
/// :725, :980), `None` without a number or a binding.
pub fn number_chord(
    n: Option<usize>,
    by_number: Option<crate::shortcuts::Binding>,
    mac: bool,
) -> Option<String> {
    let (n, b) = (n?, by_number?);
    let prefix =
        crate::shortcuts::format_binding(crate::shortcuts::Binding { code: None, ..b }, mac);
    let prefix = prefix
        .strip_suffix("1…9")
        .or_else(|| prefix.strip_suffix("1-9"))
        .unwrap_or(&prefix);
    Some(format!("{prefix}{n}"))
}

/// `TAB_LABEL_MIN` / `TAB_LABEL_MAX`.
pub const TAB_LABEL_MIN: f64 = 60.;
pub const TAB_LABEL_MAX: f64 = 600.;

/// `VERTICAL_CHROME_PX` (SessionTabs.tsx): the tab column is the shared
/// label width plus this much for padding, the status dot, the shortcut
/// digit, and the pin and close buttons.
pub const VERTICAL_CHROME_PX: f32 = 72.;

/// `TabPlacement` (`useTabPlacement.ts`): where the session tab strip docks
/// around the chat. `Top` is the horizontal strip above it; `Left` and
/// `Right` are a column beside it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TabPlacement {
    #[default]
    Top,
    Left,
    Right,
}

impl TabPlacement {
    /// `TAB_PLACEMENTS`, with each option's label.
    pub const ALL: [TabPlacement; 3] = [TabPlacement::Top, TabPlacement::Left, TabPlacement::Right];

    /// `parseTabPlacement`: anything but `left` / `right` is the top.
    pub fn parse(raw: Option<&str>) -> Self {
        match raw {
            Some("left") => TabPlacement::Left,
            Some("right") => TabPlacement::Right,
            _ => TabPlacement::Top,
        }
    }

    /// The stored value.
    pub fn as_str(self) -> &'static str {
        match self {
            TabPlacement::Top => "top",
            TabPlacement::Left => "left",
            TabPlacement::Right => "right",
        }
    }

    /// `PLACEMENT_OPTIONS`' label.
    pub fn label(self) -> &'static str {
        match self {
            TabPlacement::Top => "Top",
            TabPlacement::Left => "Left",
            TabPlacement::Right => "Right",
        }
    }

    /// `placement !== "top"`: the strip is a column.
    pub fn vertical(self) -> bool {
        self != TabPlacement::Top
    }
}

/// `tabLabelFor` over the chat's session list (the live rows, plus a
/// `{id, title}` row for an open tab with no live row but a saved title):
/// the override (the bound session's live title), else the row's title,
/// else its creation date ([`readable_session_label`]), else the id's first
/// 8 characters. Titles are trimmed.
pub fn tab_label(
    id: &str,
    sessions: &[SessionSummary],
    saved_title: Option<&str>,
    title_override: Option<&str>,
    now_year: i32,
) -> String {
    let known = sessions.iter().find(|s| s.id == id);
    label_of(id, known, saved_title, title_override, now_year)
}

/// [`tab_label`] of a session whose row is `known`.
fn label_of(
    id: &str,
    known: Option<&SessionSummary>,
    saved_title: Option<&str>,
    title_override: Option<&str>,
    now_year: i32,
) -> String {
    if let Some(t) = title_override.map(str::trim).filter(|t| !t.is_empty()) {
        return t.to_owned();
    }
    match known {
        Some(known) => {
            if let Some(t) = known
                .title
                .as_deref()
                .map(str::trim)
                .filter(|t| !t.is_empty())
            {
                return t.to_owned();
            }
            if known.created_at != 0. && !known.created_at.is_nan() {
                return readable_session_label(known.created_at, now_year);
            }
        }
        None => {
            if let Some(t) = saved_title.map(str::trim).filter(|t| !t.is_empty()) {
                return t.to_owned();
            }
        }
    }
    short_id(id)
}

/// `id.slice(0, 8)` (UTF-16 units).
pub fn short_id(id: &str) -> String {
    let units: Vec<u16> = id.encode_utf16().take(8).collect();
    String::from_utf16_lossy(&units)
}

/// `readableSessionLabel` in the user's language and local time, en-US:
/// `Jun 30 at 2:15 PM`, with the year when it isn't this one (`Jun 30, 2024 at
/// 2:15 PM`). The space before AM and PM is ICU's narrow one (U+202F) here,
/// where V8's `format()` writes a plain one.
pub fn readable_session_label(created_at_ms: f64, now_year: i32) -> String {
    use chrono::{Datelike, Local, TimeZone};
    use claudius_locale::Style;
    let Some(d) = Local.timestamp_millis_opt(created_at_ms as i64).single() else {
        return String::new();
    };
    let date = if d.year() == now_year {
        Style::Day
    } else {
        Style::DayYear
    };
    let time = claudius_locale::format(&d, Style::HourMinute)
        .replace(" AM", "\u{202f}AM")
        .replace(" PM", "\u{202f}PM");
    format!("{} at {time}", claudius_locale::format(&d, date))
}

/// The local year, for [`readable_session_label`].
pub fn current_year() -> i32 {
    use chrono::Datelike;
    chrono::Local::now().year()
}

/// `shortcutForTabIndex`: up to 9 tabs, tab N is N; past 9, tabs 1–8 keep
/// theirs, the last is 9 and the rest have none.
pub fn shortcut_for_tab_index(idx: usize, len: usize) -> Option<usize> {
    if idx >= len {
        return None;
    }
    if len <= 9 || idx < 8 {
        return Some(idx + 1);
    }
    (idx == len - 1).then_some(9)
}

/// `clampReorderTarget`: a drop inside the dragged tab's own group.
pub fn clamp_reorder_target(from: usize, to: usize, pinned_count: usize, len: usize) -> usize {
    let from_pinned = from < pinned_count;
    let (lo, hi) = if from_pinned {
        (0, pinned_count as isize - 1)
    } else {
        (pinned_count, len as isize - 1)
    };
    if hi < lo as isize {
        return from;
    }
    (to.max(lo) as isize).min(hi) as usize
}

/// `reorderArray` in place (out-of-range or same index: no change).
pub fn reorder<T>(items: &mut Vec<T>, from: usize, to: usize) {
    if from >= items.len() || to >= items.len() || from == to {
        return;
    }
    let moved = items.remove(from);
    items.insert(to, moved);
}

/// The strip's trailing controls' reserve (overflow chevron, `+`, close
/// all), px.
pub const TRAILER_PX: f32 = 120.;
/// A tab's width before it was ever measured, px.
pub const UNMEASURED_PX: f32 = 100.;
/// Width of the gradient that fades tabs out at a scrolled edge
/// (`EDGE_FADE_PX`, SessionTabs.tsx:130).
pub const EDGE_FADE_PX: f32 = 20.;
/// Default drag-to-edge auto-scroll zone width (px) and max step (px/frame).
pub const EDGE_SCROLL_ZONE_PX: f32 = 32.;
pub const EDGE_SCROLL_MAX_PX: f32 = 18.;

/// `scrollPosToReveal` (SessionTabs.tsx:270-290): scroll offset along the
/// strip's axis that brings the item spanning `[start, start + size)` fully
/// into a viewport of `view_size` px currently scrolled to `scroll_pos`.
/// "Nearest" semantics: returns `scroll_pos` unchanged when the item is already
/// fully visible (and clear of `margin`). Clamped to `[0, max_scroll]`.
pub fn scroll_pos_to_reveal(
    start: f32,
    size: f32,
    scroll_pos: f32,
    view_size: f32,
    max_scroll: f32,
    margin: f32,
) -> f32 {
    let fully_visible = start >= scroll_pos - 0.5 && start + size <= scroll_pos + view_size + 0.5;
    let mut next = scroll_pos;
    if size >= view_size {
        next = start;
    } else if size + 2. * margin > view_size {
        if !fully_visible {
            next = start - (view_size - size) / 2.;
        }
    } else if start - margin < scroll_pos {
        next = start - margin;
    } else if start + size + margin > scroll_pos + view_size {
        next = start + size + margin - view_size;
    }
    next.clamp(0., max_scroll.max(0.))
}

/// `outOfViewIds` (SessionTabs.tsx:300-308): ids of items NOT fully inside the
/// viewport `[scroll_pos, scroll_pos + view_size]`, with a 1 px tolerance for
/// sub-pixel rounding at the edges.
pub fn out_of_view_ids(items: &[(&str, f32, f32)], scroll_pos: f32, view_size: f32) -> Vec<String> {
    let lo = scroll_pos - 1.;
    let hi = scroll_pos + view_size + 1.;
    items
        .iter()
        .filter(|&&(_, start, size)| start < lo || start + size > hi)
        .map(|&(id, _, _)| id.to_owned())
        .collect()
}

/// `wheelToHorizontalDelta` (SessionTabs.tsx:320-329): vertical wheel (mouse
/// wheel or vertical two-finger swipe) over the horizontal strip scrolls it
/// sideways. Returns the horizontal delta in px, or `None` when the gesture is
/// horizontal-dominant, `ctrl_key` is held (pinch-zoom), or `delta_y == 0`.
/// `delta_mode`: 0 = pixels, 1 = lines (16 px), 2 = pages (`page_size`).
pub fn wheel_to_horizontal_delta(
    delta_x: f32,
    delta_y: f32,
    delta_mode: u8,
    ctrl_key: bool,
    page_size: f32,
) -> Option<f32> {
    if ctrl_key || delta_y == 0. || delta_x.abs() >= delta_y.abs() {
        return None;
    }
    let unit = match delta_mode {
        1 => 16.,
        2 => page_size,
        _ => 1.,
    };
    Some(delta_y * unit)
}

/// `edgeAutoScrollStep` (SessionTabs.tsx:339-353): per-frame auto-scroll step
/// while a tab is dragged near (or past) either end of the strip. Speed ramps
/// up the deeper the pointer sits in `zone`, capped at `max` px/frame; 0 when
/// comfortably inside.
pub fn edge_auto_scroll_step(
    pointer: f32,
    view_start: f32,
    view_end: f32,
    zone: f32,
    max: f32,
) -> f32 {
    if pointer < view_start + zone {
        return -max.min(((view_start + zone - pointer) / 3.).ceil());
    }
    if pointer > view_end - zone {
        return max.min(((pointer - (view_end - zone)) / 3.).ceil());
    }
    0.
}

/// The overflow rule (`SessionTabs`' layout effect): tabs fit left to right
/// in the strip minus [`TRAILER_PX`]; the active tab is always shown, by
/// dropping tabs off the end until it fits. Returns the hidden ids, in
/// strip order.
pub fn hidden_tabs(
    tabs: &[String],
    width_of: impl Fn(&str) -> Option<f32>,
    strip_width: f32,
    active: Option<&str>,
) -> Vec<String> {
    if strip_width <= 0. || tabs.is_empty() {
        return Vec::new();
    }
    let w = |id: &str| width_of(id).unwrap_or(UNMEASURED_PX);
    let available = (strip_width - TRAILER_PX).max(0.);
    let mut visible: Vec<&str> = Vec::new();
    let mut used = 0.;
    for t in tabs {
        let tw = w(t);
        if used + tw <= available {
            visible.push(t);
            used += tw;
        } else {
            break;
        }
    }
    if let Some(a) = active
        && !visible.contains(&a)
    {
        let aw = w(a);
        while !visible.is_empty() && used + aw > available {
            let popped = visible.pop().expect("not empty");
            used -= w(popped);
        }
        visible.push(a);
    }
    tabs.iter()
        .filter(|t| !visible.contains(&t.as_str()))
        .cloned()
        .collect()
}
