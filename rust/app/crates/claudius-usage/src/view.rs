//! [`UsageScreen`]: the Account page on screen over a [`UsageData`]. The
//! host keeps one, tells it whenever the route shows the page
//! ([`UsageScreen::sync`]: `false` unmounts it, as leaving the route does),
//! and draws it as the content area. The rules are [`UsagePage`]'s; this
//! sends its [`Req`]s and draws, top to bottom (page.tsx:324):
//!
//! - the header: Chat, "Usage & account", "loading…", the account error and
//!   Refresh;
//! - Accounts (`AccountsSection`): the auto-rotate toggle, Add account, the
//!   error, the empty state or the profiles (Switch, delete and its
//!   `confirm()`), the "new sessions" note, and the Add form (label, kind,
//!   the Bedrock form, the browser sign-in or the pasted secret);
//! - "Spend across all projects" (`SpendOverview`): the Range and Group by
//!   toggles, the tiles, the legend, the stacked daily chart (drawn here:
//!   gpui-component's `BarChart` has one series, no `stackId`) with its
//!   hover card, the By project / By account tables and the footer;
//! - Account, Provider switcher, Logout and Live session counters.
//!
//! Where GPUI draws differently from the browser:
//! - the `<select>`s are `claudius-select`'s (U37a): the list drops down
//!   in the window, with Chromium's keys on macOS (Enter on a closed one
//!   inside the Bedrock `<form>` submits it); the checkbox is drawn;
//! - `window.confirm` is `claudius-dialog`'s dialog over the page (the
//!   browser's keys: Escape cancels, Enter confirms);
//! - the chart's bars are 60% of their band capped at 24 px (recharts
//!   floors the 60% to whole pixels), and the hover card is a tooltip that
//!   follows the pointer.
//!
//! Links ask the host ([`UsageEvent`]): app routes (`/`, `/<ws>/cost`), the
//! sign-in page and the Anthropic dashboard (new browser tabs in the TS).
//!
//! The URL's `#fragment` ([`UsageScreen::sync_hash`], U21p4): arriving with
//! `#accounts` (`/usage#accounts`, the chat's auth and token panels' "Open
//! accounts"), or the fragment turning to it on the shown page, scrolls the
//! body to the Accounts section (`id="accounts"`, page.tsx:772) as Next's
//! hash scroll does (`scrollIntoView()`, `block: "start"`, under the
//! section's `scroll-mt-12`; `next/dist/client/components/layout-router.js`
//! :88-96, :156-158). Any other fragment names no element and scrolls
//! nothing. Coming back to the route mounts a new page with its body at
//! the top, as the browser's fresh `/usage` (U21p6), unless that hash
//! scroll places it.
//!
//! Accessibility (U22i), through claudius-a11y: every `<button>` is a
//! Button and every `<Link>` / `<a>` a Link, named by its text or its
//! `aria-label`; the auto-rotate checkbox is a CheckBox with its state,
//! `Segmented`'s buttons carry `aria-pressed` inside their named group; a
//! `disabled` control is a disabled node out of the Tab order; the inputs
//! and selects are named by their `<label>`s; "Usage & account" is the
//! page's level-1 Heading, the `<h2>`s and `<h3>`s keep their levels.
//!
//! The By project / By account `<table>`s (U22i4): a Table (no name, as
//! the TS's) with its row count (the header row and the rows shown) and
//! column count, a header Row of ColumnHeaders and a Row of Cells per
//! entity, each with its index (rows from 0, the header row; columns from
//! 0); headers and cells are named by their text, "Sess." described by its
//! `title`; a name cell holding a Link leaves the name to the Link. No
//! column sorts, so no header carries a sort direction. "Show all" is
//! after the `<table>`, outside it.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use claudius_a11y::{A11yExt as _, A11yExtra, FocusScroll as _, Pressable as _, Role, scroll};
use claudius_gpui_theme::selectable::SelectableTabText;
use claudius_gpui_theme::text_box::{self, TextBox};
use claudius_gpui_theme::tracking::{TRACKING_WIDE, tracked};
use claudius_gpui_theme::{ThemeName, density, fonts, hsla, icons, inner_radius};
use claudius_theme::{Rgba, Theme as Tokens, color, tailwind};
use futures::FutureExt as _;
use futures::future::BoxFuture;
use gpui_kit::component::Icon;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AnyView, App, AppContext as _, ClickEvent, Context, Div, ElementId, Entity,
    EventEmitter, Focusable as _, FontWeight, Hsla, InteractiveElement as _, InteractiveText,
    IntoElement, ParentElement as _, Pixels, Render, ScrollHandle, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled, StyledText, Subscription, TextRun, UnderlineStyle,
    Window, div, font, point, px, relative,
};

use claudius_dialog::{Ids, PageDialog, Spec};
use claudius_select::{self as select, Answer, PageSelect};

use crate::data::UsageData;
use crate::fixture::now_ms;
use crate::format::{fmt_axis_usd, fmt_day, fmt_usd};
use crate::overview::{
    self, ACCOUNT_USAGE_URL, Entity as Row, Group, Hue, Mode, RANGES, SeriesRow, TABLE_ROWS,
};
use crate::page::{Field, FormBody, Reply, Req, UsagePage};
use crate::sign_in::SignInErrorParts;
use crate::types::{
    AccountKind, BEDROCK_REGION_PREFIXES, BedrockAuth, CostOverview, LOGOUT_SNIPPET, PROVIDERS,
    PublicProfile, account_kind_label,
};

/// What the screen asks of its host.
#[derive(Clone, Debug, PartialEq)]
pub enum UsageEvent {
    /// A `<Link href>` into the app (`/`, `/<workspace>/cost`).
    Navigate(String),
    /// A new browser tab (the sign-in page, the Anthropic dashboard).
    External(String),
}

/// The chart's box (`h-[260px] p-3`) and recharts' layout in it: the
/// margins, the YAxis' width and the XAxis' height.
const CHART_BOX: f32 = 260.;
const CHART_PAD: f32 = 12.;
const MARGIN_TOP: f32 = 4.;
const MARGIN_RIGHT: f32 = 4.;
const Y_AXIS_W: f32 = 52.;
const X_AXIS_H: f32 = 30.;
/// The plot's height between the margin and the XAxis.
pub const PLOT_H: f32 = CHART_BOX - 2. * CHART_PAD - MARGIN_TOP - X_AXIS_H;

/// The Add form's inputs. The secret has one per place it shows (each its
/// own placeholder), all bound to `addSecret`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    Label,
    Region,
    AwsProfile,
    AccessKeyId,
    SecretAws,
    SessionToken,
    SecretBearer,
    Model,
    BaseUrl,
    Code,
    SecretOauth,
    SecretApi,
}

impl Slot {
    const ALL: [Slot; 12] = [
        Slot::Label,
        Slot::Region,
        Slot::AwsProfile,
        Slot::AccessKeyId,
        Slot::SecretAws,
        Slot::SessionToken,
        Slot::SecretBearer,
        Slot::Model,
        Slot::BaseUrl,
        Slot::Code,
        Slot::SecretOauth,
        Slot::SecretApi,
    ];

    fn field(self) -> Field {
        match self {
            Slot::Label => Field::Label,
            Slot::Region => Field::Region,
            Slot::AwsProfile => Field::AwsProfile,
            Slot::AccessKeyId => Field::AccessKeyId,
            Slot::SecretAws | Slot::SecretBearer | Slot::SecretOauth | Slot::SecretApi => {
                Field::Secret
            }
            Slot::SessionToken => Field::SessionToken,
            Slot::Model => Field::Model,
            Slot::BaseUrl => Field::BaseUrl,
            Slot::Code => Field::OauthCode,
        }
    }

    /// `(placeholder, type="password", font-mono, test id)`.
    fn spec(self) -> (&'static str, bool, bool, &'static str) {
        match self {
            Slot::Label => (
                "e.g. Personal Max, Work API",
                false,
                false,
                "account-add-label",
            ),
            Slot::Region => ("us-east-1", false, true, "account-bedrock-region"),
            Slot::AwsProfile => ("my-sso-profile", false, true, "account-bedrock-aws-profile"),
            Slot::AccessKeyId => ("AKIA\u{2026}", false, true, "account-bedrock-access-key-id"),
            Slot::SecretAws => ("", true, true, "account-add-secret"),
            Slot::SessionToken => ("", true, true, "account-bedrock-session-token"),
            Slot::SecretBearer => ("bedrock-api-key-\u{2026}", true, true, "account-add-secret"),
            Slot::Model => (
                "us.anthropic.claude-sonnet-4-6 or arn:aws:bedrock:\u{2026}:application-inference-profile/\u{2026}",
                false,
                true,
                "account-bedrock-model",
            ),
            Slot::BaseUrl => (
                "https://bedrock-runtime.us-east-1.amazonaws.com",
                false,
                true,
                "account-bedrock-base-url",
            ),
            Slot::Code => (
                "abc123\u{2026}#xyz\u{2026}",
                false,
                true,
                "account-oauth-code",
            ),
            Slot::SecretOauth => ("sk-ant-oat01-\u{2026}", true, true, "account-add-secret"),
            Slot::SecretApi => ("sk-ant-\u{2026}", true, true, "account-add-secret"),
        }
    }

    /// The field's `<label>` text (page.tsx:916-1271), its accessible
    /// name.
    fn label(self) -> &'static str {
        match self {
            Slot::Label => "Label",
            Slot::Region => "AWS region (optional)",
            Slot::AwsProfile => "AWS profile name",
            Slot::AccessKeyId => "Access key id",
            Slot::SecretAws => "Secret access key",
            Slot::SessionToken => "Session token (optional, temporary credentials)",
            Slot::SecretBearer => "Bedrock API key",
            Slot::Model => "Default model (optional)",
            Slot::BaseUrl => "Bedrock endpoint URL",
            Slot::Code => "Paste the code (format: code#state)",
            Slot::SecretOauth | Slot::SecretApi => "Secret",
        }
    }

    /// Enter in the field submits its `<form>` (the Bedrock and paste
    /// forms; the label and the code box aren't in one).
    fn submits(self) -> bool {
        !matches!(self, Slot::Label | Slot::Code)
    }
}

struct Inputs {
    slots: Vec<(Slot, Entity<InputState>)>,
    _subscriptions: Vec<Subscription>,
}

impl Inputs {
    fn get(&self, slot: Slot) -> &Entity<InputState> {
        &self
            .slots
            .iter()
            .find(|(s, _)| *s == slot)
            .expect("every slot has an input")
            .1
    }
}

struct Mounted {
    page: UsagePage,
    generation: u64,
}

/// The Accounts section's `id` (page.tsx:772): `/usage#accounts` scrolls
/// to it.
pub const ACCOUNTS_HASH: &str = "accounts";

/// The section's `scroll-mt-12` (page.tsx:773), in px: the hash scroll
/// stops this far short of its top.
pub const ACCOUNTS_SCROLL_MARGIN: f32 = 48.;

/// The Account page's screen.
pub struct UsageScreen {
    data: Arc<dyn UsageData>,
    mounted: Option<Mounted>,
    generation: u64,
    theme: ThemeName,
    inputs: Option<Inputs>,
    /// The `(generation, form rev)` the inputs were last filled from.
    shown: Option<(u64, u64)>,
    /// The delete `confirm()`, while open.
    dialog: Option<PageDialog>,
    clock: fn() -> f64,
    scroll: ScrollHandle,
    /// The window is below Tailwind's `lg`.
    narrow: bool,
    /// Whether the window is at Tailwind's `sm` (640 px) as of this frame.
    sm: bool,
    /// The URL's `#fragment` the shown page last had ([`Self::sync_hash`]).
    hash: Option<String>,
    /// The hash scroll to the Accounts section is due.
    hash_scroll: bool,
    /// A new page is mounted and not yet drawn: its first frame puts the
    /// body at the top (U21p6).
    arriving: bool,
    /// Where the Accounts section was last laid out: its top, and the
    /// body's scroll offset then (`None` until this mount lays it out).
    accounts_at: Rc<Cell<Option<(Pixels, Pixels)>>>,
    /// The Add form's selects, while they show.
    kind_select: Option<PageSelect>,
    auth_select: Option<PageSelect>,
    prefix_select: Option<PageSelect>,
    /// The select whose list is open (the browser's state, not the page's).
    select_open: Option<FormSelect>,
}

/// The Add form's `<select>`s: Kind (page.tsx:933), AWS auth (:977) and
/// the inference-profile prefix (:1129).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormSelect {
    Kind,
    Auth,
    Prefix,
}

impl FormSelect {
    /// The trigger's selector (the TS's `data-testid`); its options are
    /// `<it>-<value>` (`account-add-kind-api-key`, the chips' ids from
    /// before).
    fn id(self) -> &'static str {
        match self {
            FormSelect::Kind => "account-add-kind",
            FormSelect::Auth => "account-bedrock-auth",
            FormSelect::Prefix => "account-bedrock-prefix",
        }
    }

    /// Its `<label>` (page.tsx:930, :974, :1126), the select's name.
    fn label(self) -> &'static str {
        match self {
            FormSelect::Kind => "Kind",
            FormSelect::Auth => "AWS auth",
            FormSelect::Prefix => "Inference-profile prefix",
        }
    }
}

/// The prefix `<select>`'s values: `""` ("Derive from region (default)"),
/// then `BEDROCK_REGION_PREFIXES`.
fn prefix_values() -> Vec<Option<&'static str>> {
    std::iter::once(None)
        .chain(BEDROCK_REGION_PREFIXES.iter().copied().map(Some))
        .collect()
}

impl EventEmitter<UsageEvent> for UsageScreen {}

fn request(data: &Arc<dyn UsageData>, req: Req) -> Option<BoxFuture<'static, Reply>> {
    Some(match req {
        Req::Accounts => data.accounts().map(Reply::Accounts).boxed(),
        Req::Sessions { ticket } => data
            .sessions()
            .map(move |r| Reply::Sessions(ticket, r))
            .boxed(),
        Req::Account { ticket, session_id } => data
            .account(&session_id)
            .map(move |r| Reply::Account(ticket, r))
            .boxed(),
        Req::Profile {
            ticket,
            id,
            refresh,
        } => data
            .profile(&id, refresh)
            .map(move |r| Reply::Profile(ticket, r))
            .boxed(),
        Req::Overview { ticket } => data
            .overview()
            .map(move |r| Reply::Overview(ticket, r))
            .boxed(),
        Req::Switch { id } => data.switch(&id).map(Reply::Switch).boxed(),
        Req::Delete { id } => data.delete(&id).map(Reply::Delete).boxed(),
        Req::AutoRotate { on } => data.set_auto_rotate(on).map(Reply::AutoRotate).boxed(),
        Req::Add { input } => data.add(&input).map(Reply::Add).boxed(),
        Req::OAuthStart => data.oauth_start().map(Reply::OAuthStart).boxed(),
        Req::OAuthComplete {
            flow_id,
            code,
            label,
        } => data
            .oauth_complete(&flow_id, &code, &label)
            .map(Reply::OAuthComplete)
            .boxed(),
        Req::Open(_) => return None,
    })
}

impl UsageScreen {
    /// The screen over `data`, showing nothing until [`Self::sync`].
    pub fn new(data: Arc<dyn UsageData>, _cx: &mut Context<Self>) -> Self {
        UsageScreen {
            data,
            mounted: None,
            generation: 0,
            theme: ThemeName::DEFAULT,
            inputs: None,
            dialog: None,
            shown: None,
            clock: now_ms,
            scroll: ScrollHandle::new(),
            narrow: false,
            sm: true,
            hash: None,
            hash_scroll: false,
            arriving: false,
            accounts_at: Rc::default(),
            kind_select: None,
            auth_select: None,
            prefix_select: None,
            select_open: None,
        }
    }

    /// An Add form select's answer: its list opened or closed, an option
    /// picked (its `onChange`; the list closes), or Enter on the closed
    /// select. Only the AWS-auth and prefix selects sit in a `<form>` (the
    /// Bedrock one), so only theirs submits (its Add, nothing while that
    /// is disabled); Enter on Kind does nothing, as in the browser.
    pub fn select_answer(&mut self, which: FormSelect, answer: Answer, cx: &mut Context<Self>) {
        match answer {
            Answer::Open => self.select_open = Some(which),
            Answer::Close => {
                if self.select_open == Some(which) {
                    self.select_open = None;
                }
            }
            Answer::Pick(i) => {
                if self.select_open == Some(which) {
                    self.select_open = None;
                }
                match which {
                    FormSelect::Kind => {
                        if let Some(k) = AccountKind::ALL.get(i).copied() {
                            self.edit(move |p| p.set_kind(k), cx);
                        }
                    }
                    FormSelect::Auth => {
                        if let Some(m) = BedrockAuth::ALL.get(i).copied() {
                            self.edit(move |p| p.set_bedrock_auth(m), cx);
                        }
                    }
                    FormSelect::Prefix => {
                        if let Some(v) = prefix_values().get(i).copied() {
                            self.edit(move |p| p.set_prefix(v), cx);
                        }
                    }
                }
            }
            Answer::Submit => match which {
                FormSelect::Kind => {}
                FormSelect::Auth | FormSelect::Prefix => self.act(UsagePage::submit, cx),
            },
        }
        cx.notify();
    }

    /// The Add form select whose list is open.
    pub fn select_open(&self) -> Option<FormSelect> {
        self.select_open
    }

    /// Focus an Add form select's trigger (the tests and the screenshots).
    pub fn focus_select(&self, which: FormSelect, window: &mut Window, cx: &mut App) {
        if let Some(s) = self.form_select_slot(which) {
            s.focus(window, cx);
        }
    }

    fn form_select_slot(&self, which: FormSelect) -> Option<&PageSelect> {
        match which {
            FormSelect::Kind => self.kind_select.as_ref(),
            FormSelect::Auth => self.auth_select.as_ref(),
            FormSelect::Prefix => self.prefix_select.as_ref(),
        }
    }

    /// The Add form's selects follow the page: each shows while its part
    /// of the form does, and an open one whose part goes away closes.
    fn sync_selects(&mut self, cx: &mut Context<Self>) {
        let form = self.page().filter(|p| p.adding).map(|p| p.form.clone());
        let bedrock = form.as_ref().filter(|f| f.body() == FormBody::Bedrock);
        let advanced = bedrock.filter(|f| f.advanced);
        let shown = |w: FormSelect| match w {
            FormSelect::Kind => form.is_some(),
            FormSelect::Auth => bedrock.is_some(),
            FormSelect::Prefix => advanced.is_some(),
        };
        if self.select_open.is_some_and(|w| !shown(w)) {
            self.select_open = None;
        }
        let open = self.select_open;
        // `px-2 py-1 text-xs` on `panel`, the accent border when focused:
        // Chromium draws them 28 px tall where the fields with the same
        // classes are 26, their text 13 px in against 9 (U21p13n).
        let look = select::Look {
            pad_y: 4.,
            height: Some(TextBox::XS.pad(8., 4.).select_height()),
            on_panel: true,
            focus_accent: true,
            ..select::Look::default()
        };
        let spec = |w: FormSelect, labels: Vec<String>, keys: Vec<&'static str>, at| {
            select::Spec::new(select::Ids::new(w.id()).options(w.id()), labels, at)
                .keys(keys)
                .label(w.label())
                .open(open == Some(w))
                .look(look)
                .line_height(TextBox::XS.line)
                .text_inset(text_box::SELECT_INNER_X)
        };
        let kind = form.as_ref().map(|f| {
            spec(
                FormSelect::Kind,
                AccountKind::ALL
                    .iter()
                    .map(|k| k.option_label().to_owned())
                    .collect(),
                AccountKind::ALL.iter().map(|k| k.id()).collect(),
                AccountKind::ALL.iter().position(|k| *k == f.kind),
            )
        });
        let auth = bedrock.map(|f| {
            spec(
                FormSelect::Auth,
                BedrockAuth::ALL
                    .iter()
                    .map(|m| m.label().to_owned())
                    .collect(),
                BedrockAuth::ALL.iter().map(|m| m.id()).collect(),
                BedrockAuth::ALL.iter().position(|m| *m == f.bedrock_auth),
            )
        });
        let prefix = advanced.map(|f| {
            let values = prefix_values();
            spec(
                FormSelect::Prefix,
                values
                    .iter()
                    .map(|v| match v {
                        None => "Derive from region (default)".to_owned(),
                        Some(p) => format!("{p}."),
                    })
                    .collect(),
                values.iter().map(|v| v.unwrap_or("default")).collect(),
                values.iter().position(|v| *v == f.prefix),
            )
        });
        select::sync(&mut self.kind_select, kind, cx);
        select::sync(&mut self.auth_select, auth, cx);
        select::sync(&mut self.prefix_select, prefix, cx);
    }

    /// An Add form `<select>`: `claudius-select`'s trigger and, when open,
    /// its list.
    fn form_select(&self, which: FormSelect, cx: &mut Context<Self>) -> AnyElement {
        match self.form_select_slot(which) {
            Some(s) => s.render(self.theme, cx, move |this: &mut Self, a, _, cx| {
                this.select_answer(which, a, cx)
            }),
            None => div().into_any_element(),
        }
    }

    /// `Date.now()` for the chart's window (tests, the screenshots).
    pub fn set_clock(&mut self, clock: fn() -> f64) {
        self.clock = clock;
    }

    /// Scrolls the page's body to `y` px from its top (the screenshots).
    pub fn scroll_to(&mut self, y: f32) {
        self.scroll.set_offset(point(px(0.), px(-y)));
    }

    /// The page state, when mounted.
    pub fn page(&self) -> Option<&UsagePage> {
        self.mounted.as_ref().map(|m| &m.page)
    }

    /// The route showed (`true`) or left (`false`) the page: showing it
    /// again mounts a new one (every fetch again, the body at the top).
    pub fn sync(&mut self, shown: bool, theme: ThemeName, cx: &mut Context<Self>) {
        if self.theme != theme {
            self.theme = theme;
            cx.notify();
        }
        match (shown, self.mounted.is_some()) {
            (false, true) => {
                self.mounted = None;
                self.inputs = None;
                self.shown = None;
                self.dialog = None;
                self.select_open = None;
                self.hash = None;
                self.hash_scroll = false;
                cx.notify();
            }
            (true, false) => {
                self.generation += 1;
                self.accounts_at.set(None);
                self.arriving = true;
                let (page, out) = UsagePage::new();
                self.mounted = Some(Mounted {
                    page,
                    generation: self.generation,
                });
                self.run(out, cx);
                cx.notify();
            }
            _ => {}
        }
    }

    /// The URL's `#fragment` while the route shows the page (after
    /// [`Self::sync`], each frame): arriving with [`ACCOUNTS_HASH`], or the
    /// fragment turning to it on the shown page (a hash-only navigation),
    /// scrolls the Accounts section into view once it is laid out; the
    /// same fragment again scrolls nothing (Next scrolls for a navigation,
    /// not for a render).
    pub fn sync_hash(&mut self, hash: Option<&str>, cx: &mut Context<Self>) {
        if self.mounted.is_none() || self.hash.as_deref() == hash {
            return;
        }
        self.hash = hash.map(str::to_owned);
        if hash == Some(ACCOUNTS_HASH) {
            self.hash_scroll = true;
            cx.notify();
        }
    }

    /// The hash scroll (`scrollIntoView()`, `block: "start"`): the body
    /// scrolls to put the Accounts section [`ACCOUNTS_SCROLL_MARGIN`] under
    /// its top, as far as it scrolls. The section is the body's first, so
    /// that is the top (the TS's too: its 24 px are under the margin).
    fn scroll_to_accounts(&self, (top, painted_offset): (Pixels, Pixels)) {
        // Where the section is in the content, unscrolled.
        let in_content = f32::from(top - painted_offset - self.scroll.bounds().top());
        let max = f32::from(self.scroll.max_offset().y).max(0.);
        let to = (in_content - ACCOUNTS_SCROLL_MARGIN).clamp(0., max);
        self.scroll
            .set_offset(point(self.scroll.offset().x, px(-to)));
    }

    /// Scroll the body to the Accounts section (triggered by the `#accounts`
    /// link inside the Logout help section, CC 2.1.347).
    fn jump_to_accounts(&mut self, cx: &mut Context<Self>) {
        if let Some(at) = self.accounts_at.get() {
            self.scroll_to_accounts(at);
        } else {
            self.hash_scroll = true;
        }
        cx.notify();
    }

    /// Runs `f` on the mounted page, then its requests.
    pub fn act(&mut self, f: impl FnOnce(&mut UsagePage) -> Vec<Req>, cx: &mut Context<Self>) {
        let Some(m) = self.mounted.as_mut() else {
            return;
        };
        let out = f(&mut m.page);
        self.run(out, cx);
        cx.notify();
    }

    /// Runs `f` on the mounted page (no requests).
    fn edit(&mut self, f: impl FnOnce(&mut UsagePage), cx: &mut Context<Self>) {
        self.act(
            |p| {
                f(p);
                Vec::new()
            },
            cx,
        );
    }

    fn run(&mut self, out: Vec<Req>, cx: &mut Context<Self>) {
        let Some(generation) = self.mounted.as_ref().map(|m| m.generation) else {
            return;
        };
        for req in out {
            if let Req::Open(url) = &req {
                cx.emit(UsageEvent::External(url.clone()));
                continue;
            }
            let Some(fut) = request(&self.data, req) else {
                continue;
            };
            cx.spawn(async move |this, cx| {
                let reply = fut.await;
                this.update(cx, |this, cx| {
                    if this.mounted.as_ref().map(|m| m.generation) == Some(generation) {
                        this.act(|p| p.reply(reply), cx);
                    } else if let Reply::OAuthStart(Ok(flow)) = reply {
                        // The TS's handler runs on after the page (GF181).
                        cx.emit(UsageEvent::External(flow.auth_url));
                    }
                })
                .ok();
            })
            .detach();
        }
    }

    /// Types `text` into a form field (tests, the screenshots).
    pub fn fill(&mut self, slot: Slot, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_inputs(window, cx);
        if let Some(i) = &self.inputs {
            let value = text.to_owned();
            i.get(slot)
                .update(cx, |s, cx| s.set_value(value, window, cx));
        }
        self.edit(|p| p.set_text(slot.field(), text), cx);
    }

    /// The form fields' text as shown (tests).
    pub fn field_value(&self, slot: Slot, cx: &App) -> Option<String> {
        self.inputs
            .as_ref()
            .map(|i| i.get(slot).read(cx).value().to_string())
    }

    /// The form's inputs: made once the form shows, then filled from the
    /// form whenever it changes its fields itself; typing goes the other
    /// way.
    fn ensure_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(m) = self.mounted.as_ref() else {
            return;
        };
        if !m.page.adding {
            return;
        }
        let want = (m.generation, m.page.form.rev);
        if self.inputs.is_none() {
            let mut slots = Vec::new();
            let mut subs = Vec::new();
            for slot in Slot::ALL {
                let (placeholder, masked, _, _) = slot.spec();
                let input = cx.new(|cx| {
                    InputState::new(window, cx)
                        .placeholder(placeholder)
                        .masked(masked)
                });
                subs.push(cx.subscribe(
                    &input,
                    move |this: &mut Self, input, ev: &InputEvent, cx| match ev {
                        InputEvent::Change => {
                            let text = input.read(cx).value().to_string();
                            if let Some(m) = this.mounted.as_mut()
                                && m.page.form.text(slot.field()) != text
                            {
                                m.page.set_text(slot.field(), &text);
                                cx.notify();
                            }
                        }
                        InputEvent::PressEnter { .. } if slot.submits() => {
                            this.act(UsagePage::submit, cx);
                        }
                        _ => {}
                    },
                ));
                slots.push((slot, input));
            }
            self.inputs = Some(Inputs {
                slots,
                _subscriptions: subs,
            });
        }
        if self.shown == Some(want) {
            return;
        }
        self.shown = Some(want);
        let form = m.page.form.clone();
        if let Some(inputs) = &self.inputs {
            for (slot, input) in &inputs.slots {
                let v = form.text(slot.field()).to_owned();
                if input.read(cx).value().as_ref() != v {
                    input.update(cx, |s, cx| s.set_value(v, window, cx));
                }
            }
            if want.1 > 0 && form.label.is_empty() {
                // `autoFocus` on the label when the form opens.
                inputs
                    .get(Slot::Label)
                    .update(cx, |s, cx| s.focus(window, cx));
            }
        }
    }
}

// ---- drawing --------------------------------------------------------------

/// The page's palette colors.
#[derive(Clone, Copy)]
struct Colors {
    background: Rgba,
    foreground: Rgba,
    panel: Rgba,
    panel_2: Rgba,
    border: Rgba,
    muted: Rgba,
    accent: Rgba,
    series: [Rgba; 6],
    series_other: Rgba,
}

impl Colors {
    fn of(theme: ThemeName) -> Colors {
        let p = Tokens::of(theme).palette;
        Colors {
            background: p.background,
            foreground: p.foreground,
            panel: p.panel,
            panel_2: p.panel_2,
            border: p.border,
            muted: p.muted,
            accent: p.accent,
            series: p.series,
            series_other: p.series_other,
        }
    }

    fn hue(&self, hue: Hue) -> Hsla {
        match hue {
            Hue::Series(i) => h(self.series[i.min(5)]),
            Hue::Other => h(self.series_other),
        }
    }
}

fn h(c: Rgba) -> Hsla {
    hsla(c)
}

/// Tailwind's `/N`.
fn a(c: Rgba, pct: f64) -> Hsla {
    hsla(color::with_opacity(c, pct))
}

fn step(name: &str) -> Rgba {
    tailwind::color(name).unwrap_or_else(|| panic!("{name} is a Tailwind step"))
}

fn icon(name: &str, size: f32, color: Hsla) -> AnyElement {
    match icons::icon(name) {
        Some(i) => Icon::new(i)
            .size(px(size))
            .text_color(color)
            .into_any_element(),
        None => div().size(px(size)).into_any_element(),
    }
}

fn tooltip(text: String) -> impl Fn(&mut Window, &mut App) -> AnyView {
    move |window, cx| Tooltip::new(text.clone()).build(window, cx)
}

fn text_px<E: Styled>(size: f32, line: f32) -> impl Fn(E) -> E {
    move |d: E| d.text_size(px(size)).line_height(px(line))
}

/// A clickable element with a test selector.
fn hit(id: impl Into<String>) -> Stateful<Div> {
    let id: String = id.into();
    let sel = id.clone();
    div()
        .id(ElementId::Name(id.into()))
        .debug_selector(move || sel.clone())
}

/// An element with a test selector.
fn tagged(id: impl Into<String>) -> Div {
    let id: String = id.into();
    div().debug_selector(move || id.clone())
}

/// A run of text: plain, `<code>`, bold, coloured, or underlined (an `<a
/// class="underline">` in the paragraph's colour).
#[derive(Clone, Copy)]
enum Part<'a> {
    Plain(&'a str),
    Code(&'a str),
    Bold(&'a str),
    Colored(&'a str, Hsla),
    Underlined(&'a str),
}

/// Text in runs, wrapping as one paragraph.
fn rich(parts: &[Part], color: Hsla, code_bg: Hsla) -> StyledText {
    let mut text = String::new();
    let mut runs = Vec::new();
    for p in parts {
        let underline = matches!(p, Part::Underlined(_)).then_some(UnderlineStyle {
            thickness: px(1.),
            color: Some(color),
            wavy: false,
        });
        let (t, f, c, bg) = match *p {
            Part::Plain(t) | Part::Underlined(t) => (t, font(fonts::SANS), color, None),
            Part::Code(t) => (t, font(fonts::MONO), color, Some(code_bg)),
            Part::Bold(t) => (
                t,
                gpui_kit::Font {
                    weight: FontWeight::MEDIUM,
                    ..font(fonts::SANS)
                },
                color,
                None,
            ),
            Part::Colored(t, c) => (t, font(fonts::SANS), c, None),
        };
        if t.is_empty() {
            continue;
        }
        text.push_str(t);
        runs.push(TextRun {
            len: t.len(),
            font: f,
            color: c,
            background_color: bg,
            underline,
            strikethrough: None,
        });
    }
    StyledText::new(text).with_runs(runs)
}

/// `SignInErrorText` with a link (CC 2.1.330): the on-hold notice, its
/// appeal URL an `<a target="_blank" class="break-all underline">` in the
/// text (SignInErrorText.tsx:18-31). As the footer's dashboard link, the
/// link is a run of the paragraph's text, so the paragraph's box is the
/// Link's node (named by the URL) and tab stop: the keyboard's click opens
/// the URL, the pointer's only on the URL's words.
fn appeal_text(
    prefix: &str,
    url: &str,
    suffix: &str,
    color: Hsla,
    c: &Colors,
    cx: &mut Context<UsageScreen>,
) -> impl IntoElement {
    let text = rich(
        &[
            Part::Plain(prefix),
            Part::Underlined(url),
            Part::Plain(suffix),
        ],
        color,
        color,
    );
    let start = prefix.len();
    hit("account-on-hold-appeal")
        .pressable(Role::Link, url.to_owned(), c.accent)
        .on_click(cx.listener(|this, ev: &ClickEvent, _, cx| {
            if ev.is_keyboard() {
                this.act(UsagePage::open_appeal, cx);
            }
        }))
        .child(
            InteractiveText::new("account-on-hold-appeal-text", text).on_click(
                std::iter::once(start..start + url.len()).collect(),
                {
                    let this = cx.entity().downgrade();
                    move |_, _, cx| {
                        this.update(cx, |this, cx| this.act(UsagePage::open_appeal, cx))
                            .ok();
                    }
                },
            ),
        )
        .a11y()
}

/// `rounded-md border bg-[var(--panel-2)] px-2 py-0.5 hover:bg-[var(--panel)]`.
fn outline_button(id: &str, c: &Colors) -> Stateful<Div> {
    let hover = h(c.panel);
    hit(id)
        .flex()
        .items_center()
        .gap(px(4.))
        .rounded(px(6.))
        .border_1()
        .border_color(h(c.border))
        .bg(h(c.panel_2))
        .px(px(8.))
        .py(px(2.))
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
}

/// The accent action (`border-[var(--accent)]/60 bg-[var(--accent)]/15
/// px-3 py-1 text-xs`), faded while disabled.
fn accent_button(id: &str, label: &str, enabled: bool, c: &Colors) -> Stateful<Div> {
    let hover = a(c.accent, 25.);
    hit(id)
        .rounded(px(6.))
        .border_1()
        .border_color(a(c.accent, 60.))
        .bg(a(c.accent, 15.))
        .px(px(12.))
        .py(px(4.))
        .map(text_px(12., 16.))
        .text_color(h(c.accent))
        .child(label.to_owned())
        .when(enabled, |d| d.cursor_pointer().hover(move |s| s.bg(hover)))
        .when(!enabled, |d| d.opacity(0.5))
}

/// An underlined text button (`text-[11px] text-muted underline`).
fn link_button(id: &str, label: &str, c: &Colors) -> Stateful<Div> {
    let fg = h(c.foreground);
    hit(id)
        .map(text_px(11., 16.))
        .text_color(h(c.muted))
        .underline()
        .cursor_pointer()
        .hover(move |s| s.text_color(fg))
        .child(label.to_owned())
}

/// A form label (`mb-1 text-[10px] uppercase tracking-wide`), with an
/// optional normal-case suffix.
fn label(text: &str, suffix: Option<&str>, c: &Colors) -> Div {
    div()
        .mb(px(4.))
        .flex()
        .gap(px(4.))
        .map(text_px(10., 14.))
        .text_color(h(c.muted))
        .child(tracked(text.to_uppercase(), TRACKING_WIDE))
        .when_some(suffix, |d, s| d.child(tracked(s.to_owned(), TRACKING_WIDE)))
}

/// A form hint (`mt-1 text-[10.5px] text-muted`).
fn hint(parts: &[Part], c: &Colors) -> Div {
    div()
        .mt(px(4.))
        .map(text_px(10.5, 15.))
        .child(rich(parts, h(c.muted), h(c.panel)))
}

/// `rounded-lg border bg-[var(--panel)]/40 p-4`: a page section.
fn section(c: &Colors) -> Div {
    div()
        .rounded(px(8.))
        .border_1()
        .border_color(h(c.border))
        .bg(a(c.panel, 40.))
        .p(px(16.))
}

/// `Section`'s heading: the accent icon and the title.
fn section_title(
    id: &'static str,
    name: &str,
    title: &str,
    c: &Colors,
) -> A11yExtra<Stateful<Div>> {
    div()
        .id(id)
        // page.tsx:568: an `<h2>`.
        .role(Role::Heading)
        .aria_level(2)
        .aria_label(title.to_owned())
        .mb(px(12.))
        .flex()
        .items_center()
        .gap(px(8.))
        .map(text_px(14., 20.))
        .font_weight(FontWeight::MEDIUM)
        .child(icon(name, 16., h(c.accent)))
        .child(title.to_owned())
        .a11y()
}

/// The muted 11px paragraph.
fn note(text: &str, c: &Colors) -> Div {
    div()
        .map(text_px(11., 16.))
        .text_color(h(c.muted))
        .child(text.to_owned())
}

/// A `<pre>`.
fn pre(id: impl Into<SharedString>, text: &str, size: f32, line: f32) -> Div {
    let id = id.into();
    div()
        .debug_selector({
            let id = id.clone();
            move || id.to_string()
        })
        .font_family(fonts::MONO)
        .map(text_px(size, line))
        .whitespace_nowrap()
        .child(SelectableTabText::new(id, text.to_owned()))
}

/// A `<pre>` in its `overflow-x-auto` box, 8 px of padding around the text: a
/// long line scrolls sideways (GF618). GPUI counts only the box of the text,
/// so that one is as wide as its longest line.
fn pre_scroll(id: &str, text: &str, size: f32, line: f32, c: &Colors) -> A11yExtra<Stateful<Div>> {
    let sel = format!("{id}-box");
    div()
        .id(SharedString::from(sel.clone()))
        .debug_selector(move || sel)
        .overflow_x_scroll()
        .restrict_scroll_to_axis()
        .flex()
        .items_start()
        .bg(h(c.panel_2))
        .child(
            div()
                .flex_none()
                .min_w_full()
                .p(px(8.))
                .child(pre(id.to_owned(), text, size, line)),
        )
        .a11y()
        .keyboard_scroll(h(c.accent))
}

/// The drawn checkbox.
fn checkbox(checked: bool, c: &Colors) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(12.))
        .rounded(px(3.))
        .border_1()
        .border_color(if checked { h(c.accent) } else { h(c.muted) })
        .when(checked, |d| {
            d.bg(h(c.accent)).child(icon("Check", 9., h(step("white"))))
        })
}

/// `Segmented`: a label and its options.
fn segmented(id: &'static str, label_text: &str, c: &Colors) -> (Div, Stateful<Div>) {
    let outer = div()
        .flex()
        .items_center()
        .gap(px(6.))
        .child(div().text_color(h(c.muted)).child(label_text.to_owned()));
    let group = div()
        .id(id)
        // SpendOverview.tsx:580: `role="group" aria-label={label}`.
        .role(Role::Group)
        .aria_label(label_text.to_owned())
        .flex()
        .items_center()
        .rounded(px(6.))
        .border_1()
        .border_color(h(c.border))
        .bg(h(c.panel_2))
        .p(px(2.));
    (outer, group)
}

/// One of `Segmented`'s buttons.
fn segment(id: String, label_text: &str, active: bool, c: &Colors) -> Stateful<Div> {
    let fg = h(c.foreground);
    hit(id)
        .rounded(px(4.))
        .px(px(8.))
        .py(px(2.))
        .font_weight(FontWeight::MEDIUM)
        .cursor_pointer()
        .child(label_text.to_owned())
        .when(active, |d| d.bg(h(c.panel)).text_color(fg).shadow_xs())
        .when(!active, |d| {
            d.text_color(h(c.muted)).hover(move |s| s.text_color(fg))
        })
}

/// The footer link's text (SpendOverview.tsx:170; its arrow is the TS's
/// icon, which has no name).
const DASHBOARD_LINK: &str = "your Anthropic usage dashboard";

/// The auto-rotate checkbox's label (page.tsx:808).
const AUTO_ROTATE: &str = "Auto-rotate on rate limit";

/// The chart's hover card (`ChartTooltip`).
struct DayCard {
    day: String,
    total: String,
    rows: Vec<(Hsla, String, String)>,
    c: Colors,
}

impl Render for DayCard {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let c = &self.c;
        let body = if self.rows.is_empty() {
            div().text_color(h(c.muted)).child("No spend")
        } else {
            let mut list = div().flex().flex_col().gap(px(2.));
            for (color, usd, label_text) in &self.rows {
                list = list.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex_none()
                                .w(px(10.))
                                .h(px(2.))
                                .rounded_full()
                                .bg(*color),
                        )
                        .child(
                            div()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(h(c.foreground))
                                .child(usd.clone()),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_color(h(c.muted))
                                .child(label_text.clone()),
                        ),
                );
            }
            list
        };
        div()
            .min_w(px(192.))
            .rounded(px(8.))
            .border_1()
            .border_color(h(c.border))
            .bg(h(c.panel))
            .px(px(12.))
            .py(px(8.))
            .map(text_px(11., 16.))
            .shadow_lg()
            .child(
                div()
                    .mb(px(4.))
                    .flex()
                    .items_baseline()
                    .justify_between()
                    .gap(px(16.))
                    .child(div().text_color(h(c.muted)).child(self.day.clone()))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(h(c.foreground))
                            .child(self.total.clone()),
                    ),
            )
            .child(body)
    }
}

/// `StackedChart`: the grid and the value axis, a stacked bar per day with
/// its hover card, and the `MM-DD` ticks.
fn stacked_chart(
    rows: &[SeriesRow],
    groups: &[Group],
    range: u32,
    c: &Colors,
) -> A11yExtra<Stateful<Div>> {
    let ticks = overview::value_ticks(rows);
    let domain = ticks.last().copied().unwrap_or(0.0);
    let y_of = |v: f64| {
        if domain > 0.0 {
            MARGIN_TOP + ((1.0 - v / domain) as f32) * PLOT_H
        } else {
            MARGIN_TOP + PLOT_H
        }
    };
    let muted = h(c.muted);
    let mut area = div().relative().size_full();
    // The horizontal grid and the value axis' ticks.
    for t in &ticks {
        let y = y_of(*t);
        area = area
            .child(
                div()
                    .absolute()
                    .left(px(Y_AXIS_W))
                    .right(px(MARGIN_RIGHT))
                    .top(px(y))
                    .h(px(1.))
                    .bg(a(c.border, 60.)),
            )
            .child(
                div()
                    .absolute()
                    .left_0()
                    .w(px(Y_AXIS_W - 8.))
                    .top(px(y - 7.))
                    .h(px(14.))
                    .flex()
                    .justify_end()
                    .items_center()
                    .map(text_px(10., 14.))
                    .text_color(muted)
                    .child(fmt_axis_usd(*t)),
            );
    }
    // The XAxis' line.
    area = area.child(
        div()
            .absolute()
            .left(px(Y_AXIS_W))
            .right(px(MARGIN_RIGHT))
            .top(px(MARGIN_TOP + PLOT_H))
            .h(px(1.))
            .bg(h(c.border)),
    );
    let interval = overview::x_interval(rows.len());
    let hover = a(c.foreground, 5.);
    let mut bands = div()
        .absolute()
        .left(px(Y_AXIS_W))
        .right(px(MARGIN_RIGHT))
        .top(px(MARGIN_TOP))
        .h(px(PLOT_H))
        .flex();
    let mut labels = div()
        .absolute()
        .left(px(Y_AXIS_W))
        .right(px(MARGIN_RIGHT))
        .top(px(MARGIN_TOP + PLOT_H + 6.))
        .h(px(14.))
        .flex();
    for (i, row) in rows.iter().enumerate() {
        let mut bar = div().relative().h_full().w(relative(0.6)).max_w(px(24.));
        for s in overview::segments(&row.values, domain, PLOT_H) {
            let color = c.hue(groups[s.group].hue);
            bar = bar.child(
                tagged(format!("spend-segment-{}-{}", row.date, groups[s.group].id))
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom(px(s.bottom))
                    .h(px(s.height))
                    .rounded_tl(px(s.radius))
                    .rounded_tr(px(s.radius))
                    .bg(color),
            );
        }
        let (total, tip_rows) = overview::tooltip_rows(row);
        let card_rows: Vec<(Hsla, String, String)> = tip_rows
            .iter()
            .map(|(g, usd)| {
                (
                    c.hue(groups[*g].hue),
                    fmt_usd(*usd),
                    groups[*g].label.clone(),
                )
            })
            .collect();
        let day = fmt_day(&row.date);
        let total = fmt_usd(total);
        let colors = *c;
        bands = bands.child(
            hit(format!("spend-day-{}", row.date))
                .flex_1()
                .h_full()
                .flex()
                .justify_center()
                .hover(move |s| s.bg(hover))
                .tooltip(move |_, cx| {
                    let card = DayCard {
                        day: day.clone(),
                        total: total.clone(),
                        rows: card_rows.clone(),
                        c: colors,
                    };
                    cx.new(|_| card).into()
                })
                .child(bar),
        );
        let tick = overview::x_labelled(i, interval).then(|| overview::x_tick(&row.date));
        labels = labels.child(div().flex_1().relative().h_full().when_some(tick, |d, t| {
            d.child(
                div()
                    .absolute()
                    .left(px(-24.))
                    .right(px(-24.))
                    .top_0()
                    .flex()
                    .justify_center()
                    .map(text_px(10., 14.))
                    .text_color(muted)
                    .whitespace_nowrap()
                    .child(t),
            )
        }));
    }
    area = area.child(bands).child(labels);
    let stacked: Vec<&str> = groups.iter().map(|g| g.label.as_str()).collect();
    tagged("spend-overview-chart")
        .id("spend-overview-chart")
        // SpendOverview.tsx:375-376: `role="img"` and its `aria-label`.
        .role(Role::Image)
        .aria_label(format!(
            "Daily spend over the last {range} days, stacked by {}. The tables below list the same values.",
            stacked.join(", ")
        ))
        .h(px(CHART_BOX))
        .w_full()
        .rounded(px(8.))
        .border_1()
        .border_color(h(c.border))
        .bg(a(c.panel, 40.))
        .p(px(CHART_PAD))
        .child(area)
        .a11y()
}

impl UsageScreen {
    fn header(&self, p: &UsagePage, c: &Colors, cx: &mut Context<Self>) -> Div {
        let muted = h(c.muted);
        let fg = h(c.foreground);
        div()
            .flex()
            .flex_none()
            .h(px(36.))
            .items_center()
            .gap(px(12.))
            .border_b_1()
            .border_color(h(c.border))
            .bg(h(c.panel))
            .px(px(16.))
            .map(text_px(12., 16.))
            .child(
                hit("usage-back")
                    // page.tsx:329: a `<Link>` named by its text.
                    .pressable(Role::Link, "Chat", c.accent)
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .text_color(muted)
                    .cursor_pointer()
                    .hover(move |s| s.text_color(fg))
                    .child(icon("ArrowLeft", 14., muted))
                    .child("Chat")
                    .on_click(cx.listener(|_, _, _, cx| {
                        cx.emit(UsageEvent::Navigate("/".into()));
                    }))
                    .a11y(),
            )
            .child(div().opacity(0.5).child("\u{b7}"))
            .child(icon("Wallet", 14., muted))
            .child(
                // page.tsx:334 is a `<span>`: the page has no `<h1>`, so its
                // title is the level-1 heading (U22i).
                div()
                    .id("usage-title")
                    .role(Role::Heading)
                    .aria_level(1)
                    .aria_label("Usage & account")
                    .font_weight(FontWeight::MEDIUM)
                    .child("Usage & account")
                    .a11y(),
            )
            .when(p.loading, |d| {
                d.child(
                    tagged("usage-loading")
                        .text_color(muted)
                        .child("loading\u{2026}"),
                )
            })
            .when_some(p.account_error.clone().filter(|e| !e.is_empty()), |d, e| {
                let e = format!("account: {e}");
                d.child(
                    hit("usage-account-error")
                        .min_w_0()
                        .truncate()
                        .tooltip(tooltip(e.clone()))
                        .text_color(h(step("amber-400")))
                        .child(e),
                )
            })
            .child(
                outline_button("usage-refresh", c)
                    // page.tsx:337-342: a `<button>` named by its text.
                    .pressable(Role::Button, "Refresh", c.accent)
                    .ml_auto()
                    .child(icon("RefreshCw", 12., fg))
                    .child("Refresh")
                    .on_click(cx.listener(|this, _, _, cx| this.act(UsagePage::refresh, cx)))
                    .a11y(),
            )
    }

    // ---- AccountsSection ----------------------------------------------------------

    fn accounts(&self, p: &UsagePage, c: &Colors, window: &Window, cx: &mut Context<Self>) -> Div {
        let muted = h(c.muted);
        let profiles = p.profiles();
        let few = p.auto_rotate_disabled();
        let checked = p
            .accounts
            .as_ref()
            .is_some_and(|s| s.auto_rotate_on_rate_limit);
        let toggle = hit("accounts-auto-rotate-toggle")
            .toggle(checked)
            .flex()
            .items_center()
            .gap(px(6.))
            .rounded(px(6.))
            .border_1()
            .border_color(h(c.border))
            .px(px(8.))
            .py(px(2.))
            .map(text_px(11., 16.))
            .tooltip(tooltip(if few {
                "Add at least two accounts to enable auto-rotate".into()
            } else {
                "When the active account hits its rate limit, switch to the next configured account automatically.".into()
            }))
            .map(|d| {
                if few {
                    d.bg(a(c.panel_2, 40.)).text_color(a(c.muted, 60.))
                } else {
                    let hover = h(c.panel);
                    d.bg(h(c.panel_2))
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover))
                }
            })
            .child(checkbox(checked, c).when(few, |d| d.opacity(0.5)))
            .child(AUTO_ROTATE)
            // page.tsx:787-808: a checkbox in its `<label>`, `disabled`
            // under two profiles (out of the Tab order meanwhile).
            .clickable_or_disabled(
                few,
                Role::CheckBox,
                AUTO_ROTATE,
                c.accent,
                cx.listener(|this, _, _, cx| this.act(UsagePage::toggle_auto_rotate, cx)),
            );
        let head =
            div()
                .mb(px(12.))
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .id("accounts-heading")
                        // page.tsx:776: an `<h2>`.
                        .role(Role::Heading)
                        .aria_level(2)
                        .aria_label("Accounts")
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .map(text_px(14., 20.))
                        .font_weight(FontWeight::MEDIUM)
                        .child(icon("Users", 16., h(c.accent)))
                        .child("Accounts")
                        .a11y(),
                )
                .child(note(
                    "Switch which Claude account new sessions spawn under",
                    c,
                ))
                .child(
                    div()
                        .ml_auto()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(toggle)
                        .when(!p.adding, |d| {
                            d.child(
                                outline_button("accounts-add-btn", c)
                                    // page.tsx:811-818.
                                    .pressable(Role::Button, "Add account", c.accent)
                                    .map(text_px(12., 16.))
                                    .child(icon("Plus", 12., h(c.foreground)))
                                    .child("Add account")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.edit(UsagePage::open_add, cx)
                                    }))
                                    .a11y(),
                            )
                        }),
                );
        let mut out = tagged("accounts-section").map(|d| {
            d.rounded(px(8.))
                .border_1()
                .border_color(h(c.border))
                .bg(a(c.panel, 40.))
                .p(px(16.))
        });
        out = out.child(head);
        if let Some(e) = p.accounts_error.clone().filter(|e| !e.is_empty()) {
            out = out.child(
                tagged("accounts-error")
                    .mb(px(12.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(a(step("amber-400"), 40.))
                    .bg(a(step("amber-400"), 10.))
                    .px(px(12.))
                    .py(px(8.))
                    .map(text_px(11., 16.))
                    .text_color(h(step("amber-300")))
                    .child(e),
            );
        }
        if profiles.is_empty() && !p.adding {
            out = out.child(
                tagged("accounts-empty")
                    .rounded(px(6.))
                    .border_1()
                    .border_dashed()
                    .border_color(h(c.border))
                    .bg(a(c.panel_2, 30.))
                    .px(px(12.))
                    .py(px(16.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .map(text_px(11., 16.))
                    .text_color(muted)
                    .child(div().text_center().child(
                        "No accounts configured. Claudius is using the credential Claude Code itself is signed in with (keychain / env).",
                    ))
                    .child(div().text_center().child(rich(
                        &[
                            Part::Plain("Click "),
                            Part::Bold("Add account"),
                            Part::Plain(" to register an OAuth token (from "),
                            Part::Code("claude setup-token"),
                            Part::Plain("), an API key, or an Amazon Bedrock profile."),
                        ],
                        muted,
                        h(c.panel_2),
                    ))),
            );
        }
        if !profiles.is_empty() {
            let mut list = div().mb(px(12.)).flex().flex_col().gap(px(6.));
            for prof in profiles {
                list = list.child(self.profile_row(p, prof, c, cx));
            }
            out = out.child(list);
        }
        if !profiles.is_empty() && p.active_id().is_some() {
            out = out.child(
                tagged("accounts-new-sessions-note")
                    .mb(px(12.))
                    .map(text_px(10.5, 15.))
                    .child(rich(
                        &[
                            Part::Plain("Switching affects only "),
                            Part::Bold("new"),
                            Part::Plain(
                                " sessions. Open chats keep the credential they started under until you click the account in their status line.",
                            ),
                        ],
                        muted,
                        h(c.panel_2),
                    )),
            );
        }
        if p.adding {
            out = out.child(self.add_form(p, c, window, cx));
        }
        out
    }

    fn profile_row(
        &self,
        p: &UsagePage,
        prof: &PublicProfile,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> Div {
        let muted = h(c.muted);
        let active = p.active_id() == Some(prof.id.as_str());
        let pending = p.pending_id.as_deref() == Some(prof.id.as_str());
        let id = prof.id.clone();
        let del_id = prof.id.clone();
        let (panel, panel_2) = (h(c.panel), h(c.panel_2));
        let red = h(step("red-300"));
        tagged(format!("account-row-{}", prof.id))
            .flex()
            .items_center()
            .gap(px(12.))
            .rounded(px(6.))
            .border_1()
            .px(px(12.))
            .py(px(8.))
            .map(text_px(12., 16.))
            .map(|d| {
                if active {
                    d.border_color(a(c.accent, 60.)).bg(a(c.accent, 10.))
                } else {
                    d.border_color(h(c.border)).bg(a(c.panel_2, 40.))
                }
            })
            .child(icon(
                if prof.kind == "bedrock" {
                    "Cloud"
                } else {
                    "KeyRound"
                },
                14.,
                muted,
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .truncate()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(prof.label.clone()),
                            )
                            .when(active, |d| {
                                d.child(
                                    tagged(format!("account-active-{}", prof.id))
                                        .flex()
                                        .items_center()
                                        .gap(px(4.))
                                        .rounded(px(6.))
                                        .border_1()
                                        .border_color(a(c.accent, 40.))
                                        .bg(a(c.accent, 15.))
                                        .px(px(6.))
                                        .py(px(2.))
                                        .map(text_px(10., 12.))
                                        .text_color(h(c.accent))
                                        .child(icon("Check", 10., h(c.accent)))
                                        .child("Active"),
                                )
                            }),
                    )
                    .child(
                        div()
                            .map(text_px(10., 14.))
                            .text_color(muted)
                            .child(format!(
                                "{} \u{b7} {}",
                                account_kind_label(&prof.kind),
                                if prof.secret_preview.is_empty() {
                                    "\u{2014}"
                                } else {
                                    prof.secret_preview.as_str()
                                }
                            )),
                    ),
            )
            .when(!active, |d| {
                d.child(
                    hit(format!("account-switch-{}", prof.id))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(h(c.border))
                        .bg(panel)
                        .px(px(8.))
                        .py(px(4.))
                        .map(text_px(11., 16.))
                        .child(if pending { "\u{2026}" } else { "Switch" })
                        .when(pending, |d| d.opacity(0.5))
                        .when(!pending, |d| {
                            d.cursor_pointer().hover(move |s| s.bg(panel_2))
                        })
                        // page.tsx:875-883: named by its text, `disabled`
                        // while a switch or delete is pending.
                        .clickable_or_disabled(
                            pending,
                            Role::Button,
                            if pending { "\u{2026}" } else { "Switch" },
                            c.accent,
                            cx.listener(move |this, _, _, cx| {
                                let id = id.clone();
                                this.act(move |p| p.switch(&id), cx)
                            }),
                        ),
                )
            })
            .child(
                hit(format!("account-delete-{}", prof.id))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(h(c.border))
                    .bg(panel)
                    .p(px(4.))
                    .tooltip(tooltip(format!("Delete {}", prof.label)))
                    .child(icon("Trash2", 12., muted))
                    .when(pending, |d| d.opacity(0.5))
                    .when(!pending, |d| {
                        d.cursor_pointer()
                            .hover(move |s| s.bg(panel_2).text_color(red))
                    })
                    // page.tsx:885-898: an icon button named by its
                    // `aria-label`, `disabled` while pending.
                    .clickable_or_disabled(
                        pending,
                        Role::Button,
                        format!("Delete {}", prof.label),
                        c.accent,
                        cx.listener(move |this, _, _, cx| {
                            let id = del_id.clone();
                            this.act(move |p| p.ask_delete(&id), cx)
                        }),
                    ),
            )
    }

    fn input(&self, slot: Slot, c: &Colors, window: &Window, cx: &App) -> AnyElement {
        let (_, _, mono, test_id) = slot.spec();
        let Some(i) = &self.inputs else {
            return div().into_any_element();
        };
        let state = i.get(slot);
        let focused = state.read(cx).focus_handle(cx).is_focused(window);
        // (Tab's focus scrolls the field's frame into view, U22k2c.)
        scroll::field(
            tagged(test_id)
                .w_full()
                .rounded(px(6.))
                .border_1()
                // app/usage/page.tsx: border-[var(--border)] focus:border-[var(--accent)]
                .border_color(if focused { h(c.accent) } else { h(c.border) })
                .bg(h(c.panel))
                // `px-2 py-1 [font-mono] text-xs` (page.tsx:946, :1023):
                // 26 px around a bare line (U21p13n).
                .px(px(8.))
                .py(px(4.))
                .child(
                    if mono {
                        TextBox::XS.mono()
                    } else {
                        TextBox::XS
                    }
                    .bare(Input::new(state).aria_label(slot.label())),
                ),
        )
        .into_any_element()
    }

    fn add_form(&self, p: &UsagePage, c: &Colors, window: &Window, cx: &mut Context<Self>) -> Div {
        let f = &p.form;
        let muted = h(c.muted);
        let start_label = if f.busy {
            "Opening\u{2026}"
        } else {
            "Sign in with browser"
        };
        let complete_label = if f.busy {
            "Exchanging\u{2026}"
        } else {
            "Complete sign-in"
        };
        let add_label = if f.busy { "Adding\u{2026}" } else { "Add" };
        let (busy, can_complete, can_submit) = (f.busy, f.can_complete(), f.can_submit());
        let kinds = self.form_select(FormSelect::Kind, cx);
        let mut form = tagged("account-add-form")
            .flex()
            .flex_col()
            .gap(px(8.))
            .rounded(px(6.))
            .border_1()
            .border_color(h(c.border))
            .bg(a(c.panel_2, 40.))
            .p(px(12.))
            .map(text_px(12., 16.))
            .child(div().child(label("Label", None, c)).child(self.input(
                Slot::Label,
                c,
                window,
                cx,
            )))
            .child(div().child(label("Kind", None, c)).child(kinds));
        form = match f.body() {
            FormBody::Bedrock => form.child(self.bedrock_form(p, c, window, cx)),
            FormBody::BrowserStart => form.child(
                tagged("account-oauth-box")
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(a(c.accent, 30.))
                    .bg(a(c.accent, 5.))
                    .p(px(12.))
                    .child(div().map(text_px(11., 16.)).child(rich(
                        &[
                            Part::Plain(
                                "Sign in to your Anthropic account in the browser. You'll get back a code to paste here \u{2014} same flow as ",
                            ),
                            Part::Code("claude /login"),
                            Part::Plain("."),
                        ],
                        muted,
                        h(c.panel),
                    )))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                accent_button("account-oauth-start", start_label, !busy, c)
                                    // page.tsx:1183-1191: `disabled={busy}`.
                                    .clickable_or_disabled(
                                        busy,
                                        Role::Button,
                                        start_label,
                                        c.accent,
                                        cx.listener(|this, _, _, cx| {
                                            this.act(UsagePage::start_browser_login, cx)
                                        }),
                                    ),
                            )
                            .child(
                                link_button(
                                    "account-oauth-paste-fallback",
                                    "Or paste an existing token",
                                    c,
                                )
                                // page.tsx:1192-1199.
                                .pressable(Role::Button, "Or paste an existing token", c.accent)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.edit(UsagePage::show_paste, cx)
                                }))
                                .a11y(),
                            ),
                    ),
            ),
            FormBody::BrowserCode => {
                let url = f.flow.as_ref().map(|fl| fl.auth_url.clone()).unwrap_or_default();
                let open = url.clone();
                form.child(
                    tagged("account-oauth-flow")
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(a(c.accent, 40.))
                        .bg(a(c.accent, 10.))
                        .p(px(12.))
                        .child(
                            div()
                                .map(text_px(11., 16.))
                                .text_color(muted)
                                .child("1. Sign in at the link below (we already opened a tab).")
                                .child("2. Copy the code from the success page and paste it here."),
                        )
                        .child({
                            let hover = h(c.panel_2);
                            hit("account-oauth-authurl")
                                // page.tsx:1211-1219: an `<a>` whose text
                                // is the URL.
                                .pressable(Role::Link, url.clone(), c.accent)
                                .rounded(px(6.))
                                .border_1()
                                .border_color(h(c.border))
                                .bg(h(c.panel))
                                .px(px(8.))
                                .py(px(4.))
                                .font_family(fonts::MONO)
                                .map(text_px(10.5, 15.))
                                .text_color(h(c.accent))
                                .truncate()
                                .cursor_pointer()
                                .hover(move |s| s.bg(hover))
                                .child(url)
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    cx.emit(UsageEvent::External(open.clone()));
                                }))
                                .a11y()
                        })
                        .child(
                            div()
                                .child(
                                    div()
                                        .mb(px(4.))
                                        .flex()
                                        .items_center()
                                        .map(text_px(10., 14.))
                                        .text_color(muted)
                                        .child(tracked("PASTE THE CODE (FORMAT: ", TRACKING_WIDE))
                                        .child(
                                            div()
                                                .font_family(fonts::MONO)
                                                .bg(h(c.panel))
                                                .child(tracked("code#state", TRACKING_WIDE)),
                                        )
                                        .child(tracked(")", TRACKING_WIDE)),
                                )
                                .child(self.input(Slot::Code, c, window, cx)),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(
                                    accent_button(
                                        "account-oauth-submit",
                                        complete_label,
                                        can_complete,
                                        c,
                                    )
                                    // page.tsx:1234-1242: `disabled` without a
                                    // code, or while busy.
                                    .clickable_or_disabled(
                                        !can_complete,
                                        Role::Button,
                                        complete_label,
                                        c.accent,
                                        cx.listener(|this, _, _, cx| {
                                            this.act(UsagePage::complete_browser_login, cx)
                                        }),
                                    ),
                                )
                                .child(
                                    link_button("account-oauth-restart", "Restart", c)
                                        // page.tsx:1243-1254.
                                        .pressable(Role::Button, "Restart", c.accent)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.edit(UsagePage::restart_flow, cx)
                                        }))
                                        .a11y(),
                                ),
                        ),
                )
            }
            FormBody::Paste => {
                let oauth = f.kind == AccountKind::OauthToken;
                form.child(
                    tagged("account-paste-form")
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .child(
                            div()
                                .child(label("Secret", None, c))
                                .child(self.input(
                                    if oauth { Slot::SecretOauth } else { Slot::SecretApi },
                                    c,
                                    window,
                                    cx,
                                ))
                                .child(if oauth {
                                    hint(
                                        &[
                                            Part::Plain("Paste a long-lived "),
                                            Part::Code("sk-ant-oat01-\u{2026}"),
                                            Part::Plain(
                                                " token, e.g. one you generated earlier with ",
                                            ),
                                            Part::Code("claude setup-token"),
                                            Part::Plain("."),
                                        ],
                                        c,
                                    )
                                } else {
                                    hint(
                                        &[
                                            Part::Plain("Paste any "),
                                            Part::Code("sk-ant-\u{2026}"),
                                            Part::Plain(
                                                " API key from the Anthropic console. Pay-per-token billing \u{2014} not subject to subscription rate limits.",
                                            ),
                                        ],
                                        c,
                                    )
                                }),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(
                                    accent_button("account-add-submit", add_label, can_submit, c)
                                        // page.tsx:1293-1300: the form's submit.
                                        .clickable_or_disabled(
                                            !can_submit,
                                            Role::Button,
                                            add_label,
                                            c.accent,
                                            cx.listener(|this, _, _, cx| {
                                                this.act(UsagePage::submit, cx)
                                            }),
                                        ),
                                )
                                .when(oauth, |d| {
                                    d.child(
                                        link_button(
                                            "account-use-browser",
                                            "Use browser sign-in instead",
                                            c,
                                        )
                                        // page.tsx:1302-1313.
                                        .pressable(
                                            Role::Button,
                                            "Use browser sign-in instead",
                                            c.accent,
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.edit(UsagePage::use_browser, cx)
                                        }))
                                        .a11y(),
                                    )
                                }),
                        ),
                )
            }
        };
        if let Some(parts) = f.error_parts() {
            let amber = h(step("amber-300"));
            let error = tagged("account-add-error")
                .rounded(px(6.))
                .border_1()
                .border_color(a(step("amber-400"), 40.))
                .bg(a(step("amber-400"), 10.))
                .px(px(8.))
                .py(px(4.))
                .map(text_px(11., 16.))
                .text_color(amber);
            // page.tsx:1343: `<SignInErrorText message={addError}
            // appealUrl={addErrorAppealUrl} />`.
            form = form.child(match parts {
                SignInErrorParts::Plain(text) => error.child(text.to_owned()),
                SignInErrorParts::WithAppeal {
                    prefix,
                    appeal_url,
                    suffix,
                } => error.child(appeal_text(prefix, appeal_url, suffix, amber, c, cx)),
            });
        }
        let (panel, panel_2) = (h(c.panel), h(c.panel_2));
        form.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .border_t_1()
                .border_color(a(c.border, 50.))
                .pt(px(8.))
                .child(
                    hit("account-add-cancel")
                        // page.tsx:1327-1334.
                        .pressable(Role::Button, "Cancel", c.accent)
                        .rounded(px(6.))
                        .border_1()
                        .border_color(h(c.border))
                        .bg(panel)
                        .px(px(12.))
                        .py(px(4.))
                        .cursor_pointer()
                        .hover(move |s| s.bg(panel_2))
                        .child("Cancel")
                        .on_click(
                            cx.listener(|this, _, _, cx| this.edit(UsagePage::reset_form, cx)),
                        )
                        .a11y(),
                )
                .child(
                    div()
                        .map(text_px(10., 14.))
                        .text_color(muted)
                        .child("Stored locally at ~/.claude/.claudius/accounts.json (0600)."),
                ),
        )
    }

    fn bedrock_form(
        &self,
        p: &UsagePage,
        c: &Colors,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let f = &p.form;
        let muted = h(c.muted);
        let advanced_label = if f.advanced {
            "Hide advanced"
        } else {
            "Advanced (inference prefix, custom endpoint)"
        };
        let add_label = if f.busy { "Adding\u{2026}" } else { "Add" };
        let can_submit = f.can_submit();
        let auths = self.form_select(FormSelect::Auth, cx);
        let code = h(c.panel);
        let two = |l: Div, r: Div| {
            density::stack_below_sm(div().flex().gap(px(8.)), self.sm)
                .child(l.flex_1().min_w_0())
                .child(r.flex_1().min_w_0())
        };
        let mut form = tagged("account-bedrock-form")
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(a(c.accent, 30.))
                    .bg(a(c.accent, 5.))
                    .px(px(12.))
                    .py(px(8.))
                    .map(text_px(11., 16.))
                    .child(rich(
                        &[
                            Part::Plain("Runs the same Claude Code harness with inference on "),
                            Part::Bold("Amazon Bedrock"),
                            Part::Plain(
                                " \u{2014} billed to your AWS account. Enable Anthropic models in the Bedrock console first. The WebSearch tool is unavailable on Bedrock.",
                            ),
                        ],
                        muted,
                        code,
                    )),
            )
            .child(two(
                div().child(label("AWS auth", None, c)).child(auths),
                div()
                    .child(label("AWS region", Some("(optional)"), c))
                    .child(self.input(Slot::Region, c, window, cx)),
            ));
        match f.bedrock_auth {
            BedrockAuth::AwsProfile => {
                form = form.child(
                    div()
                        .child(label("AWS profile name", None, c))
                        .child(self.input(Slot::AwsProfile, c, window, cx))
                        .child(hint(
                            &[
                                Part::Plain("A profile from "),
                                Part::Code("~/.aws/config"),
                                Part::Plain(". For SSO, run "),
                                Part::Code("aws sso login --profile \u{2026}"),
                                Part::Plain(" in a terminal when it expires."),
                            ],
                            c,
                        )),
                );
            }
            BedrockAuth::AccessKeys => {
                form = form
                    .child(two(
                        div()
                            .child(label("Access key id", None, c))
                            .child(self.input(Slot::AccessKeyId, c, window, cx)),
                        div()
                            .child(label("Secret access key", None, c))
                            .child(self.input(Slot::SecretAws, c, window, cx)),
                    ))
                    .child(
                        div()
                            .child(label(
                                "Session token",
                                Some("(optional, temporary credentials)"),
                                c,
                            ))
                            .child(self.input(Slot::SessionToken, c, window, cx)),
                    );
            }
            BedrockAuth::BearerToken => {
                form = form.child(
                    div()
                        .child(label("Bedrock API key", None, c))
                        .child(self.input(Slot::SecretBearer, c, window, cx))
                        .child(hint(
                            &[
                                Part::Plain("Sent as "),
                                Part::Code("AWS_BEARER_TOKEN_BEDROCK"),
                                Part::Plain(
                                    ". Generate one in the Bedrock console \u{2014} no IAM role needed.",
                                ),
                            ],
                            c,
                        )),
                );
            }
            BedrockAuth::Ambient => {
                form = form.child(
                    div().map(text_px(10.5, 15.)).child(rich(
                        &[
                            Part::Plain("Nothing is injected beyond "),
                            Part::Code("CLAUDE_CODE_USE_BEDROCK=1"),
                            Part::Plain(
                                ": sessions use whatever the AWS default credential chain already resolves in Claudius's own environment (instance role, ",
                            ),
                            Part::Code("aws login"),
                            Part::Plain(", exported keys)."),
                        ],
                        muted,
                        code,
                    )),
                );
            }
        }
        form = form.child(
            div()
                .child(label("Default model", Some("(optional)"), c))
                .child(self.input(Slot::Model, c, window, cx))
                .child(hint(
                    &[
                        Part::Plain(
                            "Used when a session starts without a model of its own. A model picked in chat still wins \u{2014} Claude Code maps Anthropic ids like ",
                        ),
                        Part::Code("claude-sonnet-4-6"),
                        Part::Plain(" to Bedrock inference profiles itself."),
                    ],
                    c,
                )),
        );
        form = form.child(
            div().flex().child(
                link_button("account-bedrock-advanced-toggle", advanced_label, c)
                    // page.tsx:1115-1122: named by its text (the TS sets no
                    // `aria-expanded`).
                    .pressable(Role::Button, advanced_label, c.accent)
                    .on_click(
                        cx.listener(|this, _, _, cx| this.edit(UsagePage::toggle_advanced, cx)),
                    )
                    .a11y(),
            ),
        );
        if f.advanced {
            let prefixes = self.form_select(FormSelect::Prefix, cx);
            form = form.child(two(
                div()
                    .child(label("Inference-profile prefix", None, c))
                    .child(prefixes),
                div()
                    .child(label("Bedrock endpoint URL", None, c))
                    .child(self.input(Slot::BaseUrl, c, window, cx)),
            ));
        }
        form.child(
            div().flex().items_center().gap(px(8.)).child(
                accent_button("account-add-submit", add_label, can_submit, c)
                    // page.tsx:1160-1167: the form's submit.
                    .clickable_or_disabled(
                        !can_submit,
                        Role::Button,
                        add_label,
                        c.accent,
                        cx.listener(|this, _, _, cx| this.act(UsagePage::submit, cx)),
                    ),
            ),
        )
    }

    // ---- SpendOverview ------------------------------------------------------------

    fn spend(&self, p: &UsagePage, today: f64, c: &Colors, cx: &mut Context<Self>) -> Div {
        let o = &p.overview;
        let muted = h(c.muted);
        let (range_outer, mut range_group) = segmented("spend-overview-range-group", "Range", c);
        for r in RANGES {
            range_group = range_group.child(
                segment(
                    format!("spend-range-{r}"),
                    &format!("{r}d"),
                    o.range == r,
                    c,
                )
                // SpendOverview.tsx:582-586: `aria-pressed`.
                .pressable(Role::Button, format!("{r}d"), c.accent)
                .toggle(o.range == r)
                .on_click(cx.listener(move |this, _, _, cx| this.edit(move |p| p.set_range(r), cx)))
                .a11y(),
            );
        }
        let (mode_outer, mut mode_group) = segmented("spend-overview-mode-group", "Group by", c);
        for (m, text) in [(Mode::Project, "Project"), (Mode::Account, "Account")] {
            mode_group = mode_group.child(
                segment(format!("spend-mode-{}", m.name()), text, o.mode == m, c)
                    .pressable(Role::Button, text, c.accent)
                    .toggle(o.mode == m)
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.edit(move |p| p.set_mode(m), cx)),
                    )
                    .a11y(),
            );
        }
        let filters = div()
            .mb(px(12.))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .map(text_px(10., 14.))
            .child(
                range_outer
                    .debug_selector(|| "spend-overview-range".into())
                    .child(range_group.a11y()),
            )
            .child(
                mode_outer
                    .debug_selector(|| "spend-overview-mode".into())
                    .child(mode_group.a11y()),
            )
            .when(o.loading && o.data.is_some(), |d| {
                d.child(
                    tagged("spend-overview-refreshing")
                        .text_color(muted)
                        .child("refreshing\u{2026}"),
                )
            })
            .when_some(o.error.clone().filter(|e| !e.is_empty()), |d, e| {
                d.child(
                    tagged("spend-overview-error")
                        .text_color(h(step("red-400")))
                        .child(e),
                )
            });
        let body = match &o.data {
            Some(data) => tagged("spend-overview-body")
                .flex()
                .flex_col()
                .gap(px(16.))
                .when(o.loading, |d| d.opacity(0.6))
                .children(self.overview(p, data, today, c, cx)),
            None => tagged("spend-overview-pending")
                .h(px(260.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(8.))
                .border_1()
                .border_color(h(c.border))
                .px(px(24.))
                .map(text_px(11., 16.))
                .text_color(muted)
                .child(div().text_center().child(if o.error.is_some() {
                    "Couldn't load the overview."
                } else {
                    "Scanning transcripts across all projects\u{2026} The first scan reads every transcript once; later loads are fast."
                })),
        };
        let fg = h(c.foreground);
        let accent = h(c.accent);
        let lead = "Claude Code deletes transcripts after ";
        let mid = " (30 days without activity by default), and their spend drops out of these totals. For billing-level totals see ";
        let link = "your Anthropic usage dashboard \u{2197}";
        debug_assert!(link.starts_with(DASHBOARD_LINK));
        let parts = [
            Part::Plain(lead),
            Part::Code("cleanupPeriodDays"),
            Part::Plain(mid),
            Part::Colored(link, accent),
            Part::Plain("."),
        ];
        let start = lead.len() + "cleanupPeriodDays".len() + mid.len();
        let footer_text = rich(&parts, muted, h(c.panel_2));
        // SpendOverview.tsx:164-171: the `<a>` inside the paragraph. The
        // link is a run of the paragraph's text, so the paragraph's box is
        // the Link's node and tab stop: the keyboard's click opens the
        // dashboard, the pointer's still only on the link's words.
        let second = div()
            .id("spend-overview-dashboard-link")
            .pressable(Role::Link, DASHBOARD_LINK, c.accent)
            .on_click(cx.listener(|_, ev: &ClickEvent, _, cx| {
                if ev.is_keyboard() {
                    cx.emit(UsageEvent::External(ACCOUNT_USAGE_URL.into()));
                }
            }))
            .child(
                InteractiveText::new("spend-overview-footer-link", footer_text).on_click(
                    std::iter::once(start..start + link.len()).collect(),
                    {
                        let this = cx.entity().downgrade();
                        move |_, _, cx| {
                            this.update(cx, |_, cx| {
                                cx.emit(UsageEvent::External(ACCOUNT_USAGE_URL.into()));
                            })
                            .ok();
                        }
                    },
                ),
            )
            .a11y();
        tagged("spend-overview")
            .map(|d| {
                d.rounded(px(8.))
                    .border_1()
                    .border_color(h(c.border))
                    .bg(a(c.panel, 40.))
                    .p(px(16.))
            })
            .child(
                div()
                    .id("spend-overview-title")
                    // SpendOverview.tsx:110: an `<h2>`.
                    .role(Role::Heading)
                    .aria_level(2)
                    .aria_label("Spend across all projects")
                    .mb(px(4.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .map(text_px(14., 20.))
                    .font_weight(FontWeight::MEDIUM)
                    .child(icon("BarChart3", 16., accent))
                    .child("Spend across all projects")
                    .a11y(),
            )
            .child(note(
                "Every project on this machine \u{2014} Claudius workspaces or not \u{2014} split by project or by the account each session ran under.",
                c,
            ).mb(px(12.)))
            .child(filters)
            .child(body)
            .child(
                tagged("spend-overview-footer")
                    .mt(px(16.))
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .border_t_1()
                    .border_color(h(c.border))
                    .pt(px(12.))
                    .map(text_px(11., 16.))
                    .child(rich(
                        &[
                            Part::Plain("Covers every project in "),
                            Part::Code("~/.claude/projects"),
                            Part::Plain(
                                " on this machine, subagents included, priced like the Cost page. Accounts come from the profile each session was pinned to; ",
                            ),
                            Part::Colored("No profile", fg),
                            Part::Plain(
                                " is sessions run without one (the plain CLI, or before profiles existed).",
                            ),
                        ],
                        muted,
                        a(c.panel_2, 0.),
                    ))
                    .child(second),
            )
    }

    fn overview(
        &self,
        p: &UsagePage,
        data: &CostOverview,
        today: f64,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let o = &p.overview;
        let tz = chrono::Local;
        let ents = overview::entities(data, o.mode);
        let groups = overview::build_groups(&ents, o.mode);
        let s = overview::series(data, today, o.range, o.mode, &groups, &tz);
        let tiles = div()
            .grid()
            .grid_cols(if self.sm { 4 } else { 2 })
            .gap(px(12.))
            .child(tile("Total", fmt_usd(data.total_usd), false, c))
            .child(tile("Today", fmt_usd(data.today_usd), true, c))
            .child(tile("Last 7d", fmt_usd(data.week_usd), false, c))
            .child(tile("Last 30d", fmt_usd(data.month_usd), false, c));
        let muted = h(c.muted);
        let chart_title = format!(
            "Daily spend by {} \u{b7} last {} days",
            o.mode.name(),
            o.range
        );
        let mut chart = div().child(
            div()
                .mb(px(8.))
                .flex()
                .flex_wrap()
                .items_baseline()
                .justify_between()
                .gap(px(8.))
                .child(
                    tagged("spend-overview-heading")
                        .id("spend-overview-heading")
                        // SpendOverview.tsx:222: an `<h3>`.
                        .role(Role::Heading)
                        .aria_level(3)
                        .aria_label(chart_title.clone())
                        .map(text_px(11., 16.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(muted)
                        .child(tracked(chart_title.to_uppercase(), TRACKING_WIDE))
                        .a11y(),
                )
                .child(
                    tagged("spend-overview-in-range")
                        .map(text_px(11., 16.))
                        .text_color(muted)
                        .child(format!("{} in range", fmt_usd(s.range_usd))),
                ),
        );
        if groups.len() >= 2 {
            let mut legend = tagged("spend-overview-legend")
                .id("spend-overview-legend")
                // SpendOverview.tsx:273: `<ul aria-label="Legend">`.
                .role(Role::List)
                .aria_label("Legend")
                .mb(px(8.))
                .flex()
                .flex_wrap()
                .gap_x(px(16.))
                .gap_y(px(4.))
                .map(text_px(11., 16.))
                .text_color(h(c.foreground));
            for g in &groups {
                legend = legend.child(
                    div()
                        .flex()
                        .min_w_0()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            div()
                                .flex_none()
                                .size(px(10.))
                                .rounded(px(2.))
                                .bg(c.hue(g.hue)),
                        )
                        .child(div().max_w(px(256.)).truncate().child(g.label.clone())),
                );
            }
            chart = chart.child(legend.a11y());
        }
        chart = chart.child(stacked_chart(&s.rows, &groups, o.range, c));
        let project_totals = if o.mode == Mode::Project {
            s.range_totals.clone()
        } else {
            overview::range_totals_for(data, today, o.range, Mode::Project, &tz)
        };
        let account_totals = if o.mode == Mode::Account {
            s.range_totals.clone()
        } else {
            overview::range_totals_for(data, today, o.range, Mode::Account, &tz)
        };
        let project_rows = overview::entities(data, Mode::Project);
        let account_rows = overview::entities(data, Mode::Account);
        let projects = self.breakdown(
            0,
            "By project",
            &project_rows,
            &project_totals,
            (o.mode == Mode::Project).then_some(&groups[..]),
            o,
            |i| Label::Project(data.projects[i].clone()),
            c,
            cx,
        );
        let accounts = self.breakdown(
            1,
            "By account",
            &account_rows,
            &account_totals,
            (o.mode == Mode::Account).then_some(&groups[..]),
            o,
            |i| Label::Account(data.accounts[i].clone()),
            c,
            cx,
        );
        vec![
            tiles.into_any_element(),
            chart.into_any_element(),
            div()
                .grid()
                // `grid-cols-1 lg:grid-cols-2` (SpendOverview.tsx:220).
                .grid_cols(if self.narrow { 1 } else { 2 })
                .gap(px(16.))
                .child(projects)
                .child(accounts)
                .into_any_element(),
        ]
    }

    #[allow(clippy::too_many_arguments)]
    fn breakdown(
        &self,
        table: usize,
        title: &str,
        rows: &[Row],
        totals: &overview::Totals,
        groups: Option<&[Group]>,
        o: &crate::page::OverviewState,
        label_of: impl Fn(usize) -> Label,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> Div {
        let muted = h(c.muted);
        let order = overview::breakdown_order(rows, totals);
        let max = overview::breakdown_max(rows, totals);
        let show_all = o.show_all[table];
        let test_id = if table == 0 {
            "spend-overview-projects"
        } else {
            "spend-overview-accounts"
        };
        const W_USD: f32 = 84.;
        const W_SESS: f32 = 56.;
        let cell = |w: Option<f32>, right: bool| {
            div()
                .px(px(12.))
                .py(px(6.))
                .flex()
                .items_center()
                .when_some(w, |d, w| d.w(px(w)).flex_none())
                .when(w.is_none(), |d| d.flex_1().min_w_0())
                .when(right, |d| d.justify_end())
                .whitespace_nowrap()
        };
        // A table part (U22i4): its role, its name (the cell's text), its
        // column; the probe sees it.
        let part = |d: Div, role: Role, id: String, name: Option<String>, col: usize| {
            d.id(ElementId::Name(id.into()))
                .role(role)
                .when_some(name, |d, n| d.aria_label(n))
                .aria_column_index(col)
                .a11y()
        };
        // SpendOverview.tsx:456-462.
        const COLUMNS: usize = 4;
        let range_head = format!("{}d", o.range);
        let table_inner = inner_radius(px(8.), px(1.));
        let head = div()
            .flex()
            .rounded_t(table_inner)
            .bg(a(c.panel_2, 60.))
            .map(text_px(10., 14.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(muted)
            .child(part(
                cell(None, false).child(tracked("NAME", TRACKING_WIDE)),
                Role::ColumnHeader,
                format!("{test_id}-th-name"),
                Some("Name".into()),
                0,
            ))
            .child(part(
                cell(Some(W_USD), true).child(tracked(range_head.to_uppercase(), TRACKING_WIDE)),
                Role::ColumnHeader,
                format!("{test_id}-th-range"),
                Some(range_head),
                1,
            ))
            .child(part(
                cell(Some(W_USD), true).child(tracked("ALL TIME", TRACKING_WIDE)),
                Role::ColumnHeader,
                format!("{test_id}-th-all"),
                Some("All time".into()),
                2,
            ))
            .child(
                // `<th title="Sessions">Sess.</th>`: named by its text,
                // described by its `title`.
                part(
                    cell(Some(W_SESS), true).child(
                        div()
                            .id("sess-head")
                            .tooltip(tooltip("Sessions".into()))
                            .child(tracked("SESS.", TRACKING_WIDE)),
                    ),
                    Role::ColumnHeader,
                    format!("{test_id}-th-sessions"),
                    Some("Sess.".into()),
                    3,
                )
                .aria_description("Sessions"),
            );
        let mut body = div().flex().flex_col();
        let shown: Vec<usize> = if show_all {
            order.clone()
        } else {
            order.iter().copied().take(TABLE_ROWS).collect()
        };
        let row_count = 1 + shown.len();
        for (at, i) in shown.into_iter().enumerate() {
            let r = &rows[i];
            let in_range = overview::total_of(totals, &r.key);
            let color = groups.and_then(|g| overview::group_of(g, &r.key).map(|j| c.hue(g[j].hue)));
            let frac = overview::bar_fraction(in_range, max);
            let label = label_of(i);
            // The name cell's text; a Link inside it carries its own name.
            let label_text = match &label {
                Label::Project(p) => p.workspace_id.is_none().then(|| p.label.clone()),
                Label::Account(acc) if acc.removed => Some(format!("{} removed", acc.label)),
                Label::Account(acc) => Some(acc.label.clone()),
            };
            let name = self.entity_label(label, c, cx);
            let in_range_text = fmt_usd(in_range);
            let all_time = fmt_usd(r.usd);
            let sessions = claudius_agent::js::number_to_string(r.sessions);
            let row_id = format!("{test_id}-row-{}", r.key);
            let cell_id = |col: &str| format!("{test_id}-{}-{col}", r.key);
            body = body.child(
                tagged(row_id.clone())
                    .flex()
                    .border_t_1()
                    .border_color(h(c.border))
                    .map(text_px(11., 16.))
                    .child(part(
                        cell(None, false).child(
                            div()
                                .flex()
                                .min_w_0()
                                .flex_1()
                                .items_center()
                                .gap(px(8.))
                                .when_some(color, |d, col| {
                                    d.child(div().flex_none().size(px(10.)).rounded(px(2.)).bg(col))
                                })
                                .child(
                                    div().min_w_0().flex_1().child(name).child(
                                        div()
                                            .mt(px(2.))
                                            .h(px(4.))
                                            .w_full()
                                            .rounded_full()
                                            .bg(h(c.panel_2))
                                            .child(
                                                div()
                                                    .h(px(4.))
                                                    .rounded_full()
                                                    .w(relative(frac as f32))
                                                    .bg(color.unwrap_or(muted))
                                                    .when(color.is_none(), |d| d.opacity(0.5)),
                                            ),
                                    ),
                                ),
                        ),
                        Role::Cell,
                        cell_id("name"),
                        label_text,
                        0,
                    ))
                    .child(part(
                        cell(Some(W_USD), true).child(in_range_text.clone()),
                        Role::Cell,
                        cell_id("range"),
                        Some(in_range_text),
                        1,
                    ))
                    .child(part(
                        cell(Some(W_USD), true)
                            .text_color(muted)
                            .child(all_time.clone()),
                        Role::Cell,
                        cell_id("all"),
                        Some(all_time),
                        2,
                    ))
                    .child(part(
                        cell(Some(W_SESS), true)
                            .text_color(muted)
                            .child(sessions.clone()),
                        Role::Cell,
                        cell_id("sessions"),
                        Some(sessions),
                        3,
                    ))
                    .id(ElementId::Name(row_id.into()))
                    .role(Role::Row)
                    // Row 0 is the header row.
                    .aria_row_index(at + 1)
                    .a11y(),
            );
        }
        let fg = h(c.foreground);
        let hover_bg = a(c.panel_2, 40.);
        let more = overview::show_all_label(rows.len(), show_all).map(|text| {
            hit(format!("{test_id}-show-all"))
                .border_t_1()
                .border_color(h(c.border))
                .rounded_b(table_inner)
                .px(px(12.))
                .py(px(6.))
                .map(text_px(11., 16.))
                .text_color(muted)
                .cursor_pointer()
                .hover(move |s| s.bg(hover_bg).text_color(fg))
                // SpendOverview.tsx:506-512: named by its text.
                .pressable(Role::Button, text.clone(), c.accent)
                .child(text)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.edit(move |p| p.toggle_show_all(table), cx)
                }))
                .a11y()
        });
        tagged(test_id)
            .min_w_0()
            .child(
                div()
                    .id(ElementId::Name(format!("{test_id}-heading").into()))
                    // SpendOverview.tsx:452: an `<h3>`.
                    .role(Role::Heading)
                    .aria_level(3)
                    .aria_label(title.to_owned())
                    .mb(px(8.))
                    .map(text_px(11., 16.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(muted)
                    .child(tracked(title.to_uppercase(), TRACKING_WIDE))
                    .a11y(),
            )
            .child(
                div()
                    .debug_selector(move || format!("{test_id}-frame"))
                    .overflow_hidden()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(h(c.border))
                    // The `<table>`; "Show all" is after it, as in the DOM.
                    .child(
                        div()
                            .id(ElementId::Name(format!("{test_id}-table").into()))
                            .role(Role::Table)
                            .aria_row_count(row_count)
                            .aria_column_count(COLUMNS)
                            .child(
                                head.when(row_count == 1 && more.is_none(), |d| {
                                    d.rounded_b(table_inner)
                                })
                                .id(ElementId::Name(format!("{test_id}-head").into()))
                                .role(Role::Row)
                                .aria_row_index(0)
                                .a11y(),
                            )
                            .child(body)
                            .a11y(),
                    )
                    .children(more),
            )
    }

    fn entity_label(&self, l: Label, c: &Colors, cx: &mut Context<Self>) -> AnyElement {
        match l {
            Label::Project(p) => {
                let title = p.cwd.clone().unwrap_or_else(|| p.label.clone());
                match p.workspace_id.clone() {
                    None => div()
                        .id(ElementId::Name(format!("spend-project-{}", p.key).into()))
                        .truncate()
                        .tooltip(tooltip(title))
                        .child(p.label.clone())
                        .into_any_element(),
                    Some(ws) => hit(format!("spend-project-link-{}", p.key))
                        // SpendOverview.tsx:527-534: a `<Link>` named by
                        // its text, described by its `title`.
                        .pressable(Role::Link, p.label.clone(), c.accent)
                        .aria_description(format!("{title} \u{2014} open its Cost page"))
                        .truncate()
                        .cursor_pointer()
                        .hover(|s| s.underline())
                        .tooltip(tooltip(format!("{title} \u{2014} open its Cost page")))
                        .child(p.label.clone())
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(UsageEvent::Navigate(format!("/{ws}/cost")));
                        }))
                        .a11y()
                        .into_any_element(),
                }
            }
            Label::Account(acc) => div()
                .flex()
                .min_w_0()
                .items_center()
                .gap(px(6.))
                .child(div().truncate().child(acc.label.clone()))
                .when(acc.removed, |d| {
                    d.child(
                        tagged(format!("spend-account-removed-{}", acc.key))
                            .flex_none()
                            .rounded(px(4.))
                            .border_1()
                            .border_color(h(c.border))
                            .px(px(4.))
                            .map(text_px(9., 12.))
                            .text_color(h(c.muted))
                            .child(tracked("REMOVED", TRACKING_WIDE)),
                    )
                })
                .into_any_element(),
        }
    }

    // ---- the read-only sections -----------------------------------------------

    fn account_section(&self, p: &UsagePage, c: &Colors) -> Div {
        let muted = h(c.muted);
        let mut s = section(c)
            .debug_selector(|| "usage-account".into())
            .child(section_title(
                "usage-account-heading",
                "Building2",
                "Account",
                c,
            ));
        if let Some(fp) = p.from_profile() {
            let amber = h(step("amber-300"));
            s = s.child(
                tagged("usage-active-profile")
                    .mb(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(a(c.accent, 40.))
                    .bg(a(c.accent, 10.))
                    .px(px(8.))
                    .py(px(4.))
                    .map(text_px(11., 16.))
                    .child(icon("Check", 12., h(c.accent)))
                    .child(rich(
                        &[
                            Part::Plain("Showing info for active profile "),
                            Part::Bold(&fp.label),
                        ],
                        h(c.foreground),
                        h(c.panel_2),
                    ))
                    .when(fp.errored, |d| {
                        d.child(
                            tagged("usage-profile-error")
                                .ml_auto()
                                .text_color(amber)
                                .child(fp.error.clone().unwrap_or_else(|| "lookup failed".into())),
                        )
                    })
                    .when(!fp.errored, |d| {
                        d.when_some(fp.error.clone().filter(|e| !e.is_empty()), |d, e| {
                            d.child(
                                hit("usage-profile-cached")
                                    .ml_auto()
                                    .text_color(muted)
                                    .tooltip(tooltip(e))
                                    .child("cached"),
                            )
                        })
                    }),
            );
        }
        if !p.shows_account_rows() {
            return s.child(
                tagged("usage-account-empty").child(note(
                    "Open a chat session \u{2014} or add an account above \u{2014} to query account info.",
                    c,
                )),
            );
        }
        let acc = p.account.clone().unwrap_or_default();
        let dash = |v: &Option<String>| v.clone().unwrap_or_else(|| "\u{2014}".into());
        let rows = [
            (
                "KeyRound",
                "API provider",
                p.provider_meta().label.to_owned(),
            ),
            ("Globe", "Email", dash(&acc.email)),
            ("Building2", "Organization", dash(&acc.organization)),
            ("CreditCard", "Subscription", dash(&acc.subscription_type)),
            ("ShieldCheck", "API key source", dash(&acc.api_key_source)),
            ("Database", "Token source", dash(&acc.token_source)),
        ];
        let mut grid = tagged("usage-account-rows")
            .grid()
            .grid_cols(if self.sm { 2 } else { 1 })
            .gap(px(8.));
        for (name, label_text, value) in rows {
            grid = grid.child(
                tagged(format!("usage-row-{label_text}"))
                    .flex()
                    .items_start()
                    .gap(px(8.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(h(c.border))
                    .bg(a(c.panel_2, 40.))
                    .px(px(12.))
                    .py(px(8.))
                    .child(div().mt(px(2.)).child(icon(name, 12., muted)))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .child(
                                div()
                                    .map(text_px(10., 14.))
                                    .text_color(muted)
                                    .child(tracked(label_text.to_uppercase(), TRACKING_WIDE)),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .font_family(fonts::MONO)
                                    .map(text_px(12., 16.))
                                    .child(value),
                            ),
                    ),
            );
        }
        s.child(grid)
    }

    fn providers(&self, p: &UsagePage, c: &Colors) -> Div {
        let current = p.api_provider().to_owned();
        let mut grid = div()
            .grid()
            .grid_cols(if self.sm { 2 } else { 1 })
            .gap(px(12.));
        for pr in PROVIDERS {
            let active = pr.id == current;
            grid = grid.child(
                tagged(format!("usage-provider-{}", pr.id))
                    .rounded(px(8.))
                    .border_1()
                    .p(px(12.))
                    .map(text_px(12., 16.))
                    .map(|d| {
                        if active {
                            d.border_color(h(c.accent)).bg(h(c.panel_2))
                        } else {
                            d.border_color(h(c.border)).bg(a(c.panel, 40.))
                        }
                    })
                    .child(
                        div()
                            .mb(px(4.))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(div().font_weight(FontWeight::MEDIUM).child(pr.label))
                            .when(active, |d| {
                                d.child(
                                    tagged(format!("usage-provider-active-{}", pr.id))
                                        .rounded(px(6.))
                                        .border_1()
                                        .border_color(a(c.accent, 40.))
                                        .bg(a(c.accent, 10.))
                                        .px(px(6.))
                                        .py(px(2.))
                                        .map(text_px(10., 12.))
                                        .text_color(h(c.accent))
                                        .child("active"),
                                )
                            }),
                    )
                    .child(div().mb(px(8.)).text_color(h(c.muted)).child(pr.helper))
                    .child(div().overflow_hidden().rounded(px(4.)).child(pre_scroll(
                        &format!("usage-env-{}", pr.id),
                        pr.env_snippet,
                        10.5,
                        16.,
                        c,
                    ))),
            );
        }
        section(c)
            .debug_selector(|| "usage-providers".into())
            .child(section_title("usage-providers-heading", "Globe", "Provider switcher", c))
            .child(note(
                "Claudius reads provider env vars at session creation. Changing providers requires restarting the dev server with the right env set \u{2014} Claudius itself never stores secrets.",
                c,
            ).mb(px(12.)))
            .child(grid)
    }

    fn logout(&self, c: &Colors, cx: &mut Context<Self>) -> Div {
        let muted = h(c.muted);
        let accent = h(c.accent);
        let lead = "Claudius stores only the account profiles you add on this page; otherwise it uses whatever Claude Code itself has authenticated. To sign out, run ";
        let cmd = "claude auth logout";
        let mid = " in a terminal: it signs you out, asks MCP servers to revoke recently used logins, and names any MCP server logins it couldn't revoke. That doesn't sign out a Claudius account profile \u{2014} delete or switch it in ";
        let link = "Accounts";
        let tail = ". For other providers, revoke at the source.";
        let parts = [
            Part::Plain(lead),
            Part::Code(cmd),
            Part::Plain(mid),
            Part::Colored(link, accent),
            Part::Plain(tail),
        ];
        let start = lead.len() + cmd.len() + mid.len();
        let copy = rich(&parts, muted, h(c.panel_2));
        // CC 2.1.347 (`43eabf47`, `7c9af291`, page.tsx:543-552): pill-style
        // `claude auth logout` command and an `#accounts` link to the Accounts
        // section. Mirrors `spend-overview-dashboard-link`: keyboard activation
        // on the Link node jumps to Accounts, pointer clicks hit the link text.
        let para = div()
            .id("usage-logout-accounts-link")
            .mb(px(8.))
            .text_size(px(11.))
            .line_height(px(16.5))
            .text_color(muted)
            .pressable(Role::Link, link, c.accent)
            .on_click(cx.listener(|this, ev: &ClickEvent, _, cx| {
                if ev.is_keyboard() {
                    this.jump_to_accounts(cx);
                }
            }))
            .child(
                InteractiveText::new("usage-logout-accounts-text", copy).on_click(
                    std::iter::once(start..start + link.len()).collect(),
                    {
                        let this = cx.entity().downgrade();
                        move |_, _, cx| {
                            this.update(cx, |this, cx| this.jump_to_accounts(cx)).ok();
                        }
                    },
                ),
            )
            .a11y();
        section(c)
            .debug_selector(|| "usage-logout".into())
            .child(section_title(
                "usage-logout-heading",
                "LogOut",
                "Logout / clear credentials",
                c,
            ))
            .child(para)
            .child(
                div()
                    .overflow_hidden()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(h(c.border))
                    .child(pre_scroll(
                        "usage-logout-commands",
                        LOGOUT_SNIPPET,
                        11.,
                        16.,
                        c,
                    )),
            )
    }

    fn counters(&self, c: &Colors) -> Div {
        section(c)
            .debug_selector(|| "usage-counters".into())
            .child(section_title(
                "usage-counters-heading",
                "Wallet",
                "Live session counters",
                c,
            ))
            .child(note(
                "The status-line pill on the chat page shows the cumulative cost and output tokens for the active session, updating after each turn. Click it to open the full /cost overlay (per-token / per-cache breakdown, durations, turns).",
                c,
            ))
    }

    /// The delete `confirm()` as the shared dialog, with the ids the page's
    /// own dialog had; [`claudius_dialog::sync`] opens and closes it.
    fn sync_confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let spec = self
            .mounted
            .as_ref()
            .and_then(|m| m.page.confirm.as_ref())
            .map(|q| Spec::confirm(UsagePage::confirm_text(q), Ids::page("accounts", "confirm")));
        claudius_dialog::sync(&mut self.dialog, spec, window, cx);
    }

    /// The `confirm()` before a delete (`claudius-dialog`).
    fn confirm(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let d = self.dialog.as_ref()?;
        Some(d.render(self.theme, cx, |this: &mut Self, answer, _, cx| {
            let ok = answer.ok();
            this.act(|p| p.confirm_delete(ok), cx)
        }))
    }
}

/// A table row's label (`ProjectLabel` / `AccountLabel`).
enum Label {
    Project(crate::types::OverviewProject),
    Account(crate::types::OverviewAccount),
}

/// `Tile`.
fn tile(label_text: &str, value: String, accent: bool, c: &Colors) -> Div {
    tagged(format!(
        "spend-tile-{}",
        label_text.to_lowercase().replace(' ', "-")
    ))
    .rounded(px(8.))
    .border_1()
    .p(px(12.))
    .map(|d| {
        if accent {
            d.border_color(a(c.accent, 40.)).bg(a(c.accent, 5.))
        } else {
            d.border_color(h(c.border)).bg(a(c.panel, 40.))
        }
    })
    .child(
        div()
            .map(text_px(10., 14.))
            .text_color(h(c.muted))
            .child(tracked(label_text.to_uppercase(), TRACKING_WIDE)),
    )
    .child(
        div()
            .mt(px(4.))
            .map(text_px(20., 28.))
            .font_weight(FontWeight::SEMIBOLD)
            .child(value),
    )
}

impl Render for UsageScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sm = density::is_sm(window.viewport_size().width);
        self.narrow = window.viewport_size().width < px(1024.);
        self.ensure_inputs(window, cx);
        self.sync_confirm(window, cx);
        self.sync_selects(cx);
        let c = Colors::of(self.theme);
        let root = div()
            .id("usage-screen")
            .debug_selector(|| "usage-screen".into())
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .size_full()
            .overflow_hidden()
            .bg(h(c.background))
            .text_color(h(c.foreground))
            .font_family(fonts::SANS);
        let now = (self.clock)();
        let today = match self.mounted.as_mut() {
            Some(m) => m.page.pin_today(now),
            None => now,
        };
        let Some(m) = self.mounted.as_ref() else {
            return root;
        };
        let page = m.page.clone();
        // A new page's body opens at the top, as the browser mounts a fresh
        // `/usage` (U21p6): the screen's handle outlives the page it
        // scrolled. Arriving with `#accounts`, the hash scroll places it.
        if std::mem::take(&mut self.arriving) && self.hash.as_deref() != Some(ACCOUNTS_HASH) {
            self.scroll.set_offset(point(px(0.), px(0.)));
        }
        if self.hash_scroll {
            match self.accounts_at.get() {
                Some(at) => {
                    self.hash_scroll = false;
                    self.scroll_to_accounts(at);
                }
                // The arrival's first frame lays the section out.
                None => window.request_animation_frame(),
            }
        }
        let accounts_at = self.accounts_at.clone();
        let body_scroll = self.scroll.clone();
        let content = div().flex().justify_center().child(
            div()
                .w_full()
                .max_w(px(896.))
                .px(px(24.))
                .py(px(24.))
                .flex()
                .flex_col()
                .gap(px(20.))
                // Where Accounts (the first section) is laid out, for the
                // hash scroll.
                .on_children_prepainted(move |sections, _, _| {
                    if let Some(accounts) = sections.first() {
                        accounts_at.set(Some((accounts.top(), body_scroll.offset().y)));
                    }
                })
                .child(self.accounts(&page, &c, window, cx))
                .child(self.spend(&page, today, &c, cx))
                .child(self.account_section(&page, &c))
                .child(self.providers(&page, &c))
                .child(self.logout(&c, cx))
                .child(self.counters(&c)),
        );
        let confirm = self.confirm(cx);
        root.child(self.header(&page, &c, cx))
            .child(
                div()
                    .id("usage-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    // A control or field Tab focuses is scrolled into
                    // view (U22k2a), as a browser does in the TS's
                    // `overflow-auto`.
                    .scroll_focus_into_view(&self.scroll)
                    .child(content),
            )
            .children(confirm)
    }
}

/// The group colors as the chart paints them (tests).
pub fn group_colors(theme: ThemeName, groups: &[Group]) -> Vec<Hsla> {
    let c = Colors::of(theme);
    groups.iter().map(|g| c.hue(g.hue)).collect()
}
