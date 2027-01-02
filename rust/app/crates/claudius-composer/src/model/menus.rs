//! The pickers (U07b, U42): `SlashCommandPicker`, `SlashArgPicker`,
//! `AtMentionPicker` and `EmojiShortcodePicker` as the composer mounts them
//! over the box, with their own state (the highlight, the `@` picker's file
//! search and agent list, the slash-arg picker's model catalog) and their
//! window-capture `keydown` listeners.

use super::*;
use crate::emoji;
use crate::mention::{self, Agent, AtMenuKeyAction, FsEntry, HeldEnterOutcome, PickerItem};
use crate::rules::{PickerShape, is_held_repeat, should_reset_highlight};
use crate::slash::{self, SlashSuggestion};
use crate::slash_args::{self, SlashArgCommand, SlashArgContext, SlashArgOption};

/// A list picker's own state (the slash and emoji pickers).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct ListMenu {
    hi: usize,
    /// `lastVisibleLen`.
    last_len: usize,
    /// CC 2.1.331: reset highlight to row 0 whenever filter or count changes.
    last_filter: String,
}

/// `SlashArgPicker`'s state while it is mounted (CC 2.1.335).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct SlashArgMenuState {
    /// `None` until the user arrows to a row (Enter runs what you typed unless
    /// you arrowed to a row).
    hi: Option<usize>,
    last_len: usize,
    last_filter: String,
    models_deps: Option<(Option<String>, bool)>,
    models_fetch: Option<FetchId>,
}

/// `AtMentionPicker`'s state while it is mounted.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct AtMenu {
    entries: Vec<FsEntry>,
    file_loading: bool,
    file_error: Option<String>,
    /// CC 2.1.331: the server's walk stopped before covering the whole workspace.
    truncated: bool,
    hi: usize,
    last_len: usize,
    last_filter: String,
    /// CC 2.1.331: plain Enter held while the search for this token ran.
    held_enter_for: Option<String>,
    /// Where the caret was then: the token's end or inside it.
    held_enter_caret: usize,
    /// `agentState`: the session the list was fetched for, and the list.
    agents_for: Option<String>,
    agents: Option<Vec<Agent>>,
    /// `lastInputs`: `{ query, cwd }`.
    last_inputs: (String, Option<String>),
    /// The file search effect's deps (`[query, cwd, agentMode]`) when it
    /// last ran, and its request in flight.
    fs_deps: Option<(String, Option<String>, bool)>,
    fs_fetch: Option<FetchId>,
    /// The agents effect's dep (`[sessionId]`) and its request.
    agents_deps: Option<Option<String>>,
    agents_fetch: Option<FetchId>,
}

/// The picker open over the box, as the view draws it.
#[derive(Clone, Debug, PartialEq)]
pub enum Menu {
    Slash(SlashMenu),
    SlashArg(SlashArgMenu),
    At(AtMenuView),
    Emoji(EmojiMenu),
}

/// `SlashCommandPicker`'s rows (at most 16).
#[derive(Clone, Debug, PartialEq)]
pub struct SlashMenu {
    pub rows: Vec<SlashRow>,
    pub hi: usize,
    /// The folded token the rows matched.
    pub filter: String,
}

/// `SlashArgPicker`'s panel (CC 2.1.335).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlashArgMenu {
    pub command: SlashArgCommand,
    pub rows: Vec<SlashArgOption>,
    pub hi: Option<usize>,
    pub filter: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SlashRow {
    pub suggestion: SlashSuggestion,
    /// The category header drawn above the row (no filter, a new category).
    pub header: Option<&'static str>,
    /// The name in `(text, bold)` pieces: the matched characters bold.
    pub name: Vec<(String, bool)>,
}

/// `AtMentionPicker`'s panel.
#[derive(Clone, Debug, PartialEq)]
pub struct AtMenuView {
    /// `"loading…"`, `"3 files"`, `"1 agent"`.
    pub count: String,
    /// The failed search's row.
    pub error: Option<String>,
    /// CC 2.1.331: show partial-search note when nothing matched.
    pub truncated: bool,
    pub rows: Vec<PickerItem>,
    pub hi: usize,
}

/// `EmojiShortcodePicker`'s panel.
#[derive(Clone, Debug, PartialEq)]
pub struct EmojiMenu {
    /// `(name, emoji)`.
    pub rows: Vec<(&'static str, &'static str)>,
    pub hi: usize,
    pub count: String,
}

/// Mounts or re-renders a list picker showing `len` rows for `filter`.
fn list_render(slot: &mut Option<ListMenu>, filter: &str, len: usize) {
    match slot {
        None => {
            *slot = Some(ListMenu {
                hi: 0,
                last_len: len,
                last_filter: filter.to_owned(),
            })
        }
        Some(m) => {
            let prev = PickerShape {
                filter: &m.last_filter,
                count: m.last_len,
            };
            let next = PickerShape { filter, count: len };
            if should_reset_highlight(prev, next) {
                m.last_len = len;
                m.last_filter = filter.to_owned();
                m.hi = 0;
            }
        }
    }
}

/// `r.json().catch(() => ({}))`.
pub(super) fn json_or_empty(body: &str) -> Value {
    claudius_client::effect::read_json(body).unwrap_or_else(|_| json!({}))
}

/// Moves a highlight one row (`(h ± 1 + n) % n`).
fn step(hi: usize, n: usize, down: bool) -> usize {
    if down { (hi + 1) % n } else { (hi + n - 1) % n }
}

impl Composer {
    // ------------------------------------------------------------ reads

    /// Whether emoji completion is on (`emojiCompletionEnabled`).
    pub fn emoji_completion_enabled(&self) -> bool {
        self.emoji_enabled
    }

    /// Whether the editor underlines misspelt words (`spellcheckEnabled`,
    /// the textarea's `spellCheck`, PromptInput.tsx:2531).
    pub fn spellcheck_enabled(&self) -> bool {
        self.spellcheck_enabled
    }

    /// Whether the setting's read is yet to run or settle.
    pub fn spellcheck_pending(&self) -> bool {
        self.emoji_dep.is_none() || self.spellcheck_fetch.is_some()
    }

    /// The SDK's command list for the bound session, once it loaded.
    pub fn sdk_commands(&self) -> Option<&[slash::SdkCommand]> {
        self.sdk_commands
            .as_ref()
            .filter(|(f, _)| Some(f.as_str()) == self.session_id.as_deref())
            .and_then(|(_, l)| l.as_deref())
    }

    /// Supply or update the slash-argument completion context (models,
    /// current model/effort/advisor/color, maxEffortLevel).
    pub fn set_slash_arg_context(&mut self, ctx: SlashArgContext) {
        self.slash_arg_ctx = ctx;
        self.sync_menus();
    }

    /// The slash picker's whole list (`mergeSuggestions`).
    pub fn slash_suggestions(&self) -> Vec<SlashSuggestion> {
        let mut all =
            slash::merge_suggestions(&self.slash_commands, &self.skills, self.sdk_commands());
        if self.slash_arg_ctx.advisor_off {
            all.retain(|c| c.name != "advisor");
        }
        all
    }

    fn slash_visible(&self) -> (Vec<SlashSuggestion>, String) {
        let filter = slash::picker_filter(self.picker.slash_query.as_deref().unwrap_or(""));
        let all = self.slash_suggestions();
        let rows = slash::filter_suggestions(&all, &filter)
            .into_iter()
            .take(slash::VISIBLE_LIMIT)
            .cloned()
            .collect();
        (rows, filter)
    }

    fn effective_slash_arg_ctx(&self) -> SlashArgContext {
        let mut ctx = self.slash_arg_ctx.clone();
        if ctx.models.is_none()
            && let Some((for_id, models)) = &self.models
            && Some(for_id.as_str()) == self.session_id.as_deref()
        {
            ctx.models = Some(models.clone());
        }
        if ctx.current_color.is_none() {
            ctx.current_color = Some(self.prompt_color().map(|c| c.name().to_owned()));
        }
        ctx
    }

    fn slash_arg_visible(&self) -> Option<(SlashArgCommand, String, Vec<SlashArgOption>)> {
        let tok = self.picker.arg_token.as_ref()?;
        let ctx = self.effective_slash_arg_ctx();
        let mut rows = slash_args::slash_arg_options(tok.command, &tok.partial, &ctx);
        rows.truncate(slash::VISIBLE_LIMIT);
        Some((tok.command, tok.partial.clone(), rows))
    }

    fn emoji_visible(&self) -> Vec<(&'static str, &'static str)> {
        emoji::filter_emoji_shortcodes(self.picker.emoji_query.as_deref().unwrap_or(""))
    }

    fn at_mode(&self) -> (bool, String) {
        let q = self.picker.at_query.as_deref().unwrap_or("");
        let (agent_mode, filter) = mention::parse_at_mention_query(q);
        (agent_mode, filter.to_owned())
    }

    /// `cachedAgents`: only a list fetched for the bound session.
    fn cached_agents<'a>(&self, m: &'a AtMenu) -> Option<&'a [Agent]> {
        (m.agents_for == self.session_id)
            .then_some(m.agents.as_deref())
            .flatten()
    }

    fn at_visible(&self, m: &AtMenu) -> Vec<PickerItem> {
        let (agent_mode, filter) = self.at_mode();
        if agent_mode {
            return mention::filter_agents(self.cached_agents(m).unwrap_or(&[]), &filter);
        }
        m.entries
            .iter()
            .take(mention::PICKER_LIMIT)
            .map(|e| PickerItem::File {
                rel_path: e.rel_path.clone(),
                dir: e.dir,
            })
            .collect()
    }

    /// The displayed `loading` (AtMentionPicker.tsx:132).
    fn at_loading(&self, m: &AtMenu) -> bool {
        if self.at_mode().0 {
            self.session_id.is_some() && self.cached_agents(m).is_none()
        } else {
            m.file_loading
        }
    }

    /// The picker drawn over the box, if one is mounted and shows anything
    /// (each returns `null` with nothing to show).
    pub fn menu(&self) -> Option<Menu> {
        if let Some(m) = &self.at_menu {
            let rows = self.at_visible(m);
            let loading = self.at_loading(m);
            let agent_mode = self.at_mode().0;
            let error = (!agent_mode && !loading)
                .then(|| m.file_error.clone())
                .flatten();
            let show_truncated =
                !agent_mode && !loading && error.is_none() && m.truncated && rows.is_empty();
            if rows.is_empty() && !loading && error.is_none() && !show_truncated {
                return None;
            }
            return Some(Menu::At(AtMenuView {
                count: mention::count_label(loading, agent_mode, rows.len()),
                error,
                truncated: show_truncated,
                rows,
                hi: m.hi,
            }));
        }
        if let Some(m) = &self.emoji_menu {
            let rows = self.emoji_visible();
            if rows.is_empty() {
                return None;
            }
            return Some(Menu::Emoji(EmojiMenu {
                count: emoji::count_label(rows.len()),
                rows,
                hi: m.hi,
            }));
        }
        if let Some(m) = &self.slash_arg_menu {
            let (command, filter, rows) = self.slash_arg_visible()?;
            if rows.is_empty() {
                return None;
            }
            return Some(Menu::SlashArg(SlashArgMenu {
                command,
                rows,
                hi: m.hi,
                filter,
            }));
        }
        let m = self.slash_menu.as_ref()?;
        let (visible, filter) = self.slash_visible();
        if visible.is_empty() {
            return None;
        }
        let rows = visible
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let new_category = i == 0 || visible[i - 1].category != c.category;
                SlashRow {
                    header: (filter.is_empty() && new_category).then(|| c.category.label()),
                    name: slash::highlight_segments(&filter, &c.name),
                    suggestion: c.clone(),
                }
            })
            .collect();
        Some(Menu::Slash(SlashMenu {
            rows,
            hi: m.hi,
            filter,
        }))
    }

    // ---------------------------------------------------------- render

    /// The pickers' render: mounts and unmounts them from the picker
    /// state, resets a highlight whose filter or list length changed, and
    /// runs the `@` / slash-arg pickers' effects whose deps changed.
    pub(super) fn sync_menus(&mut self) {
        let at_on = self.picker.at_query.is_some();
        let emoji_on = !at_on && self.picker.emoji_query.is_some();
        let arg_on = !at_on && !emoji_on && self.picker.arg_token.is_some();
        let slash_on = self.picker.open && !at_on && !emoji_on && !arg_on;
        if slash_on {
            let (visible, filter) = self.slash_visible();
            list_render(&mut self.slash_menu, &filter, visible.len());
        } else {
            self.slash_menu = None;
        }
        if arg_on {
            self.sync_slash_arg();
        } else if let Some(m) = self.slash_arg_menu.take() {
            self.abort(m.models_fetch);
        }
        if emoji_on {
            let filter = self.picker.emoji_query.clone().unwrap_or_default();
            let len = self.emoji_visible().len();
            list_render(&mut self.emoji_menu, &filter, len);
        } else {
            self.emoji_menu = None;
        }
        if at_on {
            self.sync_at();
        } else if let Some(m) = self.at_menu.take() {
            // Unmount: both effects' cleanups abort.
            self.abort(m.fs_fetch);
            self.abort(m.agents_fetch);
            self.at_no_rows_for = None;
        }
    }

    fn sync_slash_arg(&mut self) {
        let Some(tok) = self.picker.arg_token.clone() else {
            return;
        };
        let needs_models = slash_args::slash_arg_needs_models(tok.command);
        let mut m = self.slash_arg_menu.take().unwrap_or_default();
        let deps = (self.session_id.clone(), needs_models);
        if m.models_deps.as_ref() != Some(&deps) {
            self.abort(m.models_fetch.take());
            m.models_deps = Some(deps);
            let already_loaded = self
                .models
                .as_ref()
                .is_some_and(|(f, _)| Some(f.as_str()) == self.session_id.as_deref())
                || self.slash_arg_ctx.models.is_some();
            if needs_models
                && !already_loaded
                && let Some(sid) = self.session_id.clone()
            {
                let url = format!("/api/sessions/{}/model", encode_uri_component(&sid));
                m.models_fetch = Some(self.menu_fetch(url, Req::Models(sid)));
            }
        }
        let len = self
            .slash_arg_visible()
            .map_or(0, |(_, _, rows)| rows.len());
        let prev = PickerShape {
            filter: &m.last_filter,
            count: m.last_len,
        };
        // Another command's rows are another list, with as many or not.
        let filter = format!("{} {}", tok.command.name(), tok.partial);
        let next = PickerShape {
            filter: &filter,
            count: len,
        };
        if should_reset_highlight(prev, next) {
            m.last_filter = filter;
            m.last_len = len;
            m.hi = None;
        }
        self.slash_arg_menu = Some(m);
    }

    fn abort(&mut self, id: Option<FetchId>) {
        if let Some(id) = id {
            self.fetches.remove(&id);
        }
    }

    /// A picker's GET, sent with the entry point's other effects.
    fn menu_fetch(&mut self, url: String, then: Req) -> FetchId {
        let mut out = Vec::new();
        self.fetch(&mut out, "GET", url, None, then);
        let id = match out.first() {
            Some(Out::Fetch(r)) => r.id,
            _ => unreachable!("fetch pushes its request"),
        };
        self.menu_out.append(&mut out);
        id
    }

    fn sync_at(&mut self) {
        let query = self.picker.at_query.clone().unwrap_or_default();
        let cwd = self.cwd.clone();
        let agent_mode = mention::parse_at_mention_query(&query).0;
        let mut m = self.at_menu.take().unwrap_or_else(|| AtMenu {
            file_loading: true,
            last_inputs: (query.clone(), cwd.clone()),
            last_filter: query.clone(),
            ..AtMenu::default()
        });
        // Render: a new query or cwd shows "loading…" until its search lands.
        if m.last_inputs != (query.clone(), cwd.clone()) {
            m.last_inputs = (query.clone(), cwd.clone());
            m.file_loading = true;
            m.truncated = false;
            if m.held_enter_for.as_deref() != Some(query.as_str()) {
                m.held_enter_for = None;
            }
        }
        // The file search (`[query, cwd, agentMode]`); agent mode fires none.
        let deps = (query.clone(), cwd.clone(), agent_mode);
        if m.fs_deps.as_ref() != Some(&deps) {
            self.abort(m.fs_fetch.take());
            m.fs_deps = Some(deps);
            if !agent_mode {
                let url = mention::fs_list_url(&query, cwd.as_deref());
                m.fs_fetch = Some(self.menu_fetch(url, Req::FsList));
            }
        }
        // The agent list, once per session (`[sessionId]`).
        let sid = self.session_id.clone();
        if m.agents_deps.as_ref() != Some(&sid) {
            self.abort(m.agents_fetch.take());
            m.agents_deps = Some(sid.clone());
            if let Some(s) = sid {
                let url = mention::agents_url(&s);
                m.agents_fetch = Some(self.menu_fetch(url, Req::Agents(s)));
            }
        }
        let rows = self.at_visible(&m);
        let loading = self.at_loading(&m);
        if !loading {
            if rows.is_empty() {
                self.at_no_rows_for = Some(query.clone());
            } else if self.at_no_rows_for.as_deref() == Some(query.as_str()) {
                self.at_no_rows_for = None;
            }
        } else if self.at_no_rows_for.as_deref() == Some(query.as_str()) {
            self.at_no_rows_for = None;
        }
        let prev = PickerShape {
            filter: &m.last_filter,
            count: m.last_len,
        };
        let next = PickerShape {
            filter: &query,
            count: rows.len(),
        };
        if should_reset_highlight(prev, next) {
            m.last_len = rows.len();
            m.last_filter = query;
            m.hi = 0;
        }
        self.at_menu = Some(m);
    }

    /// The `@` picker's file search settled.
    pub(super) fn fs_list_settled(
        &mut self,
        id: FetchId,
        outcome: &FetchOutcome,
        out: &mut Vec<Out>,
    ) {
        let Some(m) = self.at_menu.as_mut() else {
            return;
        };
        if m.fs_fetch != Some(id) {
            return;
        }
        m.fs_fetch = None;
        match outcome {
            // A network failure stays quiet.
            FetchOutcome::Failed(_) => {
                m.entries.clear();
                m.file_error = None;
                m.truncated = false;
            }
            FetchOutcome::Response { status, body } => {
                let d = json_or_empty(body);
                if d.is_null() {
                    // `d.entries` throws: the `.catch` path.
                    m.entries.clear();
                    m.file_error = None;
                    m.truncated = false;
                } else if (200..300).contains(status) {
                    m.entries = mention::fs_entries_of(&d);
                    m.file_error = None;
                    m.truncated = mention::fs_truncated_of(&d);
                } else {
                    m.entries.clear();
                    m.file_error = mention::fs_list_error_text(*status, &d);
                    m.truncated = false;
                }
            }
        }
        m.file_loading = false;
        self.sync_menus();
        self.resolve_held_at_enter(out);
    }

    /// The `@` picker's agent list settled.
    pub(super) fn agents_settled(
        &mut self,
        id: FetchId,
        for_id: String,
        outcome: &FetchOutcome,
        out: &mut Vec<Out>,
    ) {
        let Some(m) = self.at_menu.as_mut() else {
            return;
        };
        if m.agents_fetch != Some(id) {
            return;
        }
        m.agents_fetch = None;
        let agents = match ok_json(outcome) {
            Ok(Some(d)) => mention::agents_of(Some(&d)),
            Ok(None) | Err(()) => Vec::new(),
        };
        m.agents_for = Some(for_id);
        m.agents = Some(agents);
        self.sync_menus();
        self.resolve_held_at_enter(out);
    }

    /// CC 2.1.331: if a plain Enter was held while the `@` search ran and it
    /// just settled with 0 rows for the same token, send the prompt now.
    fn resolve_held_at_enter(&mut self, out: &mut Vec<Out>) {
        let Some(m) = self.at_menu.as_ref() else {
            return;
        };
        let Some(held_for) = m.held_enter_for.clone() else {
            return;
        };
        let caret = m.held_enter_caret;
        let query = self.picker.at_query.clone().unwrap_or_default();
        let loading = self.at_loading(m);
        let rows = self.at_visible(m).len();
        match mention::held_enter_outcome(&held_for, &query, loading, rows) {
            HeldEnterOutcome::Wait => {}
            HeldEnterOutcome::Drop => {
                if let Some(m) = self.at_menu.as_mut() {
                    m.held_enter_for = None;
                }
            }
            HeldEnterOutcome::Send => {
                if let Some(m) = self.at_menu.as_mut() {
                    m.held_enter_for = None;
                }
                let view = self.last_view.clone().unwrap_or_default();
                self.apply_enter(caret, false, false, &view, out);
            }
        }
    }

    /// `useSdkCommands`' fetch settled.
    pub(super) fn commands_settled(&mut self, for_id: String, outcome: &FetchOutcome) {
        let list = match ok_json(outcome) {
            Ok(Some(d)) => slash::sdk_commands_of(Some(&d)),
            Ok(None) | Err(()) => None,
        };
        self.sdk_commands = Some((for_id, list));
        self.sync_menus();
    }

    /// `GET /api/sessions/:id/model` settled (for `SlashArgPicker`).
    pub(super) fn models_settled(&mut self, id: FetchId, for_id: String, outcome: &FetchOutcome) {
        if let Some(m) = self.slash_arg_menu.as_mut()
            && m.models_fetch == Some(id)
        {
            m.models_fetch = None;
        }
        if let Ok(Some(d)) = ok_json(outcome)
            && let Some(models) = slash_args::models_of(Some(&d))
        {
            self.models = Some((for_id, models));
        }
        self.sync_menus();
    }

    /// `useEmojiCompletionEnabled`'s fetch settled.
    pub(super) fn emoji_setting_settled(&mut self, id: FetchId, outcome: &FetchOutcome) {
        if self.emoji_fetch != Some(id) {
            return;
        }
        self.emoji_fetch = None;
        if let Ok(Some(d)) = ok_json(outcome)
            && let Some(on) = emoji::emoji_enabled_of(&d)
        {
            self.emoji_enabled = on;
            // `useMaxEffortLevel(cwd)` reads the same answer.
            self.slash_arg_ctx.max_effort_level =
                d["settings"]["maxEffortLevel"].as_str().map(str::to_owned);
            self.sync_menus();
        }
    }

    /// `useSpellcheckEnabled`'s fetch settled.
    pub(super) fn spellcheck_setting_settled(&mut self, id: FetchId, outcome: &FetchOutcome) {
        if self.spellcheck_fetch != Some(id) {
            return;
        }
        self.spellcheck_fetch = None;
        if let Ok(Some(d)) = ok_json(outcome)
            && let Some(on) = emoji::spellcheck_enabled_of(&d)
        {
            self.spellcheck_enabled = on;
        }
    }

    /// `useSdkCommands(sessionId)`'s effect, on a bind.
    pub(super) fn load_sdk_commands(&mut self, out: &mut Vec<Out>) {
        self.fetches.retain(|_, r| !matches!(r, Req::Commands(_)));
        if let Some(id) = self.session_id.clone() {
            let url = format!("/api/sessions/{}/commands", encode_uri_component(&id));
            self.fetch(out, "GET", url, None, Req::Commands(id));
        }
    }

    /// What the composer reads of the bound session changed: the cwd (the
    /// `@` search's, and ChatSurface's `useEmojiCompletionEnabled(cwd)`),
    /// the init's command and skill names (the slash list).
    pub fn observe(&mut self, view: &SessionView) -> Vec<Out> {
        let woke = self
            .last_view
            .replace(view.clone())
            .is_some_and(|was| was.resting && !view.resting && was.session_id == view.session_id);
        let changed = self.cwd != view.cwd
            || self.slash_commands != view.slash_commands
            || self.skills != view.skills
            || self.slash_arg_ctx.current_model != view.model
            || self.slash_arg_ctx.current_effort != view.effort
            || self.slash_arg_ctx.current_advisor.as_ref() != Some(&view.advisor_model)
            || self.slash_arg_ctx.advisor_off != view.advisor_off;
        self.slash_arg_ctx.advisor_off = view.advisor_off;
        self.slash_arg_ctx.current_model = view.model.clone();
        self.slash_arg_ctx.current_effort = view.effort.clone();
        self.slash_arg_ctx.current_advisor = Some(view.advisor_model.clone());
        self.cwd = view.cwd.clone();
        self.slash_commands = view.slash_commands.clone();
        self.skills = view.skills.clone();
        if changed {
            self.sync_menus();
        }
        let mut out = std::mem::take(&mut self.menu_out);
        if woke {
            // No session answered while the tab rested (GF306).
            self.load_sdk_commands(&mut out);
        }
        if self.emoji_dep.as_ref() != Some(&self.cwd) {
            for id in [self.emoji_fetch.take(), self.spellcheck_fetch.take()]
                .into_iter()
                .flatten()
            {
                self.fetches.remove(&id);
            }
            self.emoji_dep = Some(self.cwd.clone());
            if let Some(cwd) = self.cwd.clone() {
                let url = emoji::settings_url(&cwd);
                self.fetch(&mut out, "GET", url.clone(), None, Req::EmojiSetting);
                if let Some(Out::Fetch(r)) = out.last() {
                    self.emoji_fetch = Some(r.id);
                }
                // ChatSurface's next hook, `useSpellcheckEnabled(cwd)`.
                self.fetch(&mut out, "GET", url, None, Req::SpellcheckSetting);
                if let Some(Out::Fetch(r)) = out.last() {
                    self.spellcheck_fetch = Some(r.id);
                }
            }
        }
        out
    }

    // ------------------------------------------------------------ keys

    /// Whether the mounted picker has rows (or is loading for `@`), so its
    /// window `keydown` listener acts on its keys.
    pub fn picker_has_rows(&self) -> bool {
        if let Some(m) = &self.at_menu {
            return self.at_loading(m) || !self.at_visible(m).is_empty();
        }
        if self.emoji_menu.is_some() {
            return !self.emoji_visible().is_empty();
        }
        if self.slash_arg_menu.is_some() {
            return self
                .slash_arg_visible()
                .is_some_and(|(_, _, r)| !r.is_empty());
        }
        self.slash_menu.is_some() && !self.slash_visible().0.is_empty()
    }

    /// The mounted picker's `keydown` listener (window, capture phase):
    /// `Some` when it took the key, so `onKeyDown` never sees it.
    pub(super) fn menu_key(&mut self, k: &Key, sel: Selection) -> Option<KeyOutcome> {
        let arrow = matches!(k.key.as_str(), "ArrowUp" | "ArrowDown");
        if (k.meta || k.ctrl) && arrow {
            return None;
        }
        let down = k.key == "ArrowDown";
        let mut o = KeyOutcome {
            handled: true,
            ..KeyOutcome::default()
        };
        if let Some(m) = &self.at_menu {
            let rows = self.at_visible(m);
            let loading = self.at_loading(m);
            let action = mention::at_menu_key_action(loading, rows.len());
            if !loading && rows.is_empty() {
                // Only Escape closes a truncated/error empty panel; Tab/Enter pass.
                if k.key == "Escape" {
                    self.picker.at_query = None;
                    self.picker.at_open_start = None;
                    self.sync_menus();
                    self.commit_into(&mut o.out);
                    return Some(o);
                }
                return None;
            }
            if is_held_repeat(k.repeat, &k.key) {
                return Some(o);
            }
            let hi = if rows.is_empty() {
                0
            } else {
                m.hi.min(rows.len() - 1)
            };
            match k.key.as_str() {
                "ArrowUp" | "ArrowDown" if !rows.is_empty() => {
                    if let Some(m) = self.at_menu.as_mut() {
                        m.hi = step(hi, rows.len(), down);
                    }
                }
                "Tab" | "Enter" => match action {
                    AtMenuKeyAction::Hold => {
                        // CC 2.1.331: remember plain Enter pressed during search.
                        if k.key == "Enter" && !k.shift && !k.ctrl && !k.meta && !k.alt {
                            let q = self.picker.at_query.clone();
                            if let Some(m) = self.at_menu.as_mut() {
                                m.held_enter_for = q;
                                m.held_enter_caret = sel.start;
                            }
                        }
                    }
                    AtMenuKeyAction::Pass => return None,
                    AtMenuKeyAction::Pick => {
                        self.pick_at(&mention::item_token(&rows[hi]), sel.start);
                    }
                },
                "Escape" => {
                    self.picker.at_query = None;
                    self.picker.at_open_start = None;
                    self.sync_menus();
                }
                _ => return None,
            }
        } else if let Some(m) = &self.emoji_menu {
            let rows = self.emoji_visible();
            if rows.is_empty() {
                return None;
            }
            if is_held_repeat(k.repeat, &k.key) {
                return Some(o);
            }
            let hi = m.hi.min(rows.len() - 1);
            match k.key.as_str() {
                "ArrowUp" | "ArrowDown" => {
                    if let Some(m) = self.emoji_menu.as_mut() {
                        m.hi = step(hi, rows.len(), down);
                    }
                }
                "Tab" | "Enter" => self.pick_emoji(rows[hi].0, sel.start),
                "Escape" => {
                    self.picker.emoji_query = None;
                    self.sync_menus();
                }
                _ => return None,
            }
        } else if let Some(m) = &self.slash_arg_menu {
            let (_, _, rows) = self.slash_arg_visible()?;
            if rows.is_empty() {
                return None;
            }
            // Shift+Tab, Shift+Enter and the chords are the composer's.
            let plain = !k.shift && !k.ctrl && !k.meta && !k.alt;
            let held = is_held_repeat(k.repeat, &k.key);
            let hi = m.hi.map(|h| h.min(rows.len() - 1));
            match k.key.as_str() {
                "ArrowUp" | "ArrowDown" => {
                    if let Some(m) = self.slash_arg_menu.as_mut() {
                        m.hi = Some(match hi {
                            Some(h) => step(h, rows.len(), down),
                            None => {
                                if down {
                                    0
                                } else {
                                    rows.len() - 1
                                }
                            }
                        });
                    }
                }
                "Tab" if plain && held => {}
                "Tab" if plain => {
                    let pick = hi.unwrap_or(0);
                    let val = rows[pick].value.clone();
                    self.pick_slash_arg(&val, false, &mut o.out);
                }
                // CC 2.1.335: Enter runs what you typed unless you arrowed to a row.
                "Enter" if plain => {
                    let pick = hi?;
                    if held {
                        return Some(o);
                    }
                    let val = rows[pick].value.clone();
                    self.pick_slash_arg(&val, true, &mut o.out);
                }
                "Escape" => {
                    self.picker.arg_token = None;
                    self.sync_menus();
                }
                _ => return None,
            }
        } else if let Some(m) = &self.slash_menu {
            let (rows, filter) = self.slash_visible();
            if rows.is_empty() {
                return None;
            }
            let capture = self.picker.slash_at_start;
            // A mid-prompt Enter is the composer's, which ignores repeats too.
            if is_held_repeat(k.repeat, &k.key) && (k.key == "Tab" || capture) {
                return Some(o);
            }
            let hi = m.hi.min(rows.len() - 1);
            match k.key.as_str() {
                "ArrowUp" | "ArrowDown" => {
                    if let Some(m) = self.slash_menu.as_mut() {
                        m.hi = step(hi, rows.len(), down);
                    }
                }
                "Tab" => self.pick_slash(&rows[hi].name, sel.start),
                // A leading `/word`: Enter runs a confident match (a prefix
                // of the name or an alias) and swallows a typo (CC 2.1.236).
                "Enter" if capture && !filter.is_empty() => {
                    let c = &rows[hi];
                    if slash::is_confident_slash_match(&c.name, &c.aliases, &filter) {
                        self.pick_slash(&c.name.clone(), sel.start);
                    } else if crate::dispatch::helpers::is_mcp_prompt_head(&filter) {
                        // CC 2.1.336: the server knows its prompts.
                        return None;
                    }
                }
                "Escape" => {
                    self.picker.open = false;
                    self.picker.slash_query = None;
                    self.picker.slash_open_start = None;
                    self.picker.slash_at_start = false;
                    self.sync_menus();
                }
                _ => return None,
            }
        } else {
            return None;
        }
        self.commit_into(&mut o.out);
        Some(o)
    }

    // ----------------------------------------------------------- picks

    /// `insertSlashCommand(cmd)`: the token the menu shows becomes
    /// `/<cmd> ` and the slash picker closes (the `@` / emoji state is left
    /// as it was). CC 2.1.347: a caret moved onto another token only closes
    /// it.
    fn pick_slash(&mut self, cmd: &str, caret: usize) {
        let spliced = self
            .picker
            .slash_query
            .as_deref()
            .and_then(|q| slash::insert_slash_command(&self.value, caret, q, cmd));
        let picked = spliced.is_some();
        self.picker.slash_query = None;
        self.picker.slash_open_start = None;
        self.picker.slash_at_start = false;
        self.picker.open = false;
        if let Some((next, at)) = spliced {
            self.set_value(next.clone(), at);
            // If the picked command has an argument menu (e.g. `/model `),
            // open it right away!
            self.picker.arg_token = slash_args::slash_arg_token_before_caret(&next, at);
        }
        self.sync_menus();
        // PromptInput.tsx:1974.
        if picked {
            self.focus_request = true;
        }
    }

    /// Pick a row in `SlashArgPicker` (CC 2.1.335); `submit`: run the
    /// command with it (an arrowed Enter).
    fn pick_slash_arg(&mut self, value: &str, submit: bool, out: &mut Vec<Out>) {
        if let Some(tok) = self.picker.arg_token.take() {
            let next = slash_args::apply_slash_arg(&self.value, &tok, value);
            let at = next.len();
            // A dictation goes on after the picked text, not over it.
            if self.voice.listening() {
                self.dictation.seed(&next);
            }
            self.set_value(next, at);
        }
        self.sync_menus();
        self.focus_request = true;
        if submit {
            let view = self.last_view.clone().unwrap_or_default();
            out.append(&mut self.submit(&view));
        }
    }

    /// `insertAtMention(rel)`, guarded the same way (CC 2.1.347).
    fn pick_at(&mut self, token: &str, caret: usize) {
        let spliced = self
            .picker
            .at_query
            .as_deref()
            .and_then(|q| mention::insert_at_mention(&self.value, caret, q, token));
        let picked = spliced.is_some();
        if let Some((next, at)) = spliced {
            self.set_value(next, at);
        }
        self.picker.at_query = None;
        self.picker.at_open_start = None;
        self.sync_menus();
        // PromptInput.tsx:1945.
        if picked {
            self.focus_request = true;
        }
    }

    /// `insertEmojiShortcode(name)`: nothing for a name with no emoji.
    fn pick_emoji(&mut self, name: &str, caret: usize) {
        let Some((next, at)) = emoji::insert_emoji_shortcode(&self.value, caret, name) else {
            return;
        };
        self.set_value(next, at);
        self.picker.emoji_query = None;
        self.sync_menus();
        self.focus_request = true;
    }

    /// A row's `onMouseEnter`: it becomes the highlight. Not in the
    /// argument menu, where Enter runs an arrowed row: a pointer resting
    /// there must not choose one.
    pub fn menu_hover(&mut self, index: usize) {
        if let Some(m) = self.at_menu.as_mut() {
            m.hi = index;
        } else if let Some(m) = self.emoji_menu.as_mut() {
            m.hi = index;
        } else if self.slash_arg_menu.is_some() {
        } else if let Some(m) = self.slash_menu.as_mut() {
            m.hi = index;
        }
    }

    /// A row's `onMouseDown` (`onSelect(row)`); `caret` is the editor's
    /// selection start.
    pub fn menu_pick(&mut self, index: usize, caret: usize) -> Vec<Out> {
        let mut out = Vec::new();
        match self.menu() {
            Some(Menu::At(m)) => {
                if let Some(item) = m.rows.get(index) {
                    self.pick_at(&mention::item_token(item), caret);
                }
            }
            Some(Menu::Emoji(m)) => {
                if let Some((name, _)) = m.rows.get(index) {
                    self.pick_emoji(name, caret);
                }
            }
            Some(Menu::SlashArg(m)) => {
                if let Some(opt) = m.rows.get(index) {
                    self.pick_slash_arg(&opt.value, false, &mut out);
                }
            }
            Some(Menu::Slash(m)) => {
                if let Some(row) = m.rows.get(index) {
                    let name = row.suggestion.name.clone();
                    self.pick_slash(&name, caret);
                }
            }
            None => {}
        }
        self.commit_into(&mut out);
        out
    }
}

#[cfg(test)]
mod tests;
