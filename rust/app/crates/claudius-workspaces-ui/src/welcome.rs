//! `WelcomeSplash` (components/welcome/WelcomeSplash.tsx), the first-run
//! page at `/welcome`, as rules: the steps (numbered after the sign-in step
//! when no account is configured) and the texts. The view is
//! [`crate::view::welcome::WelcomeScreen`].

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
