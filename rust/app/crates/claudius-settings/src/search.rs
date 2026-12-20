//! The "Search settings" box (`app/settings/page.tsx:180`): a
//! case-insensitive substring filter over each section's keywords. A
//! self-contained section shows or hides whole; "Model & UI" and "Memory"
//! match row by row (a match on the section's title shows all its rows);
//! the catalog sections keep only their matching fields and drop out when
//! none match. Raw JSON mode ignores the query.

use crate::catalog::{SettingMeta, catalog_sections};

/// The "Model & UI" rows a query keeps (page.tsx:220).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ModelUiRows {
    pub model: bool,
    pub cli_theme: bool,
    pub output_style: bool,
    /// The status-line script and its refresh interval.
    pub status_line: bool,
}

impl ModelUiRows {
    /// `sModelUi`: any row shows.
    pub fn any(&self) -> bool {
        self.model || self.cli_theme || self.output_style || self.status_line
    }
}

/// The "Memory" rows a query keeps (page.tsx:227).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MemoryRows {
    pub auto_memory: bool,
    pub auto_dream: bool,
    pub auto_memory_directory: bool,
    pub claude_md_excludes: bool,
}

impl MemoryRows {
    /// `sMemory`: any row shows.
    pub fn any(&self) -> bool {
        self.auto_memory || self.auto_dream || self.auto_memory_directory || self.claude_md_excludes
    }
}

/// What the page shows for a query.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Visibility {
    /// `q`: the query trimmed and lower-cased (`""` in Raw JSON mode).
    pub q: String,
    pub editor: bool,
    pub theme: bool,
    pub previews: bool,
    pub chat_size: bool,
    /// Desktop only, so the platform gate is folded in.
    pub link_target: bool,
    pub updater: bool,
    pub shortcuts: bool,
    pub rate_limit: bool,
    pub context: bool,
    pub resume_summary: bool,
    pub goal_banner: bool,
    /// The chat layout: the session tabs' placement.
    pub layout: bool,
    pub backup: bool,
    /// Desktop only, as `link_target`.
    pub file_permissions: bool,
    pub worktree: bool,
    pub model_ui: ModelUiRows,
    pub memory: MemoryRows,
    pub chat: bool,
    pub env: bool,
    pub plugins: bool,
    pub other: bool,
    /// `catalogEntries`: each catalog section with its matching fields.
    pub catalog: Vec<(&'static str, Vec<&'static SettingMeta>)>,
}

impl Visibility {
    /// `anyMatch` (page.tsx:255).
    pub fn any_match(&self) -> bool {
        self.editor
            || self.theme
            || self.previews
            || self.chat_size
            || self.link_target
            || self.updater
            || self.shortcuts
            || self.rate_limit
            || self.context
            || self.resume_summary
            || self.goal_banner
            || self.layout
            || self.backup
            || self.file_permissions
            || self.worktree
            || self.model_ui.any()
            || self.memory.any()
            || self.chat
            || self.env
            || self.plugins
            || self.other
            || !self.catalog.is_empty()
    }

    /// `noMatches`: a query that hides everything ("No settings match").
    pub fn no_matches(&self) -> bool {
        !self.q.is_empty() && !self.any_match()
    }

    /// The "Filtered by …" banner (page.tsx:356): a query that keeps some.
    pub fn filtered(&self) -> bool {
        !self.q.is_empty() && self.any_match()
    }
}

/// `query.trim().toLowerCase()`.
pub fn normalize_query(query: &str) -> String {
    claudius_agent::js::trim(query).to_lowercase()
}

/// What shows for `query` (page.tsx:184). `raw` is the Raw JSON mode, which
/// ignores the query; `desktop` is `isElectron` (the native app is the
/// desktop app).
pub fn visibility(query: &str, raw: bool, desktop: bool) -> Visibility {
    let q = if raw {
        String::new()
    } else {
        normalize_query(query)
    };
    let show = |keywords: &str| q.is_empty() || keywords.to_lowercase().contains(&q);

    let f_model_ui = show("model & ui defaults startup");
    let model_ui = ModelUiRows {
        model: f_model_ui || show("model"),
        cli_theme: f_model_ui || show("theme (cli rendering)"),
        output_style: f_model_ui || show("output style"),
        status_line: f_model_ui || show("status line script refresh interval padding"),
    };
    let f_memory = show("memory");
    let memory = MemoryRows {
        auto_memory: f_memory || show("automemoryenabled auto-memory"),
        auto_dream: f_memory || show("autodreamenabled auto-dream consolidation"),
        auto_memory_directory: f_memory || show("automemorydirectory directory"),
        claude_md_excludes: f_memory || show("claudemdexcludes comma-separated globs"),
    };
    let catalog = catalog_sections()
        .into_iter()
        .map(|(section, metas)| {
            let forced = show(section);
            let visible: Vec<&'static SettingMeta> = metas
                .into_iter()
                .filter(|m| forced || show(&format!("{} {}", m.key, m.desc)))
                .collect();
            (section, visible)
        })
        .filter(|(_, visible)| !visible.is_empty())
        .collect();

    Visibility {
        editor: show(
            "open in editor file paths tool blocks url scheme editor vscode click-through",
        ),
        theme: show("web app theme dark light color appearance browser ui"),
        previews: show("previews images html render inline chat file browser preview toggle"),
        chat_size: show(
            "chat size column width font body text reading column display zoom typography big screen large display retina",
        ),
        link_target: desktop
            && show("link target external browser in-app viewer click open hyperlink electron"),
        updater: show("updater auto update version release channel app update install"),
        shortcuts: show("keyboard shortcuts keybindings tab cycling navigation side nav workspace"),
        rate_limit: show("rate limit warning threshold usage pill chat"),
        context: show("context window warning compact banner threshold nudge chat"),
        resume_summary: show(
            "resume from summary idle stale session compact tokens prompt cache don't ask again",
        ),
        goal_banner: show("session goal prompt banner hide show header objective chat"),
        layout: show(
            "layout tab placement session tabs strip bar vertical horizontal left right top dock sidebar activity panel right rail collapse hide show",
        ),
        backup: show("backup restore export import config bundle json snapshot"),
        file_permissions: desktop
            && show(
                "file permissions macos tcc documents desktop downloads pictures music movies access folder privacy claude code",
            ),
        worktree: show(
            "worktree sparse paths sparsepaths sparse-checkout cone monorepo symlink directories symlinkdirectories node_modules disk bloat",
        ),
        model_ui,
        memory,
        chat: show(
            "chat promptsuggestionenabled prompt suggestion follow-up chips composer emojicompletionenabled emoji shortcode autocomplete heart spellcheckenabled spellcheck spelling underline misspelled",
        ),
        env: show("environment env variables key value"),
        plugins: show(
            "plugins enabled plugin marketplace syncclaudeaiplugins syncclaudeaiskills sync claude.ai account skills",
        ),
        other: show("other keys custom advanced extra json"),
        catalog,
        q,
    }
}
