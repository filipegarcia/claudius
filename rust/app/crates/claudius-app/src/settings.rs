//! The Settings page (U13, U29): the user, project and local settings that
//! `app/settings/page.tsx` reads and writes, over claudius-settings'
//! `SettingsData`, for the active workspace (`useActiveCwd()`, page.tsx:65:
//! the shell tells the page, and a switch re-reads the scopes). Boolean
//! settings toggle in place; string settings edit in place and apply on
//! Enter; Save sends only the keys that changed (U33, CC 2.1.323). The
//! "Search settings" box filters the sections (`search_view`), the SDK
//! catalog sections follow "Chat" (`catalog_view`), and "Backup & restore"
//! imports through the import's dialog (`backup_view`). The header's
//! Refresh, "Raw JSON" ⇄ "Form" and Save are `raw_view` (U29a); "Other"'s
//! rows, their × and the add-key row are `other_view` (U29b). The page's
//! `<select>`s are `claudius-select`'s (`select_view`, U37a). "Self-update"
//! is claudius-updater's card over the app's updater (U19f).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use claudius_a11y::{
    A11yExt as _, FocusScroll as _, Live, Message, Messages as _, Pressable as _, Role, scroll,
};
use claudius_chat::view::{PROMPT_LEADING, PROMPT_LEADING_2XL, REPLY_LEADING, REPLY_LEADING_2XL};
use claudius_core::output_styles::{BUILT_IN as OUTPUT_STYLES, built_in};
use claudius_gpui_theme::resize::ResizeY;
use claudius_gpui_theme::tracking::{TRACKING_WIDE, tracked};
use claudius_gpui_theme::{ThemeName, density};
use claudius_settings::catalog;
use claudius_settings::other::NewKeyType;
use claudius_settings::save::{Baselines, SavePlan};
use claudius_settings::search::{MemoryRows, ModelUiRows, Visibility};
use claudius_settings::{
    Scope, ScopedSettings, SettingsData, auto_memory, chat, model_picker, override_note,
};
use futures::FutureExt as _;
use gpui_kit::assets::IconName;
use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::input::TextareaState;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Div, DragMoveEvent, Entity, FontWeight, HighlightStyle,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, ScrollHandle, SharedString,
    Stateful, StatefulInteractiveElement as _, Styled as _, StyledText, Subscription, Window, div,
    point, px,
};
use serde_json::Value;

// The thresholds the offer itself uses, as ResumeFromSummarySection.tsx imports
// resume-from-summary.ts's (U09s).
use crate::chat_banners::{RESUME_SUMMARY_MIN_IDLE_MINUTES, RESUME_SUMMARY_MIN_TOKENS};
use crate::ui::{Colors, icon, tooltip};
use hash_scroll::Anchor;

/// The catalog section `/settings#mcp` names (page.tsx:881).
const MCP_SECTION: &str = "MCP";

mod backup_view;
mod catalog_view;
mod hash_scroll;
pub(crate) use catalog_view::tint;
mod other_view;
mod raw_view;
mod search_view;
mod select_view;
mod shortcuts_card;
mod text_box;

use text_box::TextBox;

/// What the page asks of the shell.
#[derive(Clone, Debug, PartialEq)]
pub enum SettingsEvent {
    /// "Web app theme": the app switches to this palette.
    Theme(ThemeName),
    /// "Previews": the app stores the choice (`claudius.showPreviews`).
    ShowPreviews(bool),
    /// "Open in editor": the app stores the editor id (`claudius.editor`).
    Editor(&'static str),
    /// The import's directory picker: the macOS folders the user let it read.
    Acked(Vec<String>),
    /// "Link target": the app stores `external` or `in-app` (`claudius.linkTarget`).
    LinkTarget(&'static str),
    /// "Session goal prompt": whether the empty goal prompt shows (`claudius.goalBannerHidden`).
    GoalBanner(bool),
    /// The Layout section's "Tab placement" (`setPlacement`).
    TabPlacement(crate::tabs::TabPlacement),
    /// The Layout section's "Show the Activity panel" (`setCollapsed(!shown)`).
    ActivityPanelShown(bool),
    /// "Resume from summary": whether the offer shows (`claudius.resumeFromSummaryEnabled`).
    ResumeSummary(bool),
    /// "Context-window warning": the threshold, 0..=100 (`claudius.contextWarningPct`).
    ContextPct(u8),
    /// "Rate-limit warnings": the threshold, 0..=100 (`claudius.rateLimitWarningPct`).
    RateLimitPct(u8),
    /// "Chat size": the column (rem) and text (px) overrides, both at once;
    /// `None` is automatic ("Auto": both).
    ChatSize { col: Option<f32>, text: Option<f32> },
    /// "Chat size": the column alone, in rem (`setColRem`).
    ChatCol(f32),
    /// "Chat size": the body text alone, in px (`setTextPx`).
    ChatText(f32),
    /// "Chat size": toggle full-width column (`claudius.chatColRem = "full"`).
    ChatColFull(bool),
    /// "App shortcuts": a change to the keymap's overrides (`claudius.shortcuts.v1`).
    Shortcut(crate::shortcuts::Edit),
    /// A link to another page (the shortcuts card's `/keybindings`).
    Navigate(&'static str),
    /// "File permissions (macOS)" → "Open permissions setup": the shell
    /// opens the priming modal (U18f).
    OpenFilePermissions,
}

/// The React `CHAT_SIZE_BOUNDS`.
pub(crate) const CHAT_COL_MIN: f32 = 36.0;
pub(crate) const CHAT_COL_MAX: f32 = 400.0;
pub(crate) const CHAT_TEXT_MIN: f32 = 13.0;
pub(crate) const CHAT_TEXT_MAX: f32 = 48.0;
/// The two chat-size sliders.
struct ChatSliders {
    col: Entity<SliderState>,
    text: Entity<SliderState>,
    _subscriptions: Vec<Subscription>,
}

/// The React section's fallbacks while automatic.
const CHAT_COL_AUTO_SHOWN: f32 = 60.0;
const CHAT_TEXT_AUTO_SHOWN: f32 = 17.0;

/// The React `RATE_LIMIT_WARNING_PRESETS`: (value, label, description).
const RATE_LIMIT_PRESETS: [(u8, &str, &str); 5] = [
    (0, "Always", "Show every rate-limit event the SDK fires."),
    (
        50,
        "Halfway",
        "Heads-up once you've burned through half the window.",
    ),
    (
        75,
        "Most-spent",
        "Wait until you're three-quarters through.",
    ),
    (90, "About to hit", "Only when you're close to the wall."),
    (
        100,
        "Hard stop only",
        "Hide warnings entirely; only show on rejection.",
    ),
];

/// The React default rate-limit threshold (`DEFAULT_PCT`).
const RATE_LIMIT_DEFAULT_PCT: u8 = 50;

/// The React `CONTEXT_WARNING_PRESETS`: (value, label, description).
const CONTEXT_PRESETS: [(u8, &str, &str); 5] = [
    (75, "Early", "Heads-up with plenty of headroom left."),
    (
        80,
        "Comfortable",
        "Warn once most of the room before auto-compact is used.",
    ),
    (
        90,
        "Recommended",
        "Nudge to compact before auto-compaction kicks in.",
    ),
    (
        95,
        "Last call",
        "Only when auto-compact (or a full window) is moments away.",
    ),
    (
        100,
        "Never",
        "Hide the soft nudge; still warns if the window is actually exceeded.",
    ),
];

/// ContextWarningSection.tsx's paragraph.
const CONTEXT_WARNING_BLURB: &str = "Controls when the context banner appears in chat, with a one-click Compact button. The percentage counts toward the point where auto-compact runs (on 1M models that can be near 400K), or toward the full window when auto-compact is off. Stored in this app.";

/// The React default threshold (`DEFAULT_PCT`).
const CONTEXT_DEFAULT_PCT: u8 = 90;

/// What a custom threshold's box sets: `parseInt` of its text within 0..=100,
/// `default` when that is no number (an emptied box).
pub fn threshold_pct(text: &str, default: u8) -> u8 {
    let n = claudius_agent::js::parse_int(text);
    if n.is_nan() {
        default
    } else {
        n.clamp(0., 100.) as u8
    }
}

/// The React `clamp`: a threshold kept to 0..=100.
pub fn clamp_context_pct(n: i64) -> u8 {
    n.clamp(0, 100) as u8
}

/// `formatSessionAge`: "45m", "2h", "2h 5m", "3d", "3d 4h".
pub fn format_session_age(minutes: f64) -> String {
    if !minutes.is_finite() || minutes < 0.0 {
        return "0m".to_owned();
    }
    if minutes < 60.0 {
        return format!("{}m", minutes.floor() as u64);
    }
    let hours = (minutes / 60.0).floor() as u64;
    if hours < 24 {
        let m = (minutes % 60.0).floor() as u64;
        return if m == 0 {
            format!("{hours}h")
        } else {
            format!("{hours}h {m}m")
        };
    }
    let days = hours / 24;
    let h = hours % 24;
    if h == 0 {
        format!("{days}d")
    } else {
        format!("{days}d {h}h")
    }
}

/// `formatTokenCount`: "950", "140k", "1.2M".
pub fn format_token_count(n: f64) -> String {
    if !n.is_finite() || n < 0.0 {
        return "0".to_owned();
    }
    if n.round() < 1_000.0 {
        return format!("{}", n.round() as u64);
    }
    let k = (n / 1_000.0).round() as u64;
    if k < 1_000 {
        return format!("{k}k");
    }
    format!("{}M", (n / 100_000.0).round() / 10.0)
}

/// The React page's `LINK_TARGETS`: (id, label, description).
const LINK_TARGETS: [(&str, &str, &str); 2] = [
    (
        "external",
        "Default browser",
        "Open links in your system browser (Safari, Chrome, Firefox, …).",
    ),
    (
        "in-app",
        "In-app viewer",
        "Open links in a sandboxed window inside Claudius — handy when you want to keep the chat side-by-side.",
    ),
];

/// The editor ids, for checking what the store holds.
pub const EDITOR_IDS: [&str; 6] = ["vscode", "cursor", "windsurf", "zed", "jetbrains", "system"];

/// The React page's `EDITORS`: (id, label, hint).
const EDITORS: [(&str, &str, &str); 6] = [
    ("vscode", "VS Code", "vscode://file/<path>:<line>"),
    ("cursor", "Cursor", "cursor://file/<path>:<line>"),
    ("windsurf", "Windsurf", "windsurf://file/<path>:<line>"),
    ("zed", "Zed", "zed://file/<path>:<line>"),
    (
        "jetbrains",
        "JetBrains",
        "jetbrains://idea/navigate/reference?path=<path>&line=<line>",
    ),
    ("system", "System default", "file://<path>"),
];

/// The React page's `SDK_THEMES`.
/// `LayoutSection.tsx`'s `PLACEMENTS`: each option's description.
const TAB_PLACEMENTS: [(crate::tabs::TabPlacement, &str); 3] = [
    (
        crate::tabs::TabPlacement::Top,
        "Horizontal strip above the chat. Scroll it sideways when it overflows.",
    ),
    (
        crate::tabs::TabPlacement::Left,
        "Vertical column between the side nav and the chat.",
    ),
    (
        crate::tabs::TabPlacement::Right,
        "Vertical column on the right, next to the activity panel.",
    ),
];

const SDK_THEMES: [&str; 6] = [
    "auto",
    "dark",
    "light",
    "dark-daltonized",
    "light-daltonized",
    "ansi",
];

/// The switches that are on unless the file says `false` (Chat and Plugins).
const DEFAULT_ON_KEYS: [&str; 7] = [
    "promptSuggestionEnabled",
    "emojiCompletionEnabled",
    "spellcheckEnabled",
    "showMessageTimestamps",
    "sessionRecapEnabled",
    "syncClaudeAiPlugins",
    "syncClaudeAiSkills",
];

/// The React page's `THEMES` previews: (background, accent), `THEMES` order.
const THEME_PREVIEWS: [(&str, &str); 7] = [
    ("#0b0b0c", "#d97757"),
    ("#fafafa", "#c0531a"),
    ("#070914", "#8b9bff"),
    ("#f6f1e7", "#7c4a2a"),
    ("#000000", "#f5a524"),
    ("#fafaf7", "#b45309"),
    ("#14092b", "#ff6ad5"),
];

/// One scope's answer: its settings, or the message the page shows.
type Loaded = (Scope, Result<Value, String>);

/// What an editor's text becomes when it applies: the text, read by the field's
/// commit ("Other"'s JSON values edit in their own text boxes, U29b).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EditKind {
    Text,
}

/// A setting's editor, and the subscription that keeps it alive.
pub(crate) struct TextEditor {
    input: Entity<InputState>,
    /// The text the draft has already taken: what the box was filled with,
    /// then each text applied. While the box still holds it there is
    /// nothing to apply, so a value the box can't show whole (a glob with a
    /// comma, a line break, another type) stays as it is (GF770). `None`
    /// for a box that never writes the draft itself ("Other"'s add row).
    seed: Option<String>,
    /// The draft's text when the box was filled; `None` once the box wrote
    /// the draft itself, until the next draw. Another text there came from
    /// elsewhere (GF270).
    filled: Option<String>,
    /// It holds an edit the draft hasn't taken yet.
    pending: bool,
    _subscription: Subscription,
}

/// The Environment add row's KEY and value (`EnvEditor`'s `k` and `v`,
/// page.tsx:1010-1011), and the subscription that redraws "Add" as the KEY
/// is typed. One for the page, not per scope: `EnvEditor` isn't keyed, so
/// its text lives while the section is mounted (U21p13h).
struct EnvAddRow {
    key: Entity<InputState>,
    value: Entity<InputState>,
    _subscription: Subscription,
}

pub struct SettingsScreen {
    data: Arc<dyn SettingsData>,
    cwd: String,
    theme: ThemeName,
    loaded: Vec<Loaded>,
    editors: HashMap<(Scope, String), TextEditor>,
    /// The Form's draft, per scope (the React page's `draft`): what the
    /// form shows over the file as read, and what Save writes. It holds an
    /// unsaved edit while the scope is [`Self::is_dirty`], and stays as
    /// edited once a save lands or sends nothing (U21p13c) until a read
    /// re-seeds it. Only the scope tab showing has one: a switch re-seeds
    /// the tab left and the tab shown (U21p13f, [`Self::show_scope`]).
    drafts: HashMap<Scope, Value>,
    /// The scope tab showing.
    active: Scope,
    /// Each scope's whole file as a multi-line editor (the React page's
    /// "Raw JSON"), made the first time the page shows that scope.
    raw: HashMap<Scope, Entity<TextareaState>>,
    /// Why the last save didn't land, shown above the cards until a later
    /// save lands (`saveError`, useSettings.ts:19-22): an edit, a save that
    /// sends nothing, a read or a Refresh leave it.
    notice: Option<String>,
    /// Each scope's file as the last good read reported it (`scopes[].path`,
    /// useSettings.ts:8): what a failed save names (`fileFor`), the scope
    /// bar shows and the override notes name (U21p13b). A failed read or a
    /// workspace switch keeps them until a read lands.
    paths: HashMap<Scope, String>,
    /// The palette the app is on, outlined in "Web app theme" (`None` when the
    /// app follows the system).
    current_theme: Option<ThemeName>,
    /// "Previews": whether file previews show (the app's stored choice).
    show_previews: bool,
    /// "Open in editor": the editor id the app stores (`vscode` by default).
    editor: String,
    /// "Link target": `external` or `in-app` (`external` by default).
    link_target: String,
    /// "Session goal prompt": whether the empty goal prompt shows.
    goal_banner_shown: bool,
    tab_placement: crate::tabs::TabPlacement,
    /// "Layout": whether the right-hand Activity panel is expanded.
    activity_panel_shown: bool,
    /// "Resume from summary": whether the offer shows (on by default).
    resume_summary_shown: bool,
    /// "Context-window warning": the threshold (90 by default).
    context_pct: u8,
    /// "Rate-limit warnings": the threshold (50 by default).
    rate_limit_pct: u8,
    /// "Chat size": the column in rem, `None` while automatic or full.
    chat_col: Option<f32>,
    /// "Chat size": whether the column fills the pane (`--chat-col: 100%`).
    chat_col_full: bool,
    /// "Chat size": the body text in px, `None` while automatic.
    chat_text: Option<f32>,
    /// The window's width in px, for the column slider's ceiling and Fit.
    viewport_px: f32,
    /// The two sliders and the subscriptions that keep them alive.
    chat_sliders: Option<ChatSliders>,
    /// "Chat size": the preview pane as last drawn, which Fit measures
    /// (`previewPaneRef`).
    preview_pane: ScrollHandle,
    /// "Backup": the pasted bundle text for an import.
    import_editor: Option<Entity<TextareaState>>,
    /// The custom thresholds' texts must be refreshed on the next render.
    threshold_text_stale: bool,
    /// "App shortcuts": the overrides shown and the press-to-record widget.
    keymap: shortcuts_card::Recorder,
    /// Each scope's file as read when its draft was seeded, refreshed after
    /// each successful save: what Save diffs against (U33).
    baselines: Baselines,
    /// "Search settings": its box, and the query it holds.
    search: Option<(Entity<InputState>, Subscription)>,
    query: String,
    /// The Raw JSON editor's refusal, under that scope's editor.
    raw_error: Option<(Scope, String)>,
    /// "Backup & restore": the import's state and its dialog.
    import: backup_view::ImportState,
    /// The server's folders, for the import's picker, and the macOS ones the
    /// user let a picker read.
    folders: Option<Arc<dyn claudius_workspaces_ui::WorkspacesData>>,
    acked: Vec<String>,
    /// "Backup & restore": the export's outcome.
    backup_notice: Option<String>,
    /// The backup is being fetched or written: its button is off.
    exporting: bool,
    /// Where it is saved instead of `~/Downloads` (tests).
    downloads: Option<std::path::PathBuf>,
    /// The advisor field's `/api/models` probe: `(authoritative, fableAccess)`.
    advisor_access: (bool, bool),
    /// "Raw JSON" ⇄ "Form" (U29a, page.tsx:69): while set, the active
    /// scope's file shows as one text box in place of the form sections.
    show_raw: bool,
    /// The Raw JSON boxes' subscriptions: typing marks the scope dirty.
    raw_subscriptions: HashMap<Scope, Subscription>,
    /// The scopes with an unsaved edit (the page's `dirty`, page.tsx:89):
    /// an edit of the Form's draft or typing in Raw JSON (page.tsx:189,
    /// :593) sets it; a re-seed (:139), a scope-tab switch (U21p13f), a
    /// workspace switch for Project and Local (U21p13g) or a save that
    /// lands or sends nothing (:173) clears it, the save only while the
    /// draft and the Raw JSON text are still the ones it saved (U21p13e).
    /// A save in flight leaves it (U21p13c).
    dirty: HashSet<Scope>,
    /// Each scope's draft's version, bumped each time an edit replaces the
    /// draft or a re-seed or switch drops it: how a save that lands tells
    /// whether the draft is still the one it saved (the TS compares the
    /// draft object's identity, `update` making a new one on each edit,
    /// U21p13e). Never reset, so a version is never reused.
    draft_versions: HashMap<Scope, u64>,
    /// The scopes a Refresh asked to re-seed even over an unsaved edit
    /// (`forceReseed`, page.tsx:84); an edit there drops the ask.
    force_reseed: HashSet<Scope>,
    /// Reads in flight: the header's "loading…" (`useSettings().loading`).
    reads_in_flight: usize,
    /// The newest read's number: an older one's answer is dropped (the
    /// effect's `controller.abort()`, useSettings.ts:46).
    read_seq: u64,
    /// The page's visits (its mounts, GF146): what a request started on an
    /// earlier one answers isn't this one's.
    visit: u64,
    /// The last read's failure, in the header until a read lands
    /// (`useSettings().error`).
    read_error: Option<String>,
    /// Saves in flight: Save reads "Saving…" and is disabled (page.tsx:321).
    saves_in_flight: usize,
    /// "Other" (U29b): the JSON rows' text boxes and their parse errors.
    json_rows: HashMap<(Scope, String), other_view::JsonRow>,
    /// "Other": the add row's type, per scope ("string" until picked).
    new_key_types: HashMap<Scope, NewKeyType>,
    /// The Environment add row while the section is mounted: the form
    /// showing and the search keeping it (`sEnv`, page.tsx:862). A
    /// re-seed, a scope-tab switch or a workspace switch leaves its text
    /// (`EnvEditor` isn't keyed); Raw JSON or a search that hides the
    /// section drops it (U21p13h).
    env_add: Option<EnvAddRow>,
    /// U29c: whether the page is the route showing (the shell says).
    shown: bool,
    /// U29c: whether the advisor field drew on the last frame: it probes
    /// `/api/models` each time it appears (the React field's mount).
    advisor_mounted: bool,
    /// U29c: the newest probe's number; an older answer is dropped.
    advisor_probe: u64,
    /// U37a: the page's `<select>`s drawn on the last frame, and the one
    /// whose list is open.
    selects: std::cell::RefCell<select_view::Selects>,
    select_open: Option<(Scope, String)>,
    /// U19f: "Self-update", claudius-updater's card (`ElectronUpdaterSettings`)
    /// over the app's updater once the shell gives it one, and the
    /// subscription that passes its "Open updater" on.
    updater_card: (Entity<claudius_updater::UpdaterCard>, Subscription),
    /// The page's scroll handle, refreshed from `scroll::area_handle` on render
    /// so shell-level screenshot harnesses can scroll to off-screen cards (U29a1).
    scroll: Option<ScrollHandle>,
    /// U30: `#self-update` (the `/updater` redirect) scrolls to the card.
    hash_scroll: hash_scroll::HashScroll,
}

impl gpui_kit::EventEmitter<SettingsEvent> for SettingsScreen {}

impl SettingsScreen {
    /// Starts reading the three scopes for the workspace at `cwd`.
    pub fn new(data: Arc<dyn SettingsData>, cwd: String, cx: &mut Context<Self>) -> Self {
        let mut screen = SettingsScreen {
            data,
            cwd,
            theme: ThemeName::Dark,
            loaded: Vec::new(),
            editors: HashMap::new(),
            drafts: HashMap::new(),
            active: Scope::User,
            raw: HashMap::new(),
            notice: None,
            paths: HashMap::new(),
            current_theme: None,
            show_previews: true,
            editor: "vscode".to_owned(),
            link_target: "external".to_owned(),
            goal_banner_shown: true,
            tab_placement: crate::tabs::TabPlacement::Top,
            activity_panel_shown: true,
            resume_summary_shown: true,
            context_pct: CONTEXT_DEFAULT_PCT,
            rate_limit_pct: RATE_LIMIT_DEFAULT_PCT,
            chat_col: None,
            chat_col_full: false,
            chat_text: None,
            viewport_px: 1440.0,
            chat_sliders: None,
            preview_pane: ScrollHandle::new(),
            import_editor: None,
            threshold_text_stale: false,
            keymap: shortcuts_card::Recorder::new(cx),
            baselines: Baselines::default(),
            search: None,
            query: String::new(),
            raw_error: None,
            import: backup_view::ImportState::default(),
            folders: None,
            acked: Vec::new(),
            backup_notice: None,
            exporting: false,
            downloads: None,
            advisor_access: (false, false),
            show_raw: false,
            raw_subscriptions: HashMap::new(),
            dirty: HashSet::new(),
            draft_versions: HashMap::new(),
            force_reseed: HashSet::new(),
            reads_in_flight: 0,
            read_seq: 0,
            visit: 0,
            read_error: None,
            saves_in_flight: 0,
            json_rows: HashMap::new(),
            new_key_types: HashMap::new(),
            env_add: None,
            shown: true,
            advisor_mounted: false,
            advisor_probe: 0,
            selects: Default::default(),
            select_open: None,
            updater_card: updater_card(cx),
            scroll: None,
            hash_scroll: Default::default(),
        };
        screen.reload(cx);
        screen
    }

    /// Scrolls the settings page to the bottom of its scroll area, if rendered
    /// (used by shell-level screenshot harnesses, U29a1).
    pub fn scroll_to_bottom(&self) {
        if let Some(scroll) = &self.scroll {
            let max = scroll.max_offset();
            scroll.set_offset(point(px(0.), -max.y));
        }
    }

    /// The workspace the page reads (`useActiveCwd()`).
    pub fn cwd(&self) -> &str {
        &self.cwd
    }

    /// The active workspace changed (`useActiveCwd()` re-renders the page
    /// and `useSettings` refetches): the project and local files are
    /// another workspace's, so their drafts, baselines, editors and Raw
    /// JSON boxes go, with what "Other" and the auto-compact field hold
    /// (the TS re-seeds a Project or Local tab and bumps `seedGen`,
    /// U21p13g), and every scope is read again. The user file is the same
    /// one, so an edit in progress there stays.
    pub fn set_cwd(&mut self, cwd: String, cx: &mut Context<Self>) {
        if self.cwd == cwd {
            return;
        }
        self.cwd = cwd;
        for scope in [Scope::Project, Scope::Local] {
            self.drop_edit(scope);
            self.baselines.forget(scope);
            self.loaded.retain(|(s, _)| *s != scope);
        }
        if !self.scope_available(self.active) {
            self.show_scope(Scope::User, cx);
        }
        self.reload(cx);
        cx.notify();
    }

    /// Whether `scope` has a file to read and save: Project and Local need
    /// a workspace (GF362).
    pub fn scope_available(&self, scope: Scope) -> bool {
        scope == Scope::User || !self.cwd.is_empty()
    }

    /// The query in the search box (`""` when cleared).
    pub fn query(&self) -> &str {
        &self.query
    }

    /// What the page shows for its query (desktop: the link-target and
    /// file-permissions sections are in). Raw JSON mode ignores the query
    /// (page.tsx:184).
    pub fn visibility(&self) -> Visibility {
        claudius_settings::search::visibility(&self.query, self.show_raw, true)
    }

    /// The Backup section's line after a cancelled import.
    pub fn backup_notice(&self) -> Option<&str> {
        self.backup_notice.as_deref()
    }

    /// The import's progress, while its dialog is open.
    pub fn import_progress(&self) -> Option<&claudius_settings::import::ImportProgress> {
        self.import.progress.as_ref()
    }

    /// `scope`'s baseline: what its next save diffs against.
    pub fn baseline(&self, scope: Scope) -> Option<&Value> {
        self.baselines.get(scope)
    }

    /// `scope`'s draft, when it has one: an unsaved edit while
    /// [`Self::is_dirty`], else kept as edited after a save (U21p13c).
    pub fn draft(&self, scope: Scope) -> Option<&Value> {
        self.drafts.get(&scope)
    }

    /// The scope tab showing.
    pub fn active_scope(&self) -> Scope {
        self.active
    }

    /// `scope`'s Raw JSON editor, once the page has read that scope.
    pub fn raw_editor(&self, scope: Scope) -> Option<Entity<TextareaState>> {
        self.raw.get(&scope).cloned()
    }

    /// The Raw JSON editor's refusal for `scope`, while it shows.
    pub fn raw_error(&self, scope: Scope) -> Option<&str> {
        self.raw_error
            .as_ref()
            .filter(|(s, _)| *s == scope)
            .map(|(_, e)| e.as_str())
    }

    /// The last save's failure, while it shows.
    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    /// Shows `scope`'s tab (`setScope`, page.tsx:363). Another tab re-seeds
    /// the page whatever it holds (`scopeChanged`, :132-141, U21p13f): the
    /// draft belongs to the scope left, so its unsaved edit, in the form or
    /// typed in Raw JSON, is gone, and coming back shows the file as read.
    /// The tab shown starts from its file as last read: draft, baseline,
    /// Raw JSON text and editors (the "Other" and auto-compact ones are
    /// keyed by scope and `seedGen`, :852, :898), with `dirty`, a Refresh's
    /// pending re-seed and the Raw JSON refusal cleared. The mode, the
    /// query, a save in flight, the save-error strip (`useSettings`' state)
    /// and the Environment add row's text (`EnvEditor` isn't keyed, :864)
    /// stay. The tab already showing changes nothing (React keeps the same
    /// state).
    pub fn show_scope(&mut self, scope: Scope, cx: &mut Context<Self>) {
        if self.active == scope || !self.scope_available(scope) {
            return;
        }
        let left = std::mem::replace(&mut self.active, scope);
        for s in [left, scope] {
            self.drop_edit(s);
            match self.settings_of(s) {
                Some(value) => self.baselines.read(s, &value, false),
                // `active?.settings ?? {}`: a scope not read yet.
                None => self.baselines.forget(s),
            }
        }
        self.raw_error = None;
        cx.notify();
    }

    /// Drops `scope`'s draft and everything made from it: `dirty`, a
    /// pending Refresh's re-seed, its editors and Raw JSON box (made again,
    /// from the file, on the next frame), the refusal under that box,
    /// "Other"'s JSON rows and its add row's type: what the TS's re-seed
    /// sets, and its `seedGen` remounts (U21p13m). The baseline is the
    /// caller's.
    fn drop_edit(&mut self, scope: Scope) {
        self.force_reseed.remove(&scope);
        self.drafts.remove(&scope);
        self.bump_draft_version(scope);
        self.dirty.remove(&scope);
        self.drop_editors(scope, "");
        self.drop_raw(scope);
        self.json_rows.retain(|(s, _), _| *s != scope);
        self.new_key_types.remove(&scope);
    }

    /// `scope`'s draft's version (see `draft_versions`).
    fn draft_version(&self, scope: Scope) -> u64 {
        self.draft_versions.get(&scope).copied().unwrap_or(0)
    }

    /// `scope`'s draft was replaced or dropped.
    fn bump_draft_version(&mut self, scope: Scope) {
        *self.draft_versions.entry(scope).or_default() += 1;
    }

    /// The text in `scope`'s Raw JSON box, when it has one (the page's
    /// `rawDraft`).
    fn raw_text_of(&self, scope: Scope, cx: &Context<Self>) -> Option<String> {
        self.raw
            .get(&scope)
            .map(|input| input.read(cx).value().to_string())
    }

    /// Drops what "Other" holds of its own for `scope` (`JsonRow`'s text,
    /// error and height, `AddKeyRow`'s name and type): what an unmount of
    /// `<OtherEditor>` loses. Its number and text rows keep their boxes:
    /// the TS rows hold no text of their own (each keystroke is the
    /// draft's), so a remount shows what was typed.
    fn unmount_other(&mut self, scope: Scope) {
        self.json_rows.retain(|(s, _), _| *s != scope);
        self.new_key_types.remove(&scope);
        self.drop_editor(scope, other_view::NEW_KEY);
    }

    /// Drops the auto-compact field's inputs for `scope` (`rawTop`,
    /// `newModel`, `newWindow` and each per-model row's `raw`): what an
    /// unmount of `AutoCompactWindowCatalogField` loses.
    fn unmount_auto_compact(&mut self, scope: Scope) {
        self.drop_editors(scope, "acw:");
    }

    /// The advisor field's probe (U29c: each time the field appears, as
    /// the React field's effect runs on each mount, page.tsx:2608). Only
    /// the newest probe's answer counts (the effect's `cancelled`).
    fn probe_advisor(&mut self, cx: &mut Context<Self>) {
        self.advisor_probe += 1;
        let probe = self.advisor_probe;
        let fut = self.data.advisor_access();
        cx.spawn(async move |this, cx| {
            // A failed probe offers no Fable row (page.tsx:2625).
            let access = fut.await.unwrap_or((false, false));
            this.update(cx, |this, cx| {
                if this.advisor_probe == probe && this.advisor_access != access {
                    this.advisor_access = access;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Drops `scope`'s editors whose key starts with `prefix` (made again,
    /// from the draft, on the next frame).
    pub(crate) fn drop_editors(&mut self, scope: Scope, prefix: &str) {
        self.editors
            .retain(|(s, k), _| !(*s == scope && k.starts_with(prefix)));
    }

    /// Drops one editor.
    pub(crate) fn drop_editor(&mut self, scope: Scope, key: &str) {
        self.editors.remove(&(scope, key.to_owned()));
    }

    /// The palette the app is on (`None` when it follows the system).
    pub fn set_current_theme(&mut self, theme: Option<ThemeName>, cx: &mut Context<Self>) {
        if self.current_theme != theme {
            self.current_theme = theme;
            cx.notify();
        }
    }

    /// The stored chat size (pushed on every shell sync).
    pub fn set_chat_size(&mut self, col: Option<f32>, text: Option<f32>, cx: &mut Context<Self>) {
        if self.chat_col != col || self.chat_text != text {
            self.chat_col = col;
            self.chat_text = text;
            cx.notify();
        }
    }

    /// Whether the chat column is set to fill the pane (`"full"`).
    pub fn set_chat_col_full(&mut self, full: bool, cx: &mut Context<Self>) {
        if self.chat_col_full != full {
            self.chat_col_full = full;
            cx.notify();
        }
    }

    /// Whether the chat column is currently in full-width mode.
    pub fn chat_col_full(&self) -> bool {
        self.chat_col_full
    }

    /// The Chat size sliders' states (`(column_rem, text_px)`), once drawn.
    pub fn chat_sliders(&self) -> Option<(Entity<SliderState>, Entity<SliderState>)> {
        self.chat_sliders
            .as_ref()
            .map(|s| (s.col.clone(), s.text.clone()))
    }

    /// The stored rate-limit threshold (pushed on every shell sync).
    pub fn set_rate_limit_pct(&mut self, pct: u8, cx: &mut Context<Self>) {
        if self.rate_limit_pct != pct {
            self.rate_limit_pct = pct;
            self.threshold_text_stale = true;
            cx.notify();
        }
    }

    /// The stored context threshold (pushed on every shell sync).
    pub fn set_context_pct(&mut self, pct: u8, cx: &mut Context<Self>) {
        if self.context_pct != pct {
            self.context_pct = pct;
            self.threshold_text_stale = true;
            cx.notify();
        }
    }

    /// The stored resume-offer choice (pushed on every shell sync).
    pub fn set_resume_summary_shown(&mut self, shown: bool, cx: &mut Context<Self>) {
        if self.resume_summary_shown != shown {
            self.resume_summary_shown = shown;
            cx.notify();
        }
    }

    /// The stored goal-prompt choice (pushed on every shell sync).
    pub fn set_goal_banner_shown(&mut self, shown: bool, cx: &mut Context<Self>) {
        if self.goal_banner_shown != shown {
            self.goal_banner_shown = shown;
            cx.notify();
        }
    }

    /// The stored tab placement (pushed on every shell sync).
    pub fn set_tab_placement(
        &mut self,
        placement: crate::tabs::TabPlacement,
        cx: &mut Context<Self>,
    ) {
        if self.tab_placement != placement {
            self.tab_placement = placement;
            cx.notify();
        }
    }

    /// Whether the Activity panel is expanded (pushed on every shell sync).
    pub fn set_activity_panel_shown(&mut self, shown: bool, cx: &mut Context<Self>) {
        if self.activity_panel_shown != shown {
            self.activity_panel_shown = shown;
            cx.notify();
        }
    }

    /// The stored link target (pushed on every shell sync).
    pub fn set_link_target(&mut self, target: String, cx: &mut Context<Self>) {
        if self.link_target != target {
            self.link_target = target;
            cx.notify();
        }
    }

    /// The stored editor id (pushed on every shell sync).
    pub fn set_editor(&mut self, editor: String, cx: &mut Context<Self>) {
        if self.editor != editor {
            self.editor = editor;
            cx.notify();
        }
    }

    /// The stored "Previews" choice (pushed on every shell sync).
    pub fn set_show_previews(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.show_previews != on {
            self.show_previews = on;
            cx.notify();
        }
    }

    /// The folders of the server the app is on.
    pub(crate) fn set_folders(
        &mut self,
        data: Option<Arc<dyn claudius_workspaces_ui::WorkspacesData>>,
        acked: Vec<String>,
    ) {
        (self.folders, self.acked) = (data, acked);
    }

    /// The page follows the shell's theme (pushed on every shell sync).
    pub fn set_theme(&mut self, theme: ThemeName, cx: &mut Context<Self>) {
        self.updater_card
            .0
            .update(cx, |card, cx| card.set_theme(theme, cx));
        if self.theme != theme {
            self.theme = theme;
            cx.notify();
        }
    }

    /// U19f: the app's updater, which "Self-update" shows and drives (a
    /// no-op when it already does).
    pub fn set_updater(
        &mut self,
        updater: Entity<claudius_updater::Updater>,
        cx: &mut Context<Self>,
    ) {
        self.updater_card
            .0
            .update(cx, |card, cx| card.set_updater(updater, cx));
    }

    /// U19f: the "Self-update" card.
    pub fn updater_card(&self) -> &Entity<claudius_updater::UpdaterCard> {
        &self.updater_card.0
    }

    /// Reads the three scopes with one request (`useSettings`' fetch of
    /// `GET /api/settings/full`, useSettings.ts:25-47).
    fn reload(&mut self, cx: &mut Context<Self>) {
        let cwd = self.cwd.clone();
        // Without a workspace there is no project: asked for one with no
        // cwd, the route would answer its own process's folder, `/` for an
        // app opened from Finder (GF362). The user file is all there is.
        let fut = if cwd.is_empty() {
            let user = self.data.settings(Scope::User, "");
            async move {
                user.await.map(|settings| {
                    vec![ScopedSettings {
                        scope: Scope::User,
                        path: None,
                        settings,
                    }]
                })
            }
            .boxed()
        } else {
            self.data.scopes(&cwd)
        };
        self.reads_in_flight += 1;
        self.read_seq += 1;
        let seq = self.read_seq;
        cx.spawn(async move |this, cx| {
            let reply = fut.await;
            this.update(cx, |this, cx| {
                this.reads_in_flight = this.reads_in_flight.saturating_sub(1);
                // A read for a workspace the page has left is stale, and
                // so is one a newer read followed.
                if this.cwd == cwd && this.read_seq == seq {
                    this.scopes_landed(reply);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The read's answer (useSettings.ts:35-43): the scopes and their paths
    /// replace the last ones and the error clears; a failure is the
    /// header's error, and the page keeps what it shows.
    fn scopes_landed(&mut self, reply: Result<Vec<ScopedSettings>, String>) {
        let scopes = match reply {
            Ok(scopes) => scopes,
            Err(message) => {
                self.read_error = Some(message);
                return;
            }
        };
        self.read_error = None;
        self.paths = scopes
            .iter()
            .filter_map(|s| s.path.clone().map(|path| (s.scope, path)))
            .collect();
        for scoped in scopes {
            self.read_landed(scoped.scope, scoped.settings);
        }
    }

    /// A read of `scope` landed (page.tsx:115). A file that differs from
    /// the last one read re-seeds the scope (its draft, baseline, editors
    /// and Raw JSON text, and clears `dirty`) unless an edit is in progress
    /// that no Refresh asked to drop; a save in flight changes none of that
    /// (U21p13c). The baseline changes only with a re-seed (page.tsx:136),
    /// so a read that doesn't re-seed keeps the one a save set (:172).
    /// A read that doesn't re-seed leaves everything else too: "Other" and
    /// the auto-compact field are keyed by the re-seeds (`seedGen`,
    /// :852, :898), so their unsaved text stays (U21p13m).
    fn read_landed(&mut self, scope: Scope, value: Value) {
        let before = self.settings_of(scope);
        let dirty = self.is_dirty(scope);
        let forced = self.force_reseed.contains(&scope);
        let reseed = claudius_settings::header::reseeds(before.as_ref(), &value, dirty, forced);
        if reseed {
            self.drop_edit(scope);
        }
        // `Baselines::read` keeps the baseline while told the scope is
        // being edited; here, while the read doesn't re-seed. A scope read
        // for the first time gets one either way.
        self.baselines.read(scope, &value, !reseed);
        self.apply(scope, Ok(value));
    }

    /// Whether `scope` has an unsaved edit: the Form's draft edited, a box
    /// holding text the draft hasn't taken yet, or
    /// Raw JSON typed in since it was seeded or last saved (the page's
    /// `dirty`).
    pub fn is_dirty(&self, scope: Scope) -> bool {
        self.dirty.contains(&scope)
            || self
                .editors
                .iter()
                .any(|((s, _), editor)| *s == scope && editor.pending)
    }

    /// The settings files with an unsaved edit, by path.
    pub fn unsaved(&self) -> Vec<String> {
        let dirty = Scope::ALL.into_iter().filter(|s| self.is_dirty(*s));
        let name = |s| self.paths.get(&s).cloned();
        dirty
            .map(|s| name(s).unwrap_or_else(|| "Settings".to_owned()))
            .collect()
    }

    /// Drops `scope`'s Raw JSON box (made again, from the file, on the next
    /// frame) and its refusal.
    fn drop_raw(&mut self, scope: Scope) {
        self.raw.remove(&scope);
        self.raw_subscriptions.remove(&scope);
        if self.raw_error.as_ref().is_some_and(|(s, _)| *s == scope) {
            self.raw_error = None;
        }
    }

    /// Saves backups in `dir` instead of `~/Downloads`.
    pub fn set_downloads_dir(&mut self, dir: std::path::PathBuf) {
        self.downloads = Some(dir);
    }

    /// "Download bundle": fetches the backup and saves it under
    /// `~/Downloads`, off the UI thread (GF877).
    pub fn export_backup(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.exporting, true) {
            return;
        }
        self.backup_notice = None;
        let fut = self.data.export_bundle();
        let visit = self.visit;
        let dir = self.downloads.clone();
        cx.spawn(async move |this, cx| {
            let notice = match fut.await {
                Ok(bytes) => {
                    let saved = cx.background_spawn(async move { save_backup(dir, &bytes) });
                    match saved.await {
                        Ok(name) => format!("Saved {name} to Downloads."),
                        Err(message) => format!("Could not save the backup: {message}"),
                    }
                }
                Err(message) => format!("Could not export the backup: {message}"),
            };
            this.update(cx, |this, cx| {
                this.exporting = false;
                if this.visit == visit {
                    this.backup_notice = Some(notice);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Saves `next` as `scope`'s file (`onSave`, page.tsx:144-178): the
    /// Form's draft, or the Raw JSON text in Raw JSON mode. Only the keys
    /// that differ from the baseline are sent (U33), the Form's without its
    /// blank model-picker rows (`dropBlankModelPickerRows`, :165).
    ///
    /// The page keeps the draft, the typed Raw JSON and `dirty` until the
    /// save lands (U21p13c): a read meanwhile re-seeds only as any read
    /// does (a Refresh's forced one drops the edit for good). A save with
    /// nothing to send counts as saved at once (useSettings.ts:67). One that
    /// lands or sends nothing makes what it sent the baseline and leaves the
    /// draft as edited (:171-174); it clears `dirty` only while the draft
    /// and the Raw JSON text are the ones it saved, so an edit made while it
    /// was in flight stays unsaved and its read-back doesn't re-seed over it
    /// (U21p13e). That is the saved scope's, whichever tab shows by then
    /// (the TS applies it only while the saved tab still shows, U21p13j),
    /// and for Project or Local only while the page reads the workspace it
    /// saved to. One that lands also clears the strip and reads the scopes
    /// back (useSettings.ts:88-94), whichever workspace shows. A failed one
    /// only says why (U21p13a, :69-87): nothing else changes and nothing is
    /// read.
    fn save(&mut self, scope: Scope, next: Value, cx: &mut Context<Self>) {
        if !self.scope_available(scope) {
            return;
        }
        if self.raw_error.as_ref().is_some_and(|(s, _)| *s == scope) {
            self.raw_error = None;
        }
        let next = if self.show_raw {
            next
        } else {
            model_picker::drop_blank_model_picker_rows(&next)
        };
        let SavePlan::Patch(patch) = self.baselines.plan(scope, &next) else {
            self.baselines.saved(scope, &next);
            self.dirty.remove(&scope);
            cx.notify();
            return;
        };
        // `fileFor(scope)` (useSettings.ts:63), from the scopes as read when
        // the save started.
        let file =
            claudius_settings::data::file_for(scope, self.paths.get(&scope).map(String::as_str));
        let fut = self.data.save_patch(scope, &self.cwd, patch);
        let cwd = self.cwd.clone();
        // What the page holds as the save starts (U21p13e).
        let version = self.draft_version(scope);
        let raw = self.raw_text_of(scope, cx);
        let visit = self.visit;
        self.saves_in_flight += 1;
        cx.spawn(async move |this, cx| {
            let reply = fut.await;
            this.update(cx, |this, cx| {
                this.saves_in_flight = this.saves_in_flight.saturating_sub(1);
                // useSettings.ts:69-88: the strip is the route's `error` as
                // is (it names the file), else a message naming `file`; only
                // a save that lands clears it.
                // The page left meanwhile: only the files changed (GF146).
                let same_visit = this.visit == visit;
                if same_visit {
                    this.notice = reply.as_ref().err().map(|f| f.message(&file));
                }
                cx.notify();
                if reply.is_err() {
                    return;
                }
                // The project and local files of a workspace the page has
                // left are gone from it (`set_cwd`); the user file is the
                // same one from every workspace.
                if same_visit && (this.cwd == cwd || scope == Scope::User) {
                    this.baselines.saved(scope, &next);
                    if this.draft_version(scope) == version && this.raw_text_of(scope, cx) == raw {
                        this.dirty.remove(&scope);
                    }
                }
                this.reload(cx);
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// What `scope` shows: its draft, else the file as read.
    fn draft_of(&self, scope: Scope) -> Option<Value> {
        self.drafts
            .get(&scope)
            .cloned()
            .or_else(|| self.settings_of(scope))
    }

    /// Replaces `scope`'s draft; nothing is written until Save. A fresh
    /// edit supersedes a Refresh whose read never differed (page.tsx:174).
    fn edit(&mut self, scope: Scope, next: Value, cx: &mut Context<Self>) {
        self.drafts.insert(scope, next);
        self.bump_draft_version(scope);
        self.dirty.insert(scope);
        self.force_reseed.remove(&scope);
        cx.notify();
    }

    /// Whether `scope` was read. Until then the page draws its sections
    /// empty (`active?.settings ?? {}`) and none of them can be edited, so
    /// nothing is saved over a file nobody could read (GF268).
    fn is_read(&self, scope: Scope) -> bool {
        self.settings_of(scope).is_some()
    }

    /// The box `key` of `scope`'s form was typed in. Text its field takes is
    /// an unsaved edit (Save writes the boxes first, [`Self::apply_boxes`];
    /// GF233); text it doesn't take, or back as it was, is none.
    fn box_typed(&mut self, scope: Scope, key: &str, cx: &mut Context<Self>) {
        let id = (scope, key.to_owned());
        if self.is_read(scope)
            && let Some(editor) = self.editors.get(&id)
        {
            let text = editor.input.read(cx).value().to_string();
            let pending = editor.seed.as_ref().is_some_and(|seed| *seed != text)
                && self.box_takes(scope, key, &text);
            if let Some(editor) = self.editors.get_mut(&id) {
                editor.pending = pending;
            }
            if pending {
                self.bump_draft_version(scope);
                self.force_reseed.remove(&scope);
            }
        }
        cx.notify();
    }

    /// Whether the field of the box `key` takes `text`: a number field
    /// ignores what isn't one.
    fn box_takes(&self, scope: Scope, key: &str, text: &str) -> bool {
        if let Some(takes) = catalog_view::takes(key, text) {
            return takes;
        }
        let Some(draft) = self.draft_of(scope) else {
            return false;
        };
        match key.strip_prefix("other:") {
            Some(name) if draft.get(name).is_some_and(Value::is_number) => {
                claudius_settings::other::number_row_value(text).is_some()
            }
            _ => key != "statusLine.refreshInterval" || set_status_refresh(&draft, text).is_some(),
        }
    }

    /// Puts what the box `key` holds into the draft, unless the draft has
    /// it already: on Enter, when the box loses focus, and before anything
    /// that reads or rearranges the draft.
    fn apply_box(&mut self, scope: Scope, key: &str, cx: &mut Context<Self>) {
        let id = (scope, key.to_owned());
        let Some(editor) = self.editors.get(&id) else {
            return;
        };
        let input = editor.input.read(cx);
        let text = input.value().to_string();
        // A disabled box (`TextBox::input_or_disabled`) commits nothing, as
        // the TS's disabled `<input>` takes no input (T07b2d6h).
        if editor.seed.as_ref().is_none_or(|seed| *seed == text)
            || input.presentation().is_disabled()
        {
            return;
        }
        if let Some(editor) = self.editors.get_mut(&id) {
            editor.pending = false;
        }
        let version = self.draft_version(scope);
        self.commit_text(scope, key, &text, cx);
        // Text the field refused (not a number, a name already taken) is
        // still to apply.
        if (is_threshold(key) || self.draft_version(scope) != version)
            && let Some(editor) = self.editors.get_mut(&id)
        {
            // What the draft makes of a status line's text (trimmed, a plain
            // number) is what its box shows.
            editor.filled = key.starts_with("statusLine.").then(|| text.clone());
            editor.seed = Some(text);
        }
    }

    /// [`Self::apply_box`] for `scope`'s boxes whose key starts with
    /// `prefix`.
    fn apply_boxes(&mut self, scope: Scope, prefix: &str, cx: &mut Context<Self>) {
        let mut keys: Vec<String> = self
            .editors
            .keys()
            .filter(|(s, k)| *s == scope && k.starts_with(prefix))
            .map(|(_, k)| k.clone())
            .collect();
        keys.sort();
        for key in keys {
            self.apply_box(scope, &key, cx);
        }
    }

    /// Sets the string `key` of `scope`'s draft to `text`.
    fn commit_text(&mut self, scope: Scope, key: &str, text: &str, cx: &mut Context<Self>) {
        if self.commit_catalog_text(scope, key, text, cx)
            || self.commit_other_text(scope, key, text, cx)
        {
            return;
        }
        if is_threshold(key) {
            // The threshold is an app preference, not part of the file. The
            // box then shows what was stored, also when that didn't change.
            self.threshold_text_stale = true;
            cx.emit(if key == "rateLimitWarning.custom" {
                SettingsEvent::RateLimitPct(threshold_pct(text, RATE_LIMIT_DEFAULT_PCT))
            } else {
                SettingsEvent::ContextPct(threshold_pct(text, CONTEXT_DEFAULT_PCT))
            });
            cx.notify();
            return;
        }
        let next = self.draft_of(scope).and_then(|s| match key {
            "statusLine.command" => set_status_command(&s, text),
            "statusLine.refreshInterval" => set_status_refresh(&s, text),
            "claudeMdExcludes" => set_list(&s, key, text),
            key if key.starts_with("worktree.") => {
                set_worktree_list(&s, &key["worktree.".len()..], text)
            }
            key if key.starts_with("env.") => set_env(&s, &key["env.".len()..], text),
            // `text || undefined`, whatever the key held.
            _ => catalog::update_key(&s, key, catalog::string_value(text)),
        });
        if let Some(next) = next {
            self.edit(scope, next, cx);
        }
    }

    /// Removes an environment variable from the draft.
    fn commit_env_remove(&mut self, scope: Scope, name: &str, cx: &mut Context<Self>) {
        if let Some(next) = self.draft_of(scope).and_then(|s| remove_env(&s, name)) {
            self.edit(scope, next, cx);
            // What its box holds goes with it.
            self.drop_editor(scope, &format!("env.{name}"));
        }
    }

    /// "Add" (page.tsx:1053-1060): the KEY, trimmed as JS trims, set to the
    /// value as typed, then both boxes empty. Nothing for a blank KEY.
    fn commit_env_add(&mut self, scope: Scope, window: &mut Window, cx: &mut Context<Self>) {
        let Some((key, value)) = self
            .env_add
            .as_ref()
            .map(|row| (row.key.clone(), row.value.clone()))
        else {
            return;
        };
        let name = claudius_agent::js::trim(&key.read(cx).value()).to_owned();
        if name.is_empty() || !self.is_read(scope) {
            return;
        }
        let text = value.read(cx).value().to_string();
        if let Some(next) = self.draft_of(scope).and_then(|s| set_env(&s, &name, &text)) {
            self.edit(scope, next, cx);
            // A row of that name shows the new value.
            self.drop_editor(scope, &format!("env.{name}"));
        }
        for input in [key, value] {
            input.update(cx, |s, cx| s.set_value(String::new(), window, cx));
        }
    }

    /// Makes the Environment add row when the section mounts (`mounted`:
    /// the form showing and the search keeping the section) and drops it,
    /// text and all, when it unmounts. Neither box has an Enter handler
    /// (page.tsx:1039-1050); "Add" follows the KEY as it's typed.
    fn ensure_env_add(&mut self, mounted: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !mounted {
            self.env_add = None;
            return;
        }
        if self.env_add.is_some() {
            return;
        }
        // page.tsx:1042, :1048: the placeholders, which are also the two
        // fields' names (they have no label).
        let key = cx.new(|cx| InputState::new(window, cx).placeholder("KEY"));
        let value = cx.new(|cx| InputState::new(window, cx).placeholder("value"));
        let subscription = cx.subscribe(&key, |_, _, ev: &InputEvent, cx| {
            if let InputEvent::Change = ev {
                cx.notify();
            }
        });
        self.env_add = Some(EnvAddRow {
            key,
            value,
            _subscription: subscription,
        });
    }

    /// The Environment add row's KEY and value boxes, while the section is
    /// mounted.
    pub fn env_add_inputs(&self) -> Option<(Entity<InputState>, Entity<InputState>)> {
        self.env_add
            .as_ref()
            .map(|row| (row.key.clone(), row.value.clone()))
    }

    /// The text box `key` of `scope` (a catalog box's `catalog-input-<key>`
    /// key, `"model"`, `"env.<name>"`, `"other:<key>"`, …), once made.
    pub fn text_input(&self, scope: Scope, key: &str) -> Option<Entity<InputState>> {
        self.editors
            .get(&(scope, key.to_owned()))
            .map(|e| e.input.clone())
    }

    /// All loaded scopes' settings (excluding failed reads).
    fn loaded_scope_values(&self) -> Vec<(Scope, &Value)> {
        self.loaded
            .iter()
            .filter_map(|(s, r)| r.as_ref().ok().map(|v| (*s, v)))
            .collect()
    }

    /// CC 2.1.327 — precedence note when a higher-precedence scope also sets
    /// `key` to a scalar, naming that scope's file as the read reported it
    /// (`settingOverriddenBy(key, scope, settings.scopes)`, page.tsx:104;
    /// U21p13b). A source that reports no path gets the route's default
    /// (`default_scope_path`).
    pub(super) fn override_note_text(&self, scope: Scope, key: &str) -> Option<String> {
        let paths: Vec<(Scope, String, &Value)> = self
            .loaded
            .iter()
            .filter_map(|(s, r)| {
                let path = self
                    .paths
                    .get(s)
                    .cloned()
                    .unwrap_or_else(|| override_note::default_scope_path(*s, &self.cwd));
                r.as_ref().ok().map(|v| (*s, path, v))
            })
            .collect();
        let scopes: Vec<override_note::ScopeSettings<'_>> = paths
            .iter()
            .map(|(s, p, v)| override_note::ScopeSettings {
                scope: *s,
                path: p.as_str(),
                settings: v,
            })
            .collect();
        override_note::setting_overridden_by(key, scope, &scopes)
            .map(|o| override_note::setting_override_note(&o))
    }

    /// Turns a Memory flag on or off in the draft.
    fn commit_flag(&mut self, scope: Scope, key: &str, on: bool, cx: &mut Context<Self>) {
        let next = self.draft_of(scope).and_then(|s| {
            if key == "autoMemoryEnabled" {
                let scope_values = self.loaded_scope_values();
                let inherited = auto_memory::effective_auto_memory(scope, &scope_values, None);
                let val = auto_memory::auto_memory_value_for(on, inherited);
                catalog::update_key(&s, key, val)
            } else if DEFAULT_ON_KEYS.contains(&key) {
                set_default_on(&s, key, on)
            } else if key == "queueDispatchMode" {
                set_asap(&s, key, on)
            } else if key == "autoDreamEnabled" {
                next_auto_dream(&s)
            } else {
                set_flag(&s, key, on)
            }
        });
        if let Some(next) = next {
            self.edit(scope, next, cx);
        }
    }

    /// Picks an option of a Model & UI select (`None` is "(unset)").
    fn commit_choice(
        &mut self,
        scope: Scope,
        key: &str,
        choice: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        if let Some(next) = self
            .draft_of(scope)
            .and_then(|s| set_choice(&s, key, choice))
        {
            self.edit(scope, next, cx);
        }
    }

    /// Saves the file from its raw editor (page.tsx:135): the text must be
    /// JSON (`JSON.parse`'s message otherwise) and an object ("Settings must
    /// be a JSON object"), else nothing is saved and the refusal shows under
    /// the editor. The Form's draft is left as it is; the read-back
    /// re-seeds it, and the form's fields, from what was saved.
    pub fn save_raw(&mut self, scope: Scope, cx: &mut Context<Self>) {
        let Some(input) = self.raw.get(&scope).cloned() else {
            return;
        };
        let text = input.read(cx).value().to_string();
        match claudius_settings::save::parse_raw(&text) {
            Ok(value) => self.save(scope, value, cx),
            Err(message) => {
                self.raw_error = Some((scope, message));
                cx.notify();
            }
        }
    }

    /// `scope`'s file as last read (not the draft; a save shows once its
    /// read-back lands, U21p13c); `None` until it loaded (a failed read
    /// keeps the last one).
    pub fn saved(&self, scope: Scope) -> Option<&Value> {
        self.loaded
            .iter()
            .find(|(s, _)| *s == scope)
            .and_then(|(_, r)| r.as_ref().ok())
    }

    /// Sets `key` of `scope`'s draft to `value` and saves it (a toggle,
    /// then Save).
    pub fn save_setting(&mut self, scope: Scope, key: &str, value: Value, cx: &mut Context<Self>) {
        if let Some(next) = self.draft_of(scope).and_then(|s| set_key(&s, key, value)) {
            self.edit(scope, next.clone(), cx);
            self.save(scope, next, cx);
        }
    }

    fn settings_of(&self, scope: Scope) -> Option<Value> {
        self.loaded
            .iter()
            .find(|(s, _)| *s == scope)
            .and_then(|(_, r)| r.as_ref().ok().cloned())
    }

    /// Keeps the scopes in `Scope::ALL` order, one answer per scope.
    fn apply(&mut self, scope: Scope, reply: Result<Value, String>) {
        self.loaded.retain(|(s, _)| *s != scope);
        self.loaded.push((scope, reply));
        self.loaded
            .sort_by_key(|(s, _)| Scope::ALL.iter().position(|x| x == s));
    }

    /// The editor of a string setting, made the first time the page shows it.
    fn editor_for(
        &mut self,
        scope: Scope,
        key: &str,
        kind: EditKind,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        self.editor_with(scope, key, kind, text, None, window, cx)
    }

    /// [`Self::editor_for`] with a placeholder. Typing in a box makes the
    /// scope dirty; its text goes into the draft on Enter, when the box
    /// loses focus and with Save ([`Self::apply_box`]).
    #[allow(clippy::too_many_arguments)]
    fn editor_with(
        &mut self,
        scope: Scope,
        key: &str,
        kind: EditKind,
        text: &str,
        placeholder: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        if let Some(editor) = self.editors.get_mut(&(scope, key.to_owned())) {
            let input = editor.input.clone();
            let moved = editor.filled.replace(text.to_owned());
            let moved = moved.is_some_and(|was| was != text);
            // Nothing typed waits in it: it shows what the draft holds now.
            if moved && editor.seed.as_deref() == Some(input.read(cx).value().as_ref()) {
                input.update(cx, |s, cx| s.set_value(text.to_owned(), window, cx));
                editor.seed = Some(input.read(cx).value().to_string());
            }
            return input;
        }
        let placeholder = placeholder.map(str::to_owned);
        let input = cx.new(|cx| {
            let state = InputState::new(window, cx);
            match placeholder {
                Some(p) => state.placeholder(p),
                None => state,
            }
        });
        input.update(cx, |s, cx| s.set_value(text.to_owned(), window, cx));
        let owned_key = key.to_owned();
        let subscription =
            cx.subscribe(
                &input,
                move |this: &mut Self, _, ev: &InputEvent, cx| match ev {
                    InputEvent::PressEnter { .. } | InputEvent::Blur => match kind {
                        EditKind::Text => this.apply_box(scope, &owned_key, cx),
                    },
                    // The auto-compact add row's notes follow its text; it is
                    // no edit until "+".
                    InputEvent::Change if owned_key.starts_with("acw:new-") => cx.notify(),
                    // The thresholds are the app's, not the file's.
                    InputEvent::Change if !is_threshold(&owned_key) => {
                        this.box_typed(scope, &owned_key, cx)
                    }
                    _ => {}
                },
            );
        // As the box holds it: a single-line box has no line breaks.
        let seed = Some(input.read(cx).value().to_string());
        self.editors.insert(
            (scope, key.to_owned()),
            TextEditor {
                input: input.clone(),
                seed,
                filled: Some(text.to_owned()),
                pending: false,
                _subscription: subscription,
            },
        );
        input
    }
}

/// The custom threshold boxes, which set an app preference.
fn is_threshold(key: &str) -> bool {
    matches!(key, "rateLimitWarning.custom" | "contextWarning.custom")
}

/// The object with its boolean `key` flipped; `None` when `key` isn't a
/// boolean of an object.
pub fn flip_bool(settings: &Value, key: &str) -> Option<Value> {
    let mut next = settings.as_object()?.clone();
    let flipped = !next.get(key)?.as_bool()?;
    next.insert(key.to_owned(), Value::Bool(flipped));
    Some(Value::Object(next))
}

/// The object with `key` set to `value`; `None` when `settings` isn't an object.
pub fn set_key(settings: &Value, key: &str, value: Value) -> Option<Value> {
    let mut next = settings.as_object()?.clone();
    next.insert(key.to_owned(), value);
    Some(Value::Object(next))
}

/// What the editor's text means as a setting value.
pub fn parse_json_edit(text: &str) -> Result<Value, String> {
    let text = text.trim();
    serde_json::from_str(text).or_else(|e| {
        // What only `JSON.parse` reads: half an emoji, `1e400`.
        claudius_core::js_string::parse(text).map_err(|_| format!("not valid JSON ({e})"))
    })
}

/// The object with `key` set to the choice, or removed for "(unset)".
pub fn set_choice(settings: &Value, key: &str, choice: Option<&str>) -> Option<Value> {
    let mut next = settings.as_object()?.clone();
    match choice {
        Some(value) => next.insert(key.to_owned(), Value::String(value.to_owned())),
        None => next.shift_remove(key),
    };
    Some(Value::Object(next))
}

/// The status line's command, trimmed: an empty text removes the whole
/// `statusLine`.
pub fn set_status_command(settings: &Value, text: &str) -> Option<Value> {
    let mut next = settings.as_object()?.clone();
    let text = claudius_agent::js::trim(text);
    if text.is_empty() {
        next.shift_remove("statusLine");
    } else {
        let mut line = next
            .get("statusLine")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        line.insert("type".to_owned(), Value::String("command".to_owned()));
        line.insert("command".to_owned(), Value::String(text.to_owned()));
        next.insert("statusLine".to_owned(), Value::Object(line));
    }
    Some(Value::Object(next))
}

/// The status line's refresh interval in seconds. Only with a status line
/// set; empty text removes the interval, and a non-number is refused.
pub fn set_status_refresh(settings: &Value, text: &str) -> Option<Value> {
    let mut next = settings.as_object()?.clone();
    let mut line = next.get("statusLine")?.as_object()?.clone();
    let text = claudius_agent::js::trim(text);
    if text.is_empty() {
        line.shift_remove("refreshInterval");
    } else {
        let seconds = claudius_agent::js::to_number(text);
        if !seconds.is_finite() || seconds < 0.0 {
            return None;
        }
        line.insert("refreshInterval".to_owned(), claudius_core::js_num(seconds));
    }
    next.insert("statusLine".to_owned(), Value::Object(line));
    Some(Value::Object(next))
}

/// A flag set to `true`, or removed when off (the React page writes
/// `true` or `undefined`).
pub fn set_flag(settings: &Value, key: &str, on: bool) -> Option<Value> {
    let mut next = settings.as_object()?.clone();
    if on {
        next.insert(key.to_owned(), Value::Bool(true));
    } else {
        next.shift_remove(key);
    }
    Some(Value::Object(next))
}

/// The next state of `autoDreamEnabled` (GF228): not set, on, off, and not
/// set again. Claude Code decides while it isn't set, so off has to be
/// written; the React page deletes the key instead.
pub fn next_auto_dream(settings: &Value) -> Option<Value> {
    let mut next = settings.as_object()?.clone();
    match next.get("autoDreamEnabled").and_then(Value::as_bool) {
        None => next.insert("autoDreamEnabled".into(), Value::Bool(true)),
        Some(true) => next.insert("autoDreamEnabled".into(), Value::Bool(false)),
        Some(false) => next.shift_remove("autoDreamEnabled"),
    };
    Some(Value::Object(next))
}

/// A switch that is on unless the file says `false`: on removes the key,
/// off writes `false` (the React page's `b ? undefined : false`).
pub fn set_default_on(settings: &Value, key: &str, on: bool) -> Option<Value> {
    let mut next = settings.as_object()?.clone();
    if on {
        next.shift_remove(key);
    } else {
        next.insert(key.to_owned(), Value::Bool(false));
    }
    Some(Value::Object(next))
}

/// The queue dispatch mode: on writes `"asap"`, off removes the key.
pub fn set_asap(settings: &Value, key: &str, on: bool) -> Option<Value> {
    let mut next = settings.as_object()?.clone();
    if on {
        next.insert(key.to_owned(), Value::String("asap".to_owned()));
    } else {
        next.shift_remove(key);
    }
    Some(Value::Object(next))
}

/// `env` with `name` set to `value`; an empty `env` is removed, as the React
/// page writes `undefined`.
pub fn set_env(settings: &Value, name: &str, value: &str) -> Option<Value> {
    let mut next = settings.as_object()?.clone();
    let mut env = next
        .get("env")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    env.insert(name.to_owned(), Value::String(value.to_owned()));
    next.insert("env".to_owned(), Value::Object(env));
    Some(Value::Object(next))
}

/// `env` without `name`; an empty `env` is removed.
pub fn remove_env(settings: &Value, name: &str) -> Option<Value> {
    let mut next = settings.as_object()?.clone();
    let mut env = next.get("env")?.as_object()?.clone();
    env.shift_remove(name);
    if env.is_empty() {
        next.shift_remove("env");
    } else {
        next.insert("env".to_owned(), Value::Object(env));
    }
    Some(Value::Object(next))
}

/// One list field of the `worktree` object: an empty list removes the field,
/// and an empty object removes `worktree` (React's `nextWorktree`).
pub fn set_worktree_list(settings: &Value, field: &str, text: &str) -> Option<Value> {
    let mut next = settings.as_object()?.clone();
    let mut worktree = next
        .get("worktree")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let items: Vec<Value> = text
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| Value::String(s.to_owned()))
        .collect();
    if items.is_empty() {
        worktree.shift_remove(field);
    } else {
        worktree.insert(field.to_owned(), Value::Array(items));
    }
    if worktree.is_empty() {
        next.shift_remove("worktree");
    } else {
        next.insert("worktree".to_owned(), Value::Object(worktree));
    }
    Some(Value::Object(next))
}

/// A comma-separated list as an array of trimmed, non-empty items; an empty
/// list removes the key.
pub fn set_list(settings: &Value, key: &str, text: &str) -> Option<Value> {
    let mut next = settings.as_object()?.clone();
    let items: Vec<Value> = text
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| Value::String(s.to_owned()))
        .collect();
    if items.is_empty() {
        next.shift_remove(key);
    } else {
        next.insert(key.to_owned(), Value::Array(items));
    }
    Some(Value::Object(next))
}

/// The object with its string `key` set to `text`; `None` when `key` isn't
/// a string of an object.
pub fn set_string(settings: &Value, key: &str, text: &str) -> Option<Value> {
    let mut next = settings.as_object()?.clone();
    next.get(key)?.as_str()?;
    next.insert(key.to_owned(), Value::String(text.to_owned()));
    Some(Value::Object(next))
}

fn scope_label(scope: Scope) -> &'static str {
    match scope {
        Scope::User => "User",
        Scope::Project => "Project",
        Scope::Local => "Local",
    }
}

impl Render for SettingsScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_raw_editors(window, cx);
        self.ensure_search(window, cx);
        self.prune_selects();
        let vis = self.visibility();
        // `EnvEditor` mounts with the form and the search's `sEnv`
        // (page.tsx:862), whatever the scope's read: the TS form shows
        // `{}` while it loads.
        self.ensure_env_add(!self.show_raw && vis.env, window, cx);

        let c = Colors::of(self.theme);
        // The page owns its scroll container so Tab's focus scrolls off-screen
        // controls and fields into view (U22k2d), while wheeling `#screen`
        // still lands on this full-size scroller.
        let page_scroll = scroll::area_handle("settings-scroll", window, cx);
        self.scroll = Some(page_scroll.clone());
        let hash_shown = match self.hash_due() {
            Some(Anchor::SelfUpdate) => vis.updater,
            Some(Anchor::RateLimit) => vis.rate_limit,
            // Raw JSON stands in for the catalog.
            Some(Anchor::Mcp) => {
                !self.show_raw && vis.catalog.iter().any(|(s, _)| *s == MCP_SECTION)
            }
            None => false,
        };
        self.scroll_to_hash(hash_shown, window);
        let wrap = |page: Div, cx: &mut Context<Self>| {
            div()
                .id("settings-scroll")
                .debug_selector(|| "settings-scroll".into())
                .size_full()
                .overflow_y_scroll()
                .scroll_focus_into_view(&page_scroll)
                // "Other" JSON rows' `resize-y` drag, wherever the pointer goes.
                .on_drag_move(cx.listener(|this, e: &DragMoveEvent<ResizeY>, _, cx| {
                    let y = f32::from(e.event.position.y);
                    if this.drag_other_json_resizer(y) {
                        cx.notify();
                    }
                }))
                .capture_any_mouse_up(cx.listener(|this, _, _, _| {
                    this.release_other_json_resizer();
                }))
                .child(page)
                // GF924: "Record" follows its shortcut's name.
                .a11y_texts()
        };
        let mut page = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(16.))
            .p(px(24.))
            .text_color(c.foreground)
            .child(self.header(&c, cx));
        if let Some(notice) = self.notice.clone() {
            page = page.child(
                div()
                    .id("settings-save-error")
                    .debug_selector(|| "settings-save-error".into())
                    .a11y_message(Message::Alert, Live::Assertive, notice.clone())
                    .flex()
                    .items_start()
                    .gap(px(8.))
                    .px(px(12.))
                    .py(px(8.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(catalog_view::tint("red-500", 0.3))
                    .bg(catalog_view::tint("red-500", 0.1))
                    .text_size(px(12.))
                    .text_color(Colors::step("red-300"))
                    .test_text(notice.clone())
                    .child(SharedString::from(notice)),
            );
        }
        page = page.child(self.scope_tabs(&c, cx));
        let scope = self.active;
        if vis.filtered() {
            page = page.child(self.filter_banner(&c, cx));
        }
        if let Some(dialog) = self.import_dialog(&c, window, cx) {
            page = page.child(dialog);
        }
        // `active?.settings ?? {}`: a scope not read (yet) draws every
        // section, empty; the header says "loading…" or why (GF268).
        let draft = self
            .draft_of(scope)
            .unwrap_or_else(|| Value::Object(Default::default()));
        // U29c: the advisor field probes `/api/models` each time it
        // appears: the page shown, the form showing (not Raw JSON) and the
        // search keeping it, as the React field's effect runs on each mount.
        let advisor_shown = self.shown
            && !self.show_raw
            && vis
                .catalog
                .iter()
                .any(|(_, metas)| metas.iter().any(|m| m.key == "advisorModel"));
        if advisor_shown && !self.advisor_mounted {
            self.probe_advisor(cx);
        }
        self.advisor_mounted = advisor_shown;
        // The text fields of "Model & UI" are editors like any other value.
        let model_text = draft
            .get("model")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let line = draft.get("statusLine");
        let command = line
            .and_then(|l| l.get("command"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let refresh = line
            .and_then(|l| l.get("refreshInterval"))
            .map(|v| claudius_agent::js::to_string(Some(v)))
            .unwrap_or_default();
        let directory = draft
            .get("autoMemoryDirectory")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let excludes = match draft.get("claudeMdExcludes") {
            Some(Value::Array(items)) => items
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", "),
            Some(Value::String(text)) => text.clone(),
            _ => String::new(),
        };
        // As the file has them.
        let env_values: Vec<(String, String)> = match draft.get("env") {
            Some(Value::Object(map)) => map
                .iter()
                .map(|(k, v)| {
                    (
                        k.clone(),
                        v.as_str().map_or_else(|| v.to_string(), str::to_owned),
                    )
                })
                .collect(),
            _ => Vec::new(),
        };
        for (name, value) in &env_values {
            self.editor_for(
                scope,
                &format!("env.{name}"),
                EditKind::Text,
                value,
                window,
                cx,
            );
        }
        let worktree_text = |field: &str| match draft.get("worktree").and_then(|w| w.get(field)) {
            Some(Value::Array(items)) => items
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", "),
            _ => String::new(),
        };
        let sparse = worktree_text("sparsePaths");
        let symlinks = worktree_text("symlinkDirectories");
        if std::mem::take(&mut self.threshold_text_stale) {
            for (key, pct) in [
                ("rateLimitWarning.custom", self.rate_limit_pct),
                ("contextWarning.custom", self.context_pct),
            ] {
                let text = pct.to_string();
                if let Some(editor) = self.editors.get_mut(&(self.active, key.to_owned()))
                    && editor.input.read(cx).value() != text
                {
                    editor.seed = Some(text.clone());
                    editor
                        .input
                        .update(cx, |s, cx| s.set_value(text, window, cx));
                }
            }
        }
        // page.tsx:579, :625, :647, :679, :700, :720, :734: each labelled
        // field keeps its TS placeholder alongside its `aria_label`.
        for (key, text, placeholder) in [
            (
                "rateLimitWarning.custom",
                self.rate_limit_pct.to_string(),
                None,
            ),
            ("contextWarning.custom", self.context_pct.to_string(), None),
            (
                "worktree.sparsePaths",
                sparse,
                Some("apps/web, packages/ui"),
            ),
            (
                "worktree.symlinkDirectories",
                symlinks,
                Some("node_modules, .cache, .bin"),
            ),
            ("model", model_text, Some("(unset — uses CLI default)")),
            (
                "statusLine.command",
                command,
                Some("/path/to/statusline.sh"),
            ),
            (
                "statusLine.refreshInterval",
                refresh,
                Some("(event-driven only)"),
            ),
            (
                "autoMemoryDirectory",
                directory,
                Some("~/.claude/projects/<sanitized-cwd>/memory/"),
            ),
            (
                "claudeMdExcludes",
                excludes,
                Some("**/secrets/**, vendor/**"),
            ),
        ] {
            self.editor_with(scope, key, EditKind::Text, &text, placeholder, window, cx);
        }
        // The form's catalog fields mount only with the form (page.tsx:587).
        let catalog_metas: Vec<&'static catalog::SettingMeta> = if self.show_raw {
            Vec::new()
        } else {
            vis.catalog
                .iter()
                .flat_map(|(_, metas)| metas.iter().copied())
                .collect()
        };
        // "Other" (`sOther`, page.tsx:893) and the auto-compact field (its
        // catalog row, :846) unmount when Raw JSON or a search hides them,
        // and what they hold of their own goes with them (U21p13k), as the
        // Environment add row's text does: shown again, they start from the
        // draft.
        if !catalog_metas.iter().any(|m| m.key == "autoCompactWindow") {
            self.unmount_auto_compact(scope);
        }
        self.catalog_editors(scope, &draft, &catalog_metas, window, cx);
        if vis.other && !self.show_raw {
            self.other_editors(scope, &draft, window, cx);
        } else {
            self.unmount_other(scope);
        }

        // The sections, in the React page's order, as the search keeps them.
        if vis.editor {
            page = page.child(self.editor_section(&c, cx));
        }
        if vis.theme {
            page = page.child(self.theme_section(&c, cx));
        }
        if vis.previews {
            page = page.child(self.previews_section(&c, cx));
        }
        if vis.chat_size {
            page = page.child(self.chat_size_section(&c, window, cx));
        }
        if vis.link_target {
            page = page.child(self.link_target_section(&c, cx));
        }
        if vis.updater {
            page = page.child(self.updater_section());
        }
        if vis.shortcuts {
            page = page.child(self.shortcuts_section(&c, cx));
        }
        if vis.rate_limit {
            let section = self.rate_limit_section(&c, cx);
            let section = section.debug_selector(|| "rate-limit-section".into());
            page = page.child(self.anchored(Anchor::RateLimit, section));
        }
        if vis.context {
            page = page.child(self.context_section(&c, cx));
        }
        if vis.resume_summary {
            page = page.child(self.resume_summary_section(&c, cx));
        }
        if vis.goal_banner {
            page = page.child(self.goal_banner_section(&c, cx));
        }
        if vis.layout {
            page = page.child(self.layout_section(&c, cx));
        }
        if self.import_editor.is_none() {
            self.import_editor = Some(cx.new(|cx| {
                // `spellCheck={false}` (BackupSection.tsx:204).
                TextareaState::new(window, cx)
                    .auto_grow(6, 12)
                    .placeholder(backup_view::PASTE_HINT)
                    .spellcheck(false)
            }));
        }
        if vis.backup {
            page = page.child(self.backup_section(&c, cx));
        }
        if vis.file_permissions {
            page = page.child(self.file_permissions_section(&c, cx));
        }
        if self.read_error.is_some() && !self.is_read(scope) {
            page = page.child(catalog_view::amber_note(
                "settings-unread",
                "The settings files couldn't be read, so the settings below show empty and can't be changed. Fix the file, then press Refresh.".to_owned(),
            ));
        }
        // Raw JSON mode: the active scope's file as text, in place of the
        // form's sections (page.tsx:550).
        if self.show_raw {
            return wrap(page.child(self.raw_section(&c)), cx);
        }
        if vis.model_ui.any() {
            page = page.child(self.model_ui_section(scope, &draft, vis.model_ui, &c, cx));
        }
        if vis.memory.any() {
            page = page.child(self.memory_section(scope, &draft, vis.memory, &c, cx));
        }
        if vis.worktree {
            page = page.child(self.worktree_section(scope, &c));
        }
        if vis.chat {
            page = page.child(self.chat_section(scope, &draft, &c, cx));
        }
        page = page.children(self.catalog_sections(scope, &draft, &vis.catalog, &c, cx));
        if vis.env {
            page = page.child(self.environment_section(scope, &env_values, &c, cx));
        }
        if vis.plugins {
            page = page.child(self.plugins_section(scope, &draft, &c, cx));
        }

        // "Other": the keys neither a section nor the catalog owns.
        if vis.other {
            page = page.child(self.other_section(scope, &draft, &c, cx));
        }
        if vis.no_matches() {
            page = page.child(
                div()
                    .debug_selector(|| "settings-no-matches".into())
                    .w(px(640.))
                    .max_w_full()
                    .py(px(40.))
                    .flex()
                    .justify_center()
                    .text_size(px(12.))
                    .text_color(c.muted)
                    .child(SharedString::from(format!(
                        "No settings match “{}”.",
                        self.query
                    ))),
            );
        }
        wrap(page, cx)
    }
}

/// A bordered card, as the React page's sections.
fn card_plain(c: &Colors) -> Div {
    div()
        .w(px(640.))
        .max_w_full()
        .p(px(16.))
        .rounded(px(8.))
        .border_1()
        .border_color(c.border)
        .bg(c.panel)
        .flex()
        .flex_col()
        .gap(px(10.))
}

/// A section's title and its React subtitle.
fn section_title(title: &str, subtitle: Option<&str>, c: &Colors) -> Div {
    let mut head = div().flex().flex_col().gap(px(2.)).child(
        div()
            .text_size(px(13.))
            .font_weight(FontWeight::SEMIBOLD)
            .child(SharedString::from(title.to_owned())),
    );
    if let Some(sub) = subtitle {
        head = head.child(
            div()
                .text_size(px(11.))
                .text_color(c.muted)
                .child(SharedString::from(sub.to_owned())),
        );
    }
    head
}

/// The chat size preview's texts (ChatSizeSection.tsx:279-340); `code` is
/// between backticks.
const PREVIEW_PROMPT: &str =
    "Can you walk me through how the chat reading column is sized on big screens?";
const PREVIEW_REPLY: &str = "The column width and base text size are driven by two CSS variables \u{2014} `--chat-col` and `--chat-text` \u{2014} which scale fluidly with viewport above 1536\u{a0}px. Anything you set here in Settings overrides the stylesheet rule for every chat.";
const PREVIEW_REPLY_2: &str =
    "Let me check the current rule and confirm the override path lands on the right element:";
const PREVIEW_TAIL: &str = "Confirmed \u{2014} the inline style on `<html>` beats the `@media` rule at every viewport, and removing the inline style restores the responsive default.";

/// A preview paragraph, its code on `--panel-2`.
fn preview_text(marked: &str, c: &Colors) -> StyledText {
    let mut text = String::new();
    let mut code = Vec::new();
    for (i, part) in marked.split('`').enumerate() {
        let at = text.len();
        text.push_str(part);
        if i % 2 == 1 {
            code.push((
                at..text.len(),
                HighlightStyle {
                    background_color: Some(c.panel_2),
                    ..HighlightStyle::default()
                },
            ));
        }
    }
    StyledText::new(text).with_highlights(code)
}

/// A preview tool call (`PreviewToolCall`).
fn preview_tool(name: &'static str, arg: &'static str, c: &Colors) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .rounded(px(8.))
        .border_1()
        .border_color(c.border)
        .bg(c.alpha(c.panel, 40.))
        .px(px(12.))
        .py(px(6.))
        .text_size(px(12.))
        .line_height(px(16.))
        .font_family(claudius_gpui_theme::fonts::MONO)
        .child(icon(IconName::ChevronRight, 14., c.foreground))
        .child(icon(IconName::Wrench, 14., c.accent))
        .child(name)
        .child(div().min_w_0().truncate().text_color(c.muted).child(arg))
        .child(
            div()
                .ml_auto()
                .flex_none()
                .size(px(6.))
                .rounded_full()
                .bg(Colors::step("emerald-400")),
        )
}

/// Writes the bundle as `claudius-backup-<UTC date>.json` (the route's name)
/// in `dir`, else `~/Downloads`, and returns the file name, which holds no
/// user input. A backup of that name stays: the new one gets a number, as a
/// browser's download does (GF246).
fn save_backup(dir: Option<std::path::PathBuf>, bytes: &[u8]) -> Result<String, String> {
    let dir = match dir {
        Some(dir) => dir,
        None => {
            let home = std::env::var_os("HOME").ok_or_else(|| "HOME is not set".to_owned())?;
            std::path::Path::new(&home).join("Downloads")
        }
    };
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let stem = format!("claudius-backup-{}", chrono::Utc::now().format("%Y-%m-%d"));
    crate::download::write_new(&dir, &stem, "json", bytes).map_err(|e| e.to_string())
}

/// One slider with its label, value and hint, as the React `SliderField`.
#[allow(clippy::too_many_arguments)]
fn chat_slider_field(
    label: &str,
    state: &Entity<SliderState>,
    value: f32,
    auto: bool,
    tag: Option<&str>,
    hint: &str,
    unit: &str,
    limits: (&str, &str),
    c: &Colors,
) -> Div {
    let aria_label = match tag {
        Some(t) => format!("{label} {t}"),
        None => format!("{label} {value:.0}{unit}"),
    };
    let readout: gpui_kit::AnyElement = if let Some(t) = tag {
        let sel = format!("chat-size-tag-{t}");
        div()
            .debug_selector(move || sel.clone())
            .rounded(px(4.))
            .px(px(6.))
            .py(px(1.))
            .bg(c.panel_2)
            .text_size(px(10.))
            .font_family(claudius_gpui_theme::fonts::MONO)
            .text_color(c.accent)
            .child(SharedString::from(t.to_uppercase()))
            .into_any_element()
    } else {
        // The value, then "auto" or the hint (ChatSizeSection.tsx:235-258).
        let text = SharedString::from(match (auto, hint) {
            (true, _) => format!("auto · {value:.0} {unit}"),
            (false, "") => format!("{value:.0} {unit}"),
            (false, hint) => format!("{value:.0} {unit} · {hint}"),
        });
        div()
            .font_family(claudius_gpui_theme::fonts::MONO)
            .text_size(px(11.))
            .text_color(c.muted)
            .test_text(text.clone())
            .child(text)
            .into_any_element()
    };
    let (min_label, max_label) = (
        SharedString::from(limits.0.to_owned()),
        SharedString::from(limits.1.to_owned()),
    );
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .flex_1()
        .min_w(px(220.))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(c.muted)
                        .child(tracked(label.to_uppercase(), TRACKING_WIDE)),
                )
                .child(readout),
        )
        // ChatSizeSection.tsx:262: `aria-label={tag ? `${label} ${tag}` : `${label} ${value}${unit}`}`.
        .child(scroll::field(
            Slider::new(state)
                .horizontal()
                .accessibility_label(aria_label),
        ))
        // The range (ChatSizeSection.tsx:269-277).
        .child(
            div()
                .flex()
                .justify_between()
                .font_family(claudius_gpui_theme::fonts::MONO)
                .text_size(px(9.))
                .text_color(c.muted)
                .child(div().test_text(min_label.clone()).child(min_label))
                .child(div().test_text(max_label.clone()).child(max_label)),
        )
}

/// A "Chat size" slider's state over `min..=max`, a whole step at a time.
fn chat_slider(min: f32, max: f32, value: f32) -> SliderState {
    SliderState::new()
        .min(min)
        .max(max)
        .step(1.0)
        .default_value(value.clamp(min, max))
}

/// Moves a slider's thumb and its right end to what the setting and the
/// window say now (GF127). Nothing while they agree, as during a drag.
fn follow_chat_slider(
    state: &Entity<SliderState>,
    max: f32,
    value: f32,
    window: &mut Window,
    cx: &mut Context<SettingsScreen>,
) {
    let (min, shown_max, shown) = {
        let s = state.read(cx);
        (s.min_value(), s.max_value(), s.value().start())
    };
    let value = value.clamp(min, max);
    if shown_max != max {
        state.update(cx, |s, cx| {
            *s = chat_slider(min, max, value);
            cx.notify();
        });
    } else if shown != value {
        state.update(cx, |s, cx| s.set_value(value, window, cx));
    }
}

/// The "Resume from summary" checkbox's two lines, and its accessible name
/// (the `<label>`'s whole text, ResumeFromSummarySection.tsx:36-50).
const RESUME_SUMMARY_TITLE: &str = "Offer to resume idle sessions from a summary";
const RESUME_SUMMARY_NOTE: &str =
    "On by default. “Don't ask me again” on the offer turns this off.";
pub const RESUME_SUMMARY_NAME: &str = "Offer to resume idle sessions from a summary On by default. “Don't ask me again” on the offer turns this off.";
/// The "Session goal prompt" checkbox's (GoalBannerSection.tsx:32-46).
const GOAL_BANNER_TITLE: &str = "Show the session goal prompt";
const GOAL_BANNER_NOTE: &str = "On by default. Turn off to hide the empty “Set a session goal” row (same as dismissing it with the × on the banner).";
pub const GOAL_BANNER_NAME: &str = "Show the session goal prompt On by default. Turn off to hide the empty “Set a session goal” row (same as dismissing it with the × on the banner).";
/// The "Previews" checkbox's label (page.tsx:450-452).
pub const PREVIEWS_NAME: &str = "Show file previews — images (PNG, GIF, SVG, …) and rendered HTML";

/// A context preset's mono suffix (ContextWarningSection.tsx:60-62).
fn context_suffix(value: u8) -> String {
    if value >= 100 {
        "off".to_owned()
    } else {
        format!("≥ {value}%")
    }
}

/// CC 2.1.327 — amber precedence note under a row when a higher-precedence
/// settings file also sets its key.
pub(super) fn override_note_el(key: &str, text: Option<String>) -> Option<gpui_kit::AnyElement> {
    let text = SharedString::from(text?);
    let selector = format!("setting-override-{key}");
    Some(
        div()
            .debug_selector(move || selector.clone())
            .mt(px(4.))
            .text_size(px(10.))
            .text_color(catalog_view::tint("amber-300", 0.9))
            .test_text(text.clone())
            .child(text)
            .into_any_element(),
    )
}

/// A switch row: the label and its description, and On or Off. A click
/// flips the flag in the draft. Tests find the row as `flag-<key>` and its
/// state as `flag-<key>-on` or `flag-<key>-off`.
fn flag_row(
    scope: Scope,
    key: &'static str,
    label: &str,
    description: &str,
    on: bool,
    c: &Colors,
    cx: &mut Context<SettingsScreen>,
) -> impl IntoElement + use<> {
    flag_row_with_note(scope, key, label, description, on, None, c, cx)
}

/// One of a row of choices (page.tsx:460-462, :485-487, :563-565;
/// ContextWarningSection.tsx:57-60): `border-[var(--accent)]
/// bg-[var(--panel-2)]` chosen, else `bg-[var(--panel)]
/// hover:bg-[var(--panel-2)]`.
fn choice(d: Stateful<Div>, selected: bool, c: &Colors) -> Stateful<Div> {
    if selected {
        d.border_color(c.accent).bg(c.panel_2)
    } else {
        d.border_color(c.border)
            .bg(c.panel)
            .hover(|d| d.bg(c.panel_2))
    }
}

#[allow(clippy::too_many_arguments)]
fn flag_row_with_note(
    scope: Scope,
    key: &'static str,
    label: &str,
    description: &str,
    on: bool,
    note: Option<String>,
    c: &Colors,
    cx: &mut Context<SettingsScreen>,
) -> impl IntoElement + use<> {
    // The note is read with the switch.
    let name = [label, description, note.as_deref().unwrap_or_default()];
    let name = name.join(" ").trim_end().to_owned();
    div()
        .id(SharedString::from(format!("flag-{key}")))
        .debug_selector(move || format!("flag-{key}"))
        .flex()
        .items_start()
        .gap(px(12.))
        .p(px(8.))
        .rounded(px(6.))
        .border_1()
        .border_color(c.border)
        .bg(c.panel_2)
        .cursor_pointer()
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .text_size(px(12.))
                        .font_family(claudius_gpui_theme::fonts::MONO)
                        .child(SharedString::from(label.to_owned())),
                )
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(c.muted)
                        .child(SharedString::from(description.to_owned())),
                )
                .children(override_note_el(key, note)),
        )
        .child(
            div()
                .debug_selector(move || format!("flag-{key}-{}", if on { "on" } else { "off" }))
                .flex_none()
                .text_size(px(11.))
                .text_color(if on { c.accent } else { c.muted })
                .child(if on { "On" } else { "Off" }),
        )
        // page.tsx:888-911 `ToggleRow`: a checkbox in a `<label>`, named by the
        // label's whole text. Drawn as On / Off here, hence the switch (U21k1).
        .pressable(Role::Switch, name, c.accent)
        .toggle(on)
        .on_click(cx.listener(move |this, _, _, cx| {
            this.commit_flag(scope, key, !on, cx);
        }))
        .a11y()
}

/// The React page's `Field`: an uppercase label over its control.
fn field(label: &str, control: impl IntoElement, c: &Colors) -> Div {
    field_with_note(label, None, control, c)
}

fn field_with_note(
    label: &str,
    note: Option<gpui_kit::AnyElement>,
    control: impl IntoElement,
    c: &Colors,
) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(
            div()
                .text_size(px(10.))
                .text_color(c.muted)
                .child(tracked(label.to_uppercase(), TRACKING_WIDE)),
        )
        .child(control)
        .children(note)
}

fn enabled_plugins_text(draft: &Value) -> String {
    match &draft["enabledPlugins"] {
        Value::Null => "{}".into(),
        value => claudius_core::js_string::stringify_pretty(value),
    }
}

impl SettingsScreen {
    /// The React page's "Plugins": the enabled plugins (read-only) and the
    /// two claude.ai sync switches.
    fn plugins_section(
        &self,
        scope: Scope,
        draft: &Value,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> Div {
        let shown = enabled_plugins_text(draft);
        let default_on = |key: &str| draft.get(key) != Some(&Value::Bool(false));
        card_plain(c)
            .child(section_title(
                "Plugins",
                Some("Read-only here — manage via /plugin (Phase 13)."),
                c,
            ))
            .child(
                div()
                    .p(px(10.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(c.border)
                    .bg(c.panel_2)
                    .font_family(claudius_gpui_theme::fonts::MONO)
                    .text_size(px(11.))
                    .id("settings-plugins-json")
                    .overflow_x_scroll()
                    .restrict_scroll_to_axis()
                    .flex()
                    .flex_col()
                    .items_start()
                    .whitespace_nowrap()
                    .child(
                        div()
                            .flex_none()
                            .debug_selector(|| "settings-plugins-text".into())
                            .child(SharedString::from(shown)),
                    )
                    .a11y()
                    .keyboard_scroll(c.accent),
            )
            .child(flag_row(
                scope,
                "syncClaudeAiPlugins",
                "syncClaudeAiPlugins",
                "Sync plugins you've enabled on claude.ai into every session (only applies when signed in with your Claude account). Only 'off' is honored here — turning this on doesn't enable the feature early if your account doesn't already have it. On by default.",
                default_on("syncClaudeAiPlugins"),
                c,
                cx,
            ))
            .child(flag_row(
                scope,
                "syncClaudeAiSkills",
                "syncClaudeAiSkills",
                "Sync skills you've enabled on claude.ai into every session (only applies when signed in with your Claude account). Only 'off' is honored here — turning this on doesn't enable the feature early if your account doesn't already have it. On by default.",
                default_on("syncClaudeAiSkills"),
                c,
                cx,
            ))
    }

    /// The React page's "Environment": the variables, and the add row.
    fn environment_section(
        &self,
        scope: Scope,
        values: &[(String, String)],
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut list = div().flex().flex_col().gap(px(4.));
        for (index, (name, _)) in values.iter().enumerate() {
            let editor = self
                .editors
                .get(&(scope, format!("env.{name}")))
                .map(|e| e.input.clone());
            let remove_name = name.clone();
            let mut row = div()
                // By variable, as the web's `key` (GF594).
                .id(SharedString::from(format!("env-{name}")))
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(8.))
                .py(px(4.))
                .rounded(px(6.))
                .border_1()
                .border_color(c.border)
                .bg(c.panel_2)
                .child(
                    div()
                        .w(px(200.))
                        .flex_none()
                        .min_w_0()
                        .font_family(claudius_gpui_theme::fonts::MONO)
                        .text_size(px(11.))
                        .child(SharedString::from(name.clone())),
                );
            if let Some(input) = editor {
                let selector = format!("env-value-{index}");
                row = row.child(scroll::field(
                    div()
                        .debug_selector(move || selector.clone())
                        .flex_1()
                        .min_w_0()
                        // page.tsx:1024: `bg-[var(--panel)]` on the row's tint.
                        .child(TextBox::MONO_11.panel().input(&input, c)),
                ));
            }
            row = row.child(
                div()
                    .id(SharedString::from(format!("env-remove-{name}")))
                    .debug_selector(move || format!("env-remove-{index}"))
                    // page.tsx:933-943: named by its `title`.
                    .pressable(Role::Button, "Remove", c.accent)
                    .flex_none()
                    .px(px(4.))
                    .rounded(px(4.))
                    .text_size(px(12.))
                    .text_color(c.muted)
                    .hover(|d| d.bg(c.panel).text_color(Colors::step("red-400")))
                    .child("×")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.commit_env_remove(scope, &remove_name, cx);
                    }))
                    .a11y(),
            );
            list = list.child(row);
        }
        let row = self
            .env_add
            .as_ref()
            .map(|row| (row.key.clone(), row.value.clone()));
        // `disabled={!k.trim()}` (page.tsx:1061).
        let disabled = row
            .as_ref()
            .is_none_or(|(key, _)| claudius_agent::js::trim(&key.read(cx).value()).is_empty());
        // `mt-2 flex gap-2` (page.tsx:1037): the row stretches its items, so
        // "Add" is as tall as the boxes, its label centred as a `<button>`'s.
        let mut add_row = div().flex().gap(px(8.));
        if let Some((key, value)) = row {
            for (selector, input) in [("env-new-key", key), ("env-new-value", value)] {
                add_row = add_row.child(scroll::field(
                    div()
                        .debug_selector(move || selector.into())
                        .flex_1()
                        .min_w_0()
                        // page.tsx:1045, :1051.
                        .child(TextBox::MONO_11.input(&input, c)),
                ));
            }
        }
        let add = div()
            .id("env-add")
            .debug_selector(|| "env-add".into())
            .flex_none()
            .flex()
            .items_center()
            .px(px(8.))
            .py(px(4.))
            .rounded(px(6.))
            .bg(c.accent)
            .text_color(Colors::white())
            .text_size(px(11.))
            .child("Add");
        // page.tsx:1053-1067: `hover:opacity-90 disabled:opacity-40`, and out
        // of the Tab order while disabled. The ring is the foreground: the
        // button is filled with the accent.
        let add = if disabled {
            add.opacity(0.4)
        } else {
            add.hover(|s| s.opacity(0.9))
        };
        add_row = add_row.child(add.clickable_or_disabled(
            disabled,
            Role::Button,
            "Add",
            c.foreground,
            cx.listener(move |this, _, window, cx| {
                this.commit_env_add(scope, window, cx);
            }),
        ));
        card_plain(c)
            .child(section_title("Environment", None, c))
            .child(list)
            .child(add_row)
    }

    /// The React page's "Self-update" (`UpdaterSettingsSection`'s desktop
    /// variant, `ElectronUpdaterSettings`): claudius-updater's card (U19f).
    fn updater_section(&self) -> Div {
        self.anchored(Anchor::SelfUpdate, self.updater_card.0.clone())
    }

    /// The React page's "File permissions (macOS)" (`FilePermissionsSection`):
    /// "Open permissions setup" re-opens the first-run priming modal (U18f),
    /// which the shell draws. The app always has the bridge, so the browser
    /// build's "Only applies to the Claudius desktop app." note never shows.
    fn file_permissions_section(&self, c: &Colors, cx: &mut Context<Self>) -> Div {
        card_plain(c)
            .child(section_title(
                "File permissions (macOS)",
                Some("Claudius runs Claude Code, which reads files in the projects you open. macOS asks permission the first time anything touches your Desktop, Documents, Downloads, Pictures, Music, or Movies folders. Run setup to front-load those prompts instead of hitting them at random mid-session."),
                c,
            ))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .id("file-permissions-open")
                            // FilePermissionsSection.tsx:37-44.
                            .pressable(Role::Button, "Open permissions setup", c.accent)
                            .debug_selector(|| "file-permissions-open".into())
                            .px(px(12.))
                            .py(px(6.))
                            .rounded(px(6.))
                            .border_1()
                            .border_color(c.border)
                            .bg(c.alpha(c.panel_2, 40.))
                            .hover(|s| s.bg(c.panel_2))
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .child("Open permissions setup")
                            .on_click(cx.listener(|_, _, _, cx| {
                                cx.emit(SettingsEvent::OpenFilePermissions);
                            }))
                            .a11y(),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(c.muted)
                            .child("Manage grants in System Settings → Privacy & Security → Files and Folders."),
                    ),
            )
    }

    /// The React page's "Rate-limit warnings": when the chat shows the
    /// "Approaching" pill.
    fn rate_limit_section(&self, c: &Colors, cx: &mut Context<Self>) -> Div {
        let pct = self.rate_limit_pct;
        let mut presets = div().flex().flex_wrap().gap(px(8.));
        for (index, (value, label, description)) in RATE_LIMIT_PRESETS.iter().enumerate() {
            let selected = pct == *value;
            let value = *value;
            let suffix = match value {
                0 => "0%".to_owned(),
                100 => "rejection only".to_owned(),
                v => format!("≥ {v}%"),
            };
            presets = presets.child(
                div()
                    .id(SharedString::from(format!("rate-preset-{index}")))
                    .px(px(12.))
                    .py(px(6.))
                    .rounded(px(6.))
                    .border_1()
                    .map(|d| choice(d, selected, c))
                    .text_size(px(12.))
                    .child(
                        div().flex().items_center().gap(px(6.)).child(*label).child(
                            div()
                                .font_family(claudius_gpui_theme::fonts::MONO)
                                .text_size(px(10.))
                                .text_color(c.muted)
                                .child(suffix.clone()),
                        ),
                    )
                    // RateLimitWarningSection.tsx:54-72: the label and its mono suffix; the
                    // `title` is the description.
                    .pressable(Role::Button, format!("{label} {suffix}"), c.accent)
                    .aria_description(*description)
                    .tooltip(tooltip((*description).into()))
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(SettingsEvent::RateLimitPct(value));
                    }))
                    .a11y(),
            );
        }
        let custom = self
            .editors
            .get(&(self.active, "rateLimitWarning.custom".to_owned()))
            .map(|e| {
                // RateLimitWarningSection.tsx:77-80: `<label htmlFor>`.
                div()
                    .debug_selector(|| "rate-limit-custom".into())
                    .child(scroll::field(
                        TextBox::MONO_XS_TIGHT
                            .input(&e.input, c)
                            .aria_label("Custom threshold")
                            .w(px(80.)),
                    ))
                    .into_any_element()
            })
            .unwrap_or_else(|| div().child("").into_any_element());
        let description = RATE_LIMIT_PRESETS
            .iter()
            .find(|(value, _, _)| *value == pct)
            .map(|(_, _, description)| (*description).to_owned())
            .unwrap_or_else(|| {
                format!("Custom: warn at {pct}% utilization or above. Rejection always shown.")
            });
        card_plain(c)
            .child(section_title(
                "Rate-limit warnings",
                Some("Controls when the “Approaching” pill appears in chat. Rejection events (you’ve actually hit the wall) always show regardless. Stored in this app."),
                c,
            ))
            .child(presets)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(c.muted)
                            .child("Custom threshold"),
                    )
                    .child(custom)
                    .child(
                        div()
                            .font_family(claudius_gpui_theme::fonts::MONO)
                            .text_size(px(11.))
                            .text_color(c.muted)
                            .child("% utilization"),
                    ),
            )
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(c.muted)
                    .child(SharedString::from(format!(
                        "{description} The SDK doesn’t always attach a percentage to its warning events; events without one are hidden unless you choose “Always”."
                    ))),
            )
    }

    /// The React page's "Context-window warning": when the chat nudges to compact.
    fn context_section(&self, c: &Colors, cx: &mut Context<Self>) -> Div {
        let pct = self.context_pct;
        let mut presets = div().flex().flex_wrap().gap(px(8.));
        for (index, (value, label, description)) in CONTEXT_PRESETS.iter().enumerate() {
            let selected = pct == *value;
            let value = *value;
            presets = presets.child(
                div()
                    .id(SharedString::from(format!("context-preset-{index}")))
                    .px(px(12.))
                    .py(px(6.))
                    .rounded(px(6.))
                    .border_1()
                    .map(|d| choice(d, selected, c))
                    .text_size(px(12.))
                    .child(
                        div().flex().items_center().gap(px(6.)).child(*label).child(
                            div()
                                .font_family(claudius_gpui_theme::fonts::MONO)
                                .text_size(px(10.))
                                .text_color(c.muted)
                                .child(context_suffix(value)),
                        ),
                    )
                    // ContextWarningSection.tsx:47-65.
                    .pressable(
                        Role::Button,
                        format!("{label} {}", context_suffix(value)),
                        c.accent,
                    )
                    .aria_description(*description)
                    .tooltip(tooltip((*description).into()))
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(SettingsEvent::ContextPct(value));
                    }))
                    .a11y(),
            );
        }
        let custom = self
            .editors
            .get(&(self.active, "contextWarning.custom".to_owned()))
            .map(|e| {
                // ContextWarningSection.tsx:70-73: `<label htmlFor>`.
                div()
                    .debug_selector(|| "context-warning-custom".into())
                    .child(scroll::field(
                        TextBox::MONO_XS_TIGHT
                            .input(&e.input, c)
                            .aria_label("Custom threshold")
                            .w(px(80.)),
                    ))
                    .into_any_element()
            })
            .unwrap_or_else(|| div().child("").into_any_element());
        let description = CONTEXT_PRESETS
            .iter()
            .find(|(value, _, _)| *value == pct)
            .map(|(_, _, description)| (*description).to_owned())
            .unwrap_or_else(|| {
                if pct >= 100 {
                    "The context warning is hidden.".to_owned()
                } else {
                    format!("Custom: warn at {pct}% of the way to auto-compact (or of the window, with auto-compact off).")
                }
            });
        card_plain(c)
            .child(section_title(
                "Context-window warning",
                Some(CONTEXT_WARNING_BLURB),
                c,
            ))
            .child(presets)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(c.muted)
                            .child("Custom threshold"),
                    )
                    .child(custom)
                    .child(
                        div()
                            .font_family(claudius_gpui_theme::fonts::MONO)
                            .text_size(px(11.))
                            .text_color(c.muted)
                            .child("% of context window"),
                    ),
            )
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(c.muted)
                    .child(SharedString::from(description)),
            )
    }

    /// The React page's "Resume from summary": the offer for idle sessions.
    fn resume_summary_section(&self, c: &Colors, cx: &mut Context<Self>) -> Div {
        let on = self.resume_summary_shown;
        let idle = format_session_age(RESUME_SUMMARY_MIN_IDLE_MINUTES);
        let tokens = format_token_count(RESUME_SUMMARY_MIN_TOKENS);
        card_plain(c)
            .child(section_title(
                "Resume from summary",
                Some(&format!("When a conversation has been idle for {idle} or more and holds at least {tokens} tokens, the prompt cache has expired and the next message re-sends all of it. The chat offers to compact it into a summary first, the way Claude Code does. Stored in this app.")),
                c,
            ))
            .child(
                div()
                    .id("resume-summary-toggle")
                    .flex()
                    .items_start()
                    .gap(px(12.))
                    .p(px(8.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(c.border)
                    .bg(c.panel_2)
                    .cursor_pointer()
                    .child(
                        div()
                            .w(px(14.))
                            .h(px(14.))
                            .mt(px(1.))
                            .rounded(px(3.))
                            .border_1()
                            .border_color(c.border)
                            .bg(if on { c.accent } else { c.panel }),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(RESUME_SUMMARY_TITLE),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(c.muted)
                                    .child(RESUME_SUMMARY_NOTE),
                            ),
                    )
                    // ResumeFromSummarySection.tsx:36-50: a checkbox named by its `<label>`.
                    .pressable(Role::CheckBox, RESUME_SUMMARY_NAME, c.accent)
                    .toggle(on)
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(SettingsEvent::ResumeSummary(!on));
                    }))
                    .a11y(),
            )
    }

    /// The React page's "Session goal prompt": hides the empty goal prompt.
    fn goal_banner_section(&self, c: &Colors, cx: &mut Context<Self>) -> Div {
        let shown = self.goal_banner_shown;
        card_plain(c)
            .child(section_title(
                "Session goal prompt",
                Some("The “Set a session goal” row in the chat header. Hiding it only suppresses the empty prompt — an active goal still shows, and the /goal command always works. Stored in this app."),
                c,
            ))
            .child(
                div()
                    .id("goal-banner-toggle")
                    .flex()
                    .items_start()
                    .gap(px(12.))
                    .p(px(8.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(c.border)
                    .bg(c.panel_2)
                    .cursor_pointer()
                    .child(
                        div()
                            .w(px(14.))
                            .h(px(14.))
                            .mt(px(1.))
                            .rounded(px(3.))
                            .border_1()
                            .border_color(c.border)
                            .bg(if shown { c.accent } else { c.panel }),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(GOAL_BANNER_TITLE),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(c.muted)
                                    .child(GOAL_BANNER_NOTE),
                            ),
                    )
                    // GoalBannerSection.tsx:32-46.
                    .pressable(Role::CheckBox, GOAL_BANNER_NAME, c.accent)
                    .toggle(shown)
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(SettingsEvent::GoalBanner(!shown));
                    }))
                    .a11y(),
            )
    }

    /// `LayoutSection.tsx`: the "Tab placement" radio group (Top / Left /
    /// Right), also on the tab strip's right-click menu, and the "Show the
    /// Activity panel" checkbox synced with the panel's collapse button.
    fn layout_section(&self, c: &Colors, cx: &mut Context<Self>) -> Div {
        let mut cards = Vec::new();
        for (placement, description) in TAB_PLACEMENTS {
            let selected = self.tab_placement == placement;
            let label = placement.label();
            cards.push(
                div()
                    .id(SharedString::from(format!(
                        "tab-placement-{}",
                        placement.as_str()
                    )))
                    .debug_selector(move || format!("tab-placement-{}", placement.as_str()))
                    .flex()
                    .flex_col()
                    .flex_1()
                    .items_start()
                    .gap(px(4.))
                    .p(px(8.))
                    .rounded(px(6.))
                    .border_1()
                    // LayoutSection.tsx:78-81.
                    .border_color(if selected { c.accent } else { c.border })
                    .bg(if selected {
                        c.alpha(c.accent, 10.)
                    } else {
                        c.alpha(c.panel_2, 40.)
                    })
                    .when(!selected, |d| d.hover(|d| d.bg(c.panel_2)))
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(label),
                    )
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(c.muted)
                            .child(description),
                    )
                    .pressable(
                        Role::RadioButton,
                        format!("{label} {description}"),
                        c.accent,
                    )
                    .toggle(selected)
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(SettingsEvent::TabPlacement(placement));
                    }))
                    .a11y(),
            );
        }
        let options = div()
            .id("tab-placement-group")
            .flex()
            .gap(px(8.))
            .children(cards)
            .role(Role::RadioGroup)
            .aria_label("Tab placement")
            .a11y();
        let activity_shown = self.activity_panel_shown;
        let activity_title = "Show the Activity panel";
        let activity_desc = "The right-hand panel with the session card, context, to-dos and tools. Turned off, it collapses to a slim stripe that still shows when Claude is working and your unread notifications \u{2014} click it to expand. Same as the collapse button in the panel\u{2019}s header.";
        let activity_toggle = div()
            .id("activity-panel-show-toggle")
            .debug_selector(|| "activity-panel-show-toggle".into())
            .flex()
            .items_start()
            .gap(px(10.))
            .p(px(8.))
            .rounded(px(6.))
            .border_1()
            .border_color(c.border)
            .bg(c.panel_2)
            .cursor_pointer()
            .child(
                div()
                    .w(px(14.))
                    .h(px(14.))
                    .mt(px(2.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(3.))
                    .border_1()
                    .border_color(if activity_shown { c.accent } else { c.border })
                    .bg(if activity_shown { c.accent } else { c.panel })
                    .text_size(px(10.))
                    .text_color(c.panel)
                    .child(if activity_shown { "✓" } else { "" }),
            )
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(activity_title),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(c.muted)
                            .child(activity_desc),
                    ),
            )
            .pressable(
                Role::CheckBox,
                format!("{activity_title} {activity_desc}"),
                c.accent,
            )
            .toggle(activity_shown)
            .on_click(cx.listener(move |_, _, _, cx| {
                cx.emit(SettingsEvent::ActivityPanelShown(!activity_shown));
            }))
            .a11y();
        card_plain(c)
            .child(section_title(
                "Layout",
                Some("How the chat screen is arranged. Stored in this app."),
                c,
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .child("Tab placement"),
                    )
                    .child(div().text_size(px(11.)).text_color(c.muted).child(
                        "Where the session tabs dock around the chat. You can also switch it by right-clicking the tab strip.",
                    )),
            )
            .child(options)
            .child(activity_toggle)
    }

    /// The React page's "Link target": where clicked links open.
    fn link_target_section(&self, c: &Colors, cx: &mut Context<Self>) -> Div {
        let mut options = div().flex().flex_col().gap(px(8.));
        for (index, (id, label, description)) in LINK_TARGETS.iter().enumerate() {
            let selected = self.link_target == *id;
            options = options.child(
                div()
                    .id(SharedString::from(format!("link-target-{index}")))
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(px(4.))
                    .px(px(12.))
                    .py(px(8.))
                    .rounded(px(6.))
                    .border_1()
                    .map(|d| choice(d, selected, c))
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(*label),
                    )
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(c.muted)
                            .child(*description),
                    )
                    // page.tsx:489-505: named by its two lines of text.
                    .pressable(Role::Button, format!("{label} {description}"), c.accent)
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(SettingsEvent::LinkTarget(id));
                    }))
                    .a11y(),
            );
        }
        card_plain(c)
            .child(section_title(
                "Link target",
                Some("Where clicked links open. Right-click still lets you override per-link."),
                c,
            ))
            .child(options)
    }

    /// The React page's "Open in editor": the editor the file links open in.
    fn editor_section(&self, c: &Colors, cx: &mut Context<Self>) -> Div {
        let mut chips = div().flex().flex_wrap().gap(px(8.));
        for (index, (id, label, hint)) in EDITORS.iter().enumerate() {
            let selected = self.editor == *id;
            chips = chips.child(
                div()
                    .id(SharedString::from(format!("editor-{index}")))
                    // page.tsx:386-398: the `title` is the description.
                    .pressable(Role::Button, *label, c.accent)
                    .aria_description(*hint)
                    .tooltip(tooltip((*hint).into()))
                    .px(px(12.))
                    .py(px(6.))
                    .rounded(px(6.))
                    .border_1()
                    .map(|d| choice(d, selected, c))
                    .text_size(px(12.))
                    .child(*label)
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(SettingsEvent::Editor(id));
                    }))
                    .a11y(),
            );
        }
        let hint = EDITORS
            .iter()
            .find(|(id, _, _)| self.editor == *id)
            .map(|(_, _, hint)| *hint)
            .unwrap_or("");
        card_plain(c)
            .child(section_title(
                "Open in editor",
                Some("Click-through editor for file paths in tool blocks. URL scheme only — no install required."),
                c,
            ))
            .child(chips)
            .child(
                div()
                    .font_family(claudius_gpui_theme::fonts::MONO)
                    .text_size(px(10.))
                    .text_color(c.muted)
                    .child(SharedString::from(hint.to_owned())),
            )
    }

    /// The React page's "Chat size": reading column width and body text size.
    fn chat_size_section(
        &mut self,
        c: &Colors,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let width = window.viewport_size().width;
        self.viewport_px = f32::from(width);
        let col_max = (self.viewport_px / 16.0)
            .floor()
            .clamp(CHAT_COL_MIN + 1.0, CHAT_COL_MAX);
        let col_full = self.chat_col_full;
        let col_auto = self.chat_col.is_none() && !col_full;
        // Full parks the thumb at the right end (ChatSizeSection.tsx:62-76).
        let col_shown = if col_full {
            col_max
        } else {
            self.chat_col.unwrap_or(CHAT_COL_AUTO_SHOWN)
        };
        let text_shown = self.chat_text.unwrap_or(CHAT_TEXT_AUTO_SHOWN);
        let both_auto = col_auto && self.chat_text.is_none();
        if self.chat_sliders.is_none() {
            let col = cx.new(|_| chat_slider(CHAT_COL_MIN, col_max, col_shown));
            let text = cx.new(|_| chat_slider(CHAT_TEXT_MIN, CHAT_TEXT_MAX, text_shown));
            // Each slider writes its own value only (GF110).
            let subscriptions = vec![
                cx.subscribe(&col, |_: &mut Self, _, ev: &SliderEvent, cx| {
                    if let SliderEvent::Change(v) = ev {
                        let rem = v.start().round().clamp(CHAT_COL_MIN, CHAT_COL_MAX);
                        cx.emit(SettingsEvent::ChatCol(rem));
                    }
                }),
                cx.subscribe(&text, |_: &mut Self, _, ev: &SliderEvent, cx| {
                    if let SliderEvent::Change(v) = ev {
                        let px = v.start().round().clamp(CHAT_TEXT_MIN, CHAT_TEXT_MAX);
                        cx.emit(SettingsEvent::ChatText(px));
                    }
                }),
            ];
            self.chat_sliders = Some(ChatSliders {
                col,
                text,
                _subscriptions: subscriptions,
            });
        }
        let sliders = self
            .chat_sliders
            .as_ref()
            .map(|s| (s.col.clone(), s.text.clone()));
        if let Some((col, text)) = &sliders {
            follow_chat_slider(col, col_max, col_shown, window, cx);
            follow_chat_slider(text, CHAT_TEXT_MAX, text_shown, window, cx);
        }
        // "screen" only while the window is what limits the column.
        let screen = if (self.viewport_px / 16.0).floor() <= CHAT_COL_MAX {
            " · screen"
        } else {
            ""
        };

        let mut controls = div().flex().gap(px(16.)).flex_wrap();
        if let Some((col, text)) = sliders {
            controls = controls
                .child(chat_slider_field(
                    "Column width",
                    &col,
                    col_shown,
                    col_auto,
                    col_full.then_some("full"),
                    &format!("~{} px", (col_shown * 16.0).round()),
                    "rem",
                    (
                        &format!("{CHAT_COL_MIN}rem"),
                        &format!("{col_max} rem{screen}"),
                    ),
                    c,
                ))
                .child(chat_slider_field(
                    "Body text",
                    &text,
                    text_shown,
                    self.chat_text.is_none(),
                    None,
                    if text_shown == 16.0 { "default" } else { "" },
                    "px",
                    (&format!("{CHAT_TEXT_MIN}px"), &format!("{CHAT_TEXT_MAX}px")),
                    c,
                ));
        }

        const FIT_TITLE: &str =
            "Set the column to the current width of the preview pane (a fixed size)";
        let fit = div()
            .id("chat-fit")
            // ChatSizeSection.tsx:92-100.
            .pressable(Role::Button, "Fit", c.accent)
            .aria_description(FIT_TITLE)
            .tooltip(tooltip(FIT_TITLE.into()))
            .px(px(8.))
            .py(px(3.))
            .rounded(px(5.))
            .border_1()
            .border_color(c.border)
            .bg(c.panel_2)
            .text_size(px(11.))
            .text_color(c.muted)
            .hover(|d| d.text_color(c.foreground))
            .child("Fit")
            .debug_selector(|| "chat-size-fit".into())
            .on_click(cx.listener(|this, _, _, cx| {
                // `setColRem(Math.floor(pane.clientWidth / 16))`, clamped.
                let pane = f32::from(this.preview_pane.bounds().size.width);
                if pane > 0. {
                    let rem = (pane / 16.0).floor().clamp(CHAT_COL_MIN, CHAT_COL_MAX);
                    cx.emit(SettingsEvent::ChatCol(rem));
                }
            }))
            .a11y();
        let full_title = if col_full {
            "Filling the pane \u{2014} click to go back to the automatic width"
        } else {
            "Let the chat fill the whole pane, and keep filling it as the window or panels resize"
        };
        let full = div()
            .id("chat-size-full")
            .debug_selector(|| "chat-size-full".into())
            // ChatSizeSection.tsx:103-122 (CC 2.1.349).
            .pressable(Role::Button, "Full", c.accent)
            .toggle(col_full)
            .aria_description(full_title)
            .tooltip(tooltip(full_title.into()))
            .px(px(8.))
            .py(px(3.))
            .rounded(px(5.))
            .border_1()
            .map(|d| {
                if col_full {
                    d.border_color(c.alpha(c.accent, 50.))
                        .bg(c.alpha(c.accent, 15.))
                        .text_color(c.accent)
                } else {
                    d.border_color(c.border)
                        .bg(c.panel_2)
                        .text_color(c.muted)
                        .hover(|d| d.text_color(c.foreground))
                }
            })
            .text_size(px(11.))
            .child("Full")
            .on_click(cx.listener(move |_, _, _, cx| {
                cx.emit(SettingsEvent::ChatColFull(!col_full));
            }))
            .a11y();
        let auto = div()
            .id("chat-auto")
            .aria_description("Restore the responsive default")
            .tooltip(tooltip("Restore the responsive default".into()))
            .px(px(8.))
            .py(px(3.))
            .rounded(px(5.))
            .border_1()
            .border_color(c.border)
            .bg(c.panel_2)
            .text_size(px(11.))
            .text_color(c.muted)
            .map(|d| {
                if both_auto {
                    d.opacity(0.4)
                } else {
                    d.hover(|d| d.text_color(c.foreground))
                }
            })
            .child("Auto")
            // ChatSizeSection.tsx:123-132: `disabled` while both are
            // automatic: no Tab stop and no press, a focus it held kept in
            // its place (T07b2d6d).
            .clickable_or_disabled(
                both_auto,
                Role::Button,
                "Auto",
                c.accent,
                cx.listener(move |_, _, _, cx| {
                    cx.emit(SettingsEvent::ChatSize {
                        col: None,
                        text: None,
                    });
                }),
            );
        // ChatSizeSection.tsx:257,272,290: `leading-6 2xl:leading-7` on the
        // sample prompt and `leading-7 2xl:leading-8` on the sample reply.
        let is_2xl = density::is_2xl(width);
        let prompt_leading = if is_2xl {
            PROMPT_LEADING_2XL
        } else {
            PROMPT_LEADING
        };
        let reply_leading = if is_2xl {
            REPLY_LEADING_2XL
        } else {
            REPLY_LEADING
        };
        let preview = div().debug_selector(|| "settings-chat-size-preview".into());
        let preview = if col_full {
            preview.w_full()
        } else {
            preview.w(px(col_shown * 16.0))
        };
        // ChatSizeSection.tsx:170-182: `mx-auto space-y-4 px-4 py-6`.
        let preview = preview
            .flex_none()
            .mx_auto()
            .px(px(16.))
            .py(px(24.))
            .text_size(px(text_shown))
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(
                div().flex().justify_end().child(
                    div()
                        .max_w(gpui_kit::relative(0.8))
                        .rounded(px(16.))
                        .border_1()
                        .border_color(c.border)
                        .bg(c.panel_2)
                        .px(px(16.))
                        .py(px(8.))
                        .child(
                            div()
                                .debug_selector(|| "settings-chat-size-preview-prompt".into())
                                .line_height(px(prompt_leading))
                                .child(PREVIEW_PROMPT),
                        ),
                ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .line_height(px(reply_leading))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .text_size(px(11.))
                            .line_height(px(16.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(c.muted)
                            .child(div().size(px(6.)).rounded_full().bg(c.accent))
                            .child("Claude"),
                    )
                    .child(preview_text(PREVIEW_REPLY, c))
                    .child(
                        div()
                            .debug_selector(|| "settings-chat-size-preview-reply".into())
                            .child(PREVIEW_REPLY_2),
                    ),
            )
            .child(preview_tool("Edit", "app/globals.css", c))
            .child(preview_tool("Bash", "bun run lint app/globals.css", c))
            .child(
                div()
                    .line_height(px(reply_leading))
                    .child(preview_text(PREVIEW_TAIL, c)),
            );

        // The title gives way and wraps; the buttons keep their width
        // (`shrink-0`, ChatSizeSection.tsx:91), inside the card.
        // As wide as the page, not the other cards' column
        // (ChatSizeSection.tsx:16-21): the pane Fit measures is in it.
        card_plain(c)
            .w_full()
            .debug_selector(|| "settings-chat-size".into())
            .child(
                div()
                    .flex()
                    .items_start()
                    .justify_between()
                    .gap(px(12.))
                    .child(
                        section_title(
                            "Chat size",
                            Some("Reading-column width and base text size for the chat surface. Unset = automatic, which scales fluidly with viewport (the default)."),
                            c,
                        )
                        .min_w_0(),
                    )
                    .child(
                        div()
                            .debug_selector(|| "settings-chat-size-buttons".into())
                            .flex()
                            .flex_none()
                            .gap(px(6.))
                            .child(fit)
                            .child(full)
                            .child(auto),
                    ),
            )
            .child(controls)
            .child(
                div()
                    .text_size(px(10.))
                    .text_color(c.muted)
                    .child(tracked("LIVE PREVIEW", TRACKING_WIDE)),
            )
            .child(
                // `rounded-md border bg-[var(--background)]/60`, around the
                // pane Fit measures (`clientWidth`, without the border).
                div()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(c.border)
                    .bg(c.alpha(c.background, 60.))
                    .child(
                        div()
                            .id("settings-preview-pane")
                            .debug_selector(|| "settings-preview-pane".into())
                            .overflow_x_scroll()
                            .restrict_scroll_to_axis()
                            .flex()
                            .flex_col()
                            .child(preview)
                            .scroll_focus_into_view(&self.preview_pane)
                            .keyboard_scroll(c.accent),
                    ),
            )
    }

    /// The React page's "Previews": one switch, stored in the app.
    fn previews_section(&self, c: &Colors, cx: &mut Context<Self>) -> Div {
        let on = self.show_previews;
        card_plain(c)
            .child(section_title(
                "Previews",
                Some("Show inline image and HTML previews in chat tool calls and the file browser."),
                c,
            ))
            .child(
                div()
                    .id("previews-toggle")
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .cursor_pointer()
                    .child(
                        div()
                            .w(px(14.))
                            .h(px(14.))
                            .rounded(px(3.))
                            .border_1()
                            .border_color(c.border)
                            .bg(if on { c.accent } else { c.panel_2 }),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .child(PREVIEWS_NAME),
                    )
                    // page.tsx:443-453: a checkbox named by its `<label>`.
                    .pressable(Role::CheckBox, PREVIEWS_NAME, c.accent)
                    .toggle(on)
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(SettingsEvent::ShowPreviews(!on));
                    }))
                    .a11y(),
            )
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(c.muted)
                    .child("Stored in this app. Images render expanded by default; HTML renders collapsed. Pages run in a sandbox: their scripts can't reach Claudius, its server or your files, and nothing loads from the web until you ask for it."),
            )
    }

    /// The React page's "Chat": six switches, five of them on by default.
    fn chat_section(&self, scope: Scope, draft: &Value, c: &Colors, cx: &mut Context<Self>) -> Div {
        let default_on = |key: &str| draft.get(key) != Some(&Value::Bool(false));
        let asap = draft.get("queueDispatchMode").and_then(Value::as_str) == Some("asap");
        card_plain(c)
            .child(section_title("Chat", None, c))
            .child(flag_row(
                scope,
                chat::PROMPT_SUGGESTION_KEY,
                chat::PROMPT_SUGGESTION_LABEL,
                chat::PROMPT_SUGGESTION_DESCRIPTION,
                chat::is_prompt_suggestion_enabled(draft),
                c,
                cx,
            ))
            .child(flag_row(
                scope,
                "emojiCompletionEnabled",
                "emojiCompletionEnabled",
                "Type \":heart:\" to insert ❤️, or \":hea\" to see suggestions, in the message composer. On by default.",
                default_on("emojiCompletionEnabled"),
                c,
                cx,
            ))
            .child(flag_row(
                scope,
                "spellcheckEnabled",
                "spellcheckEnabled",
                "Underline misspelled words as you type in the message composer, using the system's spellcheck. On by default.",
                default_on("spellcheckEnabled"),
                c,
                cx,
            ))
            .child(flag_row(
                scope,
                "showMessageTimestamps",
                "showMessageTimestamps",
                "Show the time each chat message was sent. On by default; turn it off to show times only when you hover over a message.",
                default_on("showMessageTimestamps"),
                c,
                cx,
            ))
            .child(flag_row(
                scope,
                "sessionRecapEnabled",
                "sessionRecapEnabled",
                "Show a \"where were we?\" one-line recap above the composer when you return after stepping away (≥5 min). On by default. Triggered automatically on tab refocus.",
                default_on("sessionRecapEnabled"),
                c,
                cx,
            ))
            .child(flag_row(
                scope,
                "queueDispatchMode",
                "queueDispatchMode = asap",
                "When you send a message while the agent is still working, \"wait\" (default) stages it in the queue strip until the current turn ends. \"asap\" mirrors the Claude Code TUI — the message is pushed to the agent immediately and runs as the very next turn, with no queue-strip step. Per-message override available via the \"Send now\" button on individual queued messages.",
                asap,
                c,
                cx,
            ))
    }

    /// The React page's "Worktree": the sparse-checkout and symlink lists.
    fn worktree_section(&self, scope: Scope, c: &Colors) -> Div {
        // Named by its `Field`'s `<label>`, which holds the hint paragraph
        // too (page.tsx:713-740).
        let input_of = |key: &str, label: &str, hint: &str| {
            self.editors
                .get(&(scope, key.to_owned()))
                .map(|e| {
                    let selector = format!("settings-input-{key}");
                    div()
                        .debug_selector(move || selector.clone())
                        .child(scroll::field(
                            TextBox::MONO_XS
                                .input(&e.input, c)
                                .aria_label(format!("{label} {hint}")),
                        ))
                        .into_any_element()
                })
                .unwrap_or_else(|| div().child("").into_any_element())
        };
        let hint = |text: &str| {
            div()
                .mt(px(4.))
                .text_size(px(11.))
                .text_color(c.muted)
                .child(SharedString::from(text.to_owned()))
        };
        const SPARSE_LABEL: &str = "sparsePaths (comma-separated dirs)";
        const SPARSE_HINT: &str = "Directories to include when creating worktrees, via git sparse-checkout (cone mode). Dramatically faster in large monorepos.";
        const SYMLINK_LABEL: &str = "symlinkDirectories (comma-separated dirs)";
        const SYMLINK_HINT: &str =
            "Directories symlinked from the main repository to each worktree to avoid disk bloat.";
        let sparse = div()
            .flex()
            .flex_col()
            .child(input_of("worktree.sparsePaths", SPARSE_LABEL, SPARSE_HINT))
            .child(hint(SPARSE_HINT));
        let symlinks = div()
            .flex()
            .flex_col()
            .child(input_of(
                "worktree.symlinkDirectories",
                SYMLINK_LABEL,
                SYMLINK_HINT,
            ))
            .child(hint(SYMLINK_HINT));
        card_plain(c)
            .child(section_title(
                "Worktree",
                Some("Git worktree creation options (the --worktree flag / EnterWorktree)."),
                c,
            ))
            .child(field(SPARSE_LABEL, sparse, c))
            .child(field(SYMLINK_LABEL, symlinks, c))
    }

    /// The React page's "Memory": two switches and two text fields.
    fn memory_section(
        &self,
        scope: Scope,
        draft: &Value,
        rows: MemoryRows,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> Div {
        let flag = |key: &str| draft.get(key).and_then(Value::as_bool).unwrap_or(false);
        // Named by its `Field`'s `<label>` (page.tsx:879-885).
        let text_of = |key: &str, label: &'static str| {
            self.editors
                .get(&(scope, key.to_owned()))
                .map(|e| {
                    let selector = format!("settings-input-{key}");
                    div()
                        .debug_selector(move || selector.clone())
                        .child(scroll::field(
                            TextBox::MONO_XS.input(&e.input, c).aria_label(label),
                        ))
                })
                .map(IntoElement::into_any_element)
                .unwrap_or_else(|| div().child("").into_any_element())
        };
        let mut card = card_plain(c).child(section_title("Memory", None, c));
        if rows.auto_memory {
            let scope_values = self.loaded_scope_values();
            let on = auto_memory::effective_auto_memory(
                scope,
                &scope_values,
                draft.get("autoMemoryEnabled"),
            );
            card = card.child(flag_row_with_note(
                scope,
                "autoMemoryEnabled",
                "autoMemoryEnabled",
                "Enable auto-memory for this project. When false, Claude will not read from or write to the auto-memory directory.",
                on,
                self.override_note_text(scope, "autoMemoryEnabled"),
                c,
                cx,
            ));
        }
        if rows.auto_dream {
            card = card.child(flag_row_with_note(
                scope,
                "autoDreamEnabled",
                "autoDreamEnabled",
                "Enable background memory consolidation (auto-dream). When set, overrides the server-side default.",
                flag("autoDreamEnabled"),
                self.override_note_text(scope, "autoDreamEnabled").or_else(|| {
                    let unset = draft.get("autoDreamEnabled").is_none_or(Value::is_null);
                    unset.then(|| "Not set: Claude Code decides.".to_owned())
                }),
                c,
                cx,
            ));
        }
        if rows.auto_memory_directory {
            card = card.child(field_with_note(
                "autoMemoryDirectory",
                override_note_el(
                    "autoMemoryDirectory",
                    self.override_note_text(scope, "autoMemoryDirectory"),
                ),
                text_of("autoMemoryDirectory", "autoMemoryDirectory"),
                c,
            ));
        }
        if rows.claude_md_excludes {
            card = card.child(field(
                "claudeMdExcludes (comma-separated globs)",
                text_of(
                    "claudeMdExcludes",
                    "claudeMdExcludes (comma-separated globs)",
                ),
                c,
            ));
        }
        card
    }

    /// The React page's "Model & UI": the defaults Claude Code reads on
    /// startup, for the active scope's draft.
    fn model_ui_section(
        &self,
        scope: Scope,
        draft: &Value,
        rows: ModelUiRows,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> Div {
        let theme = draft
            .get("theme")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let style = draft
            .get("outputStyle")
            .and_then(Value::as_str)
            // An older Claudius saved it in lowercase.
            .map(|s| built_in(s).unwrap_or(s).to_owned());
        // page.tsx:670: the refresh interval is `disabled={!(draft.statusLine
        // as StatusLineConfig | undefined)?.command}`, `disabled:opacity-50`
        // (:685), T07b2d6h.
        let no_command = !claudius_agent::js::prop(
            claudius_agent::js::prop(Some(draft), "statusLine"),
            "command",
        )
        .is_some_and(claudius_agent::js::truthy);
        // Named by its `Field`'s `<label>` (page.tsx:879-885).
        let text_of = |key: &str, label: &'static str| {
            let disabled = key == "statusLine.refreshInterval" && no_command;
            self.editors
                .get(&(scope, key.to_owned()))
                .map(|e| {
                    let selector = format!("settings-input-{key}");
                    div()
                        .debug_selector(move || selector.clone())
                        .child(scroll::field(
                            TextBox::MONO_XS
                                .input_or_disabled(&e.input, c, disabled, 0.5)
                                .aria_label(label),
                        ))
                })
                .map(IntoElement::into_any_element)
                .unwrap_or_else(|| div().child("").into_any_element())
        };
        let mut card = card_plain(c).child(section_title(
            "Model & UI",
            Some("Defaults Claude Code reads on startup."),
            c,
        ));
        if rows.model {
            card = card.child(field_with_note(
                "Model",
                override_note_el("model", self.override_note_text(scope, "model")),
                text_of("model", "Model"),
                c,
            ));
        }
        if rows.cli_theme {
            card = card.child(field_with_note(
                "Theme (CLI rendering)",
                override_note_el("theme", self.override_note_text(scope, "theme")),
                self.choice_row(
                    scope,
                    "theme",
                    "Theme (CLI rendering)",
                    &SDK_THEMES,
                    theme,
                    cx,
                ),
                c,
            ));
        }
        if rows.output_style {
            card = card.child(field_with_note(
                "Output style",
                override_note_el("outputStyle", self.override_note_text(scope, "outputStyle")),
                self.choice_row(
                    scope,
                    "outputStyle",
                    "Output style",
                    &OUTPUT_STYLES,
                    style,
                    cx,
                ),
                c,
            ));
        }
        if rows.status_line {
            card = card
                .child(field(
                    "Status line script",
                    text_of("statusLine.command", "Status line script"),
                    c,
                ))
                .child(field(
                    "Refresh interval (s)",
                    text_of("statusLine.refreshInterval", "Refresh interval (s)"),
                    c,
                ));
        }
        card
    }

    /// A Model & UI `<select>` (`settings-<key>`, its options
    /// `settings-<key>-<index>`): "(unset)" first, then each option. A
    /// value that is none of them shows the first, as React's
    /// `<select value>` does. A pick edits the draft. `label` is its `Field`'s, the name the
    /// combo box is read by.
    fn choice_row(
        &self,
        scope: Scope,
        key: &'static str,
        label: &'static str,
        options: &'static [&'static str],
        current: Option<String>,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let choices: Vec<Option<&'static str>> = std::iter::once(None)
            .chain(options.iter().map(|o| Some(*o)))
            .collect();
        let selected = choices
            .iter()
            .position(|c| *c == current.as_deref())
            .or(Some(0));
        let id = format!("settings-{key}");
        let spec = claudius_select::Spec::new(
            claudius_select::Ids::new(id.clone()).options(id),
            choices.iter().map(|c| c.unwrap_or("(unset)")),
            selected,
        )
        .keys((0..choices.len()).map(|i| i.to_string()))
        // The `<label>` around the `<select>` (page.tsx:585, :601).
        .label(label);
        self.page_select(scope, spec, cx, move |this, i, cx| {
            if let Some(choice) = choices.get(i).copied() {
                this.commit_choice(scope, key, choice, cx);
            }
        })
    }
}

impl SettingsScreen {
    /// The scope bar's file path (page.tsx:377-379, U21p13b): the active
    /// scope's file as the last good read reported it (`active?.path ??
    /// "—"`), so a failed read or a workspace switch keeps the last one.
    pub fn scope_path(&self) -> String {
        self.paths
            .get(&self.active)
            .cloned()
            .unwrap_or_else(|| "\u{2014}".to_owned())
    }

    /// The React page's scope bar (page.tsx:362-380): the tabs User,
    /// Project and Local (`flex items-center gap-2`), then the active
    /// scope's file (`ml-2 truncate font-mono text-[10px]
    /// text-[var(--muted)]`). The active tab's label is the page's
    /// foreground; the others' are `text-[var(--muted)]
    /// hover:text-[var(--foreground)]` (page.tsx:368-370, U21p13d).
    fn scope_tabs(&self, c: &Colors, cx: &mut Context<Self>) -> Div {
        let path = SharedString::from(self.scope_path());
        let foreground = c.foreground;
        let mut tabs = div().flex().items_center().gap(px(8.));
        for (index, scope) in Scope::ALL.into_iter().enumerate() {
            let selected = self.active == scope;
            let available = self.scope_available(scope);
            tabs = tabs.child(
                div()
                    .id(("scope-tab", index))
                    // page.tsx:363-376.
                    .pressable(Role::Button, scope_label(scope), c.accent)
                    .opacity(if available { 1. } else { 0.5 })
                    .debug_selector(move || format!("scope-tab-{}", scope.as_str()))
                    .px(px(12.))
                    .py(px(4.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(c.border)
                    .bg(if selected { c.panel_2 } else { c.panel })
                    .text_color(if selected { c.foreground } else { c.muted })
                    .hover(move |s| s.text_color(foreground))
                    .text_size(px(12.))
                    .child(scope_label(scope))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.show_scope(scope, cx);
                    }))
                    .a11y(),
            );
        }
        tabs.child(
            div()
                .debug_selector(|| "settings-scope-path".into())
                .ml(px(8.))
                .min_w_0()
                .truncate()
                .font_family(claudius_gpui_theme::fonts::MONO)
                .text_size(px(10.))
                .text_color(c.muted)
                .test_text(path.clone())
                .child(path),
        )
    }

    /// The React page's "Web app theme": one button per palette.
    fn theme_section(&self, c: &Colors, cx: &mut Context<Self>) -> Div {
        let mut buttons = div().flex().flex_wrap().gap(px(8.));
        for (index, (theme, (bg, accent))) in ThemeName::ALL
            .iter()
            .copied()
            .zip(THEME_PREVIEWS)
            .enumerate()
        {
            let selected = self.current_theme == Some(theme);
            buttons = buttons.child(
                div()
                    .id(("theme", index))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(12.))
                    .py(px(6.))
                    .rounded(px(6.))
                    .border_1()
                    .map(|d| choice(d, selected, c))
                    .text_size(px(12.))
                    .child(
                        div()
                            .flex()
                            .gap(px(4.))
                            .child(
                                div()
                                    .w(px(12.))
                                    .h(px(12.))
                                    .rounded(px(3.))
                                    .border_1()
                                    .border_color(gpui_kit::hsla(0., 0., 0., 0.1))
                                    .bg(hex(bg)),
                            )
                            .child(
                                div()
                                    .w(px(12.))
                                    .h(px(12.))
                                    .rounded(px(3.))
                                    .border_1()
                                    .border_color(gpui_kit::hsla(0., 0., 0., 0.1))
                                    .bg(hex(accent)),
                            ),
                    )
                    .child(theme.label())
                    // page.tsx:411-431.
                    .pressable(Role::Button, theme.label(), c.accent)
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(SettingsEvent::Theme(theme));
                    }))
                    .a11y(),
            );
        }
        div()
            .w(px(640.))
            .max_w_full()
            .p(px(16.))
            .rounded(px(8.))
            .border_1()
            .border_color(c.border)
            .bg(c.panel)
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Web app theme"),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(c.muted)
                            .child("Applies to this app only."),
                    ),
            )
            .child(buttons)
    }
}

/// A `#rrggbb` colour.
fn hex(value: &str) -> gpui_kit::Hsla {
    let n = u32::from_str_radix(value.trim_start_matches('#'), 16).unwrap_or(0);
    gpui_kit::rgb((n << 8) | 0xff).into()
}

/// U19f: the "Self-update" card, its "Open updater" passed on as the
/// page's own link (`SettingsEvent::Navigate`).
fn updater_card(
    cx: &mut Context<SettingsScreen>,
) -> (Entity<claudius_updater::UpdaterCard>, Subscription) {
    let card = cx.new(|_| claudius_updater::UpdaterCard::new(ThemeName::Dark));
    let sub = cx.subscribe(
        &card,
        |_, _, ev: &claudius_updater::CardEvent, cx| match ev {
            claudius_updater::CardEvent::Navigate(url) => cx.emit(SettingsEvent::Navigate(url)),
        },
    );
    (card, sub)
}

/// The screen's constructor for the shell, which keeps it as an entity.
pub fn new_screen(
    data: Arc<dyn SettingsData>,
    cwd: String,
    cx: &mut App,
) -> Entity<SettingsScreen> {
    cx.new(|cx| SettingsScreen::new(data, cwd, cx))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn enabled_plugins_matches_json_stringify_with_nullish_default() {
        assert_eq!(enabled_plugins_text(&json!({})), "{}");
        assert_eq!(enabled_plugins_text(&json!({"enabledPlugins": null})), "{}");
        assert_eq!(
            enabled_plugins_text(&json!({"enabledPlugins": false})),
            "false"
        );
        assert_eq!(
            enabled_plugins_text(&json!({"enabledPlugins": {"z": 1.0, "2": 1e21, "1": -0.0}})),
            r#"{
  "1": 0,
  "2": 1e+21,
  "z": 1
}"#
        );
    }

    #[test]
    fn flip_bool_flips_only_that_boolean() {
        let before = json!({ "includeCoAuthoredBy": true, "model": "opus" });
        let after = flip_bool(&before, "includeCoAuthoredBy").unwrap();
        assert_eq!(
            after,
            json!({ "includeCoAuthoredBy": false, "model": "opus" })
        );
    }

    #[test]
    fn flip_bool_refuses_non_booleans_and_missing_keys() {
        let s = json!({ "model": "opus" });
        assert_eq!(flip_bool(&s, "model"), None);
        assert_eq!(flip_bool(&s, "missing"), None);
        assert_eq!(flip_bool(&json!([true]), "0"), None);
    }

    #[test]
    fn set_string_replaces_only_that_string() {
        let before = json!({ "model": "opus", "theme": "dark" });
        let after = set_string(&before, "model", "sonnet").unwrap();
        assert_eq!(after, json!({ "model": "sonnet", "theme": "dark" }));
    }

    #[test]
    fn a_raw_file_that_is_not_an_object_is_not_a_settings_file() {
        assert!(!parse_json_edit("[1, 2]").unwrap().is_object());
        assert!(
            parse_json_edit("{\"model\": \"opus\"}")
                .unwrap()
                .is_object()
        );
    }

    #[test]
    fn set_key_replaces_one_value_of_any_kind() {
        let before = json!({ "permissions": { "allow": [] }, "model": "opus" });
        let after = set_key(&before, "permissions", json!({ "allow": ["Bash(ls:*)"] })).unwrap();
        assert_eq!(
            after,
            json!({ "permissions": { "allow": ["Bash(ls:*)"] }, "model": "opus" })
        );
        assert_eq!(set_key(&json!([1]), "x", json!(2)), None);
    }

    #[test]
    fn parse_json_edit_reads_json_and_names_the_error() {
        assert_eq!(parse_json_edit(" [1, \"a\"] "), Ok(json!([1, "a"])));
        assert_eq!(parse_json_edit("5"), Ok(json!(5)));
        assert!(
            parse_json_edit("{not json")
                .unwrap_err()
                .starts_with("not valid JSON")
        );
    }

    #[test]
    fn set_choice_sets_or_unsets_the_option() {
        let s = json!({ "theme": "dark" });
        assert_eq!(
            set_choice(&s, "theme", Some("light")).unwrap(),
            json!({ "theme": "light" })
        );
        assert_eq!(set_choice(&s, "theme", None).unwrap(), json!({}));
    }

    #[test]
    fn the_status_line_command_and_refresh_round_trip() {
        let s = json!({});
        let with_cmd = set_status_command(&s, "/bin/line.sh").unwrap();
        assert_eq!(
            with_cmd,
            json!({ "statusLine": { "type": "command", "command": "/bin/line.sh" } })
        );
        let refreshed = set_status_refresh(&with_cmd, "30").unwrap();
        assert_eq!(refreshed["statusLine"]["refreshInterval"], json!(30));
        let halves = set_status_refresh(&with_cmd, " 2.5 ").unwrap();
        assert_eq!(halves["statusLine"]["refreshInterval"], json!(2.5));
        assert_eq!(
            set_status_command(&s, " /bin/line.sh ").unwrap(),
            with_cmd,
            "trimmed"
        );
        assert_eq!(set_status_command(&with_cmd, "  ").unwrap(), json!({}));
        assert_eq!(
            set_status_refresh(&s, "5"),
            None,
            "no status line, no interval"
        );
        assert_eq!(set_status_refresh(&with_cmd, "soon"), None);
        assert_eq!(set_status_command(&with_cmd, "").unwrap(), json!({}));
    }

    #[test]
    fn set_flag_turns_on_and_removes_when_off() {
        let s = json!({ "model": "opus" });
        assert_eq!(
            set_flag(&s, "autoDreamEnabled", true).unwrap()["autoDreamEnabled"],
            true
        );
        let on = json!({ "autoDreamEnabled": true });
        assert_eq!(set_flag(&on, "autoDreamEnabled", false).unwrap(), json!({}));
    }

    /// GF228.
    #[test]
    fn auto_dream_can_be_turned_off() {
        let mut s = json!({});
        for want in [
            json!({"autoDreamEnabled": true}),
            json!({"autoDreamEnabled": false}),
            json!({}),
        ] {
            s = next_auto_dream(&s).unwrap();
            assert_eq!(s, want);
        }
    }

    #[test]
    fn set_list_splits_trims_and_drops_empty_items() {
        let s = json!({});
        let set = set_list(&s, "claudeMdExcludes", " **/secrets/**, vendor/** ,, ").unwrap();
        assert_eq!(
            set["claudeMdExcludes"],
            json!(["**/secrets/**", "vendor/**"])
        );
        assert_eq!(
            set_list(&set, "claudeMdExcludes", " , ").unwrap(),
            json!({})
        );
    }

    #[test]
    fn default_on_switches_remove_the_key_when_on() {
        let s = json!({ "spellcheckEnabled": false });
        assert_eq!(
            set_default_on(&s, "spellcheckEnabled", true).unwrap(),
            json!({})
        );
        assert_eq!(
            set_default_on(&json!({}), "spellcheckEnabled", false).unwrap(),
            json!({ "spellcheckEnabled": false })
        );
    }

    #[test]
    fn asap_writes_the_mode_when_on() {
        let on = set_asap(&json!({}), "queueDispatchMode", true).unwrap();
        assert_eq!(on, json!({ "queueDispatchMode": "asap" }));
        assert_eq!(
            set_asap(&on, "queueDispatchMode", false).unwrap(),
            json!({})
        );
    }

    #[test]
    fn set_env_adds_and_remove_env_drops_the_empty_map() {
        let s = json!({ "model": "opus" });
        let added = set_env(&s, "API_REGION", "eu").unwrap();
        assert_eq!(added["env"], json!({ "API_REGION": "eu" }));
        let edited = set_env(&added, "API_REGION", "us").unwrap();
        assert_eq!(edited["env"]["API_REGION"], "us");
        assert_eq!(
            remove_env(&edited, "API_REGION").unwrap(),
            json!({ "model": "opus" })
        );
    }

    #[test]
    fn set_worktree_list_keeps_siblings_and_drops_an_empty_object() {
        let s = json!({ "worktree": { "baseRef": "main" } });
        let set = set_worktree_list(&s, "sparsePaths", "apps/web, packages/ui").unwrap();
        assert_eq!(
            set["worktree"],
            json!({ "baseRef": "main", "sparsePaths": ["apps/web", "packages/ui"] })
        );
        let cleared = set_worktree_list(
            &json!({ "worktree": { "sparsePaths": ["a"] } }),
            "sparsePaths",
            " , ",
        )
        .unwrap();
        assert_eq!(cleared, json!({}));
    }

    #[test]
    fn the_resume_numbers_read_as_the_react_page_writes_them() {
        assert_eq!(
            format_session_age(RESUME_SUMMARY_MIN_IDLE_MINUTES),
            "1h 10m"
        );
        assert_eq!(format_token_count(RESUME_SUMMARY_MIN_TOKENS), "100k");
        assert_eq!(format_session_age(45.0), "45m");
        assert_eq!(format_session_age(180.0), "3h");
        assert_eq!(format_session_age(60.0 * 24.0 * 2.0), "2d");
        assert_eq!(format_token_count(950.0), "950");
        assert_eq!(format_token_count(1_200_000.0), "1.2M");
    }

    #[test]
    fn set_string_refuses_non_strings_and_missing_keys() {
        let s = json!({ "includeCoAuthoredBy": true });
        assert_eq!(set_string(&s, "includeCoAuthoredBy", "x"), None);
        assert_eq!(set_string(&s, "missing", "x"), None);
    }
}
