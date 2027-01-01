//! `ChatSurface.tsx`'s `handleSend` (line 1939) and the `runNative` it
//! calls (line 1219), as pure functions from the sent text, the session's
//! [`SendFacts`] and the command lists to the [`Action`]s the TS performs,
//! in its order (U07d, U10c).
//!
//! - [`handle_send`]: the `pendingAsk` decline, the slash routing (a head
//!   that is a command name; a user command shadowing a built-in dialog;
//!   `--help`; `/fast`; native, external and SDK commands; the init's
//!   plugin commands; the unknown-command toast), the "Message queued."
//!   announce and the plain send.
//! - [`run_native`]: every `case` of `runNative`.
//! - [`start_goal`]: `startGoal` (CC 2.1.354), `/goal <text>`'s and
//!   `/goal <text>` sent with images ([`goal_command_with_images`]).
//! - [`settle`]: what a native command does once its promise settles
//!   (`/clear`'s new session, `/rename`, `/goal`, `/fork`,
//!   `/reload-plugins`, `/output-style`, `/add-dir`,
//!   `/install-github-app`'s remote-host lookup).
//!
//! Replayed against the real `handleSend` / `runNative` (cut out of the
//! TS and run over recording stubs) by `tests/composer_dispatch_golden.rs`.

use claudius_agent::js::{stringify, to_string, trim, truthy};
use claudius_client::effect::FetchOutcome;
use claudius_client::queue::SendOpts;
use claudius_client::state::ChatState;
use claudius_client::types::{DisplayBlock, Role};
use claudius_theme::prompt::{ColorCommand, PromptColor, color_command};
use serde_json::{Map, Value, json};

use crate::rules::encode_uri_component;
use crate::slash::{Handler, SLASH_COMMANDS, SdkCommand};
use crate::target::SessionCall;

pub mod helpers;

use helpers::*;

/// `showToast`'s own time (ChatSurface.tsx).
pub const TOAST_MS: f64 = 2200.0;
/// `/add-dir` in a chat whose project isn't known yet.
pub const CHAT_NOT_RUNNING: &str =
    "This chat isn't running, so no folder was added. Send a message first, then try again.";

/// `WARNING_TOAST_MS` (ChatSurface.tsx:135).
pub const WARNING_TOAST_MS: f64 = 6000.0;

/// `EXTERNAL_SLASH_MESSAGE` (ChatSurface.tsx:181).
pub fn external_message(id: &str) -> Option<&'static str> {
    match id {
        "tui" => Some(
            "Claudius IS the UI \u{2014} /tui switches between renderers in the terminal and has nowhere to switch to here",
        ),
        "voice" => Some("/voice is the terminal CLI's voice dictation mode"),
        _ => None,
    }
}

/// `SLASH_LINKS` (ChatSurface.tsx:208).
pub mod links {
    pub const CLAUDIUS_RELEASES: &str = "https://github.com/filipegarcia/claudius/releases";
    pub const UPGRADE_PLAN: &str = "https://claude.ai/upgrade/max";
    pub const CLAUDE_CODE_ISSUES: &str = "https://github.com/anthropics/claude-code/issues";
    pub const GITHUB_APP: &str = "https://github.com/apps/claude";
    pub const SLACK_APP: &str = "https://claude.com/slack";
    pub const STICKERS: &str = "https://www.stickermule.com/claudecode";
    pub const WEB_SETUP_DOCS: &str = "https://code.claude.com/docs/en/claude-code-on-the-web";
    pub const GITLAB_CI_DOCS: &str = "https://code.claude.com/docs/en/gitlab-ci-cd";
}

/// What `requestOpenModelPicker(detail)` would answer: whether a mounted
/// picker claims a bare `/model` / `/effort` (`open`), and a bare `/fast`
/// (`fast`: the picker shows a fast-mode row).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PickerClaim {
    pub open: bool,
    pub fast: bool,
}

/// What `handleSend` / `runNative` read: the session (`useSession()`),
/// and ChatSurface's own state around it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SendFacts {
    pub session_id: Option<String>,
    pub pending: bool,
    /// `session.pendingAsk?.requestId` (the first pending ask's).
    pub pending_ask: Option<String>,
    /// `session.slashCommands` (the init's names).
    pub slash_commands: Vec<String>,
    /// `useSdkCommands`' rich list (`undefined` until it loads).
    pub sdk_commands: Option<Vec<SdkCommand>>,
    /// `session.cwd` (as JSON: a string, or `null`).
    pub cwd: Value,
    pub has_goal: bool,
    pub has_user_messages: bool,
    /// The last assistant message's text blocks joined with `\n` (`None`:
    /// no assistant message).
    pub last_assistant_text: Option<String>,
    /// `session.effort` / `session.appliedEffort` (`None`: null or unset).
    pub effort: Option<String>,
    pub applied_effort: Option<String>,
    /// The advisor has turned off: `/advisor` only says so, or clears it.
    pub advisor_off: bool,
    pub ultracode: bool,
    /// `session.effortChangeWouldWait(level)` for each `/effort` level.
    pub effort_waits: Vec<(String, bool)>,
    // ---- ChatSurface's own state
    /// `activePromptColor`.
    pub prompt_color: Option<PromptColor>,
    /// `clearedFromSessionId`: the session a `/clear` left, for `/rewind`.
    pub cleared_from: Option<String>,
    pub picker: PickerClaim,
    /// `isZen` (the host's focus mode, [`crate::HostFacts::is_zen`]).
    pub is_zen: bool,
    /// `claudiusBridge?.isElectron` (the native app is the desktop app).
    pub is_electron: bool,
    /// `activeWorkspaceId`.
    pub workspace_id: Option<String>,
    /// `Math.random()` for a bare `/color` (a cosmetic pick).
    pub random: f64,
}

impl SendFacts {
    /// The session half, read off its state.
    pub fn of(state: &ChatState) -> SendFacts {
        let last_assistant_text = state
            .messages
            .iter()
            .rev()
            .find(|m| m.role == Role::Assistant)
            .map(|m| {
                m.blocks
                    .iter()
                    .filter_map(|b| match b {
                        DisplayBlock::Text { text, .. } => Some(text.as_str()),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            });
        let text = |v: &Value| v.as_str().map(str::to_owned);
        SendFacts {
            session_id: state.session_id.clone(),
            pending: state.pending,
            pending_ask: state.pending_asks.first().map(|p| {
                p.0.get("requestId")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned()
            }),
            slash_commands: state.slash_commands.clone(),
            cwd: state.cwd.clone(),
            has_goal: state.goal.is_some(),
            has_user_messages: state.messages.iter().any(|m| m.role == Role::User),
            last_assistant_text,
            effort: text(&state.effort),
            applied_effort: state.applied_effort.as_ref().and_then(text),
            advisor_off: !state.advisor_offered(),
            ultracode: state.ultracode,
            effort_waits: effort_levels()
                .iter()
                .map(|l| ((*l).to_owned(), state.effort_change_would_wait(l)))
                .collect(),
            is_electron: true,
            ..SendFacts::default()
        }
    }

    fn effort_waits(&self, level: &str) -> bool {
        self.effort_waits.iter().any(|(l, w)| l == level && *w)
    }
}

/// What the host does for a command, outside the composer and the
/// session.
#[derive(Clone, Debug, PartialEq)]
pub enum Host {
    /// `setHelpTopicName(topic); setOverlay("help")`.
    Help { topic: Option<String> },
    /// `setOverlay(name)` for the other overlays (`skills`, `cost`,
    /// `status`, `rename`, `context`, `worktrees`, `diff`, `output-style`,
    /// `mobile`).
    Overlay(&'static str),
    /// `router.push(url)`.
    Navigate(String),
    /// `openExternalUrl(url)`: the platform's browser.
    External(String),
    /// `window.open(url, "_blank")` on a page URL (`/export`).
    OpenPage(String),
    /// A `requestOpenModelPicker(detail)` the picker claimed.
    ModelPicker { fast: bool },
    /// `OPEN_ADVISOR_PICKER_EVENT`.
    AdvisorPicker,
    /// `setFocusLevel(level)`; `None` is `cycleFocus()`.
    Focus(Option<&'static str>),
    /// `setGoalEditNonce(n + 1)`: the goal banner's editor.
    EditGoal,
    /// `/theme <name>`: `localStorage["claudius.theme"]` and the page's
    /// `data-theme`.
    Theme(String),
    /// `navigator.clipboard.writeText(text)`.
    Copy(String),
}

/// A command's continuation once its promise settles ([`settle`]).
#[derive(Clone, Debug, PartialEq)]
pub enum Then {
    /// `/clear`'s `createNewSession().then(newId => …)`, from `old`.
    Cleared { old: Option<String> },
    /// `/rename`'s `renameTitle(...).then(r => …)`.
    Renamed,
    /// `/goal clear`'s `clearGoal().then(r => …)`.
    GoalCleared,
    /// `startGoal`'s `await session.setGoal(goalText)` (`/goal <text>`, and
    /// `/goal <text>` sent with images, CC 2.1.354): then the send.
    GoalStart(GoalStart),
    /// `/plan <text>`'s mode: the text goes once it is on.
    PlanSend {
        text: String,
        started_on: Option<String>,
    },
    /// `/fork`'s POST (`title`: the fork's).
    Forked { title: Option<String> },
    /// `/reload-plugins`' POST.
    Reloaded,
    /// `/output-style <raw>`'s PATCH.
    OutputStyle { raw: String },
    /// `/add-dir <dir>`'s POST.
    AddDir { dir: String },
    /// `/install-github-app`'s `git/remote-host` GET.
    RemoteHost,
    /// `/copy`'s `navigator.clipboard.writeText(text).then(...)`.
    Copied,
    /// A fire-and-forget request (`/color`'s save).
    Ignore,
}

/// What `startGoal(goalText, sendText, images, opts)` (ChatSurface.tsx:1705,
/// CC 2.1.354) does once the goal is set: the send, and its options.
#[derive(Clone, Debug, PartialEq)]
pub struct GoalStart {
    /// `sendText`: what goes to Claude (attachment tokens kept).
    pub send_text: String,
    /// The composer's images go with the send.
    pub images: bool,
    /// `opts.announce`: the "Goal set \u{2014} starting Claude" toast.
    pub announce: bool,
    /// `opts.sendIfGoalFails`: a failed `setGoal` still sends (the goal
    /// banner's editor, already closed).
    pub send_if_goal_fails: bool,
    /// `opts.reportsFailureInline`.
    pub reports_failure_inline: bool,
    /// `opts.inlinePastes` (sent only when not empty).
    pub inline_pastes: Vec<String>,
    /// `startedOn`: the session `setGoal` posted to. The send is refused
    /// (`"no session"`) once another session is bound.
    pub started_on: String,
    /// `handleSend` returns the outcome (`delivered(startGoal(...))`).
    pub delivered: bool,
}

/// What the TS does, in order.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// `session.submitAskAnswer(requestId, [])`.
    DeclineAsk {
        request_id: String,
    },
    /// `session.send(text, images, opts)`. `images`: the composer's go
    /// with it (a plain send). `delivered`: `handleSend` returns its
    /// promise, so an undelivered one goes back in the box.
    /// `expect_session`: `opts.expectSessionId` (CC 2.1.354), delivered
    /// only while that session is still the bound one, else undelivered
    /// as `"no session"`.
    Send {
        text: String,
        images: bool,
        opts: Option<SendOpts>,
        expect_session: Option<String>,
        delivered: bool,
    },
    /// The promise `handleSend` returned settles undelivered without a
    /// send (`startGoal`'s `{ ok: false, error }`, CC 2.1.354).
    Undelivered {
        error: &'static str,
    },
    /// `announce(message)`: the polite live region.
    Announce(String),
    /// `showToast(text, ms)`.
    Toast {
        text: String,
        ms: Option<f64>,
    },
    Host(Host),
    /// A session action; `then` continues once it settles.
    Call {
        call: SessionCall,
        then: Option<Then>,
    },
    /// A page request.
    Fetch {
        method: &'static str,
        url: String,
        headers: Vec<(&'static str, &'static str)>,
        body: Option<String>,
        then: Then,
    },
    /// `setPromptColor({ sessionId, name })`.
    PromptColor {
        session_id: String,
        color: Option<PromptColor>,
    },
    /// `/clear`'s `sessionStorage["cleared:<session>"] = from` and
    /// `setClearedFromSessionId(from)`.
    ClearedFrom {
        session: String,
        from: String,
    },
    /// `/rewind`'s `setClearedFromSessionId(null)` and the storage key's
    /// removal for `session` (when there is one).
    ForgetClearedFrom {
        session: Option<String>,
    },
    /// `/copy`'s clipboard write ([`Host::Copy`]); its toast is
    /// [`Then::Copied`]'s, once the write settles.
    Copy {
        text: String,
    },
}

fn toast(out: &mut Vec<Action>, text: impl Into<String>) {
    out.push(Action::Toast {
        text: text.into(),
        ms: None,
    });
}

fn warn(out: &mut Vec<Action>, text: impl Into<String>) {
    out.push(Action::Toast {
        text: text.into(),
        ms: Some(WARNING_TOAST_MS),
    });
}

fn host(out: &mut Vec<Action>, h: Host) {
    out.push(Action::Host(h));
}

fn push(out: &mut Vec<Action>, url: &str) {
    host(out, Host::Navigate(url.into()));
}

fn call(out: &mut Vec<Action>, call: SessionCall, then: Option<Then>) {
    out.push(Action::Call { call, then });
}

/// `delivered(session.send(text, undefined, { asSlashCommand: true,
/// reportsFailureInline: true }))`.
fn slash_send(text: &str) -> Action {
    Action::Send {
        text: text.into(),
        images: false,
        opts: Some(SendOpts {
            as_slash_command: true,
            reports_failure_inline: true,
            ..SendOpts::default()
        }),
        expect_session: None,
        delivered: true,
    }
}

/// `handleSend(text, images, opts)` (ChatSurface.tsx:1939). `has_images`:
/// images are attached; `from_suggestion`: a suggestion chip sent it.
pub fn handle_send(
    text: &str,
    has_images: bool,
    from_suggestion: bool,
    f: &SendFacts,
) -> Vec<Action> {
    handle_send_with_pastes(text, has_images, from_suggestion, Vec::new(), f)
}

/// [`handle_send`] with the composer's `opts.inlinePastes` (U07c): only a
/// plain send passes them on (ChatSurface.tsx:2076), when there are any.
pub fn handle_send_with_pastes(
    text: &str,
    has_images: bool,
    from_suggestion: bool,
    inline_pastes: Vec<String>,
    f: &SendFacts,
) -> Vec<Action> {
    let mut out = Vec::new();
    // ChatSurface.tsx:1961: a live ask is declined by a new message.
    if let Some(id) = &f.pending_ask {
        out.push(Action::DeclineAsk {
            request_id: id.clone(),
        });
    }
    let trimmed = trim(text);
    // :2554 (CC 2.1.354), `/goal <objective>` with images attached sets the
    // goal and starts Claude with them; a user command owning the head
    // still wins.
    let goal = goal_command_with_images(trimmed, usize::from(has_images), |head| {
        user_command_shadows_builtin(head, f.sdk_commands.as_deref())
            || user_command_owns_alias(head, f.sdk_commands.as_deref())
    });
    if let Some(g) = goal {
        if f.pending {
            out.push(Action::Announce("Message queued.".into()));
        }
        start_goal(
            &mut out,
            f,
            &g.goal_text,
            GoalStart {
                send_text: g.send_text,
                images: true,
                announce: true,
                send_if_goal_fails: false,
                reports_failure_inline: true,
                inline_pastes,
                started_on: String::new(),
                delivered: true,
            },
        );
        return out;
    }
    // :1971, only a command-shaped head dispatches (CC 2.1.246).
    let slash_head = trimmed.strip_prefix('/').map_or("", first_token);
    if trimmed.starts_with('/') && !has_images && is_slash_command_head(slash_head) {
        let head = slash_head;
        let args = trim(&trimmed[1 + head.len()..]);
        // :2520, a user command named like a built-in dialog runs, and
        // (CC 2.1.346) one named like a built-in's alias (`/new`).
        if user_command_shadows_builtin(head, f.sdk_commands.as_deref())
            || user_command_owns_alias(head, f.sdk_commands.as_deref())
        {
            out.push(slash_send(text));
            return out;
        }
        let cmd = find_slash_command(head);
        // :1987, `/<cmd> --help` shows the usage (U10c).
        if let Some(c) = cmd
            && answers_own_help(c)
            && is_help_request(args)
        {
            host(
                &mut out,
                Host::Help {
                    topic: Some(c.name.into()),
                },
            );
            return out;
        }
        match cmd {
            // :1992, a bare `/fast` opens the picker's fast row if one
            // claims it; anything else goes to the SDK.
            Some(c) if c.id == "fast" => {
                if fast_opens_picker(args) && f.picker.fast {
                    host(&mut out, Host::ModelPicker { fast: true });
                    return out;
                }
                out.push(slash_send(text));
            }
            // :2008.
            Some(c) if c.handler == Handler::Native => {
                if !run_native(c.id, args, f, &mut out) {
                    toast(&mut out, format!("/{} isn't wired up yet", c.name));
                }
            }
            // :2018.
            Some(c) if c.handler == Handler::External => {
                let msg = external_message(c.id).map_or_else(
                    || format!("/{} is terminal/hosted only", c.name),
                    str::to_owned,
                );
                toast(&mut out, msg);
            }
            // :2025, the registry's SDK commands.
            Some(_) => out.push(slash_send(text)),
            // :2604, the init's plugin / SDK commands, and (CC 2.1.336)
            // an MCP prompt whose server is still connecting.
            // The aliases the session reports are its commands too (GF1076).
            None if session_lists(f, head) || is_mcp_prompt_head(head) => {
                out.push(slash_send(text));
            }
            // :2610 (CC 2.1.352), a name the SDK lists in another Unicode
            // form goes out in its spelling, the arguments as typed; else a
            // typo.
            None => match find_listed_slash_command(&f.slash_commands, head) {
                Some(listed) => {
                    out.push(slash_send(&format!(
                        "/{listed}{}",
                        &trimmed[1 + head.len()..]
                    )));
                }
                None => toast(&mut out, unknown_command(head)),
            },
        }
        return out;
    }
    // :2068, sent mid-turn, it waits behind the running turn.
    if f.pending {
        out.push(Action::Announce("Message queued.".into()));
    }
    out.push(Action::Send {
        text: text.into(),
        images: true,
        opts: Some(SendOpts {
            reports_failure_inline: true,
            from_suggestion,
            inline_pastes,
            ..SendOpts::default()
        }),
        expect_session: None,
        delivered: true,
    });
    out
}

/// What a typed text's command head names (GF1076).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommandHead {
    /// A prompt, or a command written as it is listed.
    AsTyped,
    /// One command, written in other letter case: the text with its name.
    Named(String),
    /// Nothing: the text stays in the box, and this says why.
    Unknown(String),
}

fn unknown_command(head: &str) -> String {
    format!("Unknown command: /{head} \u{2014} type / to see what's available")
}

/// The session's own names and aliases for `head` (its init list and
/// `/commands`).
fn session_lists(f: &SendFacts, head: &str) -> bool {
    f.slash_commands.iter().any(|c| c == head)
        || f.sdk_commands
            .iter()
            .flatten()
            .any(|c| c.name == head || c.aliases.iter().flatten().any(|a| a == head))
}

/// [`CommandHead`] of a text about to be sent. Better than the TS, which
/// empties the box for a command that doesn't exist.
pub fn command_head(text: &str, has_images: bool, f: &SendFacts) -> CommandHead {
    let trimmed = trim(text);
    let Some(head) = trimmed.strip_prefix('/').map(first_token) else {
        return CommandHead::AsTyped;
    };
    if has_images
        || !is_slash_command_head(head)
        || find_slash_command(head).is_some()
        || session_lists(f, head)
        || is_mcp_prompt_head(head)
        || find_listed_slash_command(&f.slash_commands, head).is_some()
    {
        return CommandHead::AsTyped;
    }
    let lower = head.to_lowercase();
    let mut named: Vec<&str> = SLASH_COMMANDS
        .iter()
        .flat_map(|c| std::iter::once(c.name).chain(c.aliases.iter().copied()))
        .chain(f.slash_commands.iter().map(String::as_str))
        .chain(f.sdk_commands.iter().flatten().flat_map(|c| {
            std::iter::once(c.name.as_str()).chain(c.aliases.iter().flatten().map(String::as_str))
        }))
        .filter(|n| n.to_lowercase() == lower)
        .collect();
    named.sort_unstable();
    named.dedup();
    match named[..] {
        [one] => CommandHead::Named(format!("/{one}{}", &trimmed[1 + head.len()..])),
        _ => CommandHead::Unknown(unknown_command(head)),
    }
}

/// `startGoal(goalText, sendText, images, opts)` (ChatSurface.tsx:1705, CC
/// 2.1.354): with no session, the toast (and an undelivered outcome);
/// else `setGoal(goalText)`, the send waiting on it ([`Then::GoalStart`]).
/// `start.started_on` is filled in from the session.
pub fn start_goal(out: &mut Vec<Action>, f: &SendFacts, goal_text: &str, mut start: GoalStart) {
    let Some(sid) = f.session_id.as_deref().filter(|s| !s.is_empty()) else {
        no_session(out);
        if start.delivered {
            out.push(Action::Undelivered {
                error: "no session",
            });
        }
        return;
    };
    start.started_on = sid.to_owned();
    call(
        out,
        SessionCall::SetGoal {
            text: goal_text.into(),
        },
        Some(Then::GoalStart(start)),
    );
}

const PLAN_MODE_ON: &str = "Plan mode \u{2014} Claude will produce a plan before executing";

fn no_session(out: &mut Vec<Action>) {
    toast(out, "No active session");
}

/// `URLSearchParams`' `application/x-www-form-urlencoded` byte encoding.
fn form_encode(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'*' | b'-' | b'.' | b'_' => {
                o.push(b as char)
            }
            b' ' => o.push('+'),
            _ => o.push_str(&format!("%{b:02X}")),
        }
    }
    o
}

/// `runNative(id, args)` (ChatSurface.tsx:1219): `false` for an id with
/// no `case` (the `default:` arm).
pub fn run_native(id: &str, args: &str, f: &SendFacts, out: &mut Vec<Action>) -> bool {
    let sid = f.session_id.as_deref().filter(|s| !s.is_empty());
    let targs = trim(args);
    match id {
        // :1222.
        "clear" => {
            call(
                out,
                SessionCall::CreateNewSession,
                Some(Then::Cleared {
                    old: f.session_id.clone(),
                }),
            );
            toast(out, "New session \u{2014} /rewind to return");
        }
        // :1240 (the host sets focus mode, [`Host::Focus`]).
        "focus" => {
            let lvl = targs.to_lowercase();
            let level = match lvl.as_str() {
                "off" => Some("off"),
                "focus" => Some("focus"),
                "zen" => Some("zen"),
                _ => None,
            };
            match level {
                Some(l) => {
                    host(out, Host::Focus(Some(l)));
                    toast(
                        out,
                        match l {
                            "off" => "Focus mode off",
                            "zen" => "Zen mode",
                            _ => "Focus mode",
                        },
                    );
                }
                None => host(out, Host::Focus(None)),
            }
        }
        // :1253.
        "zen" => {
            let next = if f.is_zen { "off" } else { "zen" };
            host(out, Host::Focus(Some(next)));
            toast(
                out,
                if next == "zen" {
                    "Zen mode"
                } else {
                    "Focus mode off"
                },
            );
        }
        // :1734, `openSessionHere` (:1625): the main chat's URL, the id
        // encoded (the native app has no split pane yet, U40).
        "resume" => {
            if !args.is_empty() {
                let id = encode_uri_component(targs);
                push(out, &format!("/?session={id}"));
            } else {
                push(out, "/sessions");
            }
        }
        // :1265.
        "fork" => {
            let Some(sid) = sid else { return true };
            let title = (!args.is_empty()).then(|| args.to_owned());
            let mut body = Map::new();
            body.insert("sessionId".into(), json!(sid));
            if let Some(t) = &title {
                body.insert("title".into(), json!(t));
            }
            body.insert("worktree".into(), json!(true));
            body.insert("cwd".into(), f.cwd.clone());
            out.push(Action::Fetch {
                method: "POST",
                url: "/api/sessions/fork".into(),
                headers: vec![("Content-Type", "application/json")],
                body: Some(stringify(&Value::Object(body))),
                then: Then::Forked { title },
            });
        }
        // :1307.
        "rename" => {
            if !targs.is_empty() {
                if sid.is_none() {
                    return true;
                }
                call(
                    out,
                    SessionCall::RenameTitle {
                        title: targs.into(),
                    },
                    Some(Then::Renamed),
                );
            } else {
                host(out, Host::Overlay("rename"));
            }
        }
        // :1323.
        "export" => {
            if let Some(sid) = sid {
                host(out, Host::OpenPage(format!("/api/sessions/export/{sid}")));
            }
        }
        // :1330.
        "goal" => {
            if sid.is_none() {
                no_session(out);
                return true;
            }
            if is_goal_clear(targs) {
                if !f.has_goal {
                    toast(out, "No goal to clear");
                    return true;
                }
                call(out, SessionCall::ClearGoal, Some(Then::GoalCleared));
                return true;
            }
            if !targs.is_empty() {
                // :1886, `void startGoal(text, text, undefined, { announce:
                // true })`.
                start_goal(
                    out,
                    f,
                    targs,
                    GoalStart {
                        send_text: targs.into(),
                        images: false,
                        announce: true,
                        send_if_goal_fails: false,
                        reports_failure_inline: false,
                        inline_pastes: Vec::new(),
                        started_on: String::new(),
                        delivered: false,
                    },
                );
            } else {
                host(out, Host::EditGoal);
            }
        }
        // :1368.
        "exit" => push(out, "/sessions"),
        // :1372.
        "advisor" => match resolve_advisor_command_arg(args) {
            AdvisorCommand::OpenPicker
            | AdvisorCommand::Invalid(_)
            | AdvisorCommand::Set(Some(_))
                if f.advisor_off =>
            {
                toast(out, claudius_core::advisor::OFF_NOTICE)
            }
            AdvisorCommand::OpenPicker => host(out, Host::AdvisorPicker),
            AdvisorCommand::Invalid(raw) => toast(
                out,
                format!("Unknown advisor model: {raw} \u{2014} try opus, sonnet, fable, or off"),
            ),
            AdvisorCommand::Set(choice) => {
                call(
                    out,
                    SessionCall::SetAdvisorModel {
                        model: choice.map(str::to_owned),
                    },
                    None,
                );
                toast(
                    out,
                    match choice {
                        None => "Advisor off".to_owned(),
                        Some(c) => format!(
                            "Advisor \u{2192} {}",
                            badge_advisor_label(c).unwrap_or_else(|| c.to_owned())
                        ),
                    },
                );
            }
        },
        // :1408.
        "recap" => {
            if sid.is_none() {
                no_session(out);
                return true;
            }
            call(
                out,
                SessionCall::RequestRecap {
                    origin: "manual".into(),
                },
                None,
            );
        }
        // :1422-1435.
        "permissions" | "mcp" | "agents" | "plugin" => {
            // The page acts on this chat (GF682).
            if let Some(sid) = sid {
                claudius_core::last_chat::used(sid);
            }
            let page = if id == "plugin" { "plugins" } else { id };
            push(out, &format!("/{page}"));
        }
        "hooks" => push(out, "/hooks"),
        // :1437.
        "reload-plugins" => {
            let Some(sid) = sid else {
                no_session(out);
                return true;
            };
            let force = targs.to_lowercase() == "force";
            let mut q = format!("sessionId={}", form_encode(sid));
            if force {
                q.push_str("&force=1");
            }
            out.push(Action::Fetch {
                method: "POST",
                url: format!("/api/plugins/reload?{q}"),
                headers: Vec::new(),
                body: None,
                then: Then::Reloaded,
            });
        }
        // :1461-1473.
        "settings" => push(out, "/settings"),
        "keybindings" => push(out, "/keybindings"),
        "statusline" => {
            toast(out, "Statusline lives under Settings");
            push(out, "/settings");
        }
        // :1474.
        "theme" => {
            let candidate = targs.to_lowercase();
            if ["dark", "light", "midnight", "paper"].contains(&candidate.as_str()) {
                host(out, Host::Theme(candidate.clone()));
                toast(out, format!("Theme \u{2192} {candidate}"));
            } else {
                push(out, "/settings");
            }
        }
        // :1486 (claudius-theme's `color_command`).
        "color" => match color_command(sid, args, f.prompt_color, f.random) {
            ColorCommand::NoSession { toast: t } | ColorCommand::Unknown { toast: t } => {
                toast(out, t)
            }
            ColorCommand::Set {
                session_id,
                color,
                url,
                body,
                toast: t,
            } => {
                out.push(Action::PromptColor { session_id, color });
                out.push(Action::Fetch {
                    method: "POST",
                    url,
                    headers: vec![("content-type", "application/json")],
                    body: Some(body),
                    then: Then::Ignore,
                });
                toast(out, t);
            }
        },
        // :1521.
        "output-style" => {
            let Some(sid) = sid else {
                no_session(out);
                return true;
            };
            if targs.is_empty() {
                host(out, Host::Overlay("output-style"));
                return true;
            }
            out.push(Action::Fetch {
                method: "PATCH",
                url: format!("/api/sessions/{sid}/output-style"),
                headers: vec![("content-type", "application/json")],
                body: Some(stringify(&json!({ "outputStyle": targs }))),
                then: Then::OutputStyle { raw: targs.into() },
            });
        }
        // :1554.
        "plan" if !targs.is_empty() => call(
            out,
            SessionCall::EnterPlan,
            Some(Then::PlanSend {
                text: targs.into(),
                started_on: f.session_id.clone(),
            }),
        ),
        "plan" => {
            call(
                out,
                SessionCall::SetPermissionMode {
                    mode: "plan".into(),
                },
                None,
            );
            toast(out, PLAN_MODE_ON);
        }
        // :1560.
        "worktrees" => host(out, Host::Overlay("worktrees")),
        "files" => push(out, "/files"),
        // :2045, the path quoted, shell-escaped, dropped (`@<path>`) or a
        // `file://` URL (CC 2.1.339).
        "add-dir" => {
            let dir = normalize_path_arg(args);
            if dir.is_empty() {
                toast(out, "Usage: /add-dir <absolute path>");
                return true;
            }
            // Its project is known once the chat runs.
            if f.cwd.as_str().is_none_or(str::is_empty) {
                toast(out, CHAT_NOT_RUNNING);
                return true;
            }
            let body = json!({ "scope": "project", "cwd": f.cwd, "add": [dir] });
            out.push(Action::Fetch {
                method: "POST",
                url: "/api/settings/additional-dirs".into(),
                headers: vec![("Content-Type", "application/json")],
                body: Some(stringify(&body)),
                then: Then::AddDir { dir },
            });
        }
        // :1591.
        "tasks" => toast(
            out,
            "Background tasks panel is on the right rail \u{2014} finished subagents are under \u{201c}Earlier in this session\u{201d}",
        ),
        "skills" => host(out, Host::Overlay("skills")),
        "memory" => push(out, "/memory"),
        "context" | "skill-doctor" => host(out, Host::Overlay("context")),
        "cost" => host(out, Host::Overlay("cost")),
        "diff" => host(out, Host::Overlay("diff")),
        "usage" => push(out, "/usage"),
        // :1620-1643.
        "rate-limit-options" => {
            toast(
                out,
                "Rate-limit options: switch accounts, auto-rotate, or buy credits on the Usage page",
            );
            push(out, "/usage");
        }
        "login" | "logout" | "setup-bedrock" | "setup-vertex" => {
            toast(
                out,
                match id {
                    "login" => "Sign in to Anthropic on the Usage page",
                    // CC 2.1.347: `claude auth logout` doesn't sign out a Claudius
                    // account profile; that's deleted/switched in Usage → Accounts.
                    "logout" => {
                        "Sign out with claude auth logout in a terminal; delete or switch a Claudius account profile in Usage \u{2192} Accounts"
                    }
                    "setup-bedrock" => "Configure Amazon Bedrock under Usage \u{2192} Provider",
                    _ => "Configure Google Vertex AI under Usage \u{2192} Provider",
                },
            );
            push(out, "/usage");
        }
        // :1644.
        "effort" => match parse_effort_args(args) {
            EffortCommand::Level {
                level,
                session_only,
            } => {
                let waits = f.effort_waits(&level);
                call(
                    out,
                    SessionCall::SetEffort {
                        level: level.clone(),
                        session_only,
                    },
                    None,
                );
                let base = format!(
                    "Effort set to {level}{}",
                    if session_only {
                        " (this session only)"
                    } else {
                        ""
                    }
                );
                toast(out, effort_toast_text(&base, waits));
            }
            EffortCommand::Ultracode { on } => {
                call(out, SessionCall::SetUltracode { on }, None);
                toast(out, format!("Ultracode {}", if on { "on" } else { "off" }));
            }
            EffortCommand::Show => {
                if f.picker.open {
                    host(out, Host::ModelPicker { fast: false });
                    return true;
                }
                let shown = f
                    .applied_effort
                    .as_deref()
                    .or(f.effort.as_deref())
                    .unwrap_or("auto");
                let note = if f.applied_effort.as_deref().is_some_and(|a| !a.is_empty())
                    && f.effort.as_deref() == Some("auto")
                {
                    " (default)"
                } else {
                    ""
                };
                let ultra = if f.ultracode {
                    " \u{b7} ultracode on"
                } else {
                    ""
                };
                toast(out, format!("Effort: {shown}{note}{ultra}"));
            }
            EffortCommand::Invalid { message } => toast(out, message),
        },
        // :1683.
        "status" => host(out, Host::Overlay("status")),
        // :1686, `/help <command>` opens on its usage (U10c).
        "help" => host(
            out,
            Host::Help {
                topic: help_topic(args),
            },
        ),
        "release-notes" => push(out, "/release-notes"),
        // :1694.
        "doctor" => push(
            out,
            if targs.to_lowercase() == "prompt-audit" {
                "/doctor?section=prompt-audit"
            } else {
                "/doctor"
            },
        ),
        "schedule" => push(out, "/schedule"),
        // :1718.
        "install-github-app" => match f.workspace_id.as_deref().filter(|w| !w.is_empty()) {
            Some(ws) => out.push(Action::Fetch {
                method: "GET",
                url: format!(
                    "/api/workspaces/{}/git/remote-host",
                    encode_uri_component(ws)
                ),
                headers: Vec::new(),
                body: None,
                then: Then::RemoteHost,
            }),
            None => github_app(out),
        },
        // :1748-1775.
        "install-slack-app" => {
            host(out, Host::External(links::SLACK_APP.into()));
            toast(out, "Opening the Claude Slack app install page");
        }
        "chrome" => toast(
            out,
            "Claudius runs in Chromium already \u{2014} no separate Chrome integration to configure",
        ),
        "ide" => {
            toast(
                out,
                "Claudius is the IDE \u{2014} opening the Files browser",
            );
            push(out, "/files");
        }
        "web-setup" => {
            host(out, Host::External(links::WEB_SETUP_DOCS.into()));
            toast(out, "Opening the Claude Code on the web docs");
        }
        // :1776.
        "desktop" => {
            if f.is_electron {
                toast(
                    out,
                    "You're already in the desktop app \u{2014} /desktop is for CLI Claude trying to escape \u{1f5a5}\u{fe0f}",
                );
            } else {
                host(out, Host::External(links::CLAUDIUS_RELEASES.into()));
                toast(out, "Grab the Claudius desktop app from GitHub Releases");
            }
        }
        "mobile" => host(out, Host::Overlay("mobile")),
        "passes" => toast(
            out,
            "/passes mints guest passes from the terminal CLI \u{2014} not exposed by the SDK or claude.ai",
        ),
        "stickers" => {
            host(out, Host::External(links::STICKERS.into()));
            toast(out, "Opening the Claude Code store on Sticker Mule");
        }
        "upgrade" => {
            host(out, Host::External(links::UPGRADE_PLAN.into()));
            toast(out, "Opening the Claude plan upgrade page");
        }
        // :1818-1827.
        "teleport" => toast(
            out,
            "Teleport pulls a claude.ai session into the terminal CLI \u{2014} Claudius doesn't import hosted sessions yet",
        ),
        "remote-control" => toast(
            out,
            "Remote control lets claude.ai drive a terminal Claude Code session \u{2014} not exposed by Claudius",
        ),
        "remote-env" => toast(out, "Remote environments are configured on claude.ai"),
        // :1829.
        "feedback" => {
            host(out, Host::External(links::CLAUDE_CODE_ISSUES.into()));
            toast(out, "Opening the Claude Code issues page");
        }
        "powerup" => {
            toast(out, "Feature tour lives on the Changelog page");
            push(out, "/release-notes");
        }
        // :1844.
        "model" => {
            if !targs.is_empty() {
                call(
                    out,
                    SessionCall::SetModel {
                        model: targs.into(),
                        source: "chat_command".into(),
                    },
                    None,
                );
                toast(out, format!("Switching model \u{2192} {targs}"));
            } else if f.picker.open {
                host(out, Host::ModelPicker { fast: false });
            } else {
                toast(out, "Pass a model id, e.g. /model claude-sonnet-4-6");
            }
        }
        // :1861 (the native clipboard is always there).
        "copy" => {
            let Some(text) = &f.last_assistant_text else {
                toast(out, "Nothing to copy");
                return true;
            };
            if trim(text).is_empty() {
                toast(out, "The last response has no text to copy");
                return true;
            }
            out.push(Action::Copy { text: text.clone() });
        }
        // :1888.
        "rewind" => match f.cleared_from.as_deref().filter(|c| !c.is_empty()) {
            Some(target) if !f.has_user_messages => {
                out.push(Action::ForgetClearedFrom {
                    session: sid.map(str::to_owned),
                });
                push(out, &format!("/?session={}", encode_uri_component(target)));
                toast(out, "Resuming previous session\u{2026}");
            }
            _ => toast(out, "Hover any user message and click \u{21ba} Rewind here"),
        },
        _ => return false,
    }
    true
}

fn github_app(out: &mut Vec<Action>) {
    host(out, Host::External(links::GITHUB_APP.into()));
    toast(out, "Opening the Claude GitHub App install page");
}

/// How a continuation's promise settled.
#[derive(Clone, Copy, Debug)]
pub enum Settled<'a> {
    /// A session call's value (`None`: rejected).
    Call(Option<&'a Value>),
    /// A page request.
    Fetch(&'a FetchOutcome),
}

/// `res.json()`: the body as JSON, `Err` when it isn't.
fn json_of(outcome: &FetchOutcome) -> Result<Value, ()> {
    outcome.read_json().map_err(|_| ())
}

fn status_of(outcome: &FetchOutcome) -> u16 {
    match outcome {
        FetchOutcome::Response { status, .. } => *status,
        FetchOutcome::Failed(_) => 0,
    }
}

/// `r.ok` / `r.error` of a call's `{ ok, error }`.
fn result_ok(v: Option<&Value>) -> bool {
    v.and_then(|v| v.get("ok")).is_some_and(truthy)
}

fn result_error(v: Option<&Value>) -> String {
    to_string(v.and_then(|v| v.get("error")))
}

/// What a continuation does once its promise settles: the `.then` (and
/// `.catch`) bodies of `runNative`'s async cases.
pub fn settle(then: &Then, settled: Settled<'_>) -> Vec<Action> {
    let mut out = Vec::new();
    match (then, settled) {
        // :1224, the new session remembers the one it cleared.
        (Then::Cleared { old }, Settled::Call(v)) => {
            let new_id = v.filter(|v| truthy(v)).map(|v| to_string(Some(v)));
            if let (Some(old), Some(new_id)) = (old.as_deref().filter(|o| !o.is_empty()), new_id) {
                out.push(Action::ClearedFrom {
                    session: new_id,
                    from: old.to_owned(),
                });
            }
        }
        // :1314.
        (Then::Renamed, Settled::Call(v)) => {
            if !result_ok(v) {
                warn(&mut out, format!("Rename failed: {}", result_error(v)));
            } else {
                let w = v.and_then(|v| v.get("warning"));
                let text = rename_toast_text(w);
                if w.is_some_and(truthy) {
                    warn(&mut out, text);
                } else {
                    toast(&mut out, text);
                }
            }
        }
        // :1344.
        (Then::GoalCleared, Settled::Call(v)) => {
            if result_ok(v) {
                toast(&mut out, "Goal cleared");
            } else {
                warn(
                    &mut out,
                    format!("Couldn't clear goal: {}", result_error(v)),
                );
            }
        }
        // :1722, `startGoal` once `setGoal` settles. A rejected one throws
        // out of it: no toast, and the outcome (if any) is undelivered.
        (Then::GoalStart(g), Settled::Call(v)) => {
            if v.is_none() {
                if g.delivered {
                    out.push(Action::Undelivered { error: "unknown" });
                }
                return out;
            }
            if !result_ok(v) {
                toast(&mut out, format!("Goal failed: {}", result_error(v)));
                if !g.send_if_goal_fails {
                    if g.delivered {
                        out.push(Action::Undelivered { error: "unknown" });
                    }
                    return out;
                }
            } else if g.announce {
                toast(&mut out, "Goal set \u{2014} starting Claude");
            }
            out.push(Action::Send {
                text: g.send_text.clone(),
                images: g.images,
                opts: Some(SendOpts {
                    from_goal: true,
                    reports_failure_inline: g.reports_failure_inline,
                    inline_pastes: g.inline_pastes.clone(),
                    ..SendOpts::default()
                }),
                expect_session: Some(g.started_on.clone()),
                delivered: g.delivered,
            });
        }
        // :1287, `r.json()` with no `r.ok` check; a throw is "Fork failed".
        (Then::PlanSend { text, started_on }, Settled::Call(v)) => {
            if !result_ok(v) {
                let why = v.map_or_else(|| "unknown".into(), |_| result_error(v));
                warn(
                    &mut out,
                    format!("Plan mode isn't on, so the message wasn't sent: {why}"),
                );
                out.push(Action::Undelivered { error: "unknown" });
                return out;
            }
            toast(&mut out, PLAN_MODE_ON);
            out.push(Action::Send {
                text: text.clone(),
                images: false,
                opts: None,
                expect_session: started_on.clone(),
                delivered: true,
            });
        }
        (Then::Forked { title }, Settled::Fetch(o)) => {
            let d = json_of(o).ok();
            match d.as_ref().and_then(|d| d.get("sessionId")) {
                Some(Value::String(id)) if !id.is_empty() => {
                    let d = d.as_ref().expect("a reply with a sessionId");
                    let worktree = d.get("worktree").filter(|w| !w.is_null());
                    let error = d.get("worktreeError");
                    let text = fork_confirmation(title.as_deref(), id, worktree, error);
                    let long = worktree.and_then(|w| w.get("dirty")) == Some(&Value::Null)
                        || error.is_some_and(truthy);
                    if long {
                        warn(&mut out, text);
                    } else {
                        toast(&mut out, text);
                    }
                }
                _ => toast(&mut out, "Fork failed"),
            }
        }
        // :1450.
        (Then::Reloaded, Settled::Fetch(o)) => match o {
            FetchOutcome::Failed(_) => toast(&mut out, "Reload failed"),
            _ if !o.ok() => toast(&mut out, format!("Reload failed: {}", status_of(o))),
            _ => match json_of(o) {
                Ok(d) => toast(&mut out, describe_reload_plugins_result(&d)),
                Err(()) => toast(&mut out, "Reload failed"),
            },
        },
        // :1538.
        (Then::OutputStyle { raw }, Settled::Fetch(o)) => match o {
            FetchOutcome::Failed(_) => toast(&mut out, "Output style change failed"),
            _ if !o.ok() => {
                let error = json_of(o)
                    .ok()
                    .and_then(|b| b.get("error").cloned())
                    .filter(|e| !e.is_null());
                let why = match error {
                    Some(e) => to_string(Some(&e)),
                    None => status_of(o).to_string(),
                };
                toast(&mut out, format!("Output style change failed: {why}"));
            }
            _ => {
                // As the server spells it (GF843).
                let set = json_of(o).ok();
                let set = set.as_ref().and_then(|b| b.get("outputStyle")?.as_str());
                toast(
                    &mut out,
                    format!("Output style \u{2192} {}", set.unwrap_or(raw)),
                );
            }
        },
        // :1577.
        (Then::AddDir { dir }, Settled::Fetch(o)) => match o {
            FetchOutcome::Failed(_) => toast(&mut out, "add-dir failed"),
            _ if o.ok() => toast(
                &mut out,
                format!("Added {dir} (project) \u{2014} restart session to apply"),
            ),
            _ => {
                let error = json_of(o)
                    .ok()
                    .and_then(|b| b.get("error").cloned())
                    .filter(|e| !e.is_null());
                let text = match error {
                    Some(e) => to_string(Some(&e)),
                    None => format!("add-dir failed: {}", status_of(o)),
                };
                toast(&mut out, text);
            }
        },
        // :1883.
        (Then::Copied, _) => toast(&mut out, "Copied last response"),
        // :1725, best effort: anything but a GitLab answer is GitHub.
        (Then::RemoteHost, Settled::Fetch(o)) => {
            let host_name = if o.ok() {
                json_of(o)
                    .ok()
                    .and_then(|d| d.get("host").cloned())
                    .filter(|h| !h.is_null())
            } else {
                None
            };
            if host_name.as_ref().and_then(Value::as_str) == Some("gitlab") {
                host(&mut out, Host::External(links::GITLAB_CI_DOCS.into()));
                toast(
                    &mut out,
                    "The GitHub App is GitHub-only \u{2014} opening GitLab CI/CD setup docs",
                );
            } else {
                github_app(&mut out);
            }
        }
        _ => {}
    }
    out
}

#[cfg(test)]
mod tests;
