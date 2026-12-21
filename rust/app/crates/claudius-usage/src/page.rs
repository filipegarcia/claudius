//! [`UsagePage`]: the Account page's state and rules, without GPUI. It
//! mirrors `app/usage/page.tsx` (`UsagePage` and `AccountsSection`) and
//! `components/cost/SpendOverview.tsx` with its `useCostOverview`, each
//! method citing what it ports; the requests it wants go out as [`Req`]s,
//! and their answers come back through [`UsagePage::reply`].
//!
//! The page's effects, as React runs them:
//! - on mount: `GET /api/accounts` (once), the session effect
//!   (`/api/sessions`, then `/api/account?sessionId=` for the first) and the
//!   overview's fetch;
//! - whenever the active profile id changes, or Refresh: `GET
//!   /api/accounts/profile?id=` (`&refresh=1` after a Refresh), merged over
//!   the session's account info; a change drops the request in flight;
//! - Refresh: the session effect and the overview again (a request still in
//!   flight is dropped: the effects' abort).

use serde_json::{Map, Value};

use crate::overview::{Mode, RANGES};
use crate::sign_in::{OAuthError, SignInErrorParts, sign_in_error_parts};
use crate::types::{
    AccountInfo, AccountKind, AccountsState, AddAccountInput, BedrockAuth, CostOverview, OAuthFlow,
    ProfileInfo, PublicProfile,
};

/// `startBrowserLogin`'s refusal without a label.
pub const LABEL_FIRST: &str =
    "Add a label first \u{2014} it's how you'll recognize the account in the list.";

/// The Add form's text fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Field {
    Label,
    /// `addSecret`: the pasted token / key, the Bedrock secret access key or
    /// API key.
    Secret,
    OauthCode,
    Region,
    AwsProfile,
    AccessKeyId,
    SessionToken,
    Model,
    BaseUrl,
}

/// AccountsSection's form state (page.tsx:631–658).
#[derive(Clone, Debug, PartialEq)]
pub struct AddForm {
    pub label: String,
    pub kind: AccountKind,
    pub secret: String,
    pub error: Option<String>,
    /// `addErrorAppealUrl` (CC 2.1.330): the appeal link a refused browser
    /// sign-in carried, linked where it appears in `error`. Only that
    /// refusal sets it, and nothing clears it (`reset()` leaves it,
    /// page.tsx:679-697); a later error links it only if it holds the URL.
    pub appeal_url: Option<String>,
    pub busy: bool,
    pub bedrock_auth: BedrockAuth,
    pub region: String,
    pub aws_profile: String,
    pub access_key_id: String,
    pub session_token: String,
    pub model: String,
    /// `bedrockPrefix` (`""` is none: derive from the region).
    pub prefix: Option<&'static str>,
    pub base_url: String,
    pub advanced: bool,
    pub flow: Option<OAuthFlow>,
    pub oauth_code: String,
    pub show_paste_fallback: bool,
    /// Bumped whenever the form changes its fields' text itself (a reset, a
    /// kind or auth switch), so the view writes them into its inputs.
    pub rev: u64,
}

impl Default for AddForm {
    fn default() -> Self {
        AddForm {
            label: String::new(),
            kind: AccountKind::OauthToken,
            secret: String::new(),
            error: None,
            appeal_url: None,
            busy: false,
            bedrock_auth: BedrockAuth::AwsProfile,
            region: String::new(),
            aws_profile: String::new(),
            access_key_id: String::new(),
            session_token: String::new(),
            model: String::new(),
            prefix: None,
            base_url: String::new(),
            advanced: false,
            flow: None,
            oauth_code: String::new(),
            show_paste_fallback: false,
            rev: 0,
        }
    }
}

fn filled(s: &str) -> bool {
    !claudius_agent::js::trim(s).is_empty()
}

/// Which of the form's bodies shows under the kind picker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormBody {
    /// The Bedrock `<form>`.
    Bedrock,
    /// "Sign in with browser" (oauth-token, no flow, no paste).
    BrowserStart,
    /// The flow's URL and the code box.
    BrowserCode,
    /// The pasted secret (api-key, or oauth-token's paste fallback).
    Paste,
}

impl AddForm {
    /// The field's text.
    pub fn text(&self, f: Field) -> &str {
        match f {
            Field::Label => &self.label,
            Field::Secret => &self.secret,
            Field::OauthCode => &self.oauth_code,
            Field::Region => &self.region,
            Field::AwsProfile => &self.aws_profile,
            Field::AccessKeyId => &self.access_key_id,
            Field::SessionToken => &self.session_token,
            Field::Model => &self.model,
            Field::BaseUrl => &self.base_url,
        }
    }

    fn slot(&mut self, f: Field) -> &mut String {
        match f {
            Field::Label => &mut self.label,
            Field::Secret => &mut self.secret,
            Field::OauthCode => &mut self.oauth_code,
            Field::Region => &mut self.region,
            Field::AwsProfile => &mut self.aws_profile,
            Field::AccessKeyId => &mut self.access_key_id,
            Field::SessionToken => &mut self.session_token,
            Field::Model => &mut self.model,
            Field::BaseUrl => &mut self.base_url,
        }
    }

    /// What shows under the kind picker (page.tsx:958, 1176, 1204, 1260).
    pub fn body(&self) -> FormBody {
        match self.kind {
            AccountKind::Bedrock => FormBody::Bedrock,
            AccountKind::ApiKey => FormBody::Paste,
            AccountKind::OauthToken => {
                if self.flow.is_some() {
                    FormBody::BrowserCode
                } else if self.show_paste_fallback {
                    FormBody::Paste
                } else {
                    FormBody::BrowserStart
                }
            }
        }
    }

    /// `bedrockReady` (page.tsx:682): what the auth method needs.
    pub fn bedrock_ready(&self) -> bool {
        match self.bedrock_auth {
            BedrockAuth::AwsProfile => filled(&self.aws_profile),
            BedrockAuth::AccessKeys => filled(&self.access_key_id) && filled(&self.secret),
            BedrockAuth::BearerToken => filled(&self.secret),
            BedrockAuth::Ambient => true,
        }
    }

    /// Whether the shown form's submit button is enabled (`disabled={busy
    /// || !addLabel.trim() || …}`).
    pub fn can_submit(&self) -> bool {
        if self.busy || !filled(&self.label) {
            return false;
        }
        match self.body() {
            FormBody::Bedrock => self.bedrock_ready(),
            FormBody::Paste => filled(&self.secret),
            FormBody::BrowserStart | FormBody::BrowserCode => false,
        }
    }

    /// The error box's text as `SignInErrorText` draws it (page.tsx:1338-1345):
    /// plain, or with the on-hold notice's appeal link in place.
    pub fn error_parts(&self) -> Option<SignInErrorParts<'_>> {
        let error = self.error.as_deref()?;
        Some(sign_in_error_parts(error, self.appeal_url.as_deref()))
    }

    /// Whether "Complete sign-in" is enabled.
    pub fn can_complete(&self) -> bool {
        !self.busy && filled(&self.oauth_code)
    }

    /// `submit`'s body (page.tsx:695–717): the Bedrock fields its auth
    /// method uses, or `{label, kind, secret}`.
    pub fn input(&self) -> AddAccountInput {
        if self.kind != AccountKind::Bedrock {
            return AddAccountInput {
                label: self.label.clone(),
                kind: self.kind,
                secret: Some(self.secret.clone()),
                bedrock: None,
            };
        }
        let auth = self.bedrock_auth;
        let mut b = Map::new();
        b.insert("auth".into(), auth.id().into());
        b.insert("region".into(), self.region.clone().into());
        if auth == BedrockAuth::AwsProfile {
            b.insert("awsProfile".into(), self.aws_profile.clone().into());
        }
        if auth == BedrockAuth::AccessKeys {
            b.insert("accessKeyId".into(), self.access_key_id.clone().into());
            b.insert("sessionToken".into(), self.session_token.clone().into());
        }
        b.insert("model".into(), self.model.clone().into());
        if let Some(p) = self.prefix {
            b.insert("regionPrefix".into(), p.into());
        }
        b.insert("baseUrl".into(), self.base_url.clone().into());
        AddAccountInput {
            label: self.label.clone(),
            kind: AccountKind::Bedrock,
            secret: matches!(auth, BedrockAuth::AccessKeys | BedrockAuth::BearerToken)
                .then(|| self.secret.clone()),
            bedrock: Some(b),
        }
    }
}

/// SpendOverview's state and its `useCostOverview`.
#[derive(Clone, Debug, PartialEq)]
pub struct OverviewState {
    pub data: Option<CostOverview>,
    pub loading: bool,
    pub error: Option<String>,
    pub mode: Mode,
    pub range: u32,
    /// `Overview`'s `today`, pinned when it first draws.
    pub today: Option<f64>,
    /// Each BreakdownTable's `showAll`: projects, accounts.
    pub show_all: [bool; 2],
}

impl Default for OverviewState {
    fn default() -> Self {
        OverviewState {
            data: None,
            loading: true,
            error: None,
            mode: Mode::Project,
            range: RANGES[0],
            today: None,
            show_all: [false; 2],
        }
    }
}

/// What a `PATCH` / `DELETE /api/accounts` came back as.
#[derive(Clone, Debug, PartialEq)]
pub enum Mutation {
    /// An ok answer: the new state (`null` is none).
    State(Option<AccountsState>),
    /// A non-ok answer: `e.error ?? \`HTTP ${status}\``.
    Refused(String),
    /// The fetch or the body's read rejected: nothing changes (the TS
    /// leaves the rejection unhandled).
    Rejected,
}

/// A request the page wants sent; its answer comes back as the [`Reply`]
/// of the same name.
#[derive(Clone, Debug, PartialEq)]
pub enum Req {
    Accounts,
    Sessions {
        ticket: u64,
    },
    Account {
        ticket: u64,
        session_id: String,
    },
    Profile {
        ticket: u64,
        id: String,
        refresh: bool,
    },
    Overview {
        ticket: u64,
    },
    Switch {
        id: String,
    },
    Delete {
        id: String,
    },
    AutoRotate {
        on: bool,
    },
    Add {
        input: AddAccountInput,
    },
    OAuthStart,
    OAuthComplete {
        flow_id: String,
        code: String,
        label: String,
    },
    /// `window.open(authUrl)`: for the host, no answer.
    Open(String),
}

/// An answer to a [`Req`].
#[derive(Clone, Debug, PartialEq)]
pub enum Reply {
    Accounts(Result<Option<AccountsState>, String>),
    /// The first live session (none for an empty list), or the list's
    /// failure (ignored).
    Sessions(u64, Result<Option<Value>, String>),
    Account(u64, Result<AccountInfo, String>),
    /// `info` (none for a non-ok answer or a `null` one, both ignored).
    Profile(u64, Result<Option<ProfileInfo>, String>),
    Overview(u64, Result<CostOverview, String>),
    Switch(Mutation),
    Delete(Mutation),
    AutoRotate(Mutation),
    Add(Result<Option<AccountsState>, String>),
    OAuthStart(Result<OAuthFlow, String>),
    OAuthComplete(Result<Option<AccountsState>, OAuthError>),
}

/// The Account page.
#[derive(Clone, Debug, PartialEq)]
pub struct UsagePage {
    /// The first live session (`session`): truthy, or none.
    pub session: Option<Value>,
    pub account: Option<AccountInfo>,
    pub account_error: Option<String>,
    pub loading: bool,
    /// `refetchTrigger`.
    pub refetch: u64,
    pub accounts: Option<AccountsState>,
    pub accounts_error: Option<String>,
    pub pending_id: Option<String>,
    /// AccountsSection's `adding`.
    pub adding: bool,
    pub form: AddForm,
    /// The `window.confirm` before a delete: the profile.
    pub confirm: Option<PublicProfile>,
    pub overview: OverviewState,
    sessions_ticket: u64,
    profile_ticket: u64,
    /// The active id the profile effect last ran for.
    profile_for: Option<String>,
    overview_ticket: u64,
}

impl UsagePage {
    /// The page mounted: the accounts, the session effect and the
    /// overview's fetch.
    pub fn new() -> (UsagePage, Vec<Req>) {
        let page = UsagePage {
            session: None,
            account: None,
            account_error: None,
            loading: true,
            refetch: 0,
            accounts: None,
            accounts_error: None,
            pending_id: None,
            adding: false,
            form: AddForm::default(),
            confirm: None,
            overview: OverviewState::default(),
            sessions_ticket: 1,
            profile_ticket: 0,
            profile_for: None,
            overview_ticket: 1,
        };
        (
            page,
            vec![
                Req::Overview { ticket: 1 },
                Req::Accounts,
                Req::Sessions { ticket: 1 },
            ],
        )
    }

    /// The profiles (`accounts?.profiles ?? []`).
    pub fn profiles(&self) -> &[PublicProfile] {
        self.accounts
            .as_ref()
            .map(|a| a.profiles.as_slice())
            .unwrap_or_default()
    }

    /// `accounts?.activeProfileId ?? null`.
    pub fn active_id(&self) -> Option<&str> {
        self.accounts
            .as_ref()
            .and_then(|a| a.active_profile_id.as_deref())
    }

    /// `account?.apiProvider ?? "firstParty"`.
    pub fn api_provider(&self) -> &str {
        self.account
            .as_ref()
            .and_then(|a| a.api_provider.as_deref())
            .unwrap_or("firstParty")
    }

    /// `PROVIDERS.find(p => p.id === apiProvider) ?? PROVIDERS[0]`.
    pub fn provider_meta(&self) -> &'static crate::types::Provider {
        let id = self.api_provider();
        crate::types::PROVIDERS
            .iter()
            .find(|p| p.id == id)
            .unwrap_or(&crate::types::PROVIDERS[0])
    }

    /// Whether the Account section lists its rows (`session ||
    /// account?.fromActiveProfile`).
    pub fn shows_account_rows(&self) -> bool {
        self.session.is_some() || self.from_profile().is_some()
    }

    /// `account?.fromActiveProfile`.
    pub fn from_profile(&self) -> Option<&crate::types::FromProfile> {
        self.account
            .as_ref()
            .and_then(|a| a.from_active_profile.as_ref())
    }

    /// The auto-rotate toggle's `disabled` (fewer than two profiles).
    pub fn auto_rotate_disabled(&self) -> bool {
        self.profiles().len() < 2
    }

    /// The profile effect over `[activeProfileId, refetchTrigger]`: re-run
    /// when the active id changed (`force` after a Refresh).
    fn after_accounts(&mut self) -> Vec<Req> {
        let id = self.active_id().map(str::to_owned);
        if id == self.profile_for {
            return Vec::new();
        }
        self.profile_for = id;
        self.profile_effect()
    }

    fn profile_effect(&mut self) -> Vec<Req> {
        self.profile_ticket += 1;
        match &self.profile_for {
            Some(id) => vec![Req::Profile {
                ticket: self.profile_ticket,
                id: id.clone(),
                refresh: self.refetch > 0,
            }],
            None => Vec::new(),
        }
    }

    /// The header's Refresh: `loading`, then the profile and session
    /// effects and the overview's fetch again.
    pub fn refresh(&mut self) -> Vec<Req> {
        self.loading = true;
        self.refetch += 1;
        self.overview_ticket += 1;
        self.overview.loading = true;
        let mut out = vec![Req::Overview {
            ticket: self.overview_ticket,
        }];
        out.extend(self.profile_effect());
        self.sessions_ticket += 1;
        out.push(Req::Sessions {
            ticket: self.sessions_ticket,
        });
        out
    }

    // ---- the accounts list ------------------------------------------------------

    /// A row's Switch (disabled while its request runs).
    pub fn switch(&mut self, id: &str) -> Vec<Req> {
        if self.pending_id.as_deref() == Some(id) {
            return Vec::new();
        }
        self.pending_id = Some(id.to_owned());
        vec![Req::Switch { id: id.to_owned() }]
    }

    /// A row's delete button: the `confirm()` first.
    pub fn ask_delete(&mut self, id: &str) -> Vec<Req> {
        if self.pending_id.as_deref() == Some(id) {
            return Vec::new();
        }
        self.confirm = self.profiles().iter().find(|p| p.id == id).cloned();
        Vec::new()
    }

    /// The `confirm()`'s text.
    pub fn confirm_text(p: &PublicProfile) -> String {
        format!(
            "Remove \"{}\"? The credential will be deleted from disk.",
            p.label
        )
    }

    /// The `confirm()` answered.
    pub fn confirm_delete(&mut self, ok: bool) -> Vec<Req> {
        let Some(p) = self.confirm.take() else {
            return Vec::new();
        };
        if !ok {
            return Vec::new();
        }
        self.pending_id = Some(p.id.clone());
        vec![Req::Delete { id: p.id }]
    }

    /// The auto-rotate checkbox (disabled under two profiles).
    pub fn toggle_auto_rotate(&mut self) -> Vec<Req> {
        if self.auto_rotate_disabled() {
            return Vec::new();
        }
        let on = self
            .accounts
            .as_ref()
            .is_some_and(|a| a.auto_rotate_on_rate_limit);
        vec![Req::AutoRotate { on: !on }]
    }

    // ---- the Add form -----------------------------------------------------------

    /// "Add account".
    pub fn open_add(&mut self) {
        self.adding = true;
        self.form.rev += 1;
    }

    /// `reset()` (Cancel, and after an add).
    pub fn reset_form(&mut self) {
        let rev = self.form.rev + 1;
        self.adding = false;
        self.form = AddForm {
            rev,
            // `reset()` doesn't touch `addErrorAppealUrl`.
            appeal_url: self.form.appeal_url.take(),
            ..AddForm::default()
        };
    }

    /// A field typed into.
    pub fn set_text(&mut self, field: Field, text: &str) {
        *self.form.slot(field) = text.to_owned();
    }

    /// The Kind `<select>` (resets the browser flow; api-key shows the
    /// paste form).
    pub fn set_kind(&mut self, kind: AccountKind) {
        let f = &mut self.form;
        f.kind = kind;
        f.flow = None;
        f.oauth_code.clear();
        f.show_paste_fallback = kind == AccountKind::ApiKey;
        f.rev += 1;
    }

    /// The AWS auth `<select>` (clears the secret).
    pub fn set_bedrock_auth(&mut self, auth: BedrockAuth) {
        self.form.bedrock_auth = auth;
        self.form.secret.clear();
        self.form.rev += 1;
    }

    /// The inference-profile prefix `<select>`.
    pub fn set_prefix(&mut self, prefix: Option<&'static str>) {
        self.form.prefix = prefix;
    }

    /// "Advanced …" / "Hide advanced".
    pub fn toggle_advanced(&mut self) {
        self.form.advanced = !self.form.advanced;
        self.form.rev += 1;
    }

    /// "Or paste an existing token".
    pub fn show_paste(&mut self) {
        self.form.show_paste_fallback = true;
        self.form.rev += 1;
    }

    /// "Use browser sign-in instead".
    pub fn use_browser(&mut self) {
        self.form.show_paste_fallback = false;
        self.form.secret.clear();
        self.form.rev += 1;
    }

    /// The flow's Restart.
    pub fn restart_flow(&mut self) {
        self.form.flow = None;
        self.form.oauth_code.clear();
        self.form.rev += 1;
    }

    /// The Bedrock or paste form's Add (also Enter in one of its fields);
    /// nothing while its button is disabled.
    pub fn submit(&mut self) -> Vec<Req> {
        if !self.adding || !self.form.can_submit() {
            return Vec::new();
        }
        self.form.busy = true;
        self.form.error = None;
        vec![Req::Add {
            input: self.form.input(),
        }]
    }

    /// "Sign in with browser": a label first.
    pub fn start_browser_login(&mut self) -> Vec<Req> {
        if self.form.busy {
            return Vec::new();
        }
        if !filled(&self.form.label) {
            self.form.error = Some(LABEL_FIRST.into());
            return Vec::new();
        }
        self.form.busy = true;
        self.form.error = None;
        vec![Req::OAuthStart]
    }

    /// "Complete sign-in" (disabled while busy or without a code).
    pub fn complete_browser_login(&mut self) -> Vec<Req> {
        let Some(flow) = self.form.flow.clone() else {
            return Vec::new();
        };
        if !self.form.can_complete() {
            return Vec::new();
        }
        self.form.busy = true;
        self.form.error = None;
        vec![Req::OAuthComplete {
            flow_id: flow.flow_id,
            code: self.form.oauth_code.clone(),
            label: self.form.label.clone(),
        }]
    }

    /// The on-hold notice's appeal link (SignInErrorText.tsx:21-29: `<a
    /// href={appealUrl} target="_blank">`, CC 2.1.330): the browser, while
    /// the form's error links it.
    pub fn open_appeal(&mut self) -> Vec<Req> {
        match self.form.error_parts() {
            Some(SignInErrorParts::WithAppeal { appeal_url, .. }) => {
                vec![Req::Open(appeal_url.to_owned())]
            }
            _ => Vec::new(),
        }
    }

    // ---- SpendOverview ----------------------------------------------------------

    /// The Group by toggle.
    pub fn set_mode(&mut self, mode: Mode) {
        self.overview.mode = mode;
    }

    /// The Range toggle.
    pub fn set_range(&mut self, range: u32) {
        self.overview.range = range;
    }

    /// A table's "Show all N" / "Show fewer" (0: projects, 1: accounts).
    pub fn toggle_show_all(&mut self, table: usize) {
        if let Some(s) = self.overview.show_all.get_mut(table) {
            *s = !*s;
        }
    }

    /// `Overview`'s `today`: pinned the first time it draws.
    pub fn pin_today(&mut self, now: f64) -> f64 {
        if self.overview.data.is_some() && self.overview.today.is_none() {
            self.overview.today = Some(now);
        }
        self.overview.today.unwrap_or(now)
    }

    // ---- answers ----------------------------------------------------------------

    fn set_accounts(&mut self, state: Option<AccountsState>) -> Vec<Req> {
        self.accounts = state;
        self.accounts_error = None;
        self.after_accounts()
    }

    fn mutation(&mut self, m: Mutation) -> Vec<Req> {
        match m {
            Mutation::State(s) => self.set_accounts(s),
            Mutation::Refused(e) => {
                self.accounts_error = Some(e);
                Vec::new()
            }
            Mutation::Rejected => Vec::new(),
        }
    }

    /// An answer came back.
    pub fn reply(&mut self, reply: Reply) -> Vec<Req> {
        match reply {
            Reply::Accounts(r) => match r {
                Ok(state) => self.set_accounts(state),
                Err(e) => {
                    self.accounts_error = Some(e);
                    Vec::new()
                }
            },
            Reply::Sessions(ticket, r) => {
                if ticket != self.sessions_ticket {
                    return Vec::new();
                }
                match r {
                    Ok(Some(first)) => {
                        let id = claudius_agent::js::to_string(first.get("id"));
                        self.session = Some(first);
                        vec![Req::Account {
                            ticket,
                            session_id: id,
                        }]
                    }
                    Ok(None) => {
                        self.session = None;
                        self.loading = false;
                        Vec::new()
                    }
                    Err(_) => {
                        self.loading = false;
                        Vec::new()
                    }
                }
            }
            Reply::Account(ticket, r) => {
                if ticket != self.sessions_ticket {
                    return Vec::new();
                }
                match r {
                    Ok(info) => {
                        self.account = Some(info);
                        self.account_error = None;
                    }
                    Err(e) => self.account_error = Some(e),
                }
                self.loading = false;
                Vec::new()
            }
            Reply::Profile(ticket, r) => {
                if ticket != self.profile_ticket {
                    return Vec::new();
                }
                match r {
                    Ok(Some(info)) => {
                        self.account = Some(AccountInfo::merged(self.account.as_ref(), &info));
                        self.account_error = None;
                        self.loading = false;
                    }
                    Ok(None) => {}
                    Err(e) => self.account_error = Some(e),
                }
                Vec::new()
            }
            Reply::Overview(ticket, r) => {
                if ticket != self.overview_ticket {
                    return Vec::new();
                }
                match r {
                    Ok(d) => {
                        self.overview.data = Some(d);
                        self.overview.error = None;
                    }
                    Err(e) => self.overview.error = Some(e),
                }
                self.overview.loading = false;
                Vec::new()
            }
            Reply::Switch(m) | Reply::Delete(m) => {
                let out = self.mutation(m);
                self.pending_id = None;
                out
            }
            Reply::AutoRotate(m) => self.mutation(m),
            Reply::Add(Ok(state)) | Reply::OAuthComplete(Ok(state)) => {
                let out = self.set_accounts(state);
                self.reset_form();
                out
            }
            Reply::Add(Err(e)) => {
                self.form.error = Some(e);
                self.form.busy = false;
                Vec::new()
            }
            Reply::OAuthComplete(Err(e)) => {
                // CC 2.1.330: the on-hold notice's appeal link, for the
                // error box to link (page.tsx:775-777).
                self.form.error = Some(e.message);
                self.form.appeal_url = e.appeal_url;
                // The server spends the flow on every attempt: back to the
                // start button.
                self.form.flow = None;
                self.form.oauth_code.clear();
                self.form.rev += 1;
                self.form.busy = false;
                Vec::new()
            }
            Reply::OAuthStart(r) => {
                self.form.busy = false;
                match r {
                    Ok(flow) => {
                        let url = flow.auth_url.clone();
                        self.form.flow = Some(flow);
                        self.form.rev += 1;
                        vec![Req::Open(url)]
                    }
                    Err(e) => {
                        self.form.error = Some(e);
                        Vec::new()
                    }
                }
            }
        }
    }
}
