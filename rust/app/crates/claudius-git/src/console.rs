//! What the page writes to its console (page.tsx:254 `pushConsoleEntry`),
//! the one-liner its inline errors show (page.tsx:89 `summarizeGitError`),
//! and the console panel's own rules (`components/git/GitConsole.tsx`): the
//! prompt and its history, the error count and the copied transcript, and
//! the page's run of a typed command (page.tsx:960 `runConsoleCommand`:
//! `MUTATING_GIT_SUBCOMMANDS`, the output it logs).

use std::sync::Arc;

use crate::types::{ShellOut, is_js_whitespace, js_len, js_slice_to, js_trim, js_trim_end};

/// `CONSOLE_MAX_ENTRIES`.
pub const CONSOLE_MAX_ENTRIES: usize = 200;
/// `CONSOLE_MAX_OUTPUT_CHARS`.
pub const CONSOLE_MAX_OUTPUT_CHARS: usize = 8000;

/// `[\w-]+` at the start: its byte length.
fn word_len(s: &str) -> usize {
    s.bytes()
        .take_while(|b| *b == b'_' || *b == b'-' || b.is_ascii_alphanumeric())
        .count()
}

/// The end of `/^git [\w-]+(?: [\w-]+)* exited -?\d+:\s*/` in `s`, if it
/// matches. The words are maximal (a shorter one leaves a word character
/// where a space must be), so the backtracking engine's first match is the
/// longest run of words that ` exited <n>:` follows.
pub fn git_failure_prefix_len(s: &str) -> Option<usize> {
    let body = s.strip_prefix("git ")?;
    let mut ends = Vec::new();
    let mut at = word_len(body);
    if at == 0 {
        return None;
    }
    ends.push(at);
    while body[at..].starts_with(' ') {
        let n = word_len(&body[at + 1..]);
        if n == 0 {
            break;
        }
        at += 1 + n;
        ends.push(at);
    }
    for end in ends.into_iter().rev() {
        let Some(rest) = body[end..].strip_prefix(" exited ") else {
            continue;
        };
        let rest = rest.strip_prefix('-').unwrap_or(rest);
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 {
            continue;
        }
        let Some(after) = rest[digits..].strip_prefix(':') else {
            continue;
        };
        let ws = after.len() - after.trim_start_matches(is_js_whitespace).len();
        return Some(s.len() - after.len() + ws);
    }
    None
}

/// `input.replace(/^git … exited N:\s*/, "")`.
pub fn strip_git_failure_prefix(s: &str) -> &str {
    match git_failure_prefix_len(s) {
        Some(n) => &s[n..],
        None => s,
    }
}

/// `summarizeGitError` (page.tsx:89): the `GitFailure` prefix dropped, the
/// first non-blank line (trimmed), cut at 200 UTF-16 units with `…`.
pub fn summarize_git_error(input: &str) -> String {
    let cleaned = js_trim(strip_git_failure_prefix(input));
    let first = cleaned
        .split('\n')
        .map(|l| js_trim(l.strip_suffix('\r').unwrap_or(l)))
        .find(|l| !l.is_empty())
        .unwrap_or(cleaned);
    if js_len(first) > 200 {
        format!("{}…", js_slice_to(first, 200))
    } else {
        first.to_owned()
    }
}

/// The banner's line (page.tsx:1792): `.split("\n")[0]`.
pub fn first_line(s: &str) -> &str {
    s.split('\n').next().unwrap_or_default()
}

/// `GitConsoleEntry["status"]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConsoleStatus {
    Ok,
    Error,
    Info,
}

impl ConsoleStatus {
    /// `data-status`.
    pub fn as_str(self) -> &'static str {
        match self {
            ConsoleStatus::Ok => "ok",
            ConsoleStatus::Error => "error",
            ConsoleStatus::Info => "info",
        }
    }
}

/// One console row (`GitConsoleEntry` without its React id).
#[derive(Clone, Debug, PartialEq)]
pub struct ConsoleEntry {
    /// Epoch ms (`Date.now()`).
    pub timestamp: f64,
    /// The workspace root (`consoleCwd`).
    pub cwd: Option<String>,
    pub command: String,
    pub status: ConsoleStatus,
    pub output: String,
}

/// `Date.now()`, replaceable (the tests and the screenshots pin it).
#[derive(Clone)]
pub struct Clock(pub Arc<dyn Fn() -> f64 + Send + Sync>);

impl Clock {
    /// The wall clock.
    pub fn system() -> Clock {
        Clock(Arc::new(|| {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0., |d| d.as_millis() as f64)
        }))
    }

    /// Always `ms`.
    pub fn fixed(ms: f64) -> Clock {
        Clock(Arc::new(move || ms))
    }

    pub fn now(&self) -> f64 {
        (self.0)()
    }
}

impl Default for Clock {
    fn default() -> Self {
        Clock::system()
    }
}

impl std::fmt::Debug for Clock {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Clock")
    }
}

/// Every clock is the same clock (the state compares without it).
impl PartialEq for Clock {
    fn eq(&self, _: &Clock) -> bool {
        true
    }
}

/// `MIN_HEIGHT` / `MAX_HEIGHT` / `CONSOLE_DEFAULT` (page.tsx:225).
pub const CONSOLE_MIN: f64 = 80.;
pub const CONSOLE_MAX: f64 = 600.;
pub const CONSOLE_DEFAULT: f64 = 200.;

/// The console's height from `localStorage` (page.tsx:235): the default
/// when missing or not finite, else clamped.
pub fn console_height(raw: Option<&str>) -> f64 {
    let Some(raw) = raw.filter(|r| !r.is_empty()) else {
        return CONSOLE_DEFAULT;
    };
    let n = crate::types::js_number_of(raw);
    if !n.is_finite() {
        return CONSOLE_DEFAULT;
    }
    n.clamp(CONSOLE_MIN, CONSOLE_MAX)
}

/// `pushConsoleEntry`'s output (page.tsx:273): the `GitFailure` prefix
/// dropped, `trimEnd`, capped at 8000 UTF-16 units with a count of the rest.
pub fn console_output(output: &str) -> String {
    let cleaned = js_trim_end(strip_git_failure_prefix(output));
    let len = js_len(cleaned);
    if len > CONSOLE_MAX_OUTPUT_CHARS {
        format!(
            "{}\n… {} more chars omitted",
            js_slice_to(cleaned, CONSOLE_MAX_OUTPUT_CHARS),
            len - CONSOLE_MAX_OUTPUT_CHARS
        )
    } else {
        cleaned.to_owned()
    }
}

/// The console: the page's entries, open flag and height (page.tsx:230),
/// and the panel's prompt (GitConsole.tsx:94).
#[derive(Clone, Debug, PartialEq)]
pub struct Console {
    pub entries: Vec<ConsoleEntry>,
    pub open: bool,
    pub height: f64,
    /// `consoleCwd`: the workspace's root.
    pub cwd: Option<String>,
    pub clock: Clock,
    pub prompt: Prompt,
    /// The copy-errors button's ✓ (1.2 s).
    pub copied_errors: bool,
}

impl Default for Console {
    fn default() -> Self {
        Console {
            entries: Vec::new(),
            open: false,
            height: CONSOLE_DEFAULT,
            cwd: None,
            clock: Clock::default(),
            prompt: Prompt::default(),
            copied_errors: false,
        }
    }
}

impl Console {
    /// `pushConsoleEntry`: the newest 200 kept; an error opens the panel.
    pub fn push(&mut self, command: impl Into<String>, status: ConsoleStatus, output: &str) {
        if self.entries.len() >= CONSOLE_MAX_ENTRIES {
            let drop = self.entries.len() - CONSOLE_MAX_ENTRIES + 1;
            self.entries.drain(..drop);
        }
        self.entries.push(ConsoleEntry {
            timestamp: self.clock.now(),
            cwd: self.cwd.clone(),
            command: command.into(),
            status,
            output: console_output(output),
        });
        if status == ConsoleStatus::Error {
            self.open = true;
        }
    }

    pub fn last(&self) -> Option<&ConsoleEntry> {
        self.entries.last()
    }

    /// `errorCount`.
    pub fn error_count(&self) -> usize {
        self.entries
            .iter()
            .filter(|e| e.status == ConsoleStatus::Error)
            .count()
    }

    /// The Clear button (`onClear`): the entries go, the prompt's history
    /// stays.
    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

/// The copy button's title (GitConsole.tsx:298).
pub fn copy_errors_title(n: usize) -> String {
    if n == 0 {
        "Copy all errors (none yet)".into()
    } else {
        format!(
            "Copy all {n} error{} to clipboard",
            if n == 1 { "" } else { "s" }
        )
    }
}

/// The collapsed strip's button as a screen reader names it: its text,
/// "Console", then the entries' count and the errors' pill when they show
/// (GitConsole.tsx:233-255).
pub fn toggle_name(entries: usize, errors: usize) -> String {
    let mut name = String::from("Console");
    if entries > 0 {
        name.push_str(&format!(" {entries}"));
    }
    if errors > 0 {
        name.push_str(&format!(" {errors} err"));
    }
    name
}

/// `formatTime` (GitConsole.tsx:63): local `HH:mm:ss.SSS`.
pub fn format_time(ms: f64) -> String {
    format_time_in(ms, &chrono::Local)
}

/// `formatTime` in `tz` (the golden replays it in UTC, as recorded). An
/// Invalid Date (NaN, past ±8.64e15 ms) gives the TS's `NaN` fields.
pub fn format_time_in<Tz: chrono::TimeZone>(ms: f64, tz: &Tz) -> String
where
    Tz::Offset: std::fmt::Display,
{
    use chrono::Offset as _;
    if !ms.is_finite() || ms.abs() > 8.64e15 {
        return "NaN:NaN:NaN.NaN".to_owned();
    }
    // TimeClip truncates toward zero, as `as` does.
    let ms = ms as i64;
    let utc = chrono::DateTime::from_timestamp_millis(ms)
        // Past chrono's ±262,143 years (a Date reaches ±275,760): the
        // offset at chrono's edge.
        .unwrap_or(if ms < 0 {
            chrono::DateTime::<chrono::Utc>::MIN_UTC
        } else {
            chrono::DateTime::<chrono::Utc>::MAX_UTC
        });
    let offset = tz.offset_from_utc_datetime(&utc.naive_utc()).fix();
    let day = (ms + i64::from(offset.local_minus_utc()) * 1000).rem_euclid(86_400_000);
    format!(
        "{:02}:{:02}:{:02}.{:03}",
        day / 3_600_000,
        day / 60_000 % 60,
        day / 1000 % 60,
        day % 1000
    )
}

/// `copyErrors`' text (GitConsole.tsx:208): each error as
/// `<time> [<cwd>] <command>` and its output, blank-line separated; `None`
/// with no errors.
pub fn copy_errors_text(entries: &[ConsoleEntry]) -> Option<String> {
    let errors: Vec<String> = entries
        .iter()
        .filter(|e| e.status == ConsoleStatus::Error)
        .map(|e| {
            let cwd = e
                .cwd
                .as_ref()
                .map(|c| format!("[{c}] "))
                .unwrap_or_default();
            let header = format!("{} {cwd}{}", format_time(e.timestamp), e.command);
            if e.output.is_empty() {
                header
            } else {
                format!("{header}\n{}", js_trim_end(&e.output))
            }
        })
        .collect();
    (!errors.is_empty()).then(|| errors.join("\n\n"))
}

// ---- the prompt -----------------------------------------------------------

/// The prompt's state (GitConsole.tsx:94): the input, the submitted
/// commands, where ↑ / ↓ is in them (`None`: editing fresh input) and the
/// text from before the first ↑.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Prompt {
    pub input: String,
    pub history: Vec<String>,
    pub history_index: Option<usize>,
    pub draft: String,
    pub running: bool,
    /// Bumped whenever the model rewrites `input` (the view copies it into
    /// its text field when this moves).
    pub revision: u64,
}

/// The placeholder (GitConsole.tsx:429).
pub const PROMPT_PLACEHOLDER: &str = "git status -sb   /   bun run lint   /   ls -la | head";
pub const PROMPT_RUNNING: &str = "running…";

impl Prompt {
    fn set_input(&mut self, s: String) {
        self.input = s;
        self.revision += 1;
    }

    /// `onChange`: a typed edit leaves history recall.
    pub fn typed(&mut self, s: &str) {
        self.input = s.to_owned();
        self.history_index = None;
    }

    /// `submitCommand`'s gate: the trimmed command, unless empty, running
    /// or `disabled` (`promptDisabled`). Starts the run.
    pub fn begin(&mut self, disabled: bool) -> Option<String> {
        let command = js_trim(&self.input).to_owned();
        if command.is_empty() || self.running || disabled {
            return None;
        }
        self.running = true;
        Some(command)
    }

    /// The run is over: the command into the history (unless it repeats
    /// the last one), the input and the draft cleared.
    pub fn finished(&mut self, command: &str) {
        if self.history.last().map(String::as_str) != Some(command) {
            self.history.push(command.to_owned());
        }
        self.set_input(String::new());
        self.draft.clear();
        self.history_index = None;
        self.running = false;
    }

    /// ↑ (GitConsole.tsx:175): `false` when there's no history (the key is
    /// left alone).
    pub fn up(&mut self) -> bool {
        if self.history.is_empty() {
            return false;
        }
        if self.history_index.is_none() {
            self.draft = self.input.clone();
        }
        let next = match self.history_index {
            None => self.history.len() - 1,
            Some(i) => i.saturating_sub(1),
        };
        self.history_index = Some(next);
        let text = self.history.get(next).cloned().unwrap_or_default();
        self.set_input(text);
        true
    }

    /// ↓ (GitConsole.tsx:186): past the newest, the draft comes back.
    pub fn down(&mut self) -> bool {
        let Some(i) = self.history_index else {
            return false;
        };
        let next = i + 1;
        if next >= self.history.len() {
            self.history_index = None;
            let d = self.draft.clone();
            self.set_input(d);
        } else {
            self.history_index = Some(next);
            let text = self.history.get(next).cloned().unwrap_or_default();
            self.set_input(text);
        }
        true
    }

    /// The submit button: `running || promptDisabled || !input.trim()`.
    pub fn can_submit(&self, disabled: bool) -> bool {
        !self.running && !disabled && !js_trim(&self.input).is_empty()
    }

    pub fn placeholder(&self) -> &'static str {
        if self.running {
            PROMPT_RUNNING
        } else {
            PROMPT_PLACEHOLDER
        }
    }
}

// ---- the page's run of a typed command -------------------------------------

/// `MUTATING_GIT_SUBCOMMANDS` (page.tsx:52).
pub const MUTATING_GIT_SUBCOMMANDS: [&str; 24] = [
    "add",
    "am",
    "apply",
    "branch",
    "checkout",
    "cherry-pick",
    "clean",
    "clone",
    "commit",
    "fetch",
    "merge",
    "mv",
    "pull",
    "push",
    "rebase",
    "reset",
    "restore",
    "revert",
    "rm",
    "stash",
    "submodule",
    "switch",
    "tag",
    "worktree",
];

/// `SHELL_TIMEOUT_SEC` (page.tsx:80).
pub const SHELL_TIMEOUT_SEC: u32 = 120;

/// `const [first, second] = trimmed.split(/\s+/)`.
pub fn first_two_tokens(trimmed: &str) -> (&str, Option<&str>) {
    let mut parts = trimmed.split(is_js_whitespace);
    let first = parts.next().unwrap_or_default();
    // `/\s+/`: a run of whitespace is one separator (`trimmed` has none at
    // either end, so no empty token sits between two real ones).
    let second = parts.find(|p| !p.is_empty());
    (first, second)
}

/// `mutatesGit` (page.tsx:967): `git <subcommand>` with the subcommand in
/// the set. No quoting is honoured (`"git" merge` doesn't count).
pub fn mutates_git(trimmed: &str) -> bool {
    match first_two_tokens(trimmed) {
        ("git", Some(second)) => MUTATING_GIT_SUBCOMMANDS.contains(&second),
        _ => false,
    }
}

/// The entry an ok `shell` answer logs (page.tsx:989-1002): the status
/// from the exit code, and the output with its timeout / truncation notes.
pub fn shell_entry(j: &ShellOut) -> (ConsoleStatus, String) {
    let parts: Vec<&str> = [j.stdout.as_str(), j.stderr.as_str()]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect();
    let joined = parts.join("\n");
    let out = js_trim_end(&joined);
    let mut banner = String::new();
    if let Some(signal) = &j.signal {
        banner.push_str(&format!(
            "(timed out after {SHELL_TIMEOUT_SEC}s — killed by {signal})\n"
        ));
    }
    if j.truncated {
        banner.push_str("(output truncated — ran past the 16 MB cap)\n");
    }
    let ok = j.exited_zero();
    let body = if !out.is_empty() {
        out.to_owned()
    } else if ok {
        "(no output)".to_owned()
    } else {
        format!("exit {}", j.exit_text())
    };
    (
        if ok {
            ConsoleStatus::Ok
        } else {
            ConsoleStatus::Error
        },
        banner + &body,
    )
}
