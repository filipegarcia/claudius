//! [`ReleaseNotesScreen`]: the Release notes page on screen over a
//! [`ReleaseNotesData`]. The host keeps one, tells it whenever the route
//! shows the page ([`ReleaseNotesScreen::sync`]: `false` unmounts it, as
//! leaving the route does; coming back starts a new `ClaudiusReleases`,
//! loading again from the shared answer, with the body at the top), and
//! draws it as the content area. Top to bottom (page.tsx:99):
//!
//! - the header: Chat, the FileText icon and "Release notes";
//! - "Claudius" and its blurb;
//! - "Claudius releases" (`ClaudiusReleases`): loading, the build without
//!   notes (and its GitHub link), or the count, the maintenance checkbox,
//!   "Open What's new", the release cards (`ReleaseNoteSection` with
//!   `ChangelogGroups`) or "No user-facing changes recorded yet.", and
//!   "Show older releases";
//! - "Claude Code release notes" and the changelog link;
//! - "Diagnostics" and its `/doctor` link.
//!
//! Where GPUI draws differently from the browser: the checkbox is drawn;
//! a paragraph's inline link is a wrapping row of runs (text, link, text);
//! an entry's scope pill sits beside its text, which wraps in its own
//! column rather than under the pill; upper-cased `tracking-wide` labels
//! use `tracking::tracked`.
//!
//! Links ask the host ([`ReleaseNotesEvent`]): app routes (`/`,
//! `/doctor`), new browser tabs (GitHub, the Claude Code changelog), and
//! "Open What's new" (the window the TS opens from here).
//!
//! Accessibility (U22i), through claudius-a11y: the `<Link>`s and `<a>`s are
//! Links, the `<button>`s Buttons, each named by its text (Diff is described
//! by its `title`); the maintenance checkbox is a CheckBox named by its
//! `<label>`, with its state; "Claudius" is the page's `<h1>` and the
//! sections' `<h2>`s are level 2. Tab visits them in the DOM's order.

use std::sync::Arc;
use std::time::Duration;

use claudius_a11y::{A11yExt as _, A11yExtra, FocusScroll as _, Pressable as _, Role};
use claudius_gpui_theme::text_box::TextBox;
use claudius_gpui_theme::tracking::{TRACKING_WIDE, tracked};
use claudius_gpui_theme::{ThemeName, fonts, hsla, icons};
use claudius_theme::{Rgba, Theme as Tokens, color, tailwind};
use gpui_kit::AnimationExt as _;
use gpui_kit::component::Icon;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AnyView, App, AppContext as _, Context, Div, ElementId, Entity, EventEmitter,
    FontWeight, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    ScrollHandle, Stateful, StatefulInteractiveElement as _, Styled, Subscription, Window, div,
    point, px,
};

use crate::data::ReleaseNotesData;
use crate::notes::{
    ChangelogGroup, GITHUB_RELEASES_URL, ReleaseNote, SeenVersions, is_new_since, since_last_update,
};
use crate::page::{self, Notes, ReleasesPage};

/// The official Claude Code changelog the page links to.
pub const CLAUDE_CODE_CHANGELOG_URL: &str = "https://docs.claude.com/en/release-notes/claude-code";

/// The "Claudius" section's blurb.
pub const BLURB: &str = "A web interface for Claude Code, built on the official Claude Agent SDK. Phases 0 through 16 of the original plan have shipped \u{2014} chat, sessions, permissions, slash commands, memory, MCP, hooks, subagents, settings, plan mode, file context, IDE links, plugins, cost/auth, worktrees, and polish.";

/// What the screen asks of its host.
#[derive(Clone, Debug, PartialEq)]
pub enum ReleaseNotesEvent {
    /// A `<Link href>` into the app (`/`, `/doctor`).
    Navigate(String),
    /// A new browser tab (GitHub, the Claude Code changelog).
    External(String),
    /// "Open What's new" (`openWhatsNew()`).
    OpenWhatsNew,
}

struct Mounted {
    page: ReleasesPage,
    generation: u64,
}

/// The Changelog (Release notes) page's screen.
pub struct ReleaseNotesScreen {
    data: Arc<dyn ReleaseNotesData>,
    mounted: Option<Mounted>,
    generation: u64,
    theme: ThemeName,
    /// `` `v${CLAUDIUS_VERSION}` ``: the release marked "this version".
    current: String,
    /// Last-seen and previous-seen versions for "new since your last update"
    /// badges (CC 2.1.345).
    seen: SeenVersions,
    /// Search input state (created when mounted, cleared on unmount).
    search: Option<(Entity<InputState>, Subscription)>,
    /// `formatReleaseDate` (tests and the screenshots pin the zone).
    date: fn(&str) -> String,
    scroll: ScrollHandle,
}

impl EventEmitter<ReleaseNotesEvent> for ReleaseNotesScreen {}

impl ReleaseNotesScreen {
    /// The screen over `data` for the build `current` (`v0.3.327.0`),
    /// showing nothing until [`Self::sync`].
    pub fn new(
        data: Arc<dyn ReleaseNotesData>,
        current: impl Into<String>,
        _cx: &mut Context<Self>,
    ) -> Self {
        ReleaseNotesScreen {
            data,
            mounted: None,
            generation: 0,
            theme: ThemeName::DEFAULT,
            current: current.into(),
            seen: SeenVersions::default(),
            search: None,
            date: page::format_release_date,
            scroll: ScrollHandle::new(),
        }
    }

    /// Sets the last-seen and previous-seen versions used to badge releases
    /// newer than the user's last update (CC 2.1.345).
    pub fn set_seen_versions(&mut self, seen: SeenVersions, cx: &mut Context<Self>) {
        if self.seen != seen {
            self.seen = seen;
            cx.notify();
        }
    }

    /// The search box's input state, once mounted and rendered.
    pub fn search_input(&self) -> Option<Entity<InputState>> {
        self.search.as_ref().map(|(s, _)| s.clone())
    }

    fn ensure_search_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.mounted.is_none() {
            self.search = None;
            return;
        }
        if self.search.is_none() {
            let input = cx.new(|cx| {
                // `placeholder:text-[var(--muted)]` (release-notes/page.tsx:94,
                // U43a2).
                InputState::new(window, cx)
                    .placeholder("Search releases by version or change\u{2026}")
                    .placeholder_color(claudius_gpui_theme::placeholder_muted(100.))
            });
            let sub = cx.subscribe(&input, |this: &mut Self, input, ev: &InputEvent, cx| {
                if let InputEvent::Change = ev {
                    let text = input.read(cx).value().to_string();
                    this.act(|p| p.set_query(text), cx);
                }
            });
            self.search = Some((input, sub));
        }
    }

    /// How a release's date prints (the default is local time).
    pub fn set_date_format(&mut self, f: fn(&str) -> String) {
        self.date = f;
    }

    /// Scrolls the page's body to `y` px from its top (the screenshots).
    pub fn scroll_to(&mut self, y: f32) {
        self.scroll.set_offset(point(px(0.), px(-y)));
    }

    /// The releases' state, when mounted.
    pub fn page(&self) -> Option<&ReleasesPage> {
        self.mounted.as_ref().map(|m| &m.page)
    }

    /// The route showed (`true`) or left (`false`) the page: showing it
    /// again mounts a new one (loading, the first page, maintenance hidden,
    /// the body at the top).
    pub fn sync(&mut self, shown: bool, theme: ThemeName, cx: &mut Context<Self>) {
        if self.theme != theme {
            self.theme = theme;
            cx.notify();
        }
        match (shown, self.mounted.is_some()) {
            (false, true) => {
                self.mounted = None;
                self.search = None;
                cx.notify();
            }
            (true, false) => {
                self.generation += 1;
                let generation = self.generation;
                self.mounted = Some(Mounted {
                    page: ReleasesPage::new(),
                    generation,
                });
                // A new page's body opens at the top, as the browser's
                // fresh `/release-notes` (its `overflow-y-auto` body,
                // page.tsx:111, is new DOM on each visit): the handle
                // outlives the page it scrolled (U21p6a).
                self.scroll.set_offset(point(px(0.), px(0.)));
                let fut = self.data.release_notes();
                cx.spawn(async move |this, cx| {
                    let notes = fut.await.ok();
                    this.update(cx, |this, cx| {
                        if let Some(m) = this.mounted.as_mut()
                            && m.generation == generation
                        {
                            m.page.loaded(notes);
                            cx.notify();
                        }
                    })
                    .ok();
                })
                .detach();
                cx.notify();
            }
            _ => {}
        }
    }

    /// Runs `f` on the mounted page (tests, the screenshots).
    pub fn act(&mut self, f: impl FnOnce(&mut ReleasesPage), cx: &mut Context<Self>) {
        if let Some(m) = self.mounted.as_mut() {
            f(&mut m.page);
            cx.notify();
        }
    }
}

// ---- drawing --------------------------------------------------------------

/// The page's palette colors.
#[derive(Clone, Copy)]
pub(crate) struct Colors {
    pub(crate) background: Rgba,
    pub(crate) foreground: Rgba,
    pub(crate) panel: Rgba,
    pub(crate) panel_2: Rgba,
    pub(crate) border: Rgba,
    pub(crate) muted: Rgba,
    pub(crate) accent: Rgba,
}

impl Colors {
    pub(crate) fn of(theme: ThemeName) -> Colors {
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

pub(crate) fn h(c: Rgba) -> Hsla {
    hsla(c)
}

/// Tailwind's `/N`.
pub(crate) fn a(c: Rgba, pct: f64) -> Hsla {
    hsla(color::with_opacity(c, pct))
}

pub(crate) fn step(name: &str) -> Rgba {
    tailwind::color(name).unwrap_or_else(|| panic!("{name} is a Tailwind step"))
}

pub(crate) fn icon(name: &str, size: f32, color: Hsla) -> AnyElement {
    match icons::icon(name) {
        Some(i) => Icon::new(i)
            .size(px(size))
            .text_color(color)
            .into_any_element(),
        None => div().size(px(size)).into_any_element(),
    }
}

/// [`icon`] turning as Tailwind's `animate-spin` (`spin 1s linear
/// infinite`); GPUI stills it under reduced motion, as `globals.css` does.
pub(crate) fn spinning_icon(name: &str, size: f32, color: Hsla, id: &'static str) -> AnyElement {
    match icons::icon(name) {
        Some(i) => Icon::new(i)
            .size(px(size))
            .text_color(color)
            .with_animation(
                id,
                gpui_kit::Animation::new(Duration::from_secs(1)).repeat(),
                |icon, delta| {
                    icon.transform(gpui_kit::Transformation::rotate(gpui_kit::percentage(
                        delta,
                    )))
                },
            )
            .into_any_element(),
        None => div().size(px(size)).into_any_element(),
    }
}

pub(crate) fn tooltip(text: String) -> impl Fn(&mut Window, &mut App) -> AnyView {
    move |window, cx| Tooltip::new(text.clone()).build(window, cx)
}

pub(crate) fn text_px<E: Styled>(size: f32, line: f32) -> impl Fn(E) -> E {
    move |d: E| d.text_size(px(size)).line_height(px(line))
}

/// A clickable element with a test selector.
pub(crate) fn hit(id: impl Into<String>) -> Stateful<Div> {
    let id: String = id.into();
    let sel = id.clone();
    div()
        .id(ElementId::Name(id.into()))
        .debug_selector(move || sel.clone())
}

/// An element with a test selector.
pub(crate) fn tagged(id: impl Into<String>) -> Div {
    let id: String = id.into();
    div().debug_selector(move || id.clone())
}

/// An `<h2>`: `text-sm font-medium uppercase tracking-wide text-muted`.
fn h2(id: &'static str, title: &str, mb: f32, c: &Colors) -> A11yExtra<Stateful<Div>> {
    div()
        .id(id)
        .role(Role::Heading)
        .aria_level(2)
        .aria_label(title.to_owned())
        .mb(px(mb))
        .map(text_px(14., 20.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(h(c.muted))
        .child(tracked(title.to_uppercase(), TRACKING_WIDE))
        .a11y()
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
            d.bg(h(c.accent)).child(icon("Check", 9., h(c.background)))
        })
}

/// An entry's text (ChangelogGroups.tsx:18): `text-xs leading-relaxed`,
/// 12 px on 1.625 lines.
const ENTRY_TEXT: f32 = 12.;
const ENTRY_LINE: f32 = ENTRY_TEXT * 1.625;

/// The entry's bullet (ChangelogGroups.tsx:19): `h-1 w-1`, `self-start`,
/// `mt-[0.45em]` of the entry's 12 px: on the first line however many the
/// text takes, its top half a pixel under the capitals' top and its centre
/// 6.75 px over the baseline, as Chromium draws the TS markup (U36f,
/// measured against the shell's shot at 2x).
pub const DOT_SIZE: f32 = 4.;
pub const DOT_TOP: f32 = 0.45 * ENTRY_TEXT;

/// `ChangelogGroups`: the "New / Fixes / Improvements" lists.
fn changelog_groups(groups: &[ChangelogGroup], c: &Colors) -> Div {
    let mut out = div().flex().flex_col().gap(px(12.));
    for g in groups {
        let mut list = div().flex().flex_col().gap(px(4.));
        for e in &g.entries {
            let text = div()
                .flex()
                .items_start()
                .flex_1()
                .min_w_0()
                .when_some(e.scope.clone(), |d, scope| {
                    d.child(
                        div()
                            .flex_none()
                            .mt(px(2.))
                            .mr(px(6.))
                            .rounded(px(4.))
                            .bg(h(c.panel_2))
                            .px(px(4.))
                            .py(px(1.))
                            .font_family(fonts::MONO)
                            .map(text_px(10., 14.))
                            .text_color(h(c.muted))
                            .child(scope),
                    )
                })
                .child(div().flex_1().min_w_0().child(e.text.clone()));
            list = list.child(
                tagged(format!("changelog-entry-{}", e.sha))
                    .flex()
                    .items_start()
                    .gap(px(8.))
                    .map(text_px(ENTRY_TEXT, ENTRY_LINE))
                    .child(
                        tagged(format!("changelog-dot-{}", e.sha))
                            .flex_none()
                            .mt(px(DOT_TOP))
                            .size(px(DOT_SIZE))
                            .rounded_full()
                            .bg(h(c.muted)),
                    )
                    .child(text),
            );
        }
        out = out.child(
            tagged(format!("changelog-group-{}", g.key))
                .child(
                    div()
                        .mb(px(4.))
                        .map(text_px(11., 16.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(h(c.muted))
                        .child(tracked(g.title.to_uppercase(), TRACKING_WIDE)),
                )
                .child(list),
        );
    }
    out
}

/// `ChangelogGroups` for another crate's view (the update modal's "What's
/// new" list, U30): the same lists in `theme`'s colours.
pub fn changelog_groups_view(groups: &[ChangelogGroup], theme: ThemeName) -> Div {
    changelog_groups(groups, &Colors::of(theme))
}

/// `ReleaseNoteSection`: one release (tag, "this version" pill, "new since
/// your last update" pill, date, Diff link, `ChangelogGroups`, and
/// `+N internal changes`), shared by [`ReleaseNotesScreen`] and
/// [`crate::whats_new_view::WhatsNewView`].
pub(crate) fn release_note_section(
    note: &ReleaseNote,
    current: bool,
    new_since: bool,
    date: fn(&str) -> String,
    id_prefix: &str,
    c: &Colors,
    on_diff: impl Fn(String, &mut Window, &mut App) + 'static,
) -> Div {
    let muted = h(c.muted);
    let accent = h(c.accent);
    let emerald = step("emerald-500");
    let url = note.compare_url.clone();
    let head = div()
        .flex()
        .items_baseline()
        .gap(px(8.))
        .child(
            div()
                .font_family(fonts::MONO)
                .map(text_px(12., 16.))
                .font_weight(FontWeight::MEDIUM)
                .child(note.tag.clone()),
        )
        .when(current, |d| {
            d.child(
                tagged(format!("{id_prefix}release-note-current-{}", note.tag))
                    .rounded_full()
                    .border_1()
                    .border_color(a(c.accent, 40.))
                    .bg(a(c.accent, 10.))
                    .px(px(6.))
                    .map(text_px(10., 16.))
                    .text_color(accent)
                    .child("this version"),
            )
        })
        .when(new_since, |d| {
            d.child(
                tagged(format!("{id_prefix}release-notes-new-since-{}", note.tag))
                    .rounded_full()
                    .border_1()
                    .border_color(a(emerald, 40.))
                    .bg(a(emerald, 10.))
                    .px(px(6.))
                    .map(text_px(10., 16.))
                    .text_color(h(emerald))
                    .child("new since your last update"),
            )
        })
        .child(
            div()
                .map(text_px(11., 16.))
                .text_color(muted)
                .child(date(&note.date)),
        )
        .child(
            hit(format!("{id_prefix}release-note-diff-{}", note.tag))
                // ReleaseNoteSection.tsx:30-38: an `<a>` named by its
                // text, described by its `title`.
                .pressable(Role::Link, "Diff", c.accent)
                .aria_description(page::diff_title(note))
                .ml_auto()
                .flex()
                .items_center()
                .gap(px(4.))
                .map(text_px(11., 16.))
                .text_color(muted)
                .cursor_pointer()
                .hover(move |s| s.text_color(accent))
                .tooltip(tooltip(page::diff_title(note)))
                .child("Diff")
                .child(icon("ExternalLink", 12., muted))
                .on_click(move |_, window, cx| on_diff(url.clone(), window, cx))
                .a11y(),
        );
    let body = if note.shown == 0 {
        tagged(format!("{id_prefix}release-note-maintenance-{}", note.tag))
            .map(text_px(12., 16.))
            .text_color(muted)
            .child("Maintenance release \u{2014} internal changes only.")
    } else {
        changelog_groups(&note.groups, c)
    };
    tagged(format!("{id_prefix}release-note-{}", note.tag))
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(head)
        .child(body)
        .when_some(page::hidden_label(note), |d, label| {
            d.child(
                tagged(format!("{id_prefix}release-note-hidden-{}", note.tag))
                    .map(text_px(11., 16.))
                    .text_color(muted)
                    .child(label),
            )
        })
}

impl ReleaseNotesScreen {
    fn header(&self, c: &Colors, cx: &mut Context<Self>) -> Div {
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
                hit("release-notes-back")
                    // page.tsx:103: a `<Link>` named by its text.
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
                        cx.emit(ReleaseNotesEvent::Navigate("/".into()));
                    }))
                    .a11y(),
            )
            .child(div().opacity(0.5).child("\u{b7}"))
            .child(icon("FileText", 14., muted))
            .child(
                tagged("changelog-title")
                    .font_weight(FontWeight::MEDIUM)
                    .child("Changelog"),
            )
    }

    /// `ReleaseNoteSection`: one release in its card.
    fn release(
        &self,
        note: &ReleaseNote,
        since: Option<&str>,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> Div {
        let current = page::is_current(note, &self.current);
        let current_bare = self.current.strip_prefix('v').unwrap_or(&self.current);
        let new_since = is_new_since(&note.tag, since, current_bare);
        let entity = cx.entity().downgrade();
        let section = release_note_section(
            note,
            current,
            new_since,
            self.date,
            "",
            c,
            move |url, _, cx| {
                let _ = entity.update(cx, |_, cx| {
                    cx.emit(ReleaseNotesEvent::External(url));
                });
            },
        );
        div()
            .rounded(px(8.))
            .border_1()
            .border_color(h(c.border))
            .bg(h(c.panel))
            .p(px(12.))
            .child(section)
    }

    /// `ClaudiusReleases`.
    fn releases(&self, p: &ReleasesPage, c: &Colors, cx: &mut Context<Self>) -> Div {
        let muted = h(c.muted);
        let accent = h(c.accent);
        match &p.notes {
            Notes::Loading => {
                return tagged("release-notes-loading")
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .map(text_px(12., 16.))
                    .text_color(muted)
                    .child(spinning_icon(
                        "Loader2",
                        14.,
                        muted,
                        "release-notes-spinner",
                    ))
                    .child("Loading release notes\u{2026}");
            }
            Notes::Unavailable => {
                return tagged("release-notes-unavailable")
                    .flex()
                    .flex_wrap()
                    .gap_x(px(4.))
                    .text_color(muted)
                    .child("This build doesn't include release notes.")
                    .child(
                        hit("release-notes-github")
                            // page.tsx:37: an `<a>` named by its text.
                            .pressable(Role::Link, "See releases on GitHub", c.accent)
                            .text_color(accent)
                            .cursor_pointer()
                            .hover(|s| s.underline())
                            .child("See releases on GitHub")
                            .on_click(cx.listener(|_, _, _, cx| {
                                cx.emit(ReleaseNotesEvent::External(GITHUB_RELEASES_URL.into()));
                            }))
                            .a11y(),
                    );
            }
            Notes::Ready(_) => {}
        }
        let all = p.all().len();
        let maintenance = p.maintenance();
        let searching = p.searching();
        let listed_len = p.listed().len();
        let visible = p.visible();
        let more = p.more();
        let show = p.show_maintenance;
        let current_bare = self.current.strip_prefix('v').unwrap_or(&self.current);
        let since = since_last_update(&self.seen, current_bare);
        let new_count = p.new_count(since.as_deref(), current_bare);
        let emerald = h(step("emerald-500"));

        let search_box = tagged("release-notes-search")
            .relative()
            .flex()
            .items_center()
            .rounded(px(6.))
            .border_1()
            .border_color(h(c.border))
            .bg(h(c.panel))
            // `py-1.5 pl-8 pr-3 text-sm` (page.tsx:94): 34 px around a bare
            // line (U21p13n).
            .pl(px(32.))
            .pr(px(12.))
            .py(px(6.))
            // page.tsx:83: `pointer-events-none absolute left-2.5 top-1/2
            // h-3.5 w-3.5 -translate-y-1/2` on the box's wrapper, 10 px from
            // its outer edge and 10 down; this box draws the border, and an
            // absolute child's insets start inside it (U21p13n3).
            .child(
                div()
                    .debug_selector(|| "release-notes-search-icon".into())
                    .absolute()
                    .left(px(9.))
                    .top(px(9.))
                    .size(px(14.))
                    .child(icon("Search", 14., muted)),
            )
            .when_some(self.search.as_ref().map(|(s, _)| s.clone()), |d, s| {
                d.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(TextBox::SM.bare(Input::new(&s).aria_label("Search the changelog"))),
                )
            });

        let bar = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(px(12.))
            .gap_y(px(4.))
            .map(text_px(12., 16.))
            .text_color(muted)
            .child(tagged("release-notes-summary").child(if searching {
                page::search_summary(listed_len, all)
            } else {
                page::summary(all)
            }))
            .when_some(
                since.as_deref().filter(|_| new_count > 0),
                |d, since_ver| {
                    d.child(
                        tagged("release-notes-new-summary")
                            .text_color(emerald)
                            .child(page::new_since_summary(new_count, since_ver)),
                    )
                },
            )
            .when(maintenance > 0 && !searching, |d| {
                d.child(
                    hit("release-notes-show-maintenance")
                        // page.tsx:109-118: a checkbox named by its `<label>`.
                        .pressable(
                            Role::CheckBox,
                            page::maintenance_label(maintenance),
                            c.accent,
                        )
                        .toggle(show)
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .cursor_pointer()
                        .child(checkbox(show, c))
                        .child(page::maintenance_label(maintenance))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.act(|p| p.set_show_maintenance(!show), cx);
                        }))
                        .a11y(),
                )
            })
            .child(
                hit("release-notes-whats-new")
                    // page.tsx:119: a `<button>` named by its text.
                    .pressable(Role::Button, "Open What's new", c.accent)
                    .ml_auto()
                    .text_color(accent)
                    .cursor_pointer()
                    .hover(|s| s.underline())
                    .child("Open What's new")
                    .on_click(cx.listener(|_, _, _, cx| {
                        cx.emit(ReleaseNotesEvent::OpenWhatsNew);
                    }))
                    .a11y(),
            );
        let list = if visible.is_empty() {
            if searching {
                tagged("release-notes-no-matches")
                    .text_color(muted)
                    .child(page::no_matches_label(&p.query))
            } else {
                tagged("release-notes-empty")
                    .text_color(muted)
                    .child("No user-facing changes recorded yet.")
            }
        } else {
            let mut l = tagged("release-notes-history")
                .flex()
                .flex_col()
                .gap(px(12.));
            for note in visible {
                l = l.child(self.release(note, since.as_deref(), c, cx));
            }
            l
        };
        let hover = h(c.panel_2);
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(search_box)
            .child(bar)
            .child(list)
            .when(more > 0, |d| {
                d.child(
                    div().flex().child(
                        hit("release-notes-more")
                            // page.tsx:85-91: a `<button>` named by its text.
                            .pressable(Role::Button, page::more_label(more), c.accent)
                            .rounded(px(4.))
                            .border_1()
                            .border_color(h(c.border))
                            .px(px(12.))
                            .py(px(6.))
                            .map(text_px(12., 16.))
                            .cursor_pointer()
                            .hover(move |s| s.bg(hover))
                            .child(page::more_label(more))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.act(ReleasesPage::show_more, cx);
                            }))
                            .a11y(),
                    ),
                )
            })
    }

    fn claude_code(&self, c: &Colors, cx: &mut Context<Self>) -> Div {
        let hover = a(c.accent, 20.);
        div()
            .child(h2("release-notes-cc-heading", "Claude Code release notes", 8., c))
            .child(
                div()
                    .mb(px(12.))
                    .text_color(h(c.muted))
                    .child("The agent and tool behavior come from the Claude Agent SDK and Claude Code itself. Their official changelog is here:"),
            )
            .child(
                div().flex().child(
                    hit("release-notes-cc-changelog")
                        // page.tsx:138-145: an `<a>` named by its text.
                        .pressable(Role::Link, "Claude Code changelog", c.accent)
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(a(c.accent, 40.))
                        .bg(a(c.accent, 10.))
                        .px(px(12.))
                        .py(px(6.))
                        .text_color(h(c.accent))
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover))
                        .child("Claude Code changelog")
                        .child(icon("ExternalLink", 14., h(c.accent)))
                        .on_click(cx.listener(|_, _, _, cx| {
                            cx.emit(ReleaseNotesEvent::External(
                                CLAUDE_CODE_CHANGELOG_URL.into(),
                            ));
                        }))
                        .a11y(),
                ),
            )
    }

    fn diagnostics(&self, c: &Colors, cx: &mut Context<Self>) -> Div {
        div()
            .child(h2(
                "release-notes-diagnostics-heading",
                "Diagnostics",
                8.,
                c,
            ))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_x(px(4.))
                    .text_color(h(c.muted))
                    .child("If something looks off, run")
                    .child(
                        hit("release-notes-doctor")
                            // page.tsx:153: a `<Link>` named by its text.
                            .pressable(Role::Link, "/doctor", c.accent)
                            .text_color(h(c.accent))
                            .cursor_pointer()
                            .hover(|s| s.underline())
                            .child("/doctor")
                            .on_click(cx.listener(|_, _, _, cx| {
                                cx.emit(ReleaseNotesEvent::Navigate("/doctor".into()));
                            }))
                            .a11y(),
                    )
                    .child(
                        "\u{2014} it checks Node, the SDK, auth, ~/.claude permissions, and git.",
                    ),
            )
    }
}

impl Render for ReleaseNotesScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_search_input(window, cx);
        let c = Colors::of(self.theme);
        let root = div()
            .id("release-notes-screen")
            .debug_selector(|| "release-notes-screen".into())
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .size_full()
            .overflow_hidden()
            .bg(h(c.background))
            .text_color(h(c.foreground))
            .font_family(fonts::SANS);
        let Some(m) = self.mounted.as_ref() else {
            return root;
        };
        let page = m.page.clone();
        let content = div().flex().justify_center().child(
            div()
                .w_full()
                .max_w(px(768.))
                .px(px(24.))
                .py(px(32.))
                .flex()
                .flex_col()
                .gap(px(20.))
                .map(text_px(14., 20.))
                .child(
                    div()
                        .child(
                            // page.tsx:114: the page's `<h1>`.
                            div()
                                .id("release-notes-title")
                                .role(Role::Heading)
                                .aria_level(1)
                                .aria_label("Claudius")
                                .mb(px(8.))
                                .map(text_px(24., 32.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("Claudius")
                                .a11y(),
                        )
                        .child(div().text_color(h(c.muted)).child(BLURB)),
                )
                .child(
                    div()
                        .child(h2(
                            "release-notes-releases-heading",
                            "Claudius releases",
                            12.,
                            &c,
                        ))
                        .child(self.releases(&page, &c, cx)),
                )
                .child(self.claude_code(&c, cx))
                .child(self.diagnostics(&c, cx)),
        );
        root.child(self.header(&c, cx)).child(
            div()
                .id("release-notes-scroll")
                .debug_selector(|| "release-notes-scroll".into())
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                // A control Tab focuses is scrolled into view (U22k2a), as
                // a browser does in the TS's `overflow-auto`.
                .scroll_focus_into_view(&self.scroll)
                .child(content),
        )
    }
}
