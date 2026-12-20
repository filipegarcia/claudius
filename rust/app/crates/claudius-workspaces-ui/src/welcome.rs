//! `WelcomeSplash` (components/welcome/WelcomeSplash.tsx), the first-run
//! page at `/welcome`, as rules: the steps (numbered after the sign-in step
//! when no account is configured), the texts, and the sign-in in place
//! ([`WelcomeModel`]: `POST /api/accounts/oauth` start, the authorize page
//! in the browser, the code box, complete). The view is
//! [`crate::view::welcome::WelcomeScreen`].

use claudius_agent::js;
pub use claudius_usage::types::OAuthFlow;

/// The heading.
pub const TITLE: &str = "Welcome to Claudius";

/// The lead paragraph.
pub const LEAD: &str = "Claude Code in your browser. To get started, open one of your own projects as a workspace \u{2014} then drop into the community to say hi.";

/// The create button.
pub const CREATE: &str = "Open a workspace";

/// The community link.
pub const COMMUNITY: &str = "Say hello in the community";

/// The sign-in panel's note (no account configured).
pub const SIGN_IN_NOTE: &str =
    "No Claude account connected yet. Sign in with your Anthropic account to get started.";

/// The sign-in button.
pub const SIGN_IN: &str = "Sign in with Claude";

/// The code panel's heading, note, field and links (WelcomeSplash.tsx:166-211).
pub const COMPLETE_TITLE: &str = "Complete sign-in";
pub const COMPLETE_NOTE: &str = "After signing in on Claude.ai, paste the code you received below.";
pub const CODE_PLACEHOLDER: &str = "Paste code here\u{2026}";
pub const CONFIRM: &str = "Confirm";
pub const REOPEN: &str = "Re-open sign-in page";
pub const CANCEL: &str = "Cancel";

/// `data.error ?? "Sign-in failed"` (WelcomeSplash.tsx:88).
pub const SIGN_IN_FAILED: &str = "Sign-in failed";

/// The complete request's `label` (WelcomeSplash.tsx:84: "server derives
/// label from the email returned by the token exchange"). The route still
/// requires a truthy label (`!body.label`, route.ts:47), so it answers this
/// with `400 {error: "flowId, code, label required"}`: a TS bug, mirrored.
pub const COMPLETE_LABEL: &str = "";

/// One `<Step>`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    pub n: u32,
    pub title: &'static str,
    pub body: &'static str,
}

/// The steps (WelcomeSplash.tsx:120-135). `has_accounts` is `None` while
/// `/api/accounts` loads (no sign-in step: the banner mustn't flash).
pub fn steps(has_accounts: Option<bool>) -> Vec<Step> {
    let not_logged_in = has_accounts == Some(false);
    let mut out = Vec::new();
    if not_logged_in {
        out.push(Step {
            n: 1,
            title: "Sign in to Claude",
            body: "Connect your Claude account so Claudius can run Claude Code on your behalf.",
        });
    }
    let base = u32::from(not_logged_in);
    out.push(Step {
        n: base + 1,
        title: "Open your workspace",
        body: "Point Claudius at a project folder on this machine. Each workspace gets its own sessions, files, and git view.",
    });
    out.push(Step {
        n: base + 2,
        title: "Say hello in the community",
        body: "Introduce yourself in the community channel and see what others are building.",
    });
    out
}

/// `GET /api/accounts` read as `hasAccounts` (WelcomeSplash.tsx:43-49):
/// any profile; a failure counts as none.
pub fn has_accounts(body: Option<&serde_json::Value>) -> bool {
    body.and_then(|b| b.get("profiles"))
        .and_then(serde_json::Value::as_array)
        .is_some_and(|p| !p.is_empty())
}

/// Which sign-in panel shows (WelcomeSplash.tsx:139, :164).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Panel {
    /// An account exists, or `/api/accounts` is still loading.
    None,
    /// "Sign in with Claude" (`notLoggedIn && !oauthFlow`).
    SignIn,
    /// The code box (`notLoggedIn && oauthFlow`).
    Code,
}

/// Where the sign-in stands, read off the component's four states.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// The button, enabled.
    Idle,
    /// The start request is out (the button spins, disabled).
    Starting,
    /// The code box, waiting for a code.
    WaitingForCode,
    /// The complete request is out (Confirm spins, disabled).
    Completing,
    /// The last attempt failed: its message under the button.
    Failed,
}

/// What the page asks its host for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Out {
    /// `POST /api/accounts/oauth {action: "start"}`, answered with
    /// [`WelcomeModel::started`].
    Start,
    /// `POST /api/accounts/oauth {action: "complete", flowId, code,
    /// label: ""}`, answered with [`WelcomeModel::completed`].
    Complete { flow_id: String, code: String },
    /// `window.open(authUrl, "_blank")`: the system browser.
    Open(String),
}

/// A failed `POST /api/accounts/oauth` `complete` answer: the error message,
/// plus the vetted `appealUrl` when the account is on hold (CC 2.1.330).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OAuthError {
    pub message: String,
    pub appeal_url: Option<String>,
}

impl OAuthError {
    pub fn new(message: impl Into<String>) -> Self {
        OAuthError {
            message: message.into(),
            appeal_url: None,
        }
    }

    pub fn with_appeal(message: impl Into<String>, appeal_url: impl Into<String>) -> Self {
        OAuthError {
            message: message.into(),
            appeal_url: Some(appeal_url.into()),
        }
    }
}

impl From<String> for OAuthError {
    fn from(message: String) -> Self {
        OAuthError::new(message)
    }
}

impl From<&str> for OAuthError {
    fn from(message: &str) -> Self {
        OAuthError::new(message)
    }
}

/// How `SignInErrorText` (`components/accounts/SignInErrorText.tsx`) splits a
/// sign-in error message: when `appeal_url` passes
/// [`claudius_core::account_oauth::account_on_hold_appeal_url`] and appears in
/// `message`, the URL is linked in place; otherwise the whole message renders
/// as plain text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SignInErrorParts<'a> {
    Plain(&'a str),
    WithAppeal {
        prefix: &'a str,
        appeal_url: &'a str,
        suffix: &'a str,
    },
}

pub fn sign_in_error_parts<'a>(
    message: &'a str,
    appeal_url: Option<&'a str>,
) -> SignInErrorParts<'a> {
    if let Some(url) = appeal_url
        && !url.is_empty()
        && claudius_core::account_oauth::account_on_hold_appeal_url(Some(url)) == url
        && let Some(at) = message.find(url)
    {
        return SignInErrorParts::WithAppeal {
            prefix: &message[..at],
            appeal_url: url,
            suffix: &message[at + url.len()..],
        };
    }
    SignInErrorParts::Plain(message)
}

/// `WelcomeSplash`'s state but the form's `showForm` (the host's form):
/// `hasAccounts`, `oauthFlow`, `oauthCode`, `loginBusy`, `loginError`,
/// `loginAppealUrl` (WelcomeSplash.tsx:37-43).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WelcomeModel {
    /// `null` while `/api/accounts` loads, then whether any is configured.
    pub has_accounts: Option<bool>,
    pub flow: Option<OAuthFlow>,
    pub code: String,
    pub busy: bool,
    pub error: Option<String>,
    /// CC 2.1.330 — the appeal link inside an on-hold sign-in error, if any.
    pub appeal_url: Option<String>,
}

impl WelcomeModel {
    /// The mount's `/api/accounts` read.
    pub fn accounts_read(&mut self, has: bool) {
        self.has_accounts = Some(has);
    }

    /// `hasAccounts === false`.
    pub fn not_logged_in(&self) -> bool {
        self.has_accounts == Some(false)
    }

    pub fn steps(&self) -> Vec<Step> {
        steps(self.has_accounts)
    }

    pub fn panel(&self) -> Panel {
        match (self.not_logged_in(), self.flow.is_some()) {
            (false, _) => Panel::None,
            (true, false) => Panel::SignIn,
            (true, true) => Panel::Code,
        }
    }

    pub fn phase(&self) -> Phase {
        match (self.busy, self.flow.is_some()) {
            (true, false) => Phase::Starting,
            (true, true) => Phase::Completing,
            (false, true) => Phase::WaitingForCode,
            (false, false) if self.error.is_some() => Phase::Failed,
            (false, false) => Phase::Idle,
        }
    }

    /// The sign-in button is enabled (`disabled={loginBusy}`).
    pub fn can_start(&self) -> bool {
        !self.busy
    }

    /// Confirm is enabled (`disabled={loginBusy || !oauthCode.trim()}`).
    pub fn can_confirm(&self) -> bool {
        !self.busy && !js::trim(&self.code).is_empty()
    }

    /// `startLogin` (WelcomeSplash.tsx:51-58): busy, the error cleared, the
    /// request out. The button is disabled while busy ([`Self::can_start`]);
    /// the function itself doesn't check.
    pub fn start(&mut self) -> Vec<Out> {
        self.busy = true;
        self.error = None;
        self.appeal_url = None;
        vec![Out::Start]
    }

    /// The start answer (WelcomeSplash.tsx:60-69): the flow and its page
    /// opened, or the error; not busy either way.
    pub fn started(&mut self, answer: Result<OAuthFlow, String>) -> Vec<Out> {
        self.busy = false;
        match answer {
            Ok(flow) => {
                let url = flow.auth_url.clone();
                self.flow = Some(flow);
                // `window.open(undefined)` would open a blank tab; the
                // route always answers an `authUrl`.
                if url.is_empty() {
                    Vec::new()
                } else {
                    vec![Out::Open(url)]
                }
            }
            Err(e) => {
                self.error = Some(e);
                self.appeal_url = None;
                Vec::new()
            }
        }
    }

    /// The code box's `onChange`.
    pub fn set_code(&mut self, code: &str) {
        self.code = code.to_owned();
    }

    /// `completeLogin` (WelcomeSplash.tsx:72-86), from Confirm or Enter:
    /// nothing without a flow or a code; else busy, the error cleared, the
    /// trimmed code out. Enter doesn't check `loginBusy` (only Confirm is
    /// disabled), so neither does this.
    pub fn complete(&mut self) -> Vec<Out> {
        let Some(flow) = &self.flow else {
            return Vec::new();
        };
        let code = js::trim(&self.code);
        if code.is_empty() {
            return Vec::new();
        }
        let out = Out::Complete {
            flow_id: flow.flow_id.clone(),
            code: code.to_owned(),
        };
        self.busy = true;
        self.error = None;
        self.appeal_url = None;
        vec![out]
    }

    /// The complete answer (WelcomeSplash.tsx:87-101): signed in (the
    /// sign-in step and panel go), or the error under the button (plus its
    /// `appealUrl` for an on-hold account, CC 2.1.330). The flow and the code
    /// are dropped either way: the server spends the flow on every attempt
    /// (CC 2.1.311).
    pub fn completed(&mut self, answer: Result<(), OAuthError>) {
        match answer {
            Ok(()) => {
                self.has_accounts = Some(true);
                self.error = None;
                self.appeal_url = None;
            }
            Err(e) => {
                self.error = Some(e.message);
                self.appeal_url = e.appeal_url;
            }
        }
        self.flow = None;
        self.code.clear();
        self.busy = false;
    }

    /// The code panel's Cancel (WelcomeSplash.tsx:204-208); not disabled
    /// while busy.
    pub fn cancel(&mut self) {
        self.flow = None;
        self.code.clear();
        self.error = None;
        self.appeal_url = None;
    }

    /// "Re-open sign-in page" (`<a href={authUrl} target="_blank">`).
    pub fn reopen(&self) -> Vec<Out> {
        self.flow
            .as_ref()
            .filter(|f| !f.auth_url.is_empty())
            .map(|f| vec![Out::Open(f.auth_url.clone())])
            .unwrap_or_default()
    }

    /// Opening the on-hold appeal link (`SignInErrorText.tsx`). Only opens
    /// when the appeal URL is vetted and appears in the current error message.
    pub fn open_appeal(&self) -> Vec<Out> {
        match self
            .error
            .as_deref()
            .map(|msg| sign_in_error_parts(msg, self.appeal_url.as_deref()))
        {
            Some(SignInErrorParts::WithAppeal { appeal_url, .. }) => {
                vec![Out::Open(appeal_url.to_owned())]
            }
            _ => Vec::new(),
        }
    }
}
