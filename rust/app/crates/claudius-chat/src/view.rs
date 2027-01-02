//! [`TranscriptView`]: the transcript on screen. One GPUI `list` item per
//! [`Row`] (virtualized, variable heights: only the rows near the viewport
//! are laid out), its markdown through [`MarkdownBlocks`].
//!
//! The view reads its session's `ChatState` from a [`TranscriptSource`]
//! and rebuilds the rows on each change notification (several queued ones
//! coalesce into one rebuild). The list is spliced where the rows changed,
//! so a streaming delta re-lays out only the growing row.
//!
//! **Stick to the bottom** (`MessageList.tsx`'s pin gate): the list follows
//! the tail while the user is at the bottom; a scroll up stops it, and it
//! resumes once they are back at the bottom (GPUI's `FollowMode::Tail`).
//! A new prompt (`lastUserUuid` changing after the replay) jumps to the
//! bottom, as the React list's activation anchor does, except a finished
//! `!` command's output for a reader who scrolled up (CC 2.1.354,
//! [`crate::scroll_gate`]). "Jump to latest"
//! shows while the list isn't following.
//!
//! **Older messages** ([`older`]): with more above, the list asks for the
//! page before its first message once its top row is within 200 px of the
//! viewport, and what the reader sees stays where it is when a page lands.
//!
//! The tool cards ([`card_view`]): a running call's timer reads the view's
//! clock as its row renders, and the view ticks once a second while a card
//! shows one, or a rate-limit countdown runs (U06e: `useResetCountdown`'s
//! one-second interval; it stops once every reset on the list has passed,
//! when nothing it draws changes any more).

mod block_a11y;
mod block_flow;
mod card_view;
mod code_view;
mod found;
mod ghost;
pub mod html_frame;
pub mod inline_code_view;
pub mod lightbox;
mod limit_panels;
pub(crate) mod math_view;
mod older;
mod peer_view;
mod pill_view;
pub mod pre_wrap;
pub mod preview_view;
mod prompt_actions;
mod splash_view;
mod working_view;

pub use block_a11y::{Pushed, link_click, link_menu};
use block_flow::Flow;
pub use card_view::{
    CardAction, FEEDBACK_LEADING, FEEDBACK_TEXT, PLAN_LEADING, PLAN_LEADING_2XL, PREVIEW_MAX_H,
    content_name, found_toggle_strut,
};
use found::Found;
use inline_code_view::{InlineLinks, OpenLink};
pub use lightbox::label as lightbox_label;
pub use math_view::MathImages;
pub use pill_view::PillAction;
use pre_wrap::{PreWrapHandle, PreWrapText};
pub use preview_view::{Fetched, ImageLoader};
pub use prompt_actions::Rewind;

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use claudius_a11y::tab_order::{TabSlot, at_tab_anchor, tab_anchor};
use claudius_a11y::{
    A11yExt as _, FocusScroll as _, ListRows, Live, Message, Messages as _, Pressable as _, Ring,
    Role as AxRole,
};
use claudius_client::{DisplayBlock, Role};
use claudius_context_menu::MenuKeys as _;
use claudius_dialog::FocusLoan;
use claudius_gpui_theme::clamp::{Drawn, clamped_text, wrapped_text};
use claudius_gpui_theme::motion;
use claudius_gpui_theme::picture::{CHIP, Picture, picture_format};
use claudius_gpui_theme::selectable::dragged;
use claudius_gpui_theme::tab_text::{TabText, TabTextLayout, tab_text};
use claudius_gpui_theme::thin_scroll::{ThinScroll, thin_scroll, thin_scroll_y};
use claudius_gpui_theme::{ThemeName, code, density, fonts, hsla, icons, inner_radius};
use claudius_theme::chat::ChatSize;
use claudius_theme::{Rgba, Theme as Tokens, color, tailwind};
use futures::StreamExt as _;
use gpui_kit::component::Icon;
use gpui_kit::component::text::TextViewState;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AnyView, AnyWindowHandle, App, BackgroundExecutor, Bounds, BoxShadow, Context, Div,
    ElementId, Entity, FocusHandle, FollowMode, FontWeight, HighlightStyle, Hsla, Image,
    InteractiveElement as _, IntoElement, KeyDownEvent, ListAlignment, ListOffset, ListState,
    MouseButton, ObjectFit, ParentElement as _, Pixels, Render, ScrollHandle, SharedString,
    Stateful, StatefulInteractiveElement as _, StyleRefinement, Styled as _, StyledImage as _,
    Subscription, Task, Window, div, list, point, px, relative,
};

use crate::cards::{
    CallCard, CallMain, Card, CardKind, FileLink, FilesLink, JsonView, MdText, SubBlock, SubMessage,
};
use crate::clock::{self, ClockOptions};
use crate::find_highlight::{self, CompiledFind, FindHighlight, PaintedFindHit, SearchableRow};
pub use crate::markdown::{TOO_COSTLY_NOTE, TOO_DEEP_NOTE, UNFORMATTABLE_NOTE};

use crate::inline_code::{InlineCodeLink, InlineLinkBase};
use crate::markdown::{A11yCache, A11yStats, MarkdownBlocks, MarkdownStats, Shown};
use crate::markdown_a11y::Plan;
use crate::rate_limit::{self, Levers};
use crate::rows::{
    AssistantBlock, AssistantRow, Fold, InlinePart, Pill, Placeholder, Row, RowBuilder, SystemRow,
    ThinkingBody, Thumb, Toggle, Tone, Transcript, Updated, UserRow, UserSegment, ViewOptions,
};
use crate::scroll_gate::{AnchorInput, should_anchor_to_latest_user};
use crate::source::{Revision, TranscriptSource};
use crate::text_a11y::{self, TextShape};
use crate::verbose::{self, Verbose};

/// Rows laid out past each edge of the viewport.
const OVERDRAW: f32 = 800.;

/// The list's `py-6`: the space over its first row and under its last.
const LIST_PAD: f32 = 24.;

/// The palette colors and Tailwind steps the rows use.
#[derive(Clone, Copy)]
struct Colors {
    background: Rgba,
    foreground: Rgba,
    panel: Rgba,
    panel_2: Rgba,
    border: Rgba,
    muted: Rgba,
    accent: Rgba,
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
        }
    }
}

/// A palette color.
fn h(c: Rgba) -> Hsla {
    hsla(c)
}

/// Tailwind's `/N` on a color.
fn a(c: Rgba, pct: f64) -> Hsla {
    hsla(color::with_opacity(c, pct))
}

/// A Tailwind step (`amber-300`).
fn step(name: &str) -> Rgba {
    tailwind::color(name).unwrap_or_else(|| panic!("{name} is a Tailwind step"))
}

fn tone(c: &Colors, t: Tone) -> Hsla {
    match t {
        Tone::Muted => h(c.muted),
        Tone::Emerald => h(step("emerald-400")),
        Tone::Sky => h(step("sky-400")),
        Tone::Amber => h(step("amber-400")),
        Tone::Violet => h(step("violet-400")),
        Tone::Red => h(step("red-400")),
    }
}

fn icon(name: &str, size: f32, color: Hsla) -> Option<Icon> {
    icons::icon(name).map(|i| Icon::new(i).size(px(size)).text_color(color))
}

/// [`icon`] turning as Tailwind's `animate-spin` (`spin 1s linear
/// infinite`), in a box a test finds by `selector`; `id` keys the
/// animation's start. Still under reduced motion, as `globals.css` stills it.
fn spinning_icon(
    name: &str,
    size: f32,
    color: Hsla,
    id: impl Into<ElementId>,
    selector: &'static str,
) -> AnyElement {
    let icon = match icons::icon(name) {
        Some(i) => {
            motion::spin(Icon::new(i).size(px(size)).text_color(color), id).into_any_element()
        }
        None => div().size(px(size)).into_any_element(),
    };
    div()
        .debug_selector(move || selector.into())
        .flex()
        .items_center()
        .justify_center()
        .child(icon)
        .into_any_element()
}

fn text_px(d: Div, size: f32, line: f32) -> Div {
    d.text_size(px(size)).line_height(px(line))
}

/// Marks a [`ThinScroll`] as Chromium's keyboard-focusable scroller
/// (`A11yExtra::keyboard_scroll`, U22k2d1c), sharing its `ScrollHandle`
/// with [`claudius_a11y::FocusScroll::scroll_focus_into_view`].
fn key_scroll(scroll: ThinScroll, ring: impl Into<Ring>) -> ThinScroll {
    key_scroll_with_focus(scroll, ring, None)
}

/// [`key_scroll`] with an optional shared [`FocusHandle`] (U22e2a2).
fn key_scroll_with_focus(
    scroll: ThinScroll,
    ring: impl Into<Ring>,
    focus: Option<FocusHandle>,
) -> ThinScroll {
    let ring = ring.into();
    scroll.wrap_scroller(move |body, handle| {
        let extra = body.scroll_focus_into_view(handle).keyboard_scroll(ring);
        match focus.clone() {
            Some(f) => extra.keyboard_scroll_focus(f),
            None => extra,
        }
        .into_any_element()
    })
}

/// `formatMessageTime`'s `short` (and `shortWithSeconds`) in en-US with
/// [`ClockOptions`]: the time on the day of `now` (in the target zone), else
/// with the date.
pub fn message_stamp_with(
    at_ms: f64,
    now_ms: f64,
    seconds: bool,
    opts: &ClockOptions,
) -> Option<String> {
    clock::message_stamp(at_ms, now_ms, seconds, opts)
}

/// `formatMessageTime`'s `short` (and `shortWithSeconds`) in en-US using
/// the default local 12-hour clock.
pub fn message_stamp(at_ms: f64, now_ms: f64, seconds: bool) -> Option<String> {
    message_stamp_with(at_ms, now_ms, seconds, &ClockOptions::default())
}

/// `formatMessageTime`'s `full` in en-US (the stamp's tooltip) with
/// [`ClockOptions`]: the date, the year and the time with seconds.
pub fn message_full_stamp_with(at_ms: f64, opts: &ClockOptions) -> Option<String> {
    clock::message_full_stamp(at_ms, opts)
}

/// `formatMessageTime`'s `full` in en-US (the stamp's tooltip) using the
/// default local 12-hour clock.
pub fn message_full_stamp(at_ms: f64) -> Option<String> {
    message_full_stamp_with(at_ms, &ClockOptions::default())
}

/// A bubble's time: the text, its tooltip, and whether it always shows
/// (else only while its row is hovered: `opacity-0 group-hover:opacity-100`).
#[derive(Clone, Debug, PartialEq)]
pub struct Stamp {
    pub text: String,
    pub full: String,
    pub always: bool,
}

/// The rows `MessageList` keeps in the pinned prompt's `position: sticky`
/// wrapper (`MessageList.tsx:653-690`): the latest real prompt's row, then
/// the pills anchored to it. `end` is where its turn (`<section>`) ends:
/// the next user row, or the end of the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PinnedGroup {
    pub row: usize,
    pub pills_end: usize,
    pub turn_end: usize,
}

impl PinnedGroup {
    /// The pinned prompt in `rows`, if one shows.
    pub fn of(rows: &[Row]) -> Option<PinnedGroup> {
        let row = rows
            .iter()
            .position(|r| matches!(r, Row::User(u) if u.pinned))?;
        let pills = rows[row + 1..]
            .iter()
            .take_while(|r| matches!(r, Row::System(_)))
            .count();
        let turn_end = rows[row + 1..]
            .iter()
            .position(|r| matches!(r, Row::User(_)))
            .map_or(rows.len(), |n| row + 1 + n);
        Some(PinnedGroup {
            row,
            pills_end: row + 1 + pills,
            turn_end,
        })
    }

    /// Whether the wrapper sticks to the top with the list's first visible
    /// item at `top`: its own top has scrolled past the viewport's while
    /// its turn still shows.
    pub fn stuck(&self, top: ListOffset) -> bool {
        (top.item_ix == self.row && top.offset_in_item > px(0.))
            || (top.item_ix > self.row && top.item_ix < self.turn_end)
    }
}

/// Whether `r` draws something the clock changes at `now`: a running
/// card's timer, or a rate-limit countdown that hasn't reached its reset.
fn ticks(r: &Row, now: f64) -> bool {
    match r {
        Row::Assistant(a) => {
            a.blocks.iter().any(|b| match b {
                AssistantBlock::Tool(t) => t.card.ticking(),
                _ => false,
            }) || a
                .rate_limit_hit
                .as_ref()
                .is_some_and(|hit| rate_limit::counting_down(hit.resets_at, now))
        }
        Row::System(SystemRow {
            pill: Pill::RateLimit { resets_at, .. },
            ..
        }) => rate_limit::counting_down(*resets_at, now),
        _ => false,
    }
}

/// The base64 thumbnails decoded so far (most recent last).
const THUMB_CACHE: usize = 64;

/// A tooltip with `text` (the TS's `title=`), in a view whose test
/// selector is `tooltip: {text}` (as claudius-composer's `tip`), so a test
/// can see which one a hover opened.
/// Where a markdown link of the transcript goes, when it names a file of the
/// workspace (`MarkdownLink`, U44; `InlineCode`, U21p11).
#[derive(Clone)]
struct LinkRoute {
    file_link: Option<FileLink>,
    /// The folder Claude was in when the row was written, which a relative
    /// path resolves against (CC 2.1.337, U21p11a: the row's own).
    agent_cwd: Option<String>,
    /// The inline-code links' base (U21p11).
    inline: Option<InlineLinkBase>,
}

impl LinkRoute {
    /// A markdown href that names a workspace file, at the line it names
    /// (`linkHrefWorkspaceTarget`, CC 2.1.332 / 2.1.335 / 2.1.337).
    fn href(&self, url: &str) -> Option<FilesLink> {
        let fl = self.file_link.as_ref()?;
        let target =
            crate::tool_text::link_href_workspace_target(url, &fl.cwd, self.agent_cwd.as_deref())?;
        Some(FilesLink {
            workspace_id: fl.workspace_id.clone(),
            href: crate::tool_text::files_href_at(&fl.workspace_id, &target.path, target.line),
            rel_path: target.path,
        })
    }

    /// A link node's URL (a screen reader's Click): an inline-code link's
    /// Files URL as it is (U21p11), else [`Self::href`].
    fn node(&self, url: &str) -> Option<FilesLink> {
        match &self.inline {
            Some(base) if base.is_files_href(url) => {
                let query = url.split_once("?path=").map_or("", |(_, q)| q);
                let path = query.split('&').next().unwrap_or_default();
                Some(FilesLink {
                    workspace_id: base.workspace_id.clone(),
                    rel_path: claudius_core::js_string::decode_uri_component(path)
                        .unwrap_or_else(|| path.to_owned()),
                    href: url.to_owned(),
                })
            }
            _ => self.href(url),
        }
    }
}

pub(crate) fn tip(text: String) -> impl Fn(&mut Window, &mut App) -> AnyView {
    move |window, cx| {
        let tip = Tooltip::new(text.clone()).build(window, cx);
        let text = text.clone();
        gpui_kit::AppContext::new(cx, |_| Tip { text, tip }).into()
    }
}

struct Tip {
    text: String,
    tip: AnyView,
}

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let sel = format!("tooltip: {}", self.text);
        div().debug_selector(move || sel).child(self.tip.clone())
    }
}

/// A prompt sent as the goal: its badge's `title` (`UserMessage.tsx:140`).
pub const GOAL_BADGE_TITLE: &str = "Sent as the session goal";

/// A prompt sent from a suggestion: its badge's `title`
/// (`UserMessage.tsx:148`).
pub const SUGGESTED_BADGE_TITLE: &str = "Sent from a suggested follow-up";

/// A reply's header while it streams (`AssistantMessage.tsx:98`).
pub const STREAMING_LABEL: &str = "streaming…";

/// The badge on a reply an interrupt cut short (`AssistantMessage.tsx:111`).
pub const ABORTED_BADGE: &str = "Interrupted";

/// Its `title` (`AssistantMessage.tsx:109`).
pub const ABORTED_TITLE: &str =
    "This message was cut short by an interrupt before it finished streaming.";

/// The compaction row's line in a resumed session, before the transcript's
/// path (`SystemPill.tsx:410`).
pub const EARLIER_SAVED_LEAD: &str =
    "Earlier messages aren't loaded in this resumed session \u{2014} they're saved in ";

/// The link after the path (`SystemPill.tsx:422`).
pub const EARLIER_HISTORY_LINK: &str = "View full history";

/// The text between the path and the link (`SystemPill.tsx:416`).
const EARLIER_SEP: &str = " \u{b7} ";

/// `historyHref` (`SystemPill.tsx:377-379`): the session viewer, which reads
/// the whole transcript. Includes `/{workspaceId}` when known; without one,
/// the shell's redirect rules put `/sessions/<id>` in the active workspace.
pub fn history_href_in(workspace_id: Option<&str>, session_id: &str) -> String {
    let id = claudius_core::js_string::encode_uri_component(session_id)
        .unwrap_or_else(|| session_id.to_owned());
    match workspace_id.filter(|w| !w.is_empty()) {
        Some(w) => format!("/{w}/sessions/{id}"),
        None => format!("/sessions/{id}"),
    }
}

/// [`history_href_in`] without a workspace.
pub fn history_href(session_id: &str) -> String {
    history_href_in(None, session_id)
}

/// A reply's line height: `leading-7 2xl:leading-8`
/// (AssistantMessage.tsx:137), 28 px, and 32 px from a 1536 px window.
pub const REPLY_LEADING: f32 = 28.;
pub const REPLY_LEADING_2XL: f32 = 32.;

/// A prompt's line height: `leading-6 2xl:leading-7`
/// (UserMessage.tsx:305-309), 24 px, and 28 px from a 1536 px window.
pub const PROMPT_LEADING: f32 = 24.;
pub const PROMPT_LEADING_2XL: f32 = 28.;

/// How many lines of a failed hook's stderr show before the toggle opens
/// the rest (`SystemPill.tsx:330`, `line-clamp-3`).
pub const HOOK_REASON_LINES: usize = 3;

/// The line height of that text (`leading-5`).
const HOOK_REASON_LEADING: f32 = 20.;

/// The opened reason's `max-h-60 overflow-auto` (`SystemPill.tsx:330`):
/// past 15rem the box scrolls.
pub const HOOK_REASON_MAX_H: f32 = 240.;

/// The opened system reminder's body: `max-h-60` (SystemPill.tsx:290).
pub const REMINDER_BODY_MAX_H: f32 = 240.;

/// The opened compaction summary: `max-h-80` (SystemPill.tsx:431).
pub const COMPACT_BODY_MAX_H: f32 = 320.;

/// The `!` command output box: `max-h-80` (UserMessage.tsx:372).
pub const BASH_OUTPUT_MAX_H: f32 = 320.;

/// What the host does with a card's link ([`TranscriptView::set_on_action`]).
pub type ActionHandler = Box<dyn Fn(&CardAction, &mut Window, &mut App)>;

/// What the host does when a Workflow card's Resume button prefills the
/// composer ([`TranscriptView::set_on_inject_draft`], CC 2.1.345).
pub type DraftHandler = Box<dyn Fn(&str, &mut Window, &mut App)>;

/// What the host does with a pill's link or chip
/// ([`TranscriptView::set_on_pill_action`]).
pub type PillActionHandler = Box<dyn Fn(&PillAction, &mut Window, &mut App)>;

/// What a row's own control asks of the host (U27): `MessageList`'s and
/// `ChatSurface`'s callbacks the native rows call out to.
#[derive(Clone, Debug, PartialEq)]
pub enum RowAction {
    /// A tip's command, with its slash: `onRunCommand` (`handleSend`); or
    /// a splash chip's prompt: `onPickExample` (`handleSend` too).
    RunCommand(String),
    /// × on a tip: `useTipDismissals().dismiss(id)`.
    DismissTip(String),
    /// A cooldown tip was shown: `recordShown(id, startupCount)`.
    TipShown { id: String, startup_count: f64 },
    /// The overload line's status link (`<a target="_blank">`).
    OpenUrl(String),
    /// A fork landed: `router.push("/?session=<id>")`, or a peer message's
    /// `↗` link opening a transcript or cross-workspace chat session.
    Navigate(String),
    /// A peer message's `↗` link jumping to a session in the active workspace
    /// (`claudius:jump-to-session`, `PeerMessageHeader.tsx:86-90`).
    JumpToSession(String),
    /// The chat's toast (`showToast`): a fork that failed.
    Toast(String),
}

/// What the host does with a row's action
/// ([`TranscriptView::set_on_row_action`]); the window is the clicked
/// one (`None` for what a reply or a frame does).
pub type RowActionHandler = Box<dyn Fn(&RowAction, Option<&mut Window>, &mut App)>;

/// Pending Task card to center in the list viewport after its row lays out
/// (U28a1, `scrollIntoView({ block: "center" })`).
struct PendingCenter {
    token: u64,
    tool_use_id: String,
    passes_left: u8,
    last_top: Option<ListOffset>,
}

/// Signed vertical scroll delta (in px) to align a card's vertical center
/// with the viewport's vertical center (`scrollIntoView({ block: "center" })`).
/// Positive scrolls down (moves the card up); negative scrolls up (moves the
/// card down).
fn center_scroll_delta(card_top: f32, card_height: f32, view_top: f32, view_height: f32) -> f32 {
    let card_center = card_top + card_height * 0.5;
    let view_center = view_top + view_height * 0.5;
    card_center - view_center
}

/// The transcript of one session.
pub struct TranscriptView {
    source: Arc<dyn TranscriptSource>,
    session_id: String,
    theme: ThemeName,
    /// Settings → Chat size (`lib/client/chat-size.ts`): the user's column
    /// and text overrides, "auto" until the host sets them.
    chat_size: ChatSize,
    /// `--chat-text` in px as of the row being drawn (the cards read it).
    chat_text: f32,
    /// Whether the window is at Tailwind's `2xl` (1536 px) as of the row
    /// being drawn: the `2xl:leading-*` classes.
    is_2xl: bool,
    /// As `is_2xl`, for Tailwind's `sm` (640 px).
    is_sm: bool,
    opts: ViewOptions,
    builder: RowBuilder,
    /// The source's revision the rows were last built from (U05d).
    seen: Option<Revision>,
    transcript: Transcript,
    list: ListRows,
    md: MarkdownBlocks,
    prose_cols: Option<f32>,
    /// The replies' image cards' disclosures and images (U21p11f2b).
    previews: preview_view::Store,
    /// How the cards' images are fetched (the host's, over the chat).
    image_loader: Option<ImageLoader>,
    /// The text blocks' accessibility nodes (U22f).
    a11y: A11yCache,
    /// Whether this frame builds them: an assistive technology is
    /// connected (`Window::is_a11y_active`, read as the view renders), or
    /// [`Self::set_a11y_always`].
    a11y_on: bool,
    a11y_always: bool,
    /// The last frame's pushes, while [`Self::set_a11y_always`] is on.
    a11y_log: block_a11y::PushLog,
    /// The rows whose last draw held a text still being parsed, for the
    /// list: their heights don't count yet (GF622).
    unparsed: Rc<RefCell<HashSet<usize>>>,
    /// The list's row being drawn.
    drawing: Option<usize>,
    /// `lastUserUuid` at the last jump to the bottom.
    anchored_user: Option<String>,
    /// The stamps' "today" (the wall clock when `None`).
    now_ms: Option<f64>,
    /// [`Self::follow_executor_clock`]: a start, and the executor's time
    /// then (its fake clock in tests).
    executor_clock: Option<(f64, Instant, BackgroundExecutor)>,
    rebuilds: usize,
    /// How many times [`Self::searchable_rows`] read the rows.
    searched: Cell<usize>,
    on_action: Option<ActionHandler>,
    /// Every card action so far (the tests read them).
    actions: Vec<CardAction>,
    on_inject_draft: Option<DraftHandler>,
    /// Every workflow Resume draft injected so far (for tests).
    injected_drafts: Vec<String>,
    /// Per-call "Run in background" button phase (CC 2.1.337).
    pub(super) skill_bg: HashMap<String, crate::message_actions::SkillBgPhase>,
    /// Nested scroller handles for pinned prompts and tall `<pre>` boxes so
    /// transcript find can scroll inner matches into view (CC 2.1.337).
    pinned_scroll: ScrollHandle,
    nested_scrolls: HashMap<String, ScrollHandle>,
    on_pill_action: Option<PillActionHandler>,
    /// Every pill action so far (the tests read them).
    pill_actions: Vec<PillAction>,
    /// The row under the pointer (its [`Row::key`]): the hover-only stamps.
    hovered: Option<String>,
    /// The message uuid currently highlighted by in-session transcript search
    /// (U10b2).
    search_highlight: Option<String>,
    /// Active inline find-in-transcript highlight state (`HL_ALL` /
    /// `HL_CURRENT`, U21p9).
    find_highlight: Option<CompiledFind>,
    /// Decoded thumbnails by their base64 text (kept alive here, so the
    /// pointer compare is sound).
    thumbs: VecDeque<(Arc<str>, Picture)>,
    /// The pinned prompt's rows in [`Self::transcript`] (set with it).
    pin: Option<PinnedGroup>,
    /// Whether the pinned prompt is stuck, as of this frame's render.
    pin_stuck: bool,
    /// Set while `render_row` builds a row the sticky copy covers (U22e2).
    covered: bool,
    /// Set while building a painted row in the pinned prompt group (either
    /// in-flow when unstuck, or in the sticky copy when stuck), so its
    /// controls share one [`FocusHandle`] between the two (U22e2a2).
    in_pin: bool,
    /// Shared [`FocusHandle`]s for controls in the pinned prompt group, keyed
    /// by control identity (independent of `"u"` vs `"pin"`). Cleared when
    /// the pinned prompt changes.
    pin_focus: HashMap<String, FocusHandle>,
    /// The pinned prompt's [`Row::key`] that [`Self::pin_focus`] belongs to.
    pin_focus_for: Option<String>,
    /// Where the sticky copy's Tab stops go: the place of the first row
    /// from the pinned prompt's on painted this frame (U22e2a1).
    tab_slot: TabSlot,
    /// The one-second tick while a running timer shows.
    ticker: Option<Task<()>>,
    /// On screen ([`Self::set_shown`]).
    shown: bool,
    /// [`preview_view::DECODED_BYTES`], but in the tests.
    picture_bytes: usize,
    /// [`preview_view::FILE_BYTES`], but in the tests.
    file_bytes: usize,
    ticks: usize,
    /// Whether the last draw had a row that the tick changes ([`ticks`]).
    tick_drawn: bool,
    rows_built: usize,
    /// The thumbnail open in the lightbox (U05h).
    lightbox: Option<lightbox::Zoom>,
    /// Its picture at full size, kept while it is open.
    lightbox_picture: Option<Picture>,
    /// The transcript's own focus stop (not in Tab order; receives
    /// Shift-F10 / VO-Shift-M for the selection menu, U22h2).
    focus: FocusHandle,
    /// The lightbox's focus: a thumbnail's click moves it there, as the
    /// clicked `<button>` takes it in the TS (so a focused composer doesn't
    /// see the Escape that closes it).
    lightbox_focus: FocusHandle,
    /// What had the focus before it: the thumbnail, or the message box.
    lightbox_loan: Option<FocusLoan>,
    /// The window the view last drew in (the lightbox's Escape is that
    /// window's).
    window: Option<AnyWindowHandle>,
    /// The working row's tip line (U27).
    spin: working_view::Spin,
    /// The prompts' Copy / Restore files / Rewind here (U27).
    acts: prompt_actions::Acts,
    /// The code blocks' Copy and Execute (GF06).
    code: code_view::CodeBlocks,
    /// Cross-session peer message sender lookups and `↗` open state (U21p5).
    peers: peer_view::Peers,
    /// How the HTML previews' web views fetch the preview route (U06c).
    preview_server: Option<claudius_webview::PreviewServer>,
    /// Whether Restore files (U27), which needs a live session, is active
    /// (false on a resting tab, U23d).
    row_actions_enabled: bool,
    on_row_action: Option<RowActionHandler>,
    /// Every row action so far (the tests read them).
    row_actions: Vec<RowAction>,
    /// The hook reasons as their last frame drew them, by pill uuid, and
    /// whether each was open (what [`Self::drawn_hook_reason`] and
    /// [`Self::opened_hook_reason`] read).
    hook_reasons: HashMap<String, (bool, Drawn)>,
    /// The `pre-wrap` texts of the rows as their last frame laid them out
    /// (U36c2i), by their text's key (what [`Self::pre_wrap`] reads).
    pre_wraps: HashMap<String, PreWrapHandle>,
    /// The plain fallbacks of too-deep markdown as their last frame laid
    /// them out (U36c2n), by `plain:{block key}` (what
    /// [`Self::plain_fallback`] reads).
    plain_fallbacks: HashMap<String, TabTextLayout>,
    /// Inline find highlights painted on each pill's one-line text in the
    /// last frame (U36c2u), by `pill:{uuid}/{part}` (what
    /// [`Self::pill_find_highlights`] reads).
    pill_find_highlights: HashMap<String, Vec<(Range<usize>, bool)>>,
    /// Monotonic token for [`Self::pending_center`].
    center_gen: u64,
    /// Whether a live `AskUserQuestion` waits (`!state.pending_asks.is_empty()`):
    /// switches the jump pill to "Answer question" / "Jump to pending question"
    /// (`MessageList.tsx:765-777`, U22e3).
    pending_ask: bool,
    /// Task card awaiting prepaint bounds so it can be centered (U28a1).
    pending_center: Option<PendingCenter>,
    pending_find: Option<found::PendingFind>,
    found: Option<claudius_gpui_theme::reveal::Hit>,
    /// The new-session splash's chips and greeting (T07b2d).
    splash: splash_view::Splash,
    /// The live ask the host draws after the rows, as the list's last
    /// item ([`Self::set_tail`], T07b2b), and the observation that
    /// remeasures it when it changes.
    tail: Option<(AnyView, Subscription)>,
    /// Paging older messages in, and the row that keeps its place then
    /// (GF138).
    older: older::Older,
    _listen: Task<()>,
    _escape: Subscription,
}

impl TranscriptView {
    pub fn new(
        source: Arc<dyn TranscriptSource>,
        session_id: impl Into<String>,
        theme: ThemeName,
        cx: &mut Context<Self>,
    ) -> Self {
        let session_id = session_id.into();
        let mut changes = source.subscribe();
        let id = session_id.clone();
        let listen = cx.spawn(async move |this, cx| {
            while let Some(change) = changes.next().await {
                let mut mine = change.session_id == id;
                // Coalesce what queued meanwhile into one rebuild.
                while let Ok(c) = changes.try_recv() {
                    mine |= c.session_id == id;
                }
                if mine && this.update(cx, |this, cx| this.refresh(cx)).is_err() {
                    break;
                }
            }
        });
        // The lightbox's window `keydown` listener (ImageLightbox.tsx:34):
        // Escape closes it, and goes no further.
        let weak = cx.entity().downgrade();
        let escape = cx.intercept_keystrokes(move |ev, window, cx| {
            let Some(view) = weak.upgrade() else { return };
            if view.read(cx).lightbox_closes_on(&ev.keystroke.key, window) {
                view.update(cx, |v, cx| v.close_lightbox(cx));
                cx.stop_propagation();
            }
        });
        let list = ListState::new(0, ListAlignment::Top, px(OVERDRAW));
        list.set_follow_mode(FollowMode::Tail);
        let unparsed: Rc<RefCell<HashSet<usize>>> = Rc::default();
        list.set_item_measurement_readiness({
            let unparsed = unparsed.clone();
            move |ix, _| !unparsed.borrow().contains(&ix)
        });
        let this = cx.entity().downgrade();
        list.set_scroll_handler(move |_, _, cx| {
            // Repaint the "Jump to latest" button's state. (The list is
            // borrowed here: nothing may read it.)
            let _ = this.update(cx, |this, cx| {
                this.older.scrolled();
                cx.notify();
            });
        });
        let mut view = TranscriptView {
            source,
            session_id,
            theme,
            chat_size: ChatSize::default(),
            chat_text: (claudius_theme::chat::CHAT_TEXT_REM * tailwind::REM_PX) as f32,
            is_2xl: false,
            is_sm: true,
            opts: ViewOptions::default(),
            builder: RowBuilder::default(),
            seen: None,
            transcript: Transcript {
                placeholder: Placeholder::Splash,
                rows: Vec::new(),
                last_user_uuid: String::new(),
                replaying: false,
            },
            list: ListRows::new(list),
            md: MarkdownBlocks::default(),
            prose_cols: None,
            previews: Default::default(),
            image_loader: None,
            a11y: A11yCache::default(),
            a11y_on: false,
            a11y_always: false,
            a11y_log: Default::default(),
            unparsed,
            drawing: None,
            anchored_user: None,
            now_ms: None,
            executor_clock: None,
            rebuilds: 0,
            searched: Cell::new(0),
            on_action: None,
            actions: Vec::new(),
            on_inject_draft: None,
            injected_drafts: Vec::new(),
            skill_bg: HashMap::new(),
            pinned_scroll: ScrollHandle::new(),
            nested_scrolls: HashMap::new(),
            on_pill_action: None,
            pill_actions: Vec::new(),
            hovered: None,
            search_highlight: None,
            find_highlight: None,
            thumbs: VecDeque::new(),
            pin: None,
            pin_stuck: false,
            covered: false,
            in_pin: false,
            pin_focus: HashMap::new(),
            pin_focus_for: None,
            tab_slot: TabSlot::default(),
            ticker: None,
            shown: true,
            picture_bytes: preview_view::DECODED_BYTES,
            file_bytes: preview_view::FILE_BYTES,
            ticks: 0,
            tick_drawn: false,
            rows_built: 0,
            lightbox: None,
            lightbox_picture: None,
            focus: cx.focus_handle(),
            lightbox_focus: cx.focus_handle(),
            lightbox_loan: None,
            window: None,
            spin: Default::default(),
            acts: Default::default(),
            code: Default::default(),
            peers: Default::default(),
            preview_server: None,
            row_actions_enabled: true,
            on_row_action: None,
            row_actions: Vec::new(),
            hook_reasons: HashMap::new(),
            pre_wraps: HashMap::new(),
            plain_fallbacks: HashMap::new(),
            pill_find_highlights: HashMap::new(),
            center_gen: 0,
            pending_ask: false,
            pending_center: None,
            pending_find: None,
            found: None,
            splash: Default::default(),
            tail: None,
            older: Default::default(),
            _listen: listen,
            _escape: escape,
        };
        view.refresh(cx);
        view
    }

    pub fn session_id(&self) -> &str {
        &self.session_id
    }

    pub fn transcript(&self) -> &Transcript {
        &self.transcript
    }

    /// A failed hook's reason (pill `uuid`) as the last frame drew it
    /// closed, `line-clamp-3` (U36c2b): its lines with a `\n` between
    /// them, the last ending in "…" when cut. `None` while it is open or
    /// before it is drawn.
    pub fn drawn_hook_reason(&self, uuid: &str) -> Option<String> {
        match self.hook_reasons.get(uuid)? {
            (false, drawn) => drawn.text(),
            (true, _) => None,
        }
    }

    /// A failed hook's opened reason (pill `uuid`) as the last frame drew
    /// it (U36c2e): every line, set as the closed one sets them (Chromium's
    /// breaks and tab stops). `None` while it is closed or before it is
    /// drawn.
    pub fn opened_hook_reason(&self, uuid: &str) -> Option<Drawn> {
        match self.hook_reasons.get(uuid)? {
            (true, drawn) => Some(drawn.clone()),
            (false, _) => None,
        }
    }

    /// A row's `white-space: pre-wrap` text as the last frame laid it out
    /// (U36c2i: Chromium's breaks and tab stops), by its key: a `!`
    /// command's `bash:{uuid}:{n}/stdout` or `/stderr`, an opened
    /// reminder's `pill:{uuid}/body`, an opened compaction's
    /// `pill:{uuid}/summary`, an opened card's `<pre>` `pre:{fold key}` and
    /// JSON block `json:{key}` (U36c2o). `None` before it is drawn.
    pub fn pre_wrap(&self, key: &str) -> Option<PreWrapHandle> {
        self.pre_wraps.get(key).cloned()
    }

    /// A too-deep markdown block's plain fallback (`TabText`, U36c2n) as
    /// the last frame laid it out, by `plain:{kind}:{uuid}:{index}` (a
    /// reply's text block is kind `t`). `None` before it is drawn.
    pub fn plain_fallback(&self, key: &str) -> Option<TabTextLayout> {
        self.plain_fallbacks.get(key).cloned()
    }

    /// Inline find highlights painted on pill one-line text `key`
    /// (`pill:{uuid}/{part}`, U36c2u) in the last frame: byte ranges in the
    /// rendered text and whether each is `HL_CURRENT`. `None` before it is
    /// drawn.
    pub fn pill_find_highlights(&self, key: &str) -> Option<&[(Range<usize>, bool)]> {
        self.pill_find_highlights.get(key).map(Vec::as_slice)
    }

    /// [`PreWrapText`] for the row text `key`, its layout kept for
    /// [`Self::pre_wrap`].
    fn pre_wrap_text(&mut self, key: &str, text: &str) -> PreWrapText {
        let handle = PreWrapHandle::default();
        self.pre_wraps.insert(key.to_owned(), handle.clone());
        PreWrapText::new(text.to_owned())
            .with_handle(handle)
            .selectable(SharedString::from(format!("text:{key}")))
    }

    pub fn list_state(&self) -> &ListState {
        &self.list
    }

    /// Draws `tail` as the list's last item, after the rows: where
    /// MessageList draws the live ask (`ask-user-question-inline`,
    /// MessageList.tsx:779-791), so it scrolls with the transcript and the
    /// jump pill lands on it (T07b2b). Like the rows, it shows only while
    /// the list does (not over the splash). `None` takes it out.
    pub fn set_tail<V: Render>(&mut self, tail: Option<Entity<V>>, cx: &mut Context<Self>) {
        let same = match (&self.tail, &tail) {
            (Some((shown, _)), Some(t)) => shown.entity_id() == t.entity_id(),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        let (rows, old) = (self.transcript.rows.len(), self.tail_len());
        self.tail = tail.map(|t| {
            // Drawn, the list measures it each frame; scrolled away, it
            // keeps the size it had, so a change is measured again.
            let sub = cx.observe(&t, |this, _, cx| {
                let ix = this.transcript.rows.len();
                this.list.remeasure_items(ix..ix + this.tail_len());
                cx.notify();
            });
            (AnyView::from(t), sub)
        });
        if self.list.item_count() == rows + old {
            self.list.splice(rows..rows + old, self.tail_len(), cx);
        } else {
            self.list.reset(rows + self.tail_len(), cx);
        }
        cx.notify();
    }

    /// The list's items after the rows: 1 with a [`Self::set_tail`].
    fn tail_len(&self) -> usize {
        usize::from(self.tail.is_some())
    }

    /// Whether the list follows the tail (sticks to the bottom).
    pub fn following(&self) -> bool {
        self.list.is_following_tail()
    }

    pub fn markdown_stats(&self) -> MarkdownStats {
        self.md.stats()
    }

    /// The live parsed state of reply `uuid`'s text block `index` as it's
    /// shown (its fold applied), if it has one (for the tests).
    pub fn markdown_state(&self, uuid: &str, index: usize) -> Option<Entity<TextViewState>> {
        self.transcript.rows.iter().find_map(|r| match r {
            Row::Assistant(m) if m.uuid == uuid => m.blocks.iter().find_map(|b| match b {
                AssistantBlock::Text {
                    index: i,
                    text,
                    fold,
                    ..
                } if *i == index => self.md.state(&shown_block("t", uuid, index, text, fold).0),
                _ => None,
            }),
            _ => None,
        })
    }

    /// The transcript's focus handle (for Shift-F10 / selection menu, U22h2).
    pub fn focus_handle(&self) -> FocusHandle {
        self.focus.clone()
    }

    /// What the accessibility cache did (the tests and the bench).
    pub fn a11y_stats(&self) -> A11yStats {
        self.a11y.stats()
    }

    /// The accessibility nodes the block with markdown cache key `key`
    /// last pushed (`t:<uuid>:<index>` for a reply's text block, `u:` for a
    /// prompt's, `fold:` before either while it is folded), if it was drawn
    /// lately with accessibility on.
    pub fn a11y_plan(&self, key: &str) -> Option<Arc<Plan>> {
        self.a11y.plan(key)
    }

    /// Builds the text blocks' accessibility nodes whether or not an
    /// assistive technology is connected: GPUI's headless windows never
    /// report one, so the tests and the bench turn this on.
    pub fn set_a11y_always(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.a11y_always != on {
            self.a11y_always = on;
            cx.notify();
        }
    }

    /// The plans the last frame pushed, in push order, while
    /// [`Self::set_a11y_always`] is on (U22f4: the tests read which row and
    /// element each is under).
    pub fn a11y_pushed(&self) -> Vec<Pushed> {
        self.a11y_log.borrow().clone()
    }

    /// `el` with `plan`'s nodes under it.
    pub(super) fn a11y_block(
        &self,
        key: &str,
        el: AnyElement,
        plan: Option<Arc<Plan>>,
    ) -> AnyElement {
        let log = self.a11y_always.then(|| self.a11y_log.clone());
        let block = block_a11y::block_a11y(key, el, plan.clone());
        block_a11y::logged(block, plan, log)
    }

    /// Whether the element being drawn pushes nodes: they are read, and a
    /// covered row is laid out and not drawn (`ghost`).
    fn a11y_now(&self) -> bool {
        self.a11y_on && !self.covered
    }

    /// `el`, a text block drawn under markdown cache key `key`, with its
    /// accessibility nodes (U22f): built only while they are read, and only
    /// when `text` or the way it is shown changed.
    fn with_a11y(
        &mut self,
        key: &str,
        text: &Arc<str>,
        shown: Shown,
        el: AnyElement,
    ) -> AnyElement {
        let plan = self.a11y_now().then(|| self.a11y.get(key, text, shown));
        self.a11y_block(key, el, plan)
    }

    /// `el`, `text` drawn without markdown where the TS's DOM has `shape`,
    /// with its node(s) (U22f4, [`crate::text_a11y`]) under cache key
    /// `key`, as [`Self::with_a11y`] does for a markdown block.
    pub(super) fn text_a11y(
        &mut self,
        key: &str,
        text: &str,
        shape: TextShape,
        el: impl IntoElement,
    ) -> AnyElement {
        let plan = self.text_plan(key, text, shape);
        self.a11y_block(key, el.into_any_element(), plan)
    }

    /// [`Self::text_a11y`]'s plan, for an element built after it (one its
    /// text moves into).
    pub(super) fn text_plan(
        &mut self,
        key: &str,
        text: &str,
        shape: TextShape,
    ) -> Option<Arc<Plan>> {
        self.a11y_now()
            .then(|| self.a11y.get_str(key, text, Shown::Plain(shape)))
    }

    /// [`Self::text_a11y`] for a `<span>` / `<div>` with a `title`
    /// (U22f4c): its static text described by `title`.
    pub(super) fn titled_a11y(
        &mut self,
        key: &str,
        text: &str,
        title: &str,
        el: impl IntoElement,
    ) -> AnyElement {
        let plan = self.a11y_now().then(|| {
            let text = text_a11y::titled(text, title);
            self.a11y
                .get_str(key, &text, Shown::Plain(TextShape::Titled))
        });
        self.a11y_block(key, el.into_any_element(), plan)
    }

    /// The rasterized formulas (U05b).
    pub fn math_images(&self) -> &MathImages {
        self.md.math_images()
    }

    /// How many times the rows were rebuilt.
    pub fn rebuilds(&self) -> usize {
        self.rebuilds
    }

    /// How many times the find bar read the rows' text.
    pub fn searched(&self) -> usize {
        self.searched.get()
    }

    pub fn verbose(&self) -> Verbose {
        self.opts.verbose
    }

    pub fn options(&self) -> &ViewOptions {
        &self.opts
    }

    pub fn theme(&self) -> ThemeName {
        self.theme
    }

    pub fn set_theme(&mut self, theme: ThemeName, cx: &mut Context<Self>) {
        if self.theme != theme {
            self.theme = theme;
            cx.notify();
        }
    }

    pub fn chat_size(&self) -> ChatSize {
        self.chat_size
    }

    /// Settings → Chat size: the inline `--chat-col` / `--chat-text` on
    /// `<html>` (`applyToDom`, chat-size.ts:117-123), which every row and
    /// the plan preview read. A new size lays the rows out again.
    pub fn set_chat_size(&mut self, size: ChatSize, cx: &mut Context<Self>) {
        if self.chat_size != size {
            self.chat_size = size;
            self.list.remeasure();
            cx.notify();
        }
    }

    /// `--prose-max-width` (`maxProseWidth`, CC 2.1.282), in `ch`: the
    /// width the prose keeps to, or none.
    pub fn set_prose_max_cols(&mut self, cols: Option<f32>, cx: &mut Context<Self>) {
        if self.prose_cols != cols {
            self.prose_cols = cols;
            self.md.set_prose_max_cols(cols);
            self.list.remeasure();
            cx.notify();
        }
    }

    pub fn prose_max_cols(&self) -> Option<f32> {
        self.prose_cols
    }

    /// `(--chat-col, --chat-text)` in this window, and the cards' copy of
    /// the text size.
    fn chat_column(&mut self, window: &Window) -> (gpui_kit::Pixels, f32) {
        let width = window.viewport_size().width;
        let (col, text) = density::chat_column(width, self.chat_size);
        self.chat_text = f32::from(text);
        self.is_2xl = density::is_2xl(width);
        self.is_sm = density::is_sm(width);
        (col, self.chat_text)
    }

    /// `px-2 sm:px-4`: the transcript's side padding in this window.
    fn side(&self) -> gpui_kit::Pixels {
        px(if self.is_sm { 16. } else { 8. })
    }

    /// `leading-7 2xl:leading-8`: the replies' and the plan preview's
    /// line height in this window.
    fn reply_leading(&self) -> f32 {
        if self.is_2xl {
            REPLY_LEADING_2XL
        } else {
            REPLY_LEADING
        }
    }

    /// `leading-6 2xl:leading-7`: the prompts' line height in this window.
    fn prompt_leading(&self) -> f32 {
        if self.is_2xl {
            PROMPT_LEADING_2XL
        } else {
            PROMPT_LEADING
        }
    }

    /// Fixes the clock: the stamps' "today" and the timers' now (the
    /// screenshots and tests).
    pub fn set_now(&mut self, now_ms: f64, cx: &mut Context<Self>) {
        self.now_ms = Some(now_ms);
        self.executor_clock = None;
        self.sync_ticker(cx);
        cx.notify();
    }

    /// Runs the clock from `start_ms` on the executor's time (GPUI's fake
    /// clock in tests, so `advance_clock` moves the countdowns).
    pub fn follow_executor_clock(&mut self, start_ms: f64, cx: &mut Context<Self>) {
        let ex = cx.background_executor().clone();
        self.now_ms = None;
        self.executor_clock = Some((start_ms, ex.now(), ex));
        self.sync_ticker(cx);
        cx.notify();
    }

    /// The view's clock: the fixed one, else the wall clock.
    pub fn clock_ms(&self) -> f64 {
        if let Some(t) = self.now_ms {
            return t;
        }
        if let Some((start, at, ex)) = &self.executor_clock {
            return start + ex.now().saturating_duration_since(*at).as_secs_f64() * 1000.;
        }
        claudius_core::now_ms() as f64
    }

    /// How the replies' image cards fetch their preview URLs (U21p11f2b):
    /// the host's, over the chat's transport. Without one an image shows
    /// its alt text. A new loader fetches again what failed; the same one
    /// again changes nothing.
    pub fn set_image_loader(&mut self, loader: Option<ImageLoader>, cx: &mut Context<Self>) {
        let same = match (&self.image_loader, &loader) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        self.image_loader = loader;
        preview_view::lock(&self.previews).retry_failed();
        cx.notify();
    }

    /// The replies' image loader the host gave (for the host's tests).
    pub fn image_loader(&self) -> Option<ImageLoader> {
        self.image_loader.clone()
    }

    /// Another limit for the decoded pictures (for the tests).
    pub fn set_picture_bytes(&mut self, bytes: usize) {
        self.picture_bytes = bytes;
    }

    /// Other limits for the picture files and for the text of the parsed
    /// blocks (for the tests).
    pub fn set_kept_bytes(&mut self, files: usize, text: usize) {
        self.file_bytes = files;
        self.md.set_text_bytes(text);
    }

    /// The bytes of the picture files the view holds (for the tests).
    pub fn picture_file_bytes(&self) -> usize {
        preview_view::lock(&self.previews).file_bytes()
    }

    /// How many texts of the rows' last layouts are kept (for the tests).
    pub fn laid_out_texts(&self) -> usize {
        self.hook_reasons.len()
            + self.pre_wraps.len()
            + self.plain_fallbacks.len()
            + self.pill_find_highlights.len()
    }

    /// The decoded pictures the view holds (for the tests).
    pub fn decoded_pictures(&self) -> Vec<Arc<gpui_kit::RenderImage>> {
        let store = preview_view::lock(&self.previews);
        let thumbs = self.thumbs.iter().map(|(_, p)| p);
        let held = thumbs.chain(store.pictures());
        held.chain(&self.lightbox_picture)
            .filter_map(Picture::drawn)
            .collect()
    }

    /// Whether a reply image's preview URL was fetched and decoded
    /// (`Some(true)`), failed (`Some(false)`), or is not settled (for the
    /// tests).
    pub fn preview_image(&self, url: &str) -> Option<bool> {
        preview_view::lock(&self.previews).settled(url)
    }

    /// The workspace the cards link files into (`FileLinkProvider`).
    pub fn set_file_link(&mut self, link: Option<FileLink>, cx: &mut Context<Self>) {
        if self.opts.file_link != link {
            self.opts.file_link = link;
            self.redraw(cx);
        }
    }

    /// `showPreviews` (Settings), the "Open" link's editor id, and the
    /// workflow size guideline (`workflowSizeGuideline`, resolved).
    pub fn set_card_settings(
        &mut self,
        show_previews: bool,
        editor: &str,
        workflow_size: &str,
        cx: &mut Context<Self>,
    ) {
        let (o, e, w) = (
            &mut self.opts.show_previews,
            &mut self.opts.editor,
            &mut self.opts.workflow_size,
        );
        if *o != show_previews || e != editor || w != workflow_size {
            *o = show_previews;
            *e = editor.to_owned();
            *w = workflow_size.to_owned();
            self.redraw(cx);
        }
    }

    /// Where the cards' links go (else they are only recorded).
    pub fn set_on_action(&mut self, f: ActionHandler) {
        self.on_action = Some(f);
    }

    /// Host callback for Workflow card Resume button (CC 2.1.345): prefills
    /// the pane's composer with a `resumeFromRunId` draft (never sends).
    pub fn set_on_inject_draft(&mut self, f: DraftHandler) {
        self.on_inject_draft = Some(f);
    }

    /// Workflow Resume drafts injected so far (for tests).
    pub fn injected_drafts(&self) -> &[String] {
        &self.injected_drafts
    }

    /// How the HTML previews' web views fetch
    /// `/api/workspaces/{id}/files/preview/…` (U06c, U21p11f3): the host's,
    /// over the chat's transport. Without one a pane's page is a 502. The
    /// same one again changes nothing; another remakes the shown panes.
    pub fn set_preview_server(
        &mut self,
        server: Option<claudius_webview::PreviewServer>,
        cx: &mut Context<Self>,
    ) {
        let same = match (&self.preview_server, &server) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if !same {
            self.preview_server = server;
            cx.notify();
        }
    }

    /// The pane spec of a workspace file's HTML preview, as every preview in
    /// the transcript makes it (the tool cards', the replies'): over this
    /// view's preview server, a link the page follows going where a click
    /// on a link goes.
    pub fn html_pane_spec(
        &self,
        workspace_id: &str,
        rel_path: &str,
        file_name: &str,
    ) -> claudius_webview::PaneSpec {
        html_frame::pane_spec(
            workspace_id,
            rel_path,
            file_name,
            self.preview_server.clone(),
        )
    }

    /// The Workflow card's Resume was clicked.
    pub fn inject_draft(&mut self, draft: String, window: &mut Window, cx: &mut App) {
        if let Some(f) = &self.on_inject_draft {
            f(&draft, window, cx);
        }
        self.injected_drafts.push(draft);
    }

    /// CC 2.1.337 — POST `/api/sessions/<id>/background-task` for a running
    /// Skill row.
    pub(super) fn run_skill_in_background(&mut self, tool_use_id: String, cx: &mut Context<Self>) {
        use crate::message_actions::{
            SkillBgPhase, background_task_reply, background_task_request,
        };
        let cur = self.skill_bg.get(&tool_use_id).copied().unwrap_or_default();
        if matches!(cur, SkillBgPhase::Moving | SkillBgPhase::Moved) {
            return;
        }
        let Some(session_id) = self.acts.session.clone() else {
            self.skill_bg.insert(tool_use_id, SkillBgPhase::Failed);
            cx.notify();
            return;
        };
        self.skill_bg
            .insert(tool_use_id.clone(), SkillBgPhase::Moving);
        cx.notify();
        let req = background_task_request(&session_id, &tool_use_id);
        self.post(req, cx, move |this, outcome, cx| {
            let phase = background_task_reply(&outcome);
            this.skill_bg.insert(tool_use_id, phase);
            cx.notify();
        });
    }

    /// Current `SkillBgPhase` for a Skill tool_use_id (for tests).
    pub fn skill_bg_phase(&self, tool_use_id: &str) -> crate::message_actions::SkillBgPhase {
        self.skill_bg.get(tool_use_id).copied().unwrap_or_default()
    }

    /// Where the pills' links and chips go (else they are only recorded).
    pub fn set_on_pill_action(&mut self, f: PillActionHandler) {
        self.on_pill_action = Some(f);
    }

    /// The pill actions so far, oldest first.
    pub fn pill_actions(&self) -> &[PillAction] {
        &self.pill_actions
    }

    /// Where the rows' own controls go (U27; else they are only recorded).
    pub fn set_on_row_action(&mut self, f: RowActionHandler) {
        self.on_row_action = Some(f);
    }

    /// Enables or disables Restore files (U27). Disabled while a tab rests
    /// (U23d); Rewind here forks from disk and always works.
    pub fn set_row_actions_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.row_actions_enabled != enabled {
            self.row_actions_enabled = enabled;
            cx.notify();
        }
    }

    /// The row actions so far, oldest first.
    pub fn row_actions(&self) -> &[RowAction] {
        &self.row_actions
    }

    /// Runs a row's action, as its click does.
    pub fn row_action(&mut self, action: RowAction, window: Option<&mut Window>, cx: &mut App) {
        if let Some(f) = &self.on_row_action {
            f(&action, window, cx);
        }
        self.row_actions.push(action);
    }

    /// `showMessageTimestamps` (Settings; default on): off, a bubble's time
    /// shows only while its row is hovered.
    pub fn set_show_timestamps(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.opts.show_timestamps != on {
            self.opts.show_timestamps = on;
            self.redraw(cx);
        }
    }

    /// `useRateLimitWarningPct` (Settings; default 50): below it a rate-limit
    /// warning has no pill.
    pub fn set_rate_limit_warning_pct(&mut self, pct: f64, cx: &mut Context<Self>) {
        if self.opts.rate_limit_warning_pct != pct {
            self.opts.rate_limit_warning_pct = pct;
            self.redraw(cx);
        }
    }

    /// `SystemPillLevers`: the session's model and effort (the rate-limit
    /// pill's burn-down chips) and plan tier ("Get more usage").
    pub fn set_levers(&mut self, levers: Levers, cx: &mut Context<Self>) {
        if self.opts.levers != levers {
            self.opts.levers = levers;
            self.redraw(cx);
        }
    }

    /// `autoContinueAtUsageLimit` (the user-scope setting, CC 2.1.234;
    /// default off): the hit panel says "Continuing automatically at …"
    /// with a Cancel ([`PillAction::CancelAutoContinue`]).
    pub fn set_auto_continue(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.opts.auto_continue != on {
            self.opts.auto_continue = on;
            self.redraw(cx);
        }
    }

    /// `useClockOptions` (`timeFormat` / `timeZone`, U22f4a3; default local
    /// 12-hour): overrides the hour cycle and time zone for bubble stamps
    /// and conversation-reset dividers.
    pub fn set_clock_options(&mut self, clock: ClockOptions, cx: &mut Context<Self>) {
        if self.opts.clock != clock {
            self.opts.clock = clock;
            self.redraw(cx);
        }
    }

    /// The active clock options (`timeFormat` / `timeZone`).
    pub fn clock_options(&self) -> &ClockOptions {
        &self.opts.clock
    }

    /// What the pills and stamps follow: `showMessageTimestamps`,
    /// `autoContinueAtUsageLimit` and the session's levers.
    pub fn pill_options(&self) -> (bool, bool, &Levers) {
        let o = &self.opts;
        (o.show_timestamps, o.auto_continue, &o.levers)
    }

    /// Whether HTML previews have something to fetch from.
    pub fn has_preview_server(&self) -> bool {
        self.preview_server.is_some()
    }

    /// After an option the view reads as it draws: the rows can patch to
    /// themselves (U05y), so the frame is asked for here.
    fn redraw(&mut self, cx: &mut Context<Self>) {
        self.refresh(cx);
        cx.notify();
    }

    /// The row under the pointer ([`Row::key`]).
    pub fn hovered(&self) -> Option<&str> {
        self.hovered.as_deref()
    }

    /// The pinned prompt's rows, and whether they stick to the top now.
    pub fn pinned(&self) -> Option<(PinnedGroup, bool)> {
        let g = self.pin?;
        Some((g, g.stuck(self.top_row())))
    }

    /// Marks row `key` hovered or not (the rows' `on_hover`; the screenshots).
    pub fn set_hovered(&mut self, key: &str, on: bool, cx: &mut Context<Self>) {
        let was = self.hovered.clone();
        if on {
            self.hovered = Some(key.to_owned());
        } else if self.hovered.as_deref() == Some(key) {
            self.hovered = None;
        }
        if was != self.hovered {
            cx.notify();
        }
    }

    /// The decoded image for a thumbnail (`None`: a type GPUI can't show).
    fn thumb_image(&mut self, t: &Thumb, cx: &mut App) -> Option<Picture> {
        if let Some((_, i)) = self.thumbs.iter().find(|(d, _)| Arc::ptr_eq(d, &t.data)) {
            return Some(i.clone());
        }
        let bytes = claudius_core::asset_ingest::buffer_from_base64(&t.data);
        let format = picture_format(&bytes, &[&t.media_type])?;
        let image = Picture::open(Arc::new(Image::from_bytes(format, bytes)), CHIP, cx);
        if self.thumbs.len() == THUMB_CACHE {
            self.thumbs.pop_front();
        }
        self.thumbs.push_back((t.data.clone(), image.clone()));
        Some(image)
    }

    /// The card actions so far, oldest first.
    pub fn actions(&self) -> &[CardAction] {
        &self.actions
    }

    /// Whether the host shows the view (GF647). One kept for its tab's
    /// return has no timer, records no tip and lets go of its decoded
    /// pictures and of the parsed texts that weren't on screen (GP08); it
    /// still reads its session, so its first frame back is current.
    pub fn set_shown(&mut self, shown: bool, cx: &mut Context<Self>) {
        if self.shown == shown {
            return;
        }
        self.shown = shown;
        if !shown {
            preview_view::lock(&self.previews).rest();
            self.md.rest(cx);
            self.a11y.clear();
            self.forget_layouts();
            self.thumbs.clear();
            // Its page or tab unmounted: nothing is left for an Escape to
            // close (GF640).
            self.lightbox = None;
            self.lightbox_loan = None;
            self.lightbox_picture = None;
        }
        self.sync_ticker(cx);
        self.spinner_shown(shown, cx);
        cx.notify();
    }

    /// The rows drawn next put theirs back.
    fn forget_layouts(&mut self) {
        self.hook_reasons.clear();
        self.pre_wraps.clear();
        self.plain_fallbacks.clear();
        self.pill_find_highlights.clear();
    }

    /// See [`Self::set_shown`].
    pub fn is_shown(&self) -> bool {
        self.shown
    }

    /// Whether the one-second tick runs (a running timer shows).
    pub fn ticking(&self) -> bool {
        self.ticker.is_some()
    }

    /// Ticks so far.
    pub fn ticks(&self) -> usize {
        self.ticks
    }

    /// How often a row was built to be drawn (tests).
    pub fn rows_built(&self) -> usize {
        self.rows_built
    }

    /// `view` for a host that draws itself more often than the chat changes
    /// (each key typed in the message box): the chat's last picture, until
    /// the chat is notified, also by the host as it draws. An open HTML
    /// preview has the chat drawn each time, as its web page looks then
    /// whether something covers it.
    pub fn kept(view: &Entity<Self>, cx: &App) -> AnyElement {
        if preview_view::lock(&view.read(cx).previews).page_drawn {
            return view.clone().into_any_element();
        }
        let style = StyleRefinement::default().flex_1().min_h_0().size_full();
        view.clone().cached(style).into_any_element()
    }

    /// Whether a row draws something the clock changes: a running card's
    /// timer, or a rate-limit countdown that hasn't reached its reset.
    fn needs_tick(&self) -> bool {
        let now = self.clock_ms();
        self.transcript.rows.iter().any(|r| ticks(r, now))
    }

    /// Starts or stops the tick to match the rows (each tick asks again:
    /// a countdown that reached its reset needs no more).
    fn sync_ticker(&mut self, cx: &mut Context<Self>) {
        let needs = self.shown && self.needs_tick();
        if needs == self.ticker.is_some() {
            return;
        }
        self.ticker = needs.then(|| {
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                    let alive = this.update(cx, |this, cx| {
                        this.ticks += 1;
                        // A row scrolled out of the list shows the time
                        // when it is next drawn.
                        if this.tick_drawn {
                            cx.notify();
                        }
                        this.sync_ticker(cx);
                    });
                    if alive.is_err() {
                        break;
                    }
                }
            })
        });
    }

    /// Changes the level. Cards whose default follows the level forget
    /// their clicks when `expand_all` flips (`ThinkingBlock` / `ToolCall`
    /// re-apply `defaultOpen`).
    pub fn set_verbose(&mut self, level: Verbose, cx: &mut Context<Self>) {
        if level == self.opts.verbose {
            return;
        }
        let was = verbose::expand_all(self.opts.verbose);
        if verbose::expand_all(level) != was {
            self.opts.toggled.retain(|k| !Toggle::follows_level(k));
            if was {
                // `defaultOpen={expandAll || undefined}`: leaving ultra
                // verbose doesn't re-apply a Workflow / ProposeGoal card's
                // default, so it keeps the state it had.
                for (key, open, live) in self.live_cards() {
                    if open != live {
                        self.opts.toggled.insert(key);
                    }
                }
            }
        }
        self.opts.verbose = level;
        self.redraw(cx);
    }

    /// The Workflow / ProposeGoal cards on the list: key, open, and their
    /// default outside ultra-verbose.
    fn live_cards(&self) -> Vec<(String, bool, bool)> {
        let mut out = Vec::new();
        for r in &self.transcript.rows {
            let Row::Assistant(a) = r else { continue };
            for b in &a.blocks {
                match b {
                    AssistantBlock::Tool(t) => match &t.card {
                        Card::Workflow(w) => out.push((w.key.clone(), w.open, w.live_default)),
                        Card::Goal(g) => out.push((g.key.clone(), g.open, g.live_default)),
                        _ => {}
                    },
                    _ => continue,
                }
            }
        }
        out
    }

    /// `session.catchingUp` (U04b's switch lifecycle feeds it).
    pub fn set_catching_up(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.opts.catching_up != on {
            self.opts.catching_up = on;
            self.refresh(cx);
        }
    }

    /// Flips a card, fold or toggle ([`Toggle::key`]). The card's parts
    /// reset (React unmounts its body).
    pub fn toggle(&mut self, key: String, cx: &mut Context<Self>) {
        self.opts.toggled.retain(|k| !Toggle::is_part_of(k, &key));
        // A card's markdown, whose key is its fold's.
        if let Some(whole) = key.strip_prefix("fold:")
            && !self.opts.toggled.contains(&key)
            && self.md.state(&key).is_some()
        {
            self.list.pause_following_tail();
            self.md.takes_place_of(whole, &key, cx);
        }
        // A card the find bar's query matches is open for it (ToolCall.tsx's
        // `openedBySearch`): a click still closes it, and opens it again.
        if let Some(own_open) = self
            .call_card(&key)
            .filter(|c| c.search_hit)
            .map(|c| c.own_open)
        {
            let flip = match self.opts.search_closed.remove(&key) {
                Some(was_open) => was_open,
                None => {
                    self.opts.search_closed.insert(key.clone(), own_open);
                    own_open
                }
            };
            if flip && !self.opts.toggled.remove(&key) {
                self.opts.toggled.insert(key);
            }
            self.refresh(cx);
            return;
        }
        if !self.opts.toggled.remove(&key) {
            self.opts.toggled.insert(key);
        }
        self.refresh(cx);
    }

    /// The tool card of that toggle key, a subagent's too.
    fn call_card(&self, key: &str) -> Option<&CallCard> {
        let blocks = self.transcript.rows.iter().flat_map(|r| match r {
            Row::Assistant(a) => a.blocks.as_slice(),
            _ => &[],
        });
        for b in blocks {
            let AssistantBlock::Tool(t) = b else { continue };
            match &t.card {
                Card::Call(c) if c.key == key => return Some(c),
                Card::Task(task) => {
                    let inner = task.body.iter().flat_map(|b| &b.inner);
                    for m in inner {
                        let SubMessage::Assistant { blocks, .. } = m else {
                            continue;
                        };
                        for b in blocks {
                            if let SubBlock::Tool(c) = b
                                && c.key == key
                            {
                                return Some(c);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        None
    }

    /// Page Up, Page Down, Home and End scroll the transcript the focus is
    /// in, as they do a page's scroller (GF614).
    fn scroll_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.lightbox.is_none() && self.list.scroll_key(event, window) {
            self.pending_center = None;
            self.pending_find = None;
            self.older.release();
            self.older.scrolled();
            cx.stop_propagation();
            cx.notify();
        }
    }

    /// Scrolls to the bottom and follows the tail again.
    pub fn jump_to_latest(&mut self, cx: &mut Context<Self>) {
        self.pending_center = None;
        self.pending_find = None;
        self.older.release();
        self.list.set_follow_mode(FollowMode::Tail);
        cx.notify();
    }

    /// `jumpToMessageTop` (`MessageList.tsx:530`, a prompt's `onJumpTo`):
    /// puts the top of the prompt's turn at the top of the list, so the
    /// reply reads from its start. A turn (`groupTurns`' `<section>`)
    /// starts at its prompt's row: the pills before it belong to the
    /// message before. Stops following the tail (the list resumes it at
    /// the bottom); a prompt not on the list does nothing.
    pub fn jump_to_message(&mut self, uuid: &str, cx: &mut Context<Self>) {
        let Some(ix) = self
            .transcript
            .rows
            .iter()
            .position(|r| matches!(r, Row::User(u) if u.uuid == uuid))
        else {
            return;
        };
        self.pending_center = None;
        self.pending_find = None;
        self.older.release();
        self.list.scroll_to(ListOffset {
            item_ix: ix,
            offset_in_item: px(0.),
        });
        cx.notify();
    }

    /// The message uuid highlighted by in-session transcript search (U10b2).
    pub fn search_highlight(&self) -> Option<&str> {
        self.search_highlight.as_deref()
    }

    /// Sets or clears the highlighted message uuid for in-session transcript
    /// search (U10b2).
    pub fn set_search_highlight(&mut self, uuid: Option<String>, cx: &mut Context<Self>) {
        if self.search_highlight != uuid {
            self.search_highlight = uuid;
            cx.notify();
        }
    }

    /// Active inline find-in-transcript highlight state (U21p9), or `None`
    /// when the find bar is closed or the query is empty.
    pub fn find_highlight(&self) -> Option<&FindHighlight> {
        self.find_highlight.as_ref().map(|c| &c.spec)
    }

    /// Sets or clears inline find-in-transcript highlighting across all
    /// transcript rows (`HL_ALL` / `HL_CURRENT`, U21p9).
    pub fn set_find_highlight(&mut self, find: Option<FindHighlight>, cx: &mut Context<Self>) {
        if self.find_highlight.as_ref().map(|c| &c.spec) == find.as_ref() {
            return;
        }
        let next_query = find
            .as_ref()
            .filter(|f| !f.query.is_empty())
            .map(|f| (f.query.clone(), f.match_case));
        self.find_highlight = find.map(CompiledFind::new);
        if self.find_highlight.is_none() {
            self.md.clear_highlights(cx);
            self.pending_find = None;
        }
        let query_changed = self.opts.find_query != next_query;
        if query_changed {
            self.opts.find_query = next_query;
            self.refresh(cx);
            // A card the new query doesn't match opens for the next match.
            let mut closed = std::mem::take(&mut self.opts.search_closed);
            closed.retain(|k, _| self.call_card(k).is_some_and(|c| c.search_hit));
            self.opts.search_closed = closed;
        }
        cx.notify();
    }

    /// Inline find highlights currently applied to cached markdown block `key`
    /// (U21p9, for tests).
    pub fn painted_markdown_highlights(&self, key: &str) -> Option<&[(Range<usize>, bool)]> {
        self.md.highlights(key)
    }

    fn rendered_markdown_text(&self, key: &str, shown: &str, cx: &App) -> String {
        if let Some(state) = self.md.state(key) {
            state.read(cx).rendered_text().as_str().to_owned()
        } else {
            find_highlight::markdown_plain_text(shown)
        }
    }

    fn collect_md_section(&self, md: &MdText, out: &mut Vec<String>, cx: &App) {
        let (key, shown) = match &md.fold {
            Fold::Folded { shown, .. } => (format!("fold:{}", md.key), shown.as_ref()),
            _ => (md.key.clone(), md.text.as_ref()),
        };
        let rendered = if md.plain {
            shown.to_owned()
        } else {
            self.rendered_markdown_text(&key, shown, cx)
        };
        if !rendered.is_empty() {
            out.push(rendered);
        }
    }

    fn collect_json_view(j: &JsonView, out: &mut Vec<String>) {
        if let Some(tokens) = &j.tokens {
            let text: String = tokens.iter().map(|(t, _)| t.as_str()).collect();
            if !text.is_empty() {
                out.push(text);
            }
        }
    }

    fn collect_call_segments(&self, call: &CallCard, out: &mut Vec<String>, cx: &App) {
        if !call.title.is_empty() {
            out.push(call.title.clone());
        }
        if let Some(body) = &call.body {
            match &body.main {
                CallMain::Plan(md) | CallMain::Feedback(md) => {
                    self.collect_md_section(md, out, cx);
                }
                CallMain::Input {
                    text_fields,
                    has_rest_json,
                    json,
                    ..
                } => {
                    for f in text_fields {
                        if !f.text.is_empty() {
                            out.push(f.text.clone());
                        }
                    }
                    if *has_rest_json && !json.text.is_empty() {
                        out.push(json.text.to_string());
                    }
                }
            }
            if let Some(r) = &body.result
                && !r.text.text.is_empty()
            {
                out.push(r.text.text.to_string());
            }
        }
    }

    fn collect_card_segments(&self, card: &Card, out: &mut Vec<String>, cx: &App) {
        match card {
            Card::Call(call) => self.collect_call_segments(call, out, cx),
            Card::Task(task) => {
                if !task.agent.is_empty() {
                    out.push(task.agent.clone());
                }
                if let Some(body) = &task.body {
                    if let Some(p) = &body.prompt
                        && let Some(text) = &p.body
                        && !text.text.is_empty()
                    {
                        out.push(text.text.to_string());
                    }
                    if body.empty_note.is_none() {
                        for m in &body.inner {
                            match m {
                                SubMessage::User { text, .. } => {
                                    if !text.is_empty() {
                                        out.push(text.to_string());
                                    }
                                }
                                SubMessage::Assistant { blocks, .. } => {
                                    for b in blocks {
                                        match b {
                                            SubBlock::Text(md) => {
                                                self.collect_md_section(md, out, cx);
                                            }
                                            SubBlock::Thinking {
                                                open: true,
                                                body: ThinkingBody::Text(t),
                                                ..
                                            } => {
                                                if !t.is_empty() {
                                                    out.push(t.to_string());
                                                }
                                            }
                                            SubBlock::Thinking { .. } => {}
                                            SubBlock::Tool(call) => {
                                                self.collect_call_segments(call, out, cx);
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if let Some(r) = &body.returned
                        && let Some(ret) = &r.body
                        && !ret.text.text.is_empty()
                    {
                        out.push(ret.text.text.to_string());
                    }
                }
            }
            Card::Workflow(w) => {
                if !w.name.is_empty() {
                    out.push(w.name.clone());
                }
                if let Some(b) = &w.body {
                    if let Some(args) = &b.args
                        && let Some(j) = &args.body
                    {
                        Self::collect_json_view(j, out);
                    }
                    if let Some(raw) = &b.raw
                        && let Some(j) = &raw.body
                    {
                        Self::collect_json_view(j, out);
                    }
                    if let Some(script) = &b.script
                        && let Some(p) = &script.body
                        && !p.text.is_empty()
                    {
                        out.push(p.text.to_string());
                    }
                }
            }
            Card::Goal(g) => {
                if let Some(cond) = &g.condition
                    && !cond.is_empty()
                {
                    out.push(cond.clone());
                }
                if let Some(b) = &g.body
                    && let Some(cond) = &b.condition
                    && !cond.is_empty()
                {
                    out.push(cond.clone());
                }
            }
        }
    }

    /// Every visible searchable row in document order (U36c2t), whose
    /// `segments` match the exact texts and order in which [`TranscriptView`]
    /// paints find highlights and advances each row's `current_occurrence`.
    ///
    /// Collapsed content (closed reminder body, closed compaction summary,
    /// closed thinking, closed bash output, collapsed tool card bodies) is
    /// omitted until expanded; markdown blocks use their rendered text rather
    /// than raw markdown syntax.
    pub fn searchable_rows(&self, cx: &App) -> Vec<SearchableRow> {
        self.searched.set(self.searched.get() + 1);
        let mut out = Vec::new();
        for row in &self.transcript.rows {
            match row {
                Row::User(u) => {
                    let mut segments = Vec::new();
                    for (n, seg) in u.body.iter().enumerate() {
                        match seg {
                            UserSegment::Markdown {
                                text,
                                fold,
                                too_deep,
                            } => {
                                let (key, shown) = shown_block("u", &u.uuid, n, text, fold);
                                let s = if *too_deep {
                                    shown.to_string()
                                } else {
                                    self.rendered_markdown_text(&key, &shown, cx)
                                };
                                if !s.is_empty() {
                                    segments.push(s);
                                }
                            }
                            UserSegment::Plain { text } => {
                                if !text.is_empty() {
                                    segments.push(text.to_string());
                                }
                            }
                            UserSegment::Images { parts } => {
                                for p in parts {
                                    if let InlinePart::Text(t) = p
                                        && !t.is_empty()
                                    {
                                        segments.push(t.to_string());
                                    }
                                }
                            }
                            UserSegment::Bash {
                                command,
                                stdout,
                                stderr,
                                open,
                            } => {
                                if !command.is_empty() {
                                    segments.push(command.to_string());
                                }
                                if *open {
                                    if !stdout.is_empty() {
                                        segments.push(stdout.to_string());
                                    }
                                    if !stderr.is_empty() {
                                        segments.push(stderr.to_string());
                                    }
                                }
                            }
                        }
                    }
                    if !segments.is_empty() {
                        out.push(SearchableRow {
                            uuid: u.uuid.clone(),
                            role: "user",
                            segments,
                        });
                    }
                }
                Row::Assistant(a) => {
                    let mut segments = Vec::new();
                    for b in &a.blocks {
                        match b {
                            AssistantBlock::Text {
                                index,
                                text,
                                fold,
                                too_deep,
                                ..
                            } => {
                                let (key, shown) = shown_block("t", &a.uuid, *index, text, fold);
                                let s = if *too_deep {
                                    shown.to_string()
                                } else {
                                    self.rendered_markdown_text(&key, &shown, cx)
                                };
                                if !s.is_empty() {
                                    segments.push(s);
                                }
                            }
                            AssistantBlock::Thinking {
                                open: true,
                                body: ThinkingBody::Text(t),
                                ..
                            } => {
                                if !t.is_empty() {
                                    segments.push(t.to_string());
                                }
                            }
                            AssistantBlock::Thinking { .. } => {}
                            AssistantBlock::Tool(t) => {
                                self.collect_card_segments(&t.card, &mut segments, cx);
                            }
                        }
                    }
                    if !segments.is_empty() {
                        out.push(SearchableRow {
                            uuid: a.uuid.clone(),
                            role: "assistant",
                            segments,
                        });
                    }
                }
                Row::System(s) => {
                    let mut segments = Vec::new();
                    match &s.pill {
                        Pill::Plain { label, detail, .. }
                        | Pill::Reset { label, detail, .. }
                        | Pill::HookFailure { label, detail, .. }
                        | Pill::Refusal { label, detail, .. } => {
                            if !label.is_empty() {
                                segments.push(label.clone());
                            }
                            if let Some(d) = detail
                                && !d.is_empty()
                            {
                                segments.push(d.clone());
                            }
                        }
                        Pill::Compaction {
                            label,
                            stats,
                            detail,
                            summary,
                            expanded,
                            ..
                        } => {
                            if !label.is_empty() {
                                segments.push(label.clone());
                            }
                            if let Some(st) = stats
                                && !st.is_empty()
                            {
                                segments.push(st.clone());
                            }
                            if let Some(d) = detail
                                && !d.is_empty()
                            {
                                segments.push(d.clone());
                            }
                            if summary.is_some() {
                                segments.push(
                                    if *expanded {
                                        "hide summary"
                                    } else {
                                        "show summary"
                                    }
                                    .to_owned(),
                                );
                            }
                            if *expanded
                                && let Some(sum) = summary
                                && !sum.is_empty()
                            {
                                segments.push(sum.to_string());
                            }
                        }
                        Pill::RateLimit { headline, .. } => {
                            if !headline.is_empty() {
                                segments.push(headline.clone());
                            }
                        }
                        Pill::Reminder {
                            title,
                            body,
                            expanded,
                        } => {
                            if !title.is_empty() {
                                segments.push(title.to_string());
                            }
                            if *expanded && !body.is_empty() {
                                segments.push(body.to_string());
                            }
                        }
                    }
                    if !segments.is_empty() {
                        out.push(SearchableRow {
                            uuid: s.uuid.clone(),
                            role: "system",
                            segments,
                        });
                    }
                }
                Row::Older { .. } | Row::Beginning | Row::Working { .. } => {}
            }
        }
        out
    }

    /// Every inline find-in-transcript hit currently painted across the
    /// transcript's rows (U21p9, U36c2t), in document order.
    ///
    /// Returns an empty `Vec` when no find highlight is active, on a miss, or
    /// after Escape clears the find bar. Walks [`Self::searchable_rows`] so
    /// painted hits and the find bar's match count stay in exact lockstep.
    pub fn painted_find_hits(&self, cx: &App) -> Vec<PaintedFindHit> {
        let Some(find) = &self.find_highlight else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for row in self.searchable_rows(cx) {
            let mut row_occ = 0;
            for seg in &row.segments {
                find.collect_hits(&row.uuid, seg, &mut row_occ, &mut out);
            }
        }
        out
    }

    /// Renders `text` as a `StyledText` with inline find highlights (`HL_ALL` /
    /// `HL_CURRENT`) when find-in-transcript is active, advancing `row_occ`.
    fn find_styled_text(&self, row_uuid: &str, text: &str, row_occ: &mut usize) -> AnyElement {
        let ranges = self
            .find_highlight
            .as_ref()
            .map(|f| f.match_ranges(row_uuid, text, row_occ))
            .unwrap_or_default();
        Found::text(
            find_highlight::styled_text(text.to_owned(), &ranges),
            &ranges,
        )
    }

    /// [`Self::find_styled_text`] for a text that stands on its own, which
    /// the user can select (GF269), under `id`.
    fn find_selectable(
        &self,
        id: String,
        row_uuid: &str,
        text: &str,
        row_occ: &mut usize,
    ) -> PreWrapText {
        PreWrapText::new(text.to_owned())
            .break_words()
            .with_highlights(self.find_pre_wrap_highlights(row_uuid, text, row_occ))
            .selectable(SharedString::from(id))
    }

    /// Computes inline find highlight styles for `PreWrapText::with_highlights`.
    fn find_pre_wrap_highlights(
        &self,
        row_uuid: &str,
        text: &str,
        row_occ: &mut usize,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        self.find_highlight
            .as_ref()
            .map(|f| {
                f.match_ranges(row_uuid, text, row_occ)
                    .into_iter()
                    .map(|(r, is_current)| (r, find_highlight::styled_highlight(is_current)))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Renders a pill's one-line text with inline find highlights (`HL_ALL` /
    /// `HL_CURRENT`, U36c2u), matching `text` (after optional display `prefix`
    /// such as `"— "` or `"· "`), advancing `row_occ`, and recording the
    /// painted ranges under `key` for [`Self::pill_find_highlights`].
    pub(super) fn pill_find_styled_text(
        &mut self,
        key: &str,
        row_uuid: &str,
        prefix: &str,
        text: &str,
        row_occ: &mut usize,
    ) -> AnyElement {
        let shift = prefix.len();
        let ranges: Vec<(Range<usize>, bool)> = self
            .find_highlight
            .as_ref()
            .map(|f| {
                f.match_ranges(row_uuid, text, row_occ)
                    .into_iter()
                    .map(|(r, cur)| (r.start + shift..r.end + shift, cur))
                    .collect()
            })
            .unwrap_or_default();
        self.pill_find_highlights
            .insert(key.to_owned(), ranges.clone());
        let display = if prefix.is_empty() {
            text.to_owned()
        } else {
            format!("{prefix}{text}")
        };
        Found::text(find_highlight::styled_text(display, &ranges), &ranges)
    }

    /// Jumps to and highlights any transcript row (user, assistant, or system)
    /// matching `uuid` (U10b2 in-session `TranscriptSearch`). Returns `true`
    /// when a matching row was found.
    pub fn jump_to_row_uuid(&mut self, uuid: &str, cx: &mut Context<Self>) -> bool {
        let Some(ix) = self.transcript.rows.iter().position(|r| match r {
            Row::User(u) => u.uuid == uuid,
            Row::Assistant(a) => a.uuid == uuid,
            Row::System(s) => s.uuid == uuid,
            _ => false,
        }) else {
            return false;
        };
        self.pending_center = None;
        self.search_highlight = Some(uuid.to_owned());
        self.older.release();
        self.list.pause_following_tail();
        // Drawn already, in the list or stuck on top, it only moves for the
        // match ([`Self::find_hit`]).
        let stuck = self
            .pinned()
            .is_some_and(|(g, stuck)| stuck && (g.row..g.pills_end).contains(&ix));
        if !stuck && !self.row_visible(ix) {
            self.list.scroll_to(ListOffset {
                item_ix: ix,
                offset_in_item: px(0.),
            });
        }
        self.pending_find = Some(found::PendingFind::new());
        cx.notify();
        true
    }

    /// The rail's "Earlier in this session" → Open (`openTaskInTranscript`,
    /// U28a / U28a1): the Task card of that Agent tool-use id opens
    /// (TaskBlock.tsx:88-97, `setOpen(true)`: an open card stays open) and
    /// centers in the viewport (`scrollIntoView({ block: "center" })`),
    /// clamped within the list's scroll bounds. Stops following the tail as
    /// [`Self::jump_to_message`] does. A card not on the list (an older
    /// page, a level that hides it) does nothing, as no mounted `TaskBlock`
    /// hears the event; whether one was found.
    pub fn open_task(&mut self, tool_use_id: &str, cx: &mut Context<Self>) -> bool {
        let Some((old_ix, key, open)) = self.task_card(tool_use_id) else {
            return false;
        };
        self.keep_reading_place();
        let was_visible = self.row_visible(old_ix);
        self.list.pause_following_tail();
        if !open {
            self.toggle(key, cx);
        }
        // The rows after the toggle's rebuild (a delta may have landed).
        let Some((ix, _, _)) = self.task_card(tool_use_id) else {
            return false;
        };
        if !was_visible || ix != old_ix {
            self.list.scroll_to(ListOffset {
                item_ix: ix,
                offset_in_item: px(0.),
            });
        }
        self.center_gen = self.center_gen.wrapping_add(1);
        self.pending_find = None;
        self.pending_center = Some(PendingCenter {
            token: self.center_gen,
            tool_use_id: tool_use_id.to_owned(),
            passes_left: 2,
            last_top: None,
        });
        cx.notify();
        true
    }

    /// Whether row `ix` currently intersects the list's viewport.
    fn row_visible(&self, ix: usize) -> bool {
        let vp = self.list.viewport_bounds();
        if vp.size.height <= px(0.) {
            return false;
        }
        self.list
            .bounds_for_item(ix)
            .is_some_and(|b| b.bottom() > vp.top() && b.top() < vp.bottom())
    }

    /// The generation token if `tool_use_id` is currently waiting to be
    /// centered after its Task card's prepaint (U28a1).
    pub(super) fn centering_task_token(&self, tool_use_id: &str) -> Option<u64> {
        self.pending_center
            .as_ref()
            .filter(|p| p.tool_use_id == tool_use_id)
            .map(|p| p.token)
    }

    /// Applies the vertical scroll adjustment needed to center the probed
    /// Task card in the list viewport, clamping cleanly at the list's ends
    /// (U28a1).
    pub(super) fn center_task_bounds(
        &mut self,
        token: u64,
        card_bounds: Bounds<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let Some(pending) = self.pending_center.as_mut() else {
            return;
        };
        if pending.token != token {
            return;
        }
        let viewport = self.list.viewport_bounds();
        if viewport.size.height <= px(0.) {
            self.pending_center = None;
            return;
        }
        let delta = center_scroll_delta(
            f32::from(card_bounds.top()),
            f32::from(card_bounds.size.height),
            f32::from(viewport.top()),
            f32::from(viewport.size.height),
        );
        let current_top = self.list.logical_scroll_top();
        let at_top = current_top
            == ListOffset {
                item_ix: 0,
                offset_in_item: px(0.),
            };
        let at_bottom = self.list.is_scrolled_to_end() == Some(true);
        if delta.abs() <= 0.5
            || (delta < 0. && at_top)
            || (delta > 0. && at_bottom)
            || pending.last_top == Some(current_top)
            || pending.passes_left == 0
        {
            self.pending_center = None;
            return;
        }
        pending.last_top = Some(current_top);
        pending.passes_left -= 1;
        // Keep tail-following paused even when scrolling downward.
        self.list.pause_following_tail();
        self.list.scroll_by(px(delta));
        cx.notify();
    }

    /// The row, toggle key and open state of the Task card for
    /// `tool_use_id`.
    fn task_card(&self, tool_use_id: &str) -> Option<(usize, String, bool)> {
        self.transcript.rows.iter().enumerate().find_map(|(ix, r)| {
            let Row::Assistant(a) = r else { return None };
            a.blocks.iter().find_map(|b| match b {
                AssistantBlock::Tool(t) => match &t.card {
                    Card::Task(task) if task.tool_use_id == tool_use_id => {
                        Some((ix, task.key.clone(), task.open))
                    }
                    _ => None,
                },
                _ => None,
            })
        })
    }

    /// Reads the session again and splices the list where rows changed.
    ///
    /// A reply's text blocks are marked expanded while it streams, so it
    /// doesn't fold under the reader when it finishes ("Show less" folds
    /// it).
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let (tips, redraw) = self.refresh_rows(cx);
        self.drop_gone_actions();
        self.sync_spinner(tips, cx);
        if redraw {
            cx.notify();
        }
    }

    /// [`Self::refresh`]'s rows; whether the spinner's inputs and any
    /// view-only state (the session id, `pending_ask`) moved (U27, U22e3).
    fn refresh_rows(&mut self, cx: &mut Context<Self>) -> (bool, bool) {
        let mut updated = None;
        let mut seen = None;
        let (mut tips, mut redraw) = (false, false);
        let mut pending_ask = false;
        let (builder, opts, transcript) = (&mut self.builder, &mut self.opts, &mut self.transcript);
        let (spin, acts) = (&mut self.spin, &mut self.acts);
        let since = self.seen;
        self.source
            .read_since(&self.session_id, since, &mut |state, rev, changed| {
                seen = Some(rev);
                tips |= spin.observe(state);
                redraw |= acts.observe(&state.session_id);
                pending_ask = !state.pending_asks.is_empty();
                // Only the changed messages can have started streaming or a
                // live card (U05d: a delta doesn't walk the transcript).
                let scan = changed.messages(state.messages.len());
                for m in scan.iter().filter_map(|&i| state.messages.get(i)) {
                    if m.role != Role::Assistant {
                        continue;
                    }
                    // Not in a replay, which marks every reply (GF635). One
                    // still being written when the chat was opened has lost
                    // its mark.
                    let writing = || state.scope_message_id.values().any(|id| *id == m.uuid);
                    if !state.replaying && (m.streaming == Some(true) || writing()) {
                        for i in 0..m.blocks.len() {
                            opts.toggled.insert(Toggle::Fold(m.uuid.clone(), i).key());
                        }
                    }
                    // A Workflow / ProposeGoal card first seen running stays
                    // open when its result lands (`useState(!result)`).
                    for (i, b) in m.blocks.iter().enumerate() {
                        if let DisplayBlock::ToolUse {
                            name, result: None, ..
                        } = b
                            && matches!(
                                CardKind::of(name),
                                CardKind::Workflow | CardKind::ProposeGoal
                            )
                        {
                            let key = Toggle::Tool(m.uuid.clone(), i).key();
                            if !opts.opened_live.contains(&key) {
                                opts.opened_live.insert(key);
                            }
                        }
                    }
                }
                updated = Some(builder.update(transcript, state, opts, changed));
            });
        // Not found (no read): the next read starts over.
        self.seen = seen;
        self.rebuilds += 1;
        if self.pending_ask != pending_ask {
            self.pending_ask = pending_ask;
            redraw = true;
        }
        let old = match updated {
            // Only these rows changed, each in place under its key: no row
            // moved, so the pin and the lightbox (by uuid) hold (a prompt
            // in place has a new badge, U05y). A timer one of them started
            // starts the ticker; one that ended is the ticker's next check
            // (U05d).
            Some(Updated::Rows(rows)) => {
                if !rows.is_empty() {
                    for &r in &rows {
                        self.feed(r, cx);
                        self.list.remeasure_items(r..r + 1);
                    }
                    let now = self.clock_ms();
                    if self.ticker.is_none()
                        && rows.iter().any(|&r| ticks(&self.transcript.rows[r], now))
                    {
                        self.sync_ticker(cx);
                    }
                    cx.notify();
                }
                return (tips, redraw);
            }
            // Rows spliced in or out (U05w: an append, pills, the working
            // row) and replaced in place; the pin, the lightbox, the
            // anchor and the ticker look again, as after a build.
            Some(Updated::Spliced { rows, splices }) => {
                let net: isize = splices
                    .iter()
                    .map(|s| s.inserted as isize - s.removed as isize)
                    .sum();
                // The tail (the live ask) stays after the rows.
                let tail = self.tail_len();
                let before = self.transcript.rows.len() as isize - net;
                if self.list.item_count() as isize != before + tail as isize {
                    self.list.reset(self.transcript.rows.len() + tail, cx);
                } else {
                    for s in &splices {
                        self.list.splice(s.at..s.at + s.removed, s.inserted, cx);
                    }
                }
                for &r in &rows {
                    self.feed(r, cx);
                    self.list.remeasure_items(r..r + 1);
                }
                self.after_change(cx);
                return (tips, redraw);
            }
            Some(Updated::Built(old)) => old,
            None => std::mem::replace(
                &mut self.transcript,
                Transcript {
                    placeholder: Placeholder::Splash,
                    rows: Vec::new(),
                    last_user_uuid: String::new(),
                    replaying: false,
                },
            ),
        };
        self.hold_reading_place(&old.rows);
        self.splice(&old.rows, cx);
        self.after_change(cx);
        (tips, redraw)
    }

    /// After the rows moved: the lightbox closes when its prompt left, the
    /// pin and the ticker follow the rows, and a new latest prompt (after
    /// the replay) follows the tail again.
    fn after_change(&mut self, cx: &mut Context<Self>) {
        if !self.lightbox_still_shown() {
            self.lightbox = None;
        }
        self.note_head();
        self.pin = PinnedGroup::of(&self.transcript.rows);
        let pin_key = self.pin.map(|g| self.transcript.rows[g.row].key());
        if self.pin_focus_for != pin_key {
            self.pin_focus.clear();
            self.pin_focus_for = pin_key;
        }
        let t = &self.transcript;
        if !t.replaying && Some(&t.last_user_uuid) != self.anchored_user.as_ref() {
            // CC 2.1.354 (`shouldAnchorToLatestUser`): a finished `!`
            // command's output, as the newest prompt, leaves a reader who
            // scrolled up where they are (the uuid still counts as seen).
            let bash_io_only = t
                .rows
                .iter()
                .any(|r| matches!(r, Row::User(u) if u.uuid == t.last_user_uuid && u.bash_io_only));
            let anchor = should_anchor_to_latest_user(AnchorInput {
                bash_io_only,
                near_bottom: self.list.is_following_tail(),
                previously_anchored: self.anchored_user.as_ref().is_some_and(|u| !u.is_empty()),
            });
            if self.anchored_user.is_some() && anchor {
                self.pending_center = None;
                self.pending_find = None;
                self.older.release();
                self.list.set_follow_mode(FollowMode::Tail);
            }
            self.anchored_user = Some(t.last_user_uuid.clone());
        }
        self.sync_ticker(cx);
        cx.notify();
    }

    /// Feeds patched row `r`'s live markdown states their new text, as
    /// `assistant` renders a reply's text blocks, so a delta's parse runs
    /// before the frame that shows it ([`MarkdownCache::feed`], U05s).
    fn feed(&mut self, r: usize, cx: &mut Context<Self>) {
        let (rows, md) = (&self.transcript.rows, &mut self.md);
        let Some(Row::Assistant(m)) = rows.get(r) else {
            return;
        };
        for b in &m.blocks {
            if let AssistantBlock::Text {
                index,
                text,
                fold,
                too_deep: false,
                ..
            } = b
            {
                let (key, shown) = shown_block("t", &m.uuid, *index, text, fold);
                md.feed(&key, &shown, cx);
            }
        }
    }

    fn splice(&mut self, old: &[Row], cx: &App) {
        let (new, tail) = (&self.transcript.rows, self.tail_len());
        if self.list.item_count() != old.len() + tail {
            self.list.reset(new.len() + tail, cx);
            return;
        }
        let prefix = old.iter().zip(new).take_while(|(a, b)| a.same(b)).count();
        let suffix = old[prefix..]
            .iter()
            .rev()
            .zip(new[prefix..].iter().rev())
            .take_while(|(a, b)| a.same(b))
            .count();
        let old_range = prefix..old.len() - suffix;
        let count = new.len() - suffix - prefix;
        if old_range.is_empty() && count == 0 {
            return;
        }
        let same_keys = old_range.len() == count
            && old[old_range.clone()]
                .iter()
                .zip(&new[prefix..prefix + count])
                .all(|(a, b)| a.key() == b.key());
        if same_keys {
            self.list.remeasure_items(old_range);
        } else {
            self.list.splice(old_range, count, cx);
        }
    }

    /// `math`: `<Markdown math>`. A text with no `$$` and no `math` fence
    /// keeps the plain registration, so it parses once.
    #[allow(clippy::too_many_arguments)]
    fn markdown(
        &mut self,
        key: String,
        text: &Arc<str>,
        text_px: f32,
        (math, execute): (bool, bool),
        row_uuid: &str,
        row_occ: &mut usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let find = self.find_highlight.clone();
        let file_link = self.opts.file_link.clone();
        // U21p11a: the folder this row's links resolve against
        // (`linkCwdByMessage`, MessageList.tsx:704-705), a card's and a
        // subagent trail's markdown its row's.
        let agent_cwd = self.builder.link_cwd(row_uuid).map(str::to_owned);
        // U21p11 — the inline code that reads as a file of the workspace is
        // a link to the Files page (`InlineCode`, under `FileLinkProvider`).
        let base = file_link.as_ref().map(|fl| InlineLinkBase {
            workspace_id: fl.workspace_id.clone(),
            cwd: fl.cwd.clone(),
            agent_cwd: agent_cwd.clone(),
        });
        // Without a workspace nothing links, and a link to a file is plain
        // text (GF277).
        let drawn = base.clone().unwrap_or_else(InlineLinkBase::nowhere);
        self.a11y.set_links(Some(&drawn));
        if self.md.inline_links() != Some(&drawn) {
            let links = Some(drawn).map(|base| {
                let (weak, workspace_id) = (cx.entity().downgrade(), base.workspace_id.clone());
                let open: OpenLink = Arc::new(move |link: &InlineCodeLink, window, cx| {
                    let link = FilesLink {
                        workspace_id: workspace_id.clone(),
                        rel_path: link.rel_path.clone(),
                        href: link.href.clone(),
                    };
                    let _ = weak.update(cx, |this, cx| {
                        this.act(CardAction::OpenFiles(link), window, cx);
                    });
                });
                InlineLinks { base, open }
            });
            self.md.set_inline_links(links);
        }
        let route = LinkRoute {
            file_link,
            agent_cwd,
            inline: base,
        };
        let weak = cx.entity().downgrade();
        // U21p11f2b — the block's image cards (`MarkdownFilePreview`),
        // resolved against the row's folder, their state the view's.
        let previews = Arc::new(preview_view::Previews {
            base: route.inline.clone(),
            block: key.clone(),
            row: row_uuid.to_owned(),
            view: weak.clone(),
            store: self.previews.clone(),
            loader: self.image_loader.clone(),
            server: self.preview_server.clone(),
            colors: Colors::of(self.theme),
            text_px,
            leading: self.reply_leading(),
        });
        let frame = self.code_frame(&key, text_px, execute, cx);
        let el = self.md.element_with_plugins(
            &key,
            text,
            math,
            self.theme,
            text_px,
            find.as_ref().map(|f| (f, row_uuid, row_occ)),
            {
                let (weak, route) = (weak.clone(), route.clone());
                move |url, event, window, cx| {
                    if let Some(link) = route.href(url.as_str()) {
                        let _ = weak.update(cx, |this, cx| {
                            this.act(CardAction::OpenFiles(link), window, cx);
                        });
                        return;
                    }
                    // CC 2.1.296 / 2.1.332 — local file refs outside the
                    // workspace are never handed to the OS.
                    if crate::tool_text::is_local_file_ref(url.as_str()) {
                        return;
                    }
                    claudius_context_menu::on_link_click(url, event, window, cx);
                }
            },
            move |ext| {
                ext.plugin(preview_view::PreviewBlocks(previews.clone()))
                    .plugin(preview_view::PreviewInline(previews))
            },
            Some(frame),
            cx,
        );
        if let Some(ix) = self.drawing
            && self.md.unparsed(&key, cx)
        {
            self.unparsed.borrow_mut().insert(ix);
        }
        let el = match self
            .md
            .highlights(&key)
            .and_then(|h| h.iter().find(|h| h.1))
        {
            Some((range, _)) if self.pending_find.is_some() => {
                let range = range.clone();
                if let Some(state) = self.md.state(&key) {
                    let _ = state.update(cx, |s, cx| s.reveal_range(range, cx));
                }
                Found::markdown(el)
            }
            _ => el,
        };
        // I45: text markdown-rs panicked on shows as it is, and with the
        // note `MarkdownErrorBoundary` puts under it.
        let (el, shown) = if self.md.parse_failed(&key, cx) {
            let cap = self.md.prose_max_px(text_px, cx);
            let el = unformattable(el, text_px, cap, &Colors::of(self.theme));
            (el, Shown::Unformattable)
        } else {
            (el, Shown::Markdown { math })
        };
        let plan = self.a11y_now().then(|| self.a11y.get(&key, text, shown));
        let log = self.a11y_always.then(|| self.a11y_log.clone());
        // A link node's Click opens what a click on the link opens: the Files
        // page for a workspace file (U44's hrefs, U21p11's inline code).
        let block =
            block_a11y::block_a11y(&key, el, plan.clone()).on_link_click(move |url, window, cx| {
                if let Some(link) = route.node(url.as_str()) {
                    let _ = weak.update(cx, |this, cx| {
                        this.act(CardAction::OpenFiles(link), window, cx);
                    });
                    return;
                }
                if crate::tool_text::is_local_file_ref(url.as_str()) {
                    return;
                }
                link_click(url, window, cx);
            });
        block_a11y::logged(block, plan, log)
    }

    /// The shared [`FocusHandle`] for a control in the pinned prompt group
    /// (U22e2a2), or `None` outside it. The in-flow row and the sticky copy
    /// take the same handle (only one ever prepaints or paints, because the
    /// covered row is wrapped in [`ghost::ghost`]), so focus carries across
    /// stick and unstick.
    pub(super) fn pin_focus_handle(
        &mut self,
        key: impl Into<String>,
        cx: &mut Context<Self>,
    ) -> Option<FocusHandle> {
        if !self.in_pin {
            return None;
        }
        Some(
            self.pin_focus
                .entry(key.into())
                .or_insert_with(|| cx.focus_handle().tab_stop(true))
                .clone(),
        )
    }

    fn render_row(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.rows_built += 1;
        let Some(row) = self.transcript.rows.get(ix).cloned() else {
            return self.render_tail(ix);
        };
        self.tick_drawn |= ticks(&row, self.clock_ms());
        let c = Colors::of(self.theme);
        let (col, text) = self.chat_column(window);
        let key = row.key();
        let pinned = self.pin.filter(|g| (g.row..g.pills_end).contains(&ix));
        // Stuck, the copy over the list stands in for it (CSS moves the one
        // element), so the row keeps its place but doesn't show through.
        // (`render` reads the scroll top: the list is borrowed here.)
        let covered = pinned.is_some() && self.pin_stuck;
        let max_pin = window.viewport_size().height * 0.2;
        let hoverable = matches!(row, Row::User(_) | Row::Assistant(_));
        let highlighted = self
            .search_highlight
            .as_deref()
            .is_some_and(|u| match &row {
                Row::User(r) => r.uuid == u,
                Row::Assistant(r) => r.uuid == u,
                Row::System(r) => r.uuid == u,
                _ => false,
            });
        // The web has one prompt, and stuck it is the one on top: the copy
        // over the list carries the Article, the controls and the text
        // nodes, and this row only keeps its height (U22e2).
        let article = self.article(&row).filter(|_| !covered);
        self.covered = covered;
        self.in_pin = pinned.is_some() && !covered;
        self.drawing = Some(ix);
        self.unparsed.borrow_mut().remove(&ix);
        let body = match row {
            // The `<div>`s' texts (U22f4a, MessageList.tsx:636-645).
            Row::Older { loading } => {
                let text = if loading {
                    "Loading older messages…"
                } else {
                    "Scroll up for older messages"
                };
                div().child(self.text_a11y(
                    "note:older",
                    text,
                    TextShape::Text,
                    centered_note(&c, text, 1.0),
                ))
            }
            Row::Beginning => {
                let text = "Beginning of conversation";
                div().child(self.text_a11y(
                    "note:beginning",
                    text,
                    TextShape::Text,
                    centered_note(&c, text, 0.6),
                ))
            }
            Row::System(s) => self.system(&s, &c, cx).py(px(4.)),
            Row::User(u) if pinned.is_some() => div().child(
                thin_scroll_y(
                    SharedString::from(format!("pinned-flow-{}", u.uuid)),
                    div()
                        .max_h(max_pin)
                        .child(self.user(&u, &c, text, "u", cx).py(px(8.))),
                )
                .handle(self.pinned_scroll.clone())
                .bar_selector("pinned-flow-scrollbar"),
            ),
            Row::User(u) => self.user(&u, &c, text, "u", cx).py(px(8.)),
            Row::Assistant(m) => self.assistant(&m, &c, text, cx).py(px(8.)),
            Row::Working { disconnected } => self.working(&c, disconnected, cx).py(px(8.)),
        };
        self.in_pin = false;
        self.covered = false;
        self.drawing = None;
        // The pinned prompt's wrapper keeps its look in the flow too
        // (`bg-background/90 border-b`, 16 px out to the list's edges).
        let body = match pinned {
            Some(g) => div()
                .debug_selector(|| "pinned-flow".into())
                .when(covered, |d| d.opacity(0.))
                .bg(a(c.background, 90.))
                .mx(-self.side())
                .px(self.side())
                .when(ix == g.pills_end - 1, |d| {
                    d.border_b_1().border_color(h(c.border)).mb(px(8.))
                })
                .map(|d| match covered {
                    true => d.child(ghost::ghost(body)),
                    false => d.child(body),
                }),
            None => body,
        };
        let column = div()
            .mx_auto()
            .w_full()
            .max_w(col)
            .min_w_0()
            .overflow_x_hidden()
            .when(highlighted, |d| {
                d.debug_selector(|| "transcript-search-highlight".into())
                    .rounded(px(8.))
                    .bg(a(c.accent, 10.))
                    .border_1()
                    .border_color(a(c.accent, 40.))
                    .px(px(6.))
            });
        let id = SharedString::from(format!("row-{key}"));
        let place = self.reading_place_probe(ix);
        let row = div()
            .id(id.clone())
            .debug_selector(move || id.to_string())
            .when_some(article, |d, (name, time)| {
                d.role(AxRole::Article)
                    .aria_label(name)
                    .when_some(time, |d, t| d.aria_description(t))
            })
            .w_full()
            .px(self.side())
            .when(hoverable, |d| {
                d.on_hover(
                    cx.listener(move |this, on: &bool, _, cx| this.set_hovered(&key, *on, cx)),
                )
            })
            .child(column.child(body))
            .children(place)
            .a11y();
        // Stuck, the prompt is one element in the web's DOM: its buttons come
        // after the rows above its row and before the rows below, though the
        // copy is drawn over the list, so painted after all of them. The
        // first row from the pinned one on takes the place (U22e2a1).
        match self.pin.filter(|g| self.pin_stuck && ix >= g.row) {
            Some(_) => tab_anchor(&self.tab_slot, self.list.row(ix, row)).into_any_element(),
            None => self.list.row(ix, row).into_any_element(),
        }
    }

    /// The item after the rows ([`Self::set_tail`]): the host's view as it
    /// draws itself, its column and the gaps around it included (nothing
    /// while no ask waits). Below a stuck prompt it may be the first item
    /// painted from the pinned one on, so it can take the sticky copy's
    /// Tab place as a row does.
    fn render_tail(&self, ix: usize) -> AnyElement {
        let Some((tail, _)) = self
            .tail
            .as_ref()
            .filter(|_| ix == self.transcript.rows.len())
        else {
            return div().into_any_element();
        };
        let tail = self.list.row(ix, div().w_full().child(tail.clone()));
        match self.pin.filter(|_| self.pin_stuck) {
            Some(_) => tab_anchor(&self.tab_slot, tail).into_any_element(),
            None => tail.into_any_element(),
        }
    }

    /// A message row's Article (U22e): "You" or "Claude", with its time as
    /// the description, as the bubble's stamp names it (`aria-label={`Sent
    /// ${stamp.full}`}`, UserMessage.tsx:186, AssistantMessage.tsx:129).
    /// The React rows are `<div data-message-role>` (MessageList.tsx:674-677);
    /// the role is the native list's, so VoiceOver reads who said what.
    fn article(&self, row: &Row) -> Option<(&'static str, Option<String>)> {
        let (name, at) = match row {
            Row::User(u) => ("You", u.created_at),
            Row::Assistant(m) => ("Claude", m.created_at),
            _ => return None,
        };
        let time = at
            .and_then(|t| message_full_stamp_with(t, &self.opts.clock))
            .map(|t| format!("Sent {t}"));
        Some((name, time))
    }

    /// The pinned prompt stuck to the top of the list (`sticky top-0 z-10
    /// max-h-[20vh] overflow-y-auto border-b bg-background/90 shadow`), with
    /// its pills, while its turn shows below.
    fn sticky_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (g, stuck) = self.pinned()?;
        self.pin_stuck = stuck;
        if !stuck {
            return None;
        }
        let c = Colors::of(self.theme);
        let (col, text) = self.chat_column(window);
        let rows: Vec<Row> = self.transcript.rows[g.row..g.pills_end].to_vec();
        let now = self.clock_ms();
        self.tick_drawn |= rows.iter().any(|r| ticks(r, now));
        let mut inner = div().flex().flex_col().py(px(8.));
        let mut key = String::new();
        self.in_pin = true;
        for r in &rows {
            match r {
                Row::User(u) => {
                    key = r.key();
                    // Stuck, this copy is the prompt: it takes the row's
                    // Article, which the covered row gives up (U22e2).
                    let article = self.article(r);
                    inner = inner.child(
                        div()
                            .id(SharedString::from(format!("sticky-{key}")))
                            .when_some(article, |d, (name, time)| {
                                d.role(AxRole::Article)
                                    .aria_label(name)
                                    .when_some(time, |d, t| d.aria_description(t))
                            })
                            .child(self.user(u, &c, text, "pin", cx))
                            .a11y(),
                    );
                }
                Row::System(s) => inner = inner.child(self.system(s, &c, cx).py(px(4.))),
                _ => {}
            }
        }
        self.in_pin = false;
        let max_pin = window.viewport_size().height * 0.2;
        let body = div().max_h(max_pin - px(1.)).px(self.side()).child(inner);
        let copy = div()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .px(self.side())
            .on_children_prepainted({
                // What Tab scrolls into view keeps clear of it (GF614).
                let covered = self.list.covered();
                move |boxes, _, _| {
                    covered.set(boxes.first().map_or(px(0.), |b| b.size.height));
                }
            })
            .child(
                div()
                    .id("sticky-prompt-hover")
                    .debug_selector(|| "sticky-prompt".into())
                    .mx_auto()
                    .w_full()
                    .max_w(col + self.side() * 2.)
                    .border_b_1()
                    .border_color(h(c.border))
                    .bg(a(c.background, 90.))
                    .shadow(vec![BoxShadow {
                        color: Hsla {
                            a: 0.04,
                            ..gpui_kit::black()
                        },
                        offset: point(px(0.), px(2.)),
                        blur_radius: px(4.),
                        spread_radius: px(0.),
                        inset: false,
                    }])
                    .on_hover(
                        cx.listener(move |this, on: &bool, _, cx| this.set_hovered(&key, *on, cx)),
                    )
                    .child(
                        thin_scroll_y("sticky-prompt", body)
                            .bar_selector("sticky-prompt-scrollbar"),
                    ),
            );
        // Painted over the list, ordered where its row is (U22e2a1).
        Some(at_tab_anchor(&self.tab_slot, copy).into_any_element())
    }

    /// `formatMessageTime(createdAt)`: `shortWithSeconds` at ultra-verbose,
    /// else `short`; it always shows with `showMessageTimestamps` or at
    /// ultra-verbose (`UserMessage.tsx:90-92`, `AssistantMessage.tsx:83-85`).
    pub fn stamp(&self, at: Option<f64>) -> Option<Stamp> {
        let ultra = self.opts.verbose == Verbose::UltraVerbose;
        let at = at?;
        Some(Stamp {
            text: message_stamp_with(at, self.clock_ms(), ultra, &self.opts.clock)?,
            full: message_full_stamp_with(at, &self.opts.clock)?,
            always: self.opts.show_timestamps || ultra,
        })
    }

    /// A stamp's element: 60% when it always shows, else hidden (keeping
    /// its place) until its row is hovered. The selector says which
    /// (`{selector}` or `{selector}-hidden`).
    fn stamp_el(&self, row_key: &str, s: Stamp, selector: &'static str) -> Stateful<Div> {
        let shown = s.always || self.hovered.as_deref() == Some(row_key);
        let opacity = match (s.always, shown) {
            (true, _) => 0.6,
            (false, true) => 1.0,
            (false, false) => 0.0,
        };
        div()
            .id(SharedString::from(format!("{selector}-{row_key}")))
            .debug_selector(move || {
                if shown {
                    selector.to_owned()
                } else {
                    format!("{selector}-hidden")
                }
            })
            .font_family(fonts::MONO)
            .text_size(px(10.))
            .line_height(px(14.))
            .opacity(opacity)
            .tooltip(tip(s.full))
            .child(s.text)
    }

    /// `UserMessage`; `kind` keys its markdown states ("u", or "pin" for
    /// the sticky copy, which parses its own).
    fn user(
        &mut self,
        u: &UserRow,
        c: &Colors,
        text: f32,
        kind: &'static str,
        cx: &mut Context<Self>,
    ) -> Div {
        // `UserMessage.tsx:113-123`: the bubble is `onJumpTo`'s target
        // (`cursor-pointer hover:border-accent/40`, "Scroll to this
        // message"), skipped while text is selected so selecting to copy
        // doesn't scroll. The sticky copy jumps to the same row.
        let jump_uuid = u.uuid.clone();
        let mut bubble = div()
            .id(SharedString::from(format!("bubble-{kind}-{}", u.uuid)))
            .debug_selector(move || {
                if kind == "pin" {
                    "sticky-bubble".into()
                } else {
                    "user-bubble".into()
                }
            })
            .max_w(relative(0.8))
            .min_w_0()
            .rounded(px(16.))
            .border_1()
            .border_color(h(c.border))
            .cursor_pointer()
            .hover(|s| s.border_color(a(c.accent, 40.)))
            .tooltip(tip(if u.pending {
                "Sending…"
            } else {
                "Scroll to this message"
            }
            .to_owned()))
            .on_click(cx.listener(move |this, _, window, cx| {
                if gpui_kit::base::TextSelection::selected_text(window, cx).is_empty() {
                    this.jump_to_message(&jump_uuid, cx);
                }
            }))
            .bg(h(c.panel_2))
            .px(px(16.))
            .py(px(8.))
            .text_size(px(text))
            .line_height(px(self.prompt_leading()))
            .text_color(h(c.foreground))
            .flex()
            .flex_col()
            .when(u.pending, |d| d.opacity(0.5));
        if u.goal_badge || u.suggested_badge {
            // UserMessage.tsx:134-151: the text in the DOM's case (CSS
            // draws it upper case), its `title` the description (U22f4a,
            // U22f4c) and a tooltip.
            let (name, drawn, text, title, color) = if u.goal_badge {
                ("Target", "GOAL", "Goal", GOAL_BADGE_TITLE, h(c.accent))
            } else {
                (
                    "Sparkles",
                    "SUGGESTED",
                    "Suggested",
                    SUGGESTED_BADGE_TITLE,
                    h(c.muted),
                )
            };
            let label = self.titled_a11y(&format!("user:{}/badge", u.uuid), text, title, drawn);
            bubble = bubble.child(
                text_px(div(), 10., 14.)
                    .id(SharedString::from(format!("badge-{kind}-{}", u.uuid)))
                    .debug_selector(move || {
                        if text == "Goal" {
                            "user-message-goal-badge".into()
                        } else {
                            "user-message-suggested-badge".into()
                        }
                    })
                    .mb(px(4.))
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(4.))
                    .text_color(color)
                    .children(icon(name, 12., color))
                    .child(label)
                    .tooltip(tip(title.into())),
            );
        }
        if let Some(peer) = &u.peer {
            bubble = bubble.child(self.peer_header(u, peer, kind, c, cx));
        }
        let mut row_occ = 0usize;
        for (n, seg) in u.body.iter().enumerate() {
            let el = match seg {
                UserSegment::Markdown {
                    text: t,
                    fold,
                    too_deep,
                } => self.folded_text(
                    &u.uuid,
                    n,
                    kind,
                    t,
                    fold,
                    (*too_deep, false),
                    text,
                    &mut row_occ,
                    c,
                    cx,
                ),
                UserSegment::Plain { text: t } => div()
                    .whitespace_normal()
                    .child(self.find_selectable(
                        format!("user-text:{}:{n}", u.uuid),
                        &u.uuid,
                        t,
                        &mut row_occ,
                    ))
                    .into_any_element(),
                UserSegment::Images { parts } => {
                    self.images(&u.uuid, n, parts, &mut row_occ, c, cx)
                }
                UserSegment::Bash {
                    command,
                    stdout,
                    stderr,
                    open,
                } => self.bash(
                    &u.uuid,
                    n,
                    command,
                    stdout,
                    stderr,
                    *open,
                    &mut row_occ,
                    c,
                    cx,
                ),
            };
            bubble = bubble.child(el);
        }
        if u.footer {
            bubble = bubble.child(self.footer(u, c, kind, cx));
        }
        div()
            .debug_selector(|| "user-row".into())
            .flex()
            .justify_end()
            .child(bubble)
    }

    #[allow(clippy::too_many_arguments)]
    fn bash(
        &mut self,
        uuid: &str,
        n: usize,
        command: &str,
        stdout: &str,
        stderr: &str,
        open: bool,
        row_occ: &mut usize,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = Toggle::Bash(uuid.to_owned(), n).key();
        let a11y_key = key.clone();
        let amber = step("amber-500");
        let mono = |d: Div| {
            text_px(d, 12., 18.)
                .font_family(fonts::MONO)
                .whitespace_normal()
        };
        let cmd_ranges: Vec<_> = self
            .find_highlight
            .as_ref()
            .map(|f| {
                f.match_ranges(uuid, command, row_occ)
                    .into_iter()
                    .map(|(r, cur)| ((r.start + 2)..(r.end + 2), cur))
                    .collect()
            })
            .unwrap_or_default();
        let cmd_text = PreWrapText::new(format!("$ {command}"))
            .break_words()
            .with_highlights(
                (cmd_ranges.into_iter())
                    .map(|(r, cur)| (r, find_highlight::styled_highlight(cur)))
                    .collect(),
            )
            .selectable(SharedString::from(format!("{key}/command")));
        let stdout_hl = if open && !stdout.is_empty() {
            self.find_pre_wrap_highlights(uuid, stdout, row_occ)
        } else {
            Vec::new()
        };
        let stderr_hl = if open && !stderr.is_empty() {
            self.find_pre_wrap_highlights(uuid, stderr, row_occ)
        } else {
            Vec::new()
        };
        let header_focus = self.pin_focus_handle(format!("bash:{uuid}:{n}"), cx);
        let output_focus = (open && !(stdout.is_empty() && stderr.is_empty()))
            .then(|| self.pin_focus_handle(format!("bash-output:{uuid}:{n}"), cx))
            .flatten();
        div()
            .debug_selector(|| "bash-block".into())
            .my(px(4.))
            .overflow_hidden()
            .rounded(px(8.))
            .border_1()
            .border_color(a(amber, 30.))
            .bg(a(hex(code::CODE_BLOCK_BACKGROUND), 40.))
            .flex()
            .flex_col()
            .child(
                mono(div())
                    .id(SharedString::from(format!("bash-{uuid}-{n}")))
                    .debug_selector(|| "bash-header".into())
                    // UserMessage.tsx:359-370: a button named by its
                    // `$ command`, its `title` the description.
                    .pressable(AxRole::Button, format!("$ {command}"), c.accent)
                    .when_some(header_focus, |d, f| d.track_focus(&f))
                    .aria_description(if open {
                        "Collapse output"
                    } else {
                        "Expand output"
                    })
                    .tooltip(tip(if open {
                        "Collapse output"
                    } else {
                        "Expand output"
                    }
                    .into()))
                    .disclosure(open)
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(8.))
                    .py(px(4.))
                    .rounded_t(inner_radius(px(8.), px(1.)))
                    .when(!open, |d| d.rounded_b(inner_radius(px(8.), px(1.))))
                    .border_b_1()
                    .border_color(a(amber, 20.))
                    .bg(a(amber, 5.))
                    .text_color(h(step("amber-300")))
                    .children(icon("Terminal", 12., h(step("amber-300"))))
                    .on_click(cx.listener(move |this, ev, window, cx| {
                        // `stopPropagation`: not the bubble's jump.
                        cx.stop_propagation();
                        if !dragged(ev, window, cx) {
                            this.toggle(key.clone(), cx)
                        }
                    }))
                    .child(
                        div()
                            .debug_selector(|| "bash-command".into())
                            .min_w_0()
                            .child(cmd_text),
                    )
                    .a11y(),
            )
            .when(open, |d| {
                let empty = stdout.is_empty() && stderr.is_empty();
                // UserMessage.tsx:371-387: stdout and stderr are each a
                // `<pre>`, "(no output)" a text (U22f4).
                let k = |part: &str| format!("{a11y_key}/{part}");
                if empty {
                    return d.child(
                        div().px(px(8.)).py(px(4.)).child(
                            self.text_a11y(
                                &k("empty"),
                                "(no output)",
                                TextShape::Text,
                                mono(div())
                                    .italic()
                                    .text_color(h(c.muted))
                                    .child("(no output)"),
                            ),
                        ),
                    );
                }
                // `max-h-80 overflow-auto px-2 py-1.5 scroll-thin`
                // (UserMessage.tsx:372). `PreWrapText` keeps an unbreakable
                // run whole so the box scrolls sideways.
                let body = div()
                    .debug_selector(|| "bash-output".into())
                    .max_h(px(BASH_OUTPUT_MAX_H))
                    .px(px(8.))
                    .py(px(6.))
                    .flex()
                    .flex_col()
                    .items_start()
                    .when(!stdout.is_empty(), |d| {
                        let text = self
                            .pre_wrap_text(&k("stdout"), stdout)
                            .with_highlights(stdout_hl);
                        d.child(
                            self.text_a11y(
                                &k("stdout"),
                                stdout,
                                TextShape::Pre,
                                text_px(div(), 12., 18.)
                                    .debug_selector(|| "bash-stdout".into())
                                    .font_family(fonts::MONO)
                                    .flex_none()
                                    .min_w_full()
                                    .text_color(h(c.foreground))
                                    .child(text),
                            ),
                        )
                    })
                    .when(!stderr.is_empty(), |d| {
                        let text = self
                            .pre_wrap_text(&k("stderr"), stderr)
                            .with_highlights(stderr_hl);
                        d.child(
                            self.text_a11y(
                                &k("stderr"),
                                stderr,
                                TextShape::Pre,
                                text_px(div(), 12., 18.)
                                    .debug_selector(|| "bash-stderr".into())
                                    .font_family(fonts::MONO)
                                    .flex_none()
                                    .min_w_full()
                                    .text_color(h(step("red-400")))
                                    .child(text),
                            ),
                        )
                    });
                d.child(key_scroll_with_focus(
                    thin_scroll(SharedString::from(format!("bash-output-{uuid}-{n}")), body)
                        .bar_selector("bash-output-scrollbar")
                        // The box's last child: its thumbs, at the ends of
                        // their tracks, are cut on the `overflow-hidden
                        // rounded-lg border` box's bottom curve, as Chromium
                        // clips them (UserMessage.tsx:355-357, U21c2z1).
                        .clip_to(8., 1.),
                    c.accent,
                    output_focus,
                ))
            })
            .into_any_element()
    }

    /// `InlineUserText`'s image branch (`UserMessage.tsx:255-305`): text runs
    /// and 48 px thumbnails with their `#N` caption, in a wrapping line. A
    /// thumbnail's click opens the lightbox (U05h, [`lightbox`]).
    fn images(
        &mut self,
        uuid: &str,
        n: usize,
        parts: &[InlinePart],
        row_occ: &mut usize,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut line = div()
            .debug_selector(|| "user-images".into())
            .flex()
            .flex_wrap()
            .items_center();
        // UserMessage.tsx:262-299: each text run and each `#N` caption is
        // static text (U22f4); the thumbnail is the button.
        let a11y_key = |k: usize, part: &str| format!("images:{uuid}:{n}:{k}{part}");
        for (k, part) in parts.iter().enumerate() {
            line = line.child(match part {
                InlinePart::Text(t) => {
                    let styled = self.find_styled_text(uuid, t, row_occ);
                    self.text_a11y(
                        &a11y_key(k, ""),
                        t,
                        TextShape::Text,
                        div().whitespace_normal().child(styled),
                    )
                }
                InlinePart::Image(thumb) => {
                    let image = self.thumb_image(thumb, cx);
                    let muted = h(c.muted);
                    let broken = move || {
                        div()
                            .debug_selector(|| "user-thumb-broken".into())
                            .size_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .children(icon("ImageIcon", 20., muted))
                            .into_any_element()
                    };
                    let ord = claudius_core::js_num(thumb.ordinal).to_string();
                    let (zoom_uuid, zoom) = (uuid.to_owned(), thumb.clone());
                    let focus = self.pin_focus_handle(format!("thumb:{uuid}:{n}:{k}"), cx);
                    div()
                        .debug_selector(|| "user-thumb".into())
                        .mx(px(4.))
                        .flex()
                        .flex_col()
                        .items_center()
                        .child(
                            div()
                                .id(SharedString::from(format!("thumb-{uuid}-{n}-{k}")))
                                .debug_selector(|| "user-thumb-button".into())
                                // UserMessage.tsx:273-285: a button named by
                                // its image's `alt`, its `title` the
                                // description.
                                // The image covers it: the toolkit's outer
                                // ring (`focus-visible:ring-2`, :280).
                                .pressable(
                                    AxRole::Button,
                                    format!("Image #{ord}"),
                                    Ring::from(c.accent).outer(),
                                )
                                .when_some(focus, |d, f| d.track_focus(&f))
                                .aria_description(format!("Click to zoom \u{b7} Image #{ord}"))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.open_lightbox(&zoom_uuid, zoom.clone(), cx);
                                    this.focus_lightbox(window, cx);
                                }))
                                .relative()
                                .size(px(48.))
                                .overflow_hidden()
                                .rounded(px(6.))
                                .border_1()
                                .border_color(h(c.border))
                                // UserMessage.tsx:279.
                                .tooltip(tip(format!("Click to zoom \u{b7} Image #{ord}")))
                                .child(match image {
                                    Some(image) => image
                                        .img()
                                        .debug_selector(|| "user-thumb-image".into())
                                        .size_full()
                                        .rounded(inner_radius(px(6.), px(1.)))
                                        .object_fit(ObjectFit::Cover)
                                        .with_fallback(broken)
                                        .into_any_element(),
                                    None => broken(),
                                })
                                // `hover:brightness-110`, as a light veil.
                                .child(
                                    div()
                                        .absolute()
                                        .inset_0()
                                        .rounded(inner_radius(px(6.), px(1.)))
                                        .hover(|d| d.bg(gpui_kit::white().opacity(0.1))),
                                )
                                .a11y(),
                        )
                        .child(
                            self.text_a11y(
                                &a11y_key(k, "/caption"),
                                &format!("#{ord}"),
                                TextShape::Text,
                                div()
                                    .mt(px(2.))
                                    .font_family(fonts::MONO)
                                    .text_size(px(9.))
                                    .line_height(px(12.))
                                    .text_color(h(c.muted))
                                    .child(format!("#{ord}")),
                            ),
                        )
                        .into_any_element()
                }
            });
        }
        line.into_any_element()
    }

    /// A markdown block, folded behind "Show more" past the fold size.
    /// `PlainMarkdownFallback`: `shown`, the part of the raw text `full`
    /// that shows, plain with the depth or cost note.
    #[allow(clippy::too_many_arguments)]
    fn plain_markdown(
        &mut self,
        key: &str,
        (full, shown): (&str, &Arc<str>),
        text: f32,
        uuid: &str,
        row_occ: &mut usize,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let highlights = self.find_pre_wrap_highlights(uuid, shown, row_occ);
        // `whitespace-pre-wrap break-words` (Markdown.tsx:391): a run
        // too long for the bubble breaks at its edge (U36c2n).
        let styled = tab_text(shown.to_string())
            .with_highlights(highlights)
            .break_words();
        self.plain_fallbacks
            .insert(format!("plain:{key}"), styled.layout().clone());
        let (note, shown_kind) = if crate::prepass::is_markdown_too_deep(full) {
            (TOO_DEEP_NOTE, Shown::TooDeep)
        } else {
            (TOO_COSTLY_NOTE, Shown::TooCostly)
        };
        let cap = self.md.prose_max_px(text, cx);
        let el = plain_fallback(styled, note, text, cap, c);
        self.with_a11y(&format!("plain:{key}"), shown, shown_kind, el)
    }

    /// `(too_deep, math)`: plain text with the note, or `<Markdown math>`.
    #[allow(clippy::too_many_arguments)]
    fn folded_text(
        &mut self,
        uuid: &str,
        index: usize,
        kind: &str,
        full: &Arc<str>,
        fold: &Fold,
        (too_deep, math): (bool, bool),
        text: f32,
        row_occ: &mut usize,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (key, shown) = shown_block(kind, uuid, index, full, fold);
        let button = match fold {
            Fold::Whole => None,
            Fold::Expanded => Some("Show less".to_owned()),
            Fold::Folded { hidden_bytes, .. } => Some(format!("Show more ({})", kb(*hidden_bytes))),
        };
        let md = if too_deep {
            self.plain_markdown(&key, (full, &shown), text, uuid, row_occ, c, cx)
        } else {
            // `allowExecute` (UserMessage.tsx:317): only a reply's.
            self.markdown(key, &shown, text, (math, kind == "t"), uuid, row_occ, cx)
        };
        let Some(label) = button else {
            return md;
        };
        let toggle = Toggle::Fold(uuid.to_owned(), index).key();
        let whole = format!("{kind}:{uuid}:{index}");
        let expanded = matches!(fold, Fold::Expanded);
        let focus = self.pin_focus_handle(format!("fold:{uuid}:{index}"), cx);
        div()
            .flex()
            .flex_col()
            .child(md)
            .child(
                div().flex().child(
                    text_px(div(), 11., 16.)
                        .id(SharedString::from(format!("fold-{uuid}-{index}")))
                        // A native fold (U00a, no React counterpart): a
                        // button named by its text, `expanded` while the
                        // whole text shows.
                        .pressable(AxRole::Button, label.clone(), c.accent)
                        .when_some(focus, |d, f| d.track_focus(&f))
                        .disclosure(expanded)
                        .debug_selector(move || {
                            if matches!(label.as_str(), "Show less") {
                                "fold-less".into()
                            } else {
                                "fold-more".into()
                            }
                        })
                        .mt(px(4.))
                        .px(px(8.))
                        .py(px(2.))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(h(c.border))
                        .bg(h(c.panel_2))
                        .text_color(h(c.muted))
                        .hover(|s| s.text_color(h(c.foreground)))
                        .child(match fold {
                            Fold::Folded { hidden_bytes, .. } => {
                                format!("Show more ({})", kb(*hidden_bytes))
                            }
                            _ => "Show less".to_owned(),
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            // A prompt's fold isn't its bubble's jump.
                            cx.stop_propagation();
                            if !expanded {
                                // The rest opens under the reader's line, at
                                // the end of the chat too.
                                this.list.pause_following_tail();
                                this.md.takes_place_of(&whole, &format!("fold:{whole}"), cx);
                            }
                            this.toggle(toggle.clone(), cx)
                        }))
                        .a11y(),
                ),
            )
            .into_any_element()
    }

    fn assistant(
        &mut self,
        m: &AssistantRow,
        c: &Colors,
        text: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let amber = step("amber-500");
        let red = step("red-500");
        let badge = |label: AnyElement, border: Hsla, bg: Hsla, fg: Hsla| {
            text_px(div(), 10., 14.)
                .rounded(px(6.))
                .border_1()
                .border_color(border)
                .bg(bg)
                .px(px(6.))
                .py(px(2.))
                .text_color(fg)
                .child(label)
        };
        // The header's texts (U22f4a), each badge's described by its
        // `title` (U22f4c). "Claude" names the row's Article (U22e).
        let hk = |part: &str| format!("head:{}/{part}", m.uuid);
        let streaming = m.streaming_live.then(|| {
            self.text_a11y(
                &hk("streaming"),
                STREAMING_LABEL,
                TextShape::Text,
                STREAMING_LABEL,
            )
        });
        let aborted = m
            .aborted
            .then(|| self.titled_a11y(&hk("aborted"), ABORTED_BADGE, ABORTED_TITLE, ABORTED_BADGE));
        let error = m.error_label.clone().map(|label| {
            let title = m.error_title.clone().unwrap_or_default();
            let text = self.titled_a11y(&hk("error"), &label, &title, label.clone());
            (text, title)
        });
        // The accent dot pulses while the reply streams (`streamingLive ?
        // "animate-pulse"`, AssistantMessage.tsx:96), on the view's one
        // frame timer (U27a1a): with the working row's spinner under it
        // for the whole turn, the two cost what one does.
        let dot = div()
            .debug_selector(|| "assistant-dot".into())
            .size(px(6.))
            .rounded_full()
            .bg(h(c.accent));
        let dot = if m.streaming_live {
            card_view::pulsing(dot, format!("pulse-head-{}", m.uuid), "assistant-dot-pulse")
                .into_any_element()
        } else {
            dot.into_any_element()
        };
        // Its `mb-1` collapses with a leading block's margin: the column
        // below puts the space (U21p11j, [`block_flow`]).
        let header = text_px(div(), 11., 16.)
            .debug_selector(|| "assistant-header".into())
            .flex()
            .items_center()
            .gap(px(8.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(h(c.muted))
            .child(dot)
            .child("Claude")
            .when_some(streaming, |d, text| {
                d.child(
                    div()
                        .debug_selector(|| "streaming-label".into())
                        .text_size(px(10.))
                        .opacity(0.6)
                        .child(text),
                )
            })
            .when_some(aborted, |d, text| {
                // AssistantMessage.tsx:105-113.
                d.child(
                    badge(text, a(amber, 30.), a(amber, 10.), h(step("amber-300")))
                        .id(SharedString::from(format!("aborted-{}", m.uuid)))
                        .debug_selector(|| "assistant-aborted-badge".into())
                        .tooltip(tip(ABORTED_TITLE.into())),
                )
            })
            .when_some(error, |d, (text, title)| {
                // AssistantMessage.tsx:116-123, its `title` a tooltip too.
                d.child(
                    badge(text, a(red, 40.), a(red, 10.), h(step("red-300")))
                        .id(SharedString::from(format!("error-{}", m.uuid)))
                        .debug_selector(|| "assistant-error-badge".into())
                        .tooltip(tip(title)),
                )
            })
            .when_some(self.stamp(m.created_at), |d, stamp| {
                let row_key = format!("m:{}", m.uuid);
                d.child(
                    div()
                        .ml_auto()
                        .font_weight(FontWeight::NORMAL)
                        .child(self.stamp_el(&row_key, stamp, "assistant-stamp")),
                )
            });
        // `space-y-1`, its blocks' margins collapsed (U21p11j).
        let mut body = div()
            .debug_selector(|| "assistant-column".into())
            .flex()
            .flex_col()
            .text_size(px(text))
            .line_height(px(self.reply_leading()))
            .text_color(h(c.foreground))
            .when(m.error_label.is_some(), |d| {
                d.rounded(px(6.))
                    .border_l_2()
                    .border_color(a(red, 50.))
                    .bg(a(red, 5.))
                    .pl(px(12.))
            });
        let mut row_occ = 0usize;
        let mut blocks: Vec<(Flow, AnyElement)> = Vec::with_capacity(m.blocks.len() + 2);
        for b in &m.blocks {
            let el = match b {
                AssistantBlock::Text {
                    index,
                    text: t,
                    fold,
                    too_deep,
                    math,
                } => self.folded_text(
                    &m.uuid,
                    *index,
                    "t",
                    t,
                    fold,
                    (*too_deep, *math),
                    text,
                    &mut row_occ,
                    c,
                    cx,
                ),
                AssistantBlock::Thinking {
                    index,
                    label,
                    open,
                    body,
                } => thinking(
                    self,
                    &m.uuid,
                    Toggle::Thinking(m.uuid.clone(), *index).key(),
                    label,
                    *open,
                    body,
                    &mut row_occ,
                    c,
                    cx,
                ),
                AssistantBlock::Tool(t) => self.tool_card(t, &m.uuid, &mut row_occ, c, cx),
            };
            let flow = match b {
                AssistantBlock::Text { .. } => Flow::Text,
                AssistantBlock::Thinking { .. } | AssistantBlock::Tool(_) => Flow::Block,
            };
            blocks.push((flow, el));
        }
        // `AssistantMessage.tsx:269-279`: the hard hit's panel, then the
        // high-demand banner, under the blocks.
        if let Some(hit) = &m.rate_limit_hit {
            let el = self.rate_limit_hit_panel(&m.uuid, hit, cx);
            blocks.push((Flow::Panel, el.into_any_element()));
        }
        if m.opus_high_demand {
            let el = self.opus_high_demand_panel(&m.uuid);
            blocks.push((Flow::Panel, el.into_any_element()));
        }
        // The header's `mb-1` and the column's `space-y-1`; a trailing
        // block's margin leaves the column into the rows' gaps (at least
        // 8px, the row's own `py`), where it takes no room.
        let kinds: Vec<Flow> = blocks.iter().map(|(k, _)| *k).collect();
        let (gaps, _) = block_flow::gaps(&kinds, 4., 4.);
        body = body.mt(px(gaps.first().copied().unwrap_or(4.)));
        for (i, (_, el)) in blocks.into_iter().enumerate() {
            if i > 0 {
                body = body.child(
                    div()
                        .debug_selector(move || format!("reply-gap:{i}"))
                        .flex_none()
                        .h(px(gaps[i])),
                );
            }
            body = body.child(el);
        }
        div()
            .debug_selector(|| "assistant-message".into())
            .flex()
            .flex_col()
            .child(header)
            .child(body)
    }

    fn system(&mut self, s: &SystemRow, c: &Colors, cx: &mut Context<Self>) -> Div {
        let key = Toggle::Pill(s.uuid.clone()).key();
        let toggle_id = SharedString::from(format!("pill-{}", s.uuid));
        // The opened bodies' cache keys (U22f4a).
        let pk = |part: &str| format!("pill:{}/{part}", s.uuid);
        let reason_id = toggle_id.clone();
        let base = text_px(div(), 11., 16.).text_color(h(c.muted));
        match &s.pill {
            Pill::Plain {
                icon: name,
                icon_tone,
                row_tone,
                label,
                count,
                detail,
            } => {
                // Its texts (U22f4a1): the label's `<span>`, the count's,
                // described by its `title` (a tooltip too), and the
                // detail's (SystemPill.tsx:234-243).
                let mut row_occ = 0usize;
                let label_el =
                    self.pill_find_styled_text(&pk("label"), &s.uuid, "", label, &mut row_occ);
                let label = self.text_a11y(&pk("label"), label, TextShape::Text, label_el);
                let count = count.map(|n| {
                    let text = format!("×{n}");
                    let title = format!("Repeated {n}× in a row (collapsed)");
                    let el = text_px(div(), 10., 14.)
                        .id(SharedString::from(format!("{toggle_id}-count")))
                        .debug_selector(|| "pill-count".into())
                        .rounded_full()
                        .bg(h(c.panel_2))
                        .px(px(6.))
                        .py(px(2.))
                        .opacity(0.8)
                        .child(text.clone())
                        .tooltip(tip(title.clone()));
                    self.titled_a11y(&pk("count"), &text, &title, el)
                });
                let detail = detail.as_deref().map(|t| {
                    let full = format!("— {t}");
                    let styled =
                        self.pill_find_styled_text(&pk("detail"), &s.uuid, "— ", t, &mut row_occ);
                    let el = div().opacity(0.7).child(styled);
                    self.text_a11y(&pk("detail"), &full, TextShape::Text, el)
                });
                base.debug_selector(|| "pill".into())
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_color(tone(c, *row_tone))
                    .children(icon(name, 12., tone(c, *icon_tone)))
                    .child(label)
                    .children(count)
                    .children(detail)
            }
            Pill::Compaction {
                label,
                stats,
                detail,
                summary,
                tools,
                expanded,
                earlier_saved_in,
            } => {
                let open = *expanded;
                let line = |c: &Colors| div().h(px(1.)).flex_1().bg(h(c.border));
                // Its one-line texts (U22f4a1, U36c2u, U36c2t): the label, the
                // stats, the detail and the "show/hide summary" button
                // (SystemPill.tsx:392-404); in a resumed session the lead, the
                // path's `<span title>` and the " · " before the link (:408-427).
                // `row_occ` advances across label, stats, detail, toggle button,
                // and (when open) summary in lockstep with `searchable_rows`.
                let mut row_occ = 0usize;
                let label_styled =
                    self.pill_find_styled_text(&pk("label"), &s.uuid, "", label, &mut row_occ);
                let label_el = self.text_a11y(
                    &pk("label"),
                    label,
                    TextShape::Text,
                    div().font_weight(FontWeight::MEDIUM).child(label_styled),
                );
                let stats_el = stats.as_deref().map(|t| {
                    let full = format!("· {t}");
                    let styled =
                        self.pill_find_styled_text(&pk("stats"), &s.uuid, "· ", t, &mut row_occ);
                    let el = div().opacity(0.7).child(styled);
                    self.text_a11y(&pk("stats"), &full, TextShape::Text, el)
                });
                let detail_el = detail.as_deref().map(|t| {
                    let full = format!("— {t}");
                    let styled =
                        self.pill_find_styled_text(&pk("detail"), &s.uuid, "— ", t, &mut row_occ);
                    let el = div().opacity(0.7).child(styled);
                    self.text_a11y(&pk("detail"), &full, TextShape::Text, el)
                });
                let toggle_styled = summary.is_some().then(|| {
                    self.pill_find_styled_text(
                        &pk("toggle"),
                        &s.uuid,
                        if open { "▾ " } else { "▸ " },
                        if open { "hide summary" } else { "show summary" },
                        &mut row_occ,
                    )
                });
                let session = self.acts.session.clone();
                let workspace_id = self.peers.workspace_id.clone();
                let earlier = earlier_saved_in.clone().map(|path| {
                    let lead = self.text_a11y(
                        &pk("earlier"),
                        EARLIER_SAVED_LEAD,
                        TextShape::Text,
                        EARLIER_SAVED_LEAD,
                    );
                    let path_el = self.titled_a11y(
                        &pk("earlier-path"),
                        &path,
                        &path,
                        div()
                            .id(SharedString::from(format!("{toggle_id}-path")))
                            .debug_selector(|| "compact-earlier-path".into())
                            .min_w_0()
                            .font_family(fonts::MONO)
                            .tooltip(tip(path.clone()))
                            .child(path.clone()),
                    );
                    let sep = session.as_ref().map(|_| {
                        self.text_a11y(
                            &pk("earlier-sep"),
                            EARLIER_SEP,
                            TextShape::Text,
                            EARLIER_SEP,
                        )
                    });
                    (lead, path_el, sep)
                });
                let toggle_focus = toggle_styled
                    .is_some()
                    .then(|| self.pin_focus_handle(format!("pill:{}", s.uuid), cx))
                    .flatten();
                let history_focus = (earlier.is_some() && session.is_some())
                    .then(|| self.pin_focus_handle(format!("pill:{}:history", s.uuid), cx))
                    .flatten();
                let compact_body_focus = open
                    .then(|| self.pin_focus_handle(format!("compact-body:{}", s.uuid), cx))
                    .flatten();
                base.debug_selector(|| "compaction-divider".into())
                    .my(px(12.))
                    .w_full()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(12.))
                            .child(line(c))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .children(icon("GitMerge", 14., tone(c, Tone::Violet)))
                                    .child(label_el)
                                    .children(stats_el)
                                    .children(detail_el)
                                    .when_some(toggle_styled, |d, toggle_label| {
                                        d.child(
                                            text_px(div(), 10., 14.)
                                                .id(toggle_id.clone())
                                                .debug_selector(|| "compact-summary-toggle".into())
                                                // SystemPill.tsx:396-404 (the
                                                // ▸ / ▾ is `expanded`'s).
                                                .pressable(
                                                    AxRole::Button,
                                                    if open {
                                                        "hide summary"
                                                    } else {
                                                        "show summary"
                                                    },
                                                    c.accent,
                                                )
                                                .when_some(toggle_focus, |d, f| d.track_focus(&f))
                                                .disclosure(open)
                                                .rounded(px(4.))
                                                .border_1()
                                                .border_color(h(c.border))
                                                .bg(h(c.panel_2))
                                                .px(px(6.))
                                                .py(px(2.))
                                                .child(toggle_label)
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.toggle(key.clone(), cx)
                                                }))
                                                .a11y(),
                                        )
                                    }),
                            )
                            .child(line(c)),
                    )
                    .when_some(earlier, |d, (lead, path, sep)| {
                        // SystemPill.tsx:408-427.
                        d.child(
                            text_px(div(), 10., 14.)
                                .debug_selector(|| "compact-earlier-saved".into())
                                .mt(px(4.))
                                .flex()
                                .flex_wrap()
                                .justify_center()
                                .opacity(0.8)
                                .child(lead)
                                .child(path)
                                .when_some(session.zip(sep), |d, (session, sep)| {
                                    d.child(sep).child(
                                        div()
                                            .id(SharedString::from(format!("{toggle_id}-history")))
                                            .debug_selector(|| {
                                                "compact-earlier-history-link".into()
                                            })
                                            .pressable(AxRole::Link, EARLIER_HISTORY_LINK, c.accent)
                                            .when_some(history_focus, |d, f| d.track_focus(&f))
                                            .underline()
                                            .cursor_pointer()
                                            .hover(|s| s.text_color(h(c.foreground)))
                                            .child(EARLIER_HISTORY_LINK)
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.row_action(
                                                    RowAction::Navigate(history_href_in(
                                                        workspace_id.as_deref(),
                                                        &session,
                                                    )),
                                                    Some(window),
                                                    cx,
                                                )
                                            }))
                                            .a11y(),
                                    )
                                }),
                        )
                    })
                    .when(open, |d| {
                        // `max-h-80 overflow-auto whitespace-pre-wrap scroll-thin`
                        // (SystemPill.tsx:431). `PreWrapText` keeps an
                        // unbreakable run whole so the box scrolls sideways;
                        // the 1 px border sits on the outer `frame` so GPUI's
                        // `scroll_max` (which omits border widths) doesn't
                        // stop 2 px short of the end.
                        // Its texts (U22f4a): the tools line's runs, then
                        // the summary (SystemPill.tsx:428-454).
                        let tools_el = (!tools.is_empty()).then(|| {
                            let runs = text_a11y::runs_text(
                                std::iter::once(pill_view::COMPACT_TOOLS_LEAD)
                                    .chain(tools.iter().map(String::as_str)),
                            );
                            self.text_a11y(
                                &pk("tools"),
                                &runs,
                                TextShape::Runs,
                                Self::compact_tools(tools, c),
                            )
                        });
                        let summary = summary.as_deref().unwrap_or_default();
                        // Its find highlights (U36c2o, U36c2u), counted on
                        // from the label's and the stats' as the find bar
                        // counts.
                        let highlights =
                            self.find_pre_wrap_highlights(&s.uuid, summary, &mut row_occ);
                        let text = self
                            .pre_wrap_text(&pk("summary"), summary)
                            .with_highlights(highlights);
                        let summary_el = self.text_a11y(
                            &pk("summary"),
                            summary,
                            TextShape::Text,
                            div()
                                .debug_selector(|| "compact-summary-text".into())
                                .flex_none()
                                .min_w_full()
                                .child(text),
                        );
                        let body = text_px(div(), 11., 20.)
                            .max_h(px(COMPACT_BODY_MAX_H - 2.))
                            .p(px(12.))
                            .text_color(a(c.foreground, 80.))
                            .flex()
                            .flex_col()
                            .items_start()
                            .children(tools_el)
                            .child(summary_el);
                        d.child(key_scroll_with_focus(
                            thin_scroll(
                                SharedString::from(format!("compact-body-{}", s.uuid)),
                                body,
                            )
                            .frame(|f| {
                                f.debug_selector(|| "compact-summary-body".into())
                                    .mt(px(8.))
                                    .rounded(px(6.))
                                    .border_1()
                                    .border_color(h(c.border))
                                    .bg(a(c.panel, 40.))
                                    .overflow_hidden()
                            })
                            .bar_selector("compact-summary-scrollbar"),
                            c.accent,
                            compact_body_focus,
                        ))
                    })
            }
            Pill::Reset {
                label,
                detail,
                at_ms,
            } => {
                let line = |c: &Colors| div().h(px(1.)).flex_1().bg(h(c.border));
                // Its texts (U22f4a1): the label, the detail, and the time,
                // `<span className="opacity-50" title={formatted.full}>·
                // {formatted.short}</span>` (SystemPill.tsx:479-485), its
                // `title` the description and a tooltip. "Today" is the
                // view's clock's (`new Date()`), as a bubble's stamp; the
                // reset's own time was "today" in the app, which sets no
                // clock, so a reset from another day lost its date.
                let mut row_occ = 0usize;
                let label_styled =
                    self.pill_find_styled_text(&pk("label"), &s.uuid, "", label, &mut row_occ);
                let label_el = self.text_a11y(
                    &pk("label"),
                    label,
                    TextShape::Text,
                    div().font_weight(FontWeight::MEDIUM).child(label_styled),
                );
                let detail_el = detail.as_deref().map(|t| {
                    let full = format!("— {t}");
                    let styled =
                        self.pill_find_styled_text(&pk("detail"), &s.uuid, "— ", t, &mut row_occ);
                    let el = div().opacity(0.7).child(styled);
                    self.text_a11y(&pk("detail"), &full, TextShape::Text, el)
                });
                let stamp = at_ms.and_then(|t| {
                    let short = message_stamp_with(t, self.clock_ms(), false, &self.opts.clock)?;
                    Some((
                        format!("· {short}"),
                        message_full_stamp_with(t, &self.opts.clock).unwrap_or_default(),
                    ))
                });
                let stamp_el = stamp.map(|(text, full)| {
                    let el = div()
                        .id(SharedString::from(format!("{toggle_id}-stamp")))
                        .debug_selector(|| "reset-stamp".into())
                        .opacity(0.5)
                        .child(text.clone())
                        .when(!full.is_empty(), |d| d.tooltip(tip(full.clone())));
                    self.titled_a11y(&pk("stamp"), &text, &full, el)
                });
                base.debug_selector(|| "reset-divider".into())
                    .my(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(line(c))
                    .children(icon("Eraser", 14., tone(c, Tone::Violet)))
                    .child(label_el)
                    .children(detail_el)
                    .children(stamp_el)
                    .child(line(c))
            }
            Pill::RateLimit {
                headline,
                tone: t,
                resets_at,
                info,
            } => self.rate_limit_pill(&s.uuid, headline, *t, *resets_at, info, c, cx),
            Pill::Reminder {
                title,
                body,
                expanded,
            } => {
                let mut row_occ = 0usize;
                let title_el =
                    self.pill_find_styled_text(&pk("title"), &s.uuid, "— ", title, &mut row_occ);
                let toggle_focus = self.pin_focus_handle(format!("pill:{}", s.uuid), cx);
                let reminder_body_focus = (*expanded)
                    .then(|| self.pin_focus_handle(format!("reminder-body:{}", s.uuid), cx))
                    .flatten();
                base.debug_selector(|| "reminder-pill".into())
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .id(toggle_id)
                            .debug_selector(|| "reminder-toggle".into())
                            // SystemPill.tsx:277-288: named by its text, its
                            // `title` the description, `aria-expanded`.
                            .pressable(
                                AxRole::Button,
                                format!("System reminder — {title}"),
                                c.accent,
                            )
                            .when_some(toggle_focus, |d, f| d.track_focus(&f))
                            .aria_description(if *expanded {
                                "Hide reminder text"
                            } else {
                                "Show reminder text"
                            })
                            .tooltip(tip(if *expanded {
                                "Hide reminder text"
                            } else {
                                "Show reminder text"
                            }
                            .into()))
                            .disclosure(*expanded)
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.toggle(key.clone(), cx)),
                            )
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .px(px(4.))
                            .py(px(2.))
                            .rounded(px(4.))
                            .hover(|s| s.bg(a(c.panel_2, 40.)))
                            .children(icon("Bell", 12., h(c.muted)))
                            .child(div().opacity(0.9).child("System reminder"))
                            .child(div().opacity(0.6).child(title_el))
                            .child(div().opacity(0.5).child(if *expanded { "▾" } else { "▸" }))
                            .a11y(),
                    )
                    .when(*expanded, |d| {
                        // `max-h-60 overflow-auto whitespace-pre-wrap scroll-thin`
                        // (SystemPill.tsx:290). `PreWrapText` keeps an
                        // unbreakable run whole so the box scrolls sideways;
                        // the 1 px border sits on the outer `frame` so GPUI's
                        // `scroll_max` (which omits border widths) doesn't
                        // stop 2 px short of the end.
                        // Its text (U22f4a): the `<div>`'s. Its find highlights
                        // (U36c2o, U36c2u), counted on from the title's as the
                        // find bar counts a reminder (its title, then its body).
                        let highlights = self.find_pre_wrap_highlights(&s.uuid, body, &mut row_occ);
                        let text = self
                            .pre_wrap_text(&pk("body"), body)
                            .with_highlights(highlights);
                        let body_el = self.text_a11y(
                            &pk("body"),
                            body,
                            TextShape::Text,
                            div()
                                .debug_selector(|| "reminder-body-text".into())
                                .flex_none()
                                .min_w_full()
                                .child(text),
                        );
                        let text = text_px(div(), 10.5, 20.)
                            .max_h(px(REMINDER_BODY_MAX_H - 2.))
                            .p(px(8.))
                            .text_color(a(c.foreground, 75.))
                            .flex()
                            .flex_col()
                            .items_start()
                            .child(body_el);
                        d.child(key_scroll_with_focus(
                            thin_scroll(
                                SharedString::from(format!("reminder-body-{}", s.uuid)),
                                text,
                            )
                            .frame(|f| {
                                f.debug_selector(|| "reminder-body".into())
                                    .ml(px(20.))
                                    .mt(px(4.))
                                    .rounded(px(6.))
                                    .border_1()
                                    .border_color(h(c.border))
                                    .bg(a(c.panel, 40.))
                                    .overflow_hidden()
                            })
                            .bar_selector("reminder-body-scrollbar"),
                            c.accent,
                            reminder_body_focus,
                        ))
                    })
            }
            Pill::HookFailure {
                label,
                detail,
                stderr,
                expanded,
            } => {
                let has_stderr = stderr.as_deref().is_some_and(|s| !s.is_empty());
                // SystemPill.tsx:311-322: named by its text; with stderr
                // its `title` the description and `aria-expanded`, else a
                // disabled button.
                let name = match detail {
                    Some(t) => format!("{label} — {t}"),
                    None => label.clone(),
                };
                let mut row_occ = 0usize;
                let label_el =
                    self.pill_find_styled_text(&pk("label"), &s.uuid, "", label, &mut row_occ);
                let detail_el = detail.as_deref().map(|t| {
                    let styled =
                        self.pill_find_styled_text(&pk("detail"), &s.uuid, "— ", t, &mut row_occ);
                    div().opacity(0.7).child(styled)
                });
                // Disabled, the toggle keeps the pinned group's handle as no
                // Tab stop, so a focus on it keeps its place (T07b2d6a).
                let toggle_focus = self.pin_focus_handle(format!("pill:{}", s.uuid), cx);
                let reason_focus = (has_stderr && *expanded)
                    .then(|| self.pin_focus_handle(format!("hook-reason:{}", s.uuid), cx))
                    .flatten();
                base.debug_selector(|| "hook-failure-pill".into())
                    .text_color(h(step("red-300")))
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .id(toggle_id)
                            .debug_selector(|| "hook-failure-toggle".into())
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .px(px(4.))
                            .py(px(2.))
                            .rounded(px(4.))
                            .when(has_stderr, |d| {
                                d.aria_description(if *expanded {
                                    "Show less of the hook output"
                                } else {
                                    "Show all of the hook output"
                                })
                                .tooltip(tip(if *expanded {
                                    "Show less of the hook output"
                                } else {
                                    "Show all of the hook output"
                                }
                                .into()))
                                .disclosure(*expanded)
                                .hover(|s| s.bg(a(step("red-500"), 10.)))
                            })
                            .children(icon("AlertCircle", 12., h(step("red-400"))))
                            .child(label_el)
                            .children(detail_el)
                            .when(has_stderr, |d| {
                                d.child(div().opacity(0.5).child(if *expanded {
                                    "▾"
                                } else {
                                    "▸"
                                }))
                            })
                            .clickable_or_disabled(
                                !has_stderr,
                                AxRole::Button,
                                name.clone(),
                                c.accent,
                                cx.listener(move |this, _, _, cx| this.toggle(key.clone(), cx)),
                            )
                            .when_some(toggle_focus, |d, f| d.track_focus(&f.tab_stop(has_stderr))),
                    )
                    .when(has_stderr, |d| {
                        // SystemPill.tsx:324-335: the reason always shows,
                        // its first lines until the toggle opens the rest.
                        //
                        // Closed, `whitespace-pre-wrap line-clamp-3` is
                        // `clamped_text` in pre-wrap (U36c2b): Chromium's
                        // three lines, the third ending in "…" after its
                        // own text, the spaces that end it included. (GPUI's
                        // `line_clamp` + `text_ellipsis` fills the third
                        // line with the next one's text; bare, it doesn't
                        // count the text's line breaks:
                        // `tests/gpui_line_clamp.rs`.)
                        // Opened, the whole text is in a `max-h-60
                        // overflow-auto` box, laid out by the same element
                        // unclamped (U36c2e): the closed box's lines, a tab
                        // at Chromium's 8 columns (GPUI's text would set it
                        // at CoreText's 28 px stop) and Chromium's breaks.
                        let open = *expanded;
                        let id = SharedString::from(format!("{reason_id}-reason"));
                        let stderr = stderr.as_deref().unwrap_or_default();
                        let reason = if open {
                            wrapped_text(stderr.to_owned())
                        } else {
                            clamped_text(stderr.to_owned(), HOOK_REASON_LINES)
                        }
                        .pre_wrap();
                        self.hook_reasons
                            .insert(s.uuid.clone(), (open, reason.drawn().clone()));
                        let text = reason.into_any_element();
                        // Its text (U22f4a): the whole stderr, as the DOM
                        // holds it under `line-clamp-3`.
                        let reason_text = self.text_a11y(
                            &pk("reason"),
                            stderr,
                            TextShape::Text,
                            div()
                                .debug_selector(|| "hook-failure-reason-text".into())
                                .child(text),
                        );
                        let frame_style = |d: Div| {
                            d.ml(px(20.))
                                .mt(px(4.))
                                .rounded(px(6.))
                                .border_1()
                                .border_color(a(step("red-500"), 30.))
                                .bg(a(step("red-500"), 10.))
                        };
                        let reason = text_px(div(), 10.5, HOOK_REASON_LEADING)
                            .p(px(8.))
                            .text_color(h(step("red-200")))
                            .font_family(fonts::MONO)
                            .whitespace_normal()
                            .when(open, |d| d.max_h(px(HOOK_REASON_MAX_H - 2.)))
                            .child(reason_text);
                        // Opened it is `max-h-60 overflow-auto scroll-thin`.
                        d.child(if open {
                            key_scroll_with_focus(
                                thin_scroll_y(id, reason)
                                    .frame(|f| {
                                        frame_style(f)
                                            .debug_selector(|| {
                                                "hook-failure-reason-expanded".into()
                                            })
                                            .overflow_hidden()
                                    })
                                    .bar_selector("hook-failure-reason-scrollbar"),
                                c.accent,
                                reason_focus,
                            )
                            .into_any_element()
                        } else {
                            frame_style(reason)
                                .debug_selector(|| "hook-failure-reason".into())
                                .id(id)
                                .into_any_element()
                        })
                    })
            }
            Pill::Refusal {
                label,
                detail,
                retry,
            } => {
                // Its texts (U22f4a1, U36c2u): the label's `<div>` and the
                // detail's (SystemPill.tsx:206-207).
                let mut row_occ = 0usize;
                let label_styled =
                    self.pill_find_styled_text(&pk("label"), &s.uuid, "", label, &mut row_occ);
                let label_el = self.text_a11y(
                    &pk("label"),
                    label,
                    TextShape::Text,
                    div().text_color(h(c.foreground)).child(label_styled),
                );
                let detail_el = detail.as_deref().map(|t| {
                    let styled =
                        self.pill_find_styled_text(&pk("detail"), &s.uuid, "", t, &mut row_occ);
                    self.text_a11y(
                        &pk("detail"),
                        t,
                        TextShape::Text,
                        div().mt(px(2.)).child(styled),
                    )
                });
                // "Edit & retry" when the refused turn was the user's
                // (`retryUuid && levers?.onEditAndRetry`, :209, U21p1):
                // ChatSurface always passes the lever, and it is the
                // view's only host.
                let retry_el = retry
                    .clone()
                    .map(|uuid| self.edit_and_retry_button(&s.uuid, uuid, cx));
                base.debug_selector(|| "refusal-pill".into())
                    .my(px(4.))
                    .flex()
                    .items_start()
                    .gap(px(8.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(a(step("red-500"), 30.))
                    .bg(a(step("red-500"), 5.))
                    .px(px(8.))
                    .py(px(6.))
                    .children(icon("ShieldAlert", 14., h(step("red-400"))))
                    .child(div().min_w_0().flex_1().child(label_el).children(detail_el))
                    .children(retry_el)
            }
        }
    }

    fn placeholder(
        &mut self,
        c: &Colors,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.transcript.placeholder != Placeholder::Splash {
            self.splash_gone();
        }
        let pills: Vec<SystemRow> = self
            .transcript
            .rows
            .iter()
            .filter_map(|r| match r {
                Row::System(s) => Some(s.clone()),
                _ => None,
            })
            .collect();
        let head = match self.transcript.placeholder {
            // `role="status"` (MessageList.tsx:559, 567): a polite live
            // region whose value is its line.
            Placeholder::CatchingUp { disconnected: true } => div()
                .id("transcript-catching-up-disconnected")
                .a11y_message(
                    Message::Status,
                    Live::Polite,
                    "Disconnected — reconnecting…",
                )
                .debug_selector(|| "catching-up-disconnected".into())
                .flex()
                .items_center()
                .gap(px(8.))
                .text_size(px(14.))
                .text_color(h(c.muted))
                .children(icon("WifiOff", 14., h(step("amber-300"))))
                .child("Disconnected — reconnecting…")
                .into_any_element(),
            Placeholder::CatchingUp {
                disconnected: false,
            } => div()
                .id("transcript-catching-up")
                .a11y_message(Message::Status, Live::Polite, "Catching up…")
                .debug_selector(|| "catching-up".into())
                .text_size(px(14.))
                .text_color(h(c.muted))
                .child("Catching up…")
                .into_any_element(),
            _ => self.splash_head(c, window, cx),
        };
        let mut col = div()
            .flex()
            .flex_1()
            .flex_col()
            .items_center()
            .justify_center()
            .px(px(32.))
            .child(head);
        if !pills.is_empty() {
            let mut list = div().mt(px(24.)).w_full().max_w(px(448.));
            for p in &pills {
                list = list.child(self.system(p, c, cx).py(px(4.)));
            }
            col = col.child(list);
        }
        col.into_any_element()
    }
}

/// A text block's markdown cache key and the text it shows, its fold
/// applied (`folded_text` renders it; [`TranscriptView::feed`] feeds it).
fn shown_block(
    kind: &str,
    uuid: &str,
    index: usize,
    full: &Arc<str>,
    fold: &Fold,
) -> (String, Arc<str>) {
    match fold {
        Fold::Whole | Fold::Expanded => (format!("{kind}:{uuid}:{index}"), full.clone()),
        Fold::Folded { shown, .. } => (format!("fold:{kind}:{uuid}:{index}"), shown.clone()),
    }
}

fn hex(s: &str) -> Rgba {
    color::parse(s).unwrap_or_else(|| panic!("{s} is a color"))
}

/// "12.3 KB" for the folded tail.
pub fn kb(bytes: usize) -> String {
    let k = bytes as f64 / 1024.0;
    if k < 10.0 {
        format!("{k:.1} KB")
    } else {
        format!("{} KB", k.round() as u64)
    }
}

/// `PlainMarkdownFallback` (`Markdown.tsx:389-398`) with the depth or cost note
/// (`:514-545`): the raw text, `whitespace-pre-wrap`, and an italic note.
fn plain_fallback(
    text: TabText,
    note: &'static str,
    text_px: f32,
    cap: Option<gpui_kit::Pixels>,
    c: &Colors,
) -> AnyElement {
    div()
        .debug_selector(|| "markdown-plain-fallback".into())
        .when_some(cap, |d, cap| d.max_w(cap))
        .flex()
        .flex_col()
        .child(div().whitespace_normal().child(text))
        .child(
            div()
                .mt(px(4.))
                .text_size(px(text_px * 0.79))
                .italic()
                .text_color(h(c.muted))
                .child(note),
        )
        .into_any_element()
}

/// `MarkdownErrorBoundary`'s `PlainMarkdownFallback` (`Markdown.tsx:431`,
/// I45): `el`, the text gpui-base shows as it is when markdown-rs panicked
/// on it (line breaks and spaces kept), and the note under it.
fn unformattable(
    el: AnyElement,
    text_px: f32,
    cap: Option<gpui_kit::Pixels>,
    c: &Colors,
) -> AnyElement {
    div()
        .debug_selector(|| "markdown-plain-fallback".into())
        .when_some(cap, |d, cap| d.max_w(cap))
        .flex()
        .flex_col()
        .child(el)
        .child(
            div()
                .mt(px(4.))
                .text_size(px(text_px * 0.79))
                .italic()
                .text_color(h(c.muted))
                .child(UNFORMATTABLE_NOTE),
        )
        .into_any_element()
}

fn centered_note(c: &Colors, text: &'static str, opacity: f32) -> Div {
    text_px(div(), 10., 14.)
        .debug_selector(move || {
            if text.starts_with("Beginning") {
                "beginning".into()
            } else {
                "older".into()
            }
        })
        .flex()
        .justify_center()
        .py(px(8.))
        .text_color(h(c.muted))
        .opacity(opacity)
        .child(text)
}

#[allow(clippy::too_many_arguments)]
fn thinking(
    view: &mut TranscriptView,
    row_uuid: &str,
    key: String,
    label: &'static str,
    open: bool,
    body: &ThinkingBody,
    row_occ: &mut usize,
    c: &Colors,
    cx: &mut Context<TranscriptView>,
) -> AnyElement {
    let id = SharedString::from(format!("thinking-{key}"));
    let body_key = format!("{key}/body");
    let lead = if label == crate::cards::ENCRYPTED_THINKING {
        "Lock"
    } else {
        "Brain"
    };
    // `my-2`: its column puts the collapsed margins (U21p11j).
    div()
        .debug_selector(|| "thinking-card".into())
        .rounded(px(8.))
        .border_1()
        .border_color(h(c.border))
        .bg(a(c.panel, 50.))
        .flex()
        .flex_col()
        .child(
            text_px(div(), 12., 16.)
                .id(id)
                // ThinkingBlock.tsx:52-68: a button named by its text; the
                // native one also says whether it is open.
                .pressable(AxRole::Button, label, c.accent)
                .disclosure(open)
                .debug_selector(|| "thinking-toggle".into())
                // `px-3 py-1.5 text-xs`: 28px under the border.
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(12.))
                .py(px(6.))
                .text_color(h(c.muted))
                .on_click(cx.listener(move |this, _, _, cx| this.toggle(key.clone(), cx)))
                .children(icon(
                    if open { "ChevronDown" } else { "ChevronRight" },
                    14.,
                    h(c.muted),
                ))
                .child(
                    div()
                        .debug_selector(move || format!("thinking-icon-{lead}"))
                        .flex_none()
                        .children(icon(lead, 14., h(c.muted))),
                )
                .child(label)
                .a11y(),
        )
        .when(open, |d| {
            let (text, inner): (&str, _) = match body {
                ThinkingBody::Text(t) => {
                    let styled =
                        view.find_selectable(format!("{body_key}:text"), row_uuid, t, row_occ);
                    (&**t, div().child(styled))
                }
                ThinkingBody::Note(n) => (*n, div().italic().child(*n)),
            };
            // ThinkingBlock.tsx:69-85: the body's text, or its note, is
            // static text (U22f4).
            let inner = view.text_a11y(&body_key, text, TextShape::Text, inner);
            d.child(
                text_px(div(), 12., 16.)
                    .border_t_1()
                    .border_color(h(c.border))
                    .px(px(12.))
                    .py(px(8.))
                    .font_family(fonts::MONO)
                    .whitespace_normal()
                    .text_color(h(c.muted))
                    .child(inner),
            )
        })
        .into_any_element()
}

impl Render for TranscriptView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.window = Some(window.window_handle());
        preview_view::lock(&self.previews).page_drawn = false;
        self.tick_drawn = false;
        // The rows render after this, in this frame's layout.
        self.a11y_on = self.a11y_always || window.is_a11y_active();
        self.a11y_log.borrow_mut().clear();
        self.flush_tip_records(window, cx);
        let c = Colors::of(self.theme);
        let root = div()
            .id("transcript")
            .debug_selector(|| "transcript".into())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::scroll_key))
            .role(AxRole::Region)
            .aria_label("Transcript")
            // A right press over selected text: Copy, Select All and the
            // selection's moves (U18c, `context-menu.ts`).
            .on_mouse_down(MouseButton::Right, |e, window, cx| {
                claudius_context_menu::show_selection_menu(e.position, window, cx);
            })
            .on_show_menu(|at, window, cx| {
                claudius_context_menu::show_selection_menu(at, window, cx);
            })
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .size_full()
            .bg(h(c.background))
            .text_color(h(c.foreground));
        preview_view::lock(&self.previews).start_frame(self.picture_bytes, self.file_bytes);
        if self.transcript.placeholder != Placeholder::List {
            self.md.evict(cx);
            return root.child(self.placeholder(&c, window, cx)).a11y();
        }
        self.forget_layouts();
        self.splash_gone();
        self.keep_reading_place();
        self.unparsed.borrow_mut().clear();
        let show_jump =
            !self.list.is_following_tail() && self.list.is_scrolled_to_end() != Some(true);
        self.list.follow_focus(window, cx);
        self.list.covered().set(px(0.));
        let list_el = list(self.list.state().clone(), cx.processor(Self::render_row))
            .flex_1()
            .min_h_0()
            .w_full()
            .py(px(LIST_PAD));
        self.pin_stuck = false;
        self.tab_slot.clear();
        let sticky = self.sticky_prompt(window, cx);
        // Its rows in the list are ghosts: a screen reader steps over them.
        let ghosts = self.pinned().filter(|(_, stuck)| *stuck);
        self.list
            .set_a11y_ghosts(ghosts.map_or(0..0, |(g, _)| g.row..g.pills_end));
        self.md.evict(cx);
        self.a11y.evict();
        let lightbox = self.lightbox_view(window, cx);
        let restore = self.restore_view(window, cx);
        let (find_opens, find_done) = self.find_probes(cx).unzip();
        root.children(find_opens)
            .child(list_el)
            // After the list: its prepaint reads this frame's layout.
            .child(self.older_probe(cx))
            .children(sticky)
            .children(find_done)
            .children(lightbox)
            .children(restore)
            .child(
                div()
                    .absolute()
                    .top_0()
                    .right_0()
                    .bottom_0()
                    .w(px(12.))
                    .child(gpui_kit::component::scroll::Scrollbar::vertical(
                        self.list.state(),
                    )),
            )
            .when(show_jump, |d| {
                let pending_ask = self.pending_ask;
                let text = if pending_ask {
                    "Answer question"
                } else {
                    "Jump to latest"
                };
                d.child(
                    div()
                        .absolute()
                        .bottom(px(16.))
                        .left_0()
                        .right_0()
                        .flex()
                        .justify_center()
                        .child(
                            text_px(div(), 11., 16.)
                                .id("jump-to-latest")
                                // MessageList.tsx:761-783 (U22e, U22e3).
                                // Opaque (the accent), so the toolkit's outer
                                // ring shows as a ring.
                                .pressable(
                                    AxRole::Button,
                                    if pending_ask {
                                        "Jump to pending question"
                                    } else {
                                        "Jump to latest"
                                    },
                                    Ring::from(c.accent).outer(),
                                )
                                .on_click(cx.listener(|this, _, _, cx| this.jump_to_latest(cx)))
                                .debug_selector(|| "jump-to-latest".into())
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .rounded_full()
                                .border_1()
                                .border_color(h(if pending_ask { c.accent } else { c.border }))
                                .bg(h(c.accent))
                                .px(px(12.))
                                .py(px(4.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(h(step("white")))
                                .hover(|s| s.opacity(0.9))
                                .map(|d| {
                                    if pending_ask {
                                        let dot =
                                            div().size(px(6.)).rounded_full().bg(h(step("white")));
                                        d.child(card_view::pulsing(
                                            dot,
                                            "pulse-jump-pending-ask".into(),
                                            "jump-to-latest-pulse",
                                        ))
                                    } else {
                                        d.children(icon("ChevronDown", 12., h(step("white"))))
                                    }
                                })
                                .child(
                                    div()
                                        .debug_selector(move || format!("jump-to-latest: {text}"))
                                        .child(text),
                                )
                                .a11y(),
                        ),
                )
            })
            .a11y()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A link node's Click (a screen reader's) goes where a click on the
    /// link goes: an inline-code link's Files URL as it is (U21p11), a
    /// markdown href naming a workspace file to its Files page (U44), the
    /// rest nowhere here (the caller hands it on).
    #[test]
    fn a_link_nodes_url_routes_as_its_click() {
        let fl = FileLink {
            workspace_id: "ws1".into(),
            cwd: "/repo".into(),
        };
        let route = LinkRoute {
            inline: Some(InlineLinkBase {
                workspace_id: "ws1".into(),
                cwd: "/repo".into(),
                agent_cwd: Some("/repo/web".into()),
            }),
            file_link: Some(fl),
            agent_cwd: Some("/repo/web".into()),
        };
        let link = route
            .node("/ws1/files?path=web%2Fcaf%C3%A9.ts&line=84")
            .unwrap();
        assert_eq!(link.href, "/ws1/files?path=web%2Fcaf%C3%A9.ts&line=84");
        assert_eq!(
            (link.workspace_id.as_str(), link.rel_path.as_str()),
            ("ws1", "web/caf\u{e9}.ts")
        );
        let href = route.node("index.ts:3").unwrap();
        assert_eq!(href.href, "/ws1/files?path=web%2Findex.ts&line=3");
        assert_eq!(route.node("index.ts:3"), route.href("index.ts:3"));
        // Another workspace's Files URL is no link of this one; a mouse
        // click on a markdown href never takes the inline-code route.
        assert_eq!(route.node("/ws2/files?path=a.ts"), None);
        assert_eq!(route.href("/ws1/files?path=a.ts"), None);
        assert_eq!(route.node("https://example.com"), None);
        let none = LinkRoute {
            file_link: None,
            agent_cwd: None,
            inline: None,
        };
        assert_eq!(none.node("/ws1/files?path=a.ts"), None);
        assert_eq!(none.node("index.ts"), None);
    }

    #[test]
    fn kb_has_one_decimal_under_ten() {
        assert_eq!(kb(1536), "1.5 KB");
        assert_eq!(kb(20 * 1024 + 700), "21 KB");
    }

    #[test]
    fn stamps_show_the_date_only_on_another_day() {
        let at = 1_795_683_600_000.0;
        let same = message_stamp(at, at + 60_000.0, false).unwrap();
        assert!(!same.contains(','), "{same}");
        assert!(same.ends_with("AM") || same.ends_with("PM"), "{same}");
        let other = message_stamp(at, at + 3.0 * 86_400_000.0, false).unwrap();
        assert!(other.contains(", "), "{other}");
        let secs = message_stamp(at, at, true).unwrap();
        assert_eq!(secs.matches(':').count(), 2, "{secs}");
        assert_eq!(message_stamp(f64::NAN, at, false), None);
        let full = message_full_stamp(at).unwrap();
        assert_eq!(full.matches(':').count(), 2, "{full}");
        assert_eq!(full.matches(", ").count(), 2, "{full}");
    }

    #[test]
    fn stamps_honour_clock_options_and_reset_times() {
        // 2026-01-15T14:05:09.000Z (09:05:09 AM EST in America/New_York)
        let at = 1_768_485_909_000.0;
        let utc_24 = ClockOptions {
            hour_cycle: Some(crate::clock::HourCycle::H23),
            time_zone: Some("UTC".into()),
        };
        let ny_12 = ClockOptions {
            hour_cycle: Some(crate::clock::HourCycle::H12),
            time_zone: Some("America/New_York".into()),
        };
        // Reset divider passes `now = at` (same-day short stamp).
        assert_eq!(
            message_stamp_with(at, at, false, &utc_24).as_deref(),
            Some("14:05")
        );
        assert_eq!(
            message_stamp_with(at, at, false, &ny_12).as_deref(),
            Some("09:05 AM")
        );
        assert_eq!(
            message_full_stamp_with(at, &utc_24).as_deref(),
            Some("Jan 15, 2026, 14:05:09")
        );
        assert_eq!(
            message_full_stamp_with(at, &ny_12).as_deref(),
            Some("Jan 15, 2026, 09:05:09 AM")
        );
    }

    fn user(uuid: &str, pinned: bool) -> Row {
        Row::User(Arc::new(UserRow {
            uuid: uuid.into(),
            pending: false,
            created_at: None,
            pinned,
            peer: None,
            goal_badge: false,
            suggested_badge: false,
            body: Vec::new(),
            footer: false,
            pure_bash: false,
            bash_io_only: false,
            copy: None,
            actions: false,
            link_cwd: None,
        }))
    }

    fn pill(uuid: &str) -> Row {
        Row::System(SystemRow {
            uuid: uuid.into(),
            kind: claudius_client::SystemEntryKind::Info,
            pill: Pill::Plain {
                icon: "Info",
                icon_tone: Tone::Muted,
                row_tone: Tone::Muted,
                label: "x".into(),
                count: None,
                detail: None,
            },
        })
    }

    fn top(item_ix: usize, offset: f32) -> ListOffset {
        ListOffset {
            item_ix,
            offset_in_item: px(offset),
        }
    }

    #[test]
    fn the_pinned_group_is_the_prompt_its_pills_and_its_turn() {
        let working = Row::Working {
            disconnected: false,
        };
        let rows = vec![
            user("a", false),
            working.clone(),
            user("b", true),
            pill("p1"),
            pill("p2"),
            working.clone(),
            pill("p3"),
            user("c", false),
            working,
        ];
        let g = PinnedGroup::of(&rows).expect("pinned");
        assert_eq!(
            g,
            PinnedGroup {
                row: 2,
                pills_end: 5,
                turn_end: 7
            }
        );
        assert_eq!(PinnedGroup::of(&rows[..2]), None);
        // The last turn runs to the end of the list.
        assert_eq!(PinnedGroup::of(&rows[..7]).map(|g| g.turn_end), Some(7));
        // Stuck from a pixel past its top until its turn has scrolled away.
        assert!(!g.stuck(top(1, 40.)));
        assert!(!g.stuck(top(2, 0.)));
        assert!(g.stuck(top(2, 1.)));
        assert!(g.stuck(top(3, 0.)));
        assert!(g.stuck(top(6, 99.)));
        assert!(!g.stuck(top(7, 0.)));
        assert!(!g.stuck(top(8, 0.)));
    }

    #[test]
    fn center_scroll_delta_aligns_card_center_with_viewport_center() {
        // Card above center: scroll up (negative delta) to move card down.
        assert_eq!(center_scroll_delta(20., 100., 0., 500.), -180.);
        // Card below center (e.g. partway down a tall row): scroll down
        // (positive delta) to move card up.
        assert_eq!(center_scroll_delta(800., 100., 0., 500.), 600.);
        // Already centered in a viewport offset from window top.
        assert_eq!(center_scroll_delta(250., 100., 50., 500.), 0.);
        // Card taller than the viewport still aligns centers.
        assert_eq!(center_scroll_delta(100., 700., 0., 500.), 200.);
    }

    #[test]
    fn history_href_in_scopes_to_workspace_when_known() {
        assert_eq!(
            history_href_in(Some("wks_123"), "sess-1"),
            "/wks_123/sessions/sess-1"
        );
        assert_eq!(
            history_href_in(Some("wks_123"), "a b/c"),
            "/wks_123/sessions/a%20b%2Fc"
        );
        assert_eq!(history_href_in(Some(""), "sess-1"), "/sessions/sess-1");
        assert_eq!(history_href_in(None, "a b/c"), "/sessions/a%20b%2Fc");
        assert_eq!(history_href("a b/c"), "/sessions/a%20b%2Fc");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn inline_find_highlights_paint_all_hits_distinct_current_case_miss_and_clear() {
        use std::sync::{Arc, Mutex};

        use claudius_client::state::ChatState;
        use claudius_client::types::{DisplayBlock, DisplayMessage, Role};
        use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
        use gpui::{TestAppContext, TestDispatcher, px, size};
        use gpui_apple::AppleTextSystem;

        use crate::source::{TranscriptChange, TranscriptSource};

        struct MemSource {
            state: Mutex<ChatState>,
            subs: Mutex<Vec<UnboundedSender<TranscriptChange>>>,
        }
        impl TranscriptSource for MemSource {
            fn read(&self, _: &str, f: &mut dyn FnMut(&ChatState)) -> bool {
                f(&self.state.lock().unwrap());
                true
            }
            fn subscribe(&self) -> UnboundedReceiver<TranscriptChange> {
                let (tx, rx) = unbounded();
                self.subs.lock().unwrap().push(tx);
                rx
            }
        }

        let mut st = ChatState::new("s1");
        st.ready = true;
        st.messages = vec![
            Arc::new(DisplayMessage::new(
                "find-user-1",
                Role::User,
                vec![DisplayBlock::text("Tell me about the D10 rule")],
            )),
            Arc::new(DisplayMessage::new(
                "find-asst-1",
                Role::Assistant,
                vec![DisplayBlock::text(
                    "The **D10** reminder says held-out is never visible.\n\n\
                     A second paragraph mentions d10 again, and inline code `use d10` too.",
                )],
            )),
        ];
        let src: Arc<dyn TranscriptSource> = Arc::new(MemSource {
            state: Mutex::new(st),
            subs: Mutex::new(Vec::new()),
        });

        let mut app = TestAppContext::build_with_text_system(
            TestDispatcher::new(0),
            None,
            Arc::new(AppleTextSystem::new()),
        );
        app.update(|cx| {
            gpui_kit::component::init(cx);
            claudius_gpui_theme::apply(ThemeName::Dark, cx);
        });
        let (view, cx) =
            app.add_window_view(|_, cx| TranscriptView::new(src, "s1", ThemeName::Dark, cx));
        cx.simulate_resize(size(px(900.), px(700.)));
        let draw = |cx: &mut gpui::VisualTestContext| {
            for _ in 0..3 {
                cx.run_until_parked();
                cx.update(|w, cx| {
                    w.refresh();
                    w.draw(cx).clear(cx);
                });
            }
        };
        draw(cx);

        // Case-insensitive "d10" with current = find-asst-1 occurrence 1 (the 2nd hit in asst).
        view.update(cx, |v, cx| {
            v.set_find_highlight(
                Some(FindHighlight::literal(
                    "d10",
                    false,
                    Some("find-asst-1".into()),
                    1,
                )),
                cx,
            );
        });
        draw(cx);

        cx.read(|cx| {
            let v = view.read(cx);
            let hits = v.painted_find_hits(cx);
            assert_eq!(hits.len(), 4);
            let lower: Vec<String> = hits.iter().map(|h| h.text.to_lowercase()).collect();
            assert_eq!(lower, vec!["d10", "d10", "d10", "d10"]);
            assert_eq!(
                hits.iter().filter(|h| h.is_current).count(),
                1,
                "exactly one hit should be HL_CURRENT"
            );
            assert_eq!(hits[2].message_uuid, "find-asst-1");
            assert_eq!(hits[2].text, "d10");
            assert!(hits[2].is_current);

            // Verify markdown TextViewState actually received the 3 RangeHighlights on find-asst-1.
            let md_hl = v
                .painted_markdown_highlights("t:find-asst-1:0")
                .expect("assistant markdown block should have RangeHighlights");
            assert_eq!(md_hl.len(), 3);
            assert_eq!(
                md_hl.iter().map(|(_, cur)| *cur).collect::<Vec<_>>(),
                vec![false, true, false]
            );
        });

        // Case-sensitive "d10": only the 2 lowercase hits in find-asst-1 remain.
        view.update(cx, |v, cx| {
            v.set_find_highlight(
                Some(FindHighlight::literal(
                    "d10",
                    true,
                    Some("find-asst-1".into()),
                    0,
                )),
                cx,
            );
        });
        draw(cx);
        cx.read(|cx| {
            let v = view.read(cx);
            let hits = v.painted_find_hits(cx);
            assert_eq!(hits.len(), 2);
            assert!(hits.iter().all(|h| h.text == "d10"));
            assert_eq!(hits.iter().filter(|h| h.is_current).count(), 1);
            assert!(hits[0].is_current);
            assert_eq!(
                v.painted_markdown_highlights("u:find-user-1:0"),
                None,
                "user row has no lowercase d10 so its RangeHighlights must be cleared"
            );
        });

        // Miss: 0 painted hits and markdown highlights cleared.
        view.update(cx, |v, cx| {
            v.set_find_highlight(
                Some(FindHighlight::literal(
                    "zzz-not-in-transcript",
                    false,
                    None,
                    0,
                )),
                cx,
            );
        });
        draw(cx);
        cx.read(|cx| {
            let v = view.read(cx);
            assert!(v.find_highlight().is_some());
            assert_eq!(v.painted_find_hits(cx).len(), 0);
            assert_eq!(v.painted_markdown_highlights("t:find-asst-1:0"), None);
        });

        // Clear (Esc): unregistered and 0 painted hits.
        view.update(cx, |v, cx| v.set_find_highlight(None, cx));
        draw(cx);
        cx.read(|cx| {
            let v = view.read(cx);
            assert!(v.find_highlight().is_none());
            assert_eq!(v.painted_find_hits(cx).len(), 0);
            assert_eq!(v.painted_markdown_highlights("t:find-asst-1:0"), None);
        });
    }
}
