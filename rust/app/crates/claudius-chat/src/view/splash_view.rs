//! The new-session splash on screen (T07b2d): `SplashScreen.tsx` over
//! [`crate::splash`]. The mark, the greeting, the chips and the toolbar
//! under them, in `MessageList`'s splash column (the pills under them are
//! the view's).
//!
//! The splash mounts when it first shows: it asks the source for the
//! workspace's chips ([`TranscriptSource::splash_examples`]), again when
//! the workspace changes, and forgets them when it goes, as the hook's
//! state does with the component. A chip sends itself as a prompt
//! ([`RowAction::RunCommand`], `onPickExample`, `ChatSurface`'s
//! `handleSend`).
//!
//! **The edit mode (T07b2d1).** The pencil ("Edit dashboard") opens the
//! editor over working copies of the chips and the name ([`SplashDraft`]):
//! a "Your name" field, one field per chip with its trash button, "Add
//! suggestion" below 12, and Save / Cancel / "Reset to defaults" with the
//! count. Save sends `PUT /api/splash-examples`
//! ([`TranscriptSource::splash_save`]) and closes the editor once it lands;
//! a failed one leaves it open with its draft, as the component's
//! unhandled rejection does. Reset sends `DELETE`
//! ([`TranscriptSource::splash_reset`]) and puts the defaults in the
//! editor. The fields are index-keyed, as React's `key={i}`: removing a row
//! shifts the values up and drops the last field.
//!
//! **Focus.** The component moves no focus: a control that goes away
//! under the focus (Cancel when the editor closes, Reset, "Add suggestion"
//! at 12, the last row's trash) leaves Chromium's sequential focus
//! navigation starting point where it was, so Tab and Shift-Tab go on from
//! there. Natively the focus moves to an invisible anchor painted in that
//! place (not a Tab stop, no node), which leaves as soon as the focus does.
//!
//! **Disabled (T07b2d4).** While a Save or Reset is out, Save, Cancel and
//! Reset are `<button disabled>`: marked disabled, neither focusable nor
//! clickable, out of the Tab order, back in it once re-enabled. Chromium
//! blurs a focused button that goes disabled (and one a mouse press lands
//! on), leaving its starting point on the button: Tab goes on after it and
//! Shift-Tab before it, even once it is enabled again. Natively the anchor
//! stands for the button ([`Anchor::On`]): painted where it is, the button
//! no Tab stop while the anchor has the focus. The disabled button keeps
//! its own handle too, as no Tab stop (`clickable_or_disabled`, T07b2d6e):
//! a focus that reaches it anyway keeps its place, and the Tab key goes on
//! from there.
//!
//! **The toolbar's first `<button>`.** React keeps the pencil's `<button>`
//! for Save when the editor opens, and Save's for the pencil when it
//! closes (the fragment's children are reconciled against the lone
//! button by position): a focus on the pencil stays on Save, and a Cancel
//! that goes under the focus, or a Save whose answer lands, leaves it
//! after the pencil (`rust/scripts/splash-focus.test.mjs`: SplashScreen.tsx
//! in headless Chromium).
//!
//! [`TranscriptSource::splash_examples`]: crate::source::TranscriptSource::splash_examples
//! [`TranscriptSource::splash_save`]: crate::source::TranscriptSource::splash_save
//! [`TranscriptSource::splash_reset`]: crate::source::TranscriptSource::splash_reset

use std::sync::Arc;

use claudius_a11y::{A11yExt as _, A11yExtra, Pressable as _, Role as AxRole};
use claudius_client::effect::FetchOutcome;
use claudius_core::js_string;
use claudius_gpui_theme::picture::Picture;
use claudius_gpui_theme::tracking::{TRACKING_TIGHT, tracked_text};
use claudius_gpui_theme::{ThemeName, icons};
use gpui_kit::component::Icon;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Div, Entity, FocusHandle, Focusable as _,
    FontWeight, Hsla, Image, ImageFormat, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, PictureFit, Stateful, StatefulInteractiveElement as _, Styled,
    Subscription, Window, div, px,
};

use super::{Colors, RowAction, TranscriptView, a, h, tip};
use crate::source::NO_TRANSPORT;
use crate::splash::{self, SplashData, SplashDraft};

/// The Claudius silhouette (`public/claudius.svg`, `fill="#000"`): the
/// same file the welcome page draws (claudius-workspaces-ui).
const MARK_SVG: &str = include_str!("../../../claudius-workspaces-ui/assets/claudius.svg");

/// The splash's state.
#[derive(Default)]
pub(super) struct Splash {
    /// It showed in the last frame (`SplashScreen` is mounted).
    mounted: bool,
    /// The workspace its chips were asked for.
    asked_for: Option<Option<String>>,
    /// One more for each request; an answer to an older one is dropped
    /// (the hook's `AbortController`).
    generation: u64,
    /// One more each time the splash goes: a Save or Reset that lands
    /// after it is dropped (a workspace switch keeps it, as the hook's
    /// `save` has no abort).
    life: u64,
    data: SplashData,
    /// The greeting, and the name and fixed clock it was worked out at
    /// (`useMemo(…, [displayName])`: it changes with the name, not with
    /// the clock; a fixed clock is the tests' and the screenshots').
    greeting: Option<(Option<String>, Option<f64>, String)>,
    /// The mark in the theme's foreground.
    mark: Option<(ThemeName, Picture)>,
    /// The editor, while it is open (`editing`).
    edit: Option<Editor>,
    /// A Save or a Reset is on its way (`saving`).
    saving: bool,
    /// The controls' focus handles, made on the first frame.
    focus: Option<SplashFocus>,
    /// Where the focus anchor is drawn, while it has the focus.
    anchor_at: Option<Anchor>,
}

/// The open editor: the working copies and their fields.
struct Editor {
    draft: SplashDraft,
    /// The name field, made on the editor's first frame.
    name: Option<Field>,
    /// One field per row, by index.
    rows: Vec<Field>,
}

struct Field {
    input: Entity<InputState>,
    /// The placeholder it shows.
    placeholder: String,
    _sub: Subscription,
}

/// Which field typed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Which {
    Name,
    Row(usize),
}

/// The focus handles of the controls that can go away under the focus,
/// and the anchor that takes it then.
struct SplashFocus {
    pencil: FocusHandle,
    save: FocusHandle,
    cancel: FocusHandle,
    reset: FocusHandle,
    add: FocusHandle,
    /// One per row, by index.
    trash: Vec<FocusHandle>,
    /// Not a Tab stop: Tab and Shift-Tab go on from where it is painted.
    anchor: FocusHandle,
}

/// Where a control that had the focus was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Anchor {
    /// After the last row, before "Add suggestion".
    GridEnd,
    /// After the pencil: the editor closed under the focus.
    AfterPencil,
    /// Where a toolbar button is (Reset: or was, after Cancel), standing
    /// for it: that button is no Tab stop while the anchor has the focus.
    On(Tool),
}

/// The buttons a save disables.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tool {
    Save,
    Cancel,
    Reset,
}

impl SplashFocus {
    fn tool(&self, tool: Tool) -> &FocusHandle {
        match tool {
            Tool::Save => &self.save,
            Tool::Cancel => &self.cancel,
            Tool::Reset => &self.reset,
        }
    }
}

/// A lucide icon in the text color around it (`currentColor`).
fn glyph(name: &str, size: f32) -> Option<Icon> {
    icons::icon(name).map(|i| Icon::new(i).size(px(size)))
}

impl TranscriptView {
    /// The splash went away: its chips, greeting and editor go with it,
    /// and an answer still on its way is dropped.
    pub(super) fn splash_gone(&mut self) {
        if self.splash.mounted {
            self.splash = Splash {
                generation: self.splash.generation + 1,
                life: self.splash.life + 1,
                mark: self.splash.mark.take(),
                ..Splash::default()
            };
        }
    }

    /// Mounts the splash, or asks again for a new workspace
    /// (`useEffect(…, [activeWorkspaceId])`).
    fn splash_mount(&mut self, cx: &mut Context<Self>) {
        let workspace = self.peers.workspace_id.clone();
        if self.splash.mounted && self.splash.asked_for.as_ref() == Some(&workspace) {
            return;
        }
        self.splash.mounted = true;
        self.splash.asked_for = Some(workspace);
        self.splash.generation += 1;
        let generation = self.splash.generation;
        let Some(rx) = self.source.splash_examples() else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let outcome = rx
                .await
                .unwrap_or_else(|_| FetchOutcome::Failed(NO_TRANSPORT.into()));
            let _ = this.update(cx, |v, cx| {
                if v.splash.mounted && v.splash.generation == generation {
                    v.splash.data.read(&outcome);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The chips and the greeting's name the splash shows.
    pub fn splash_data(&self) -> &SplashData {
        &self.splash.data
    }

    /// The editor's working copies while it is open.
    pub fn splash_draft(&self) -> Option<&SplashDraft> {
        self.splash.edit.as_ref().map(|e| &e.draft)
    }

    /// A Save or Reset is on its way.
    pub fn splash_saving(&self) -> bool {
        self.splash.saving
    }

    /// Which splash control has the focus (tests): `edit` (the pencil),
    /// `save`, `cancel`, `reset`, `add`, `remove-N`, `name`, `input-N`, or
    /// `anchor` (where a control that went had it).
    pub fn splash_focused(&self, window: &Window, cx: &gpui_kit::App) -> Option<String> {
        if let Some(edit) = &self.splash.edit {
            let is = |f: &Field| f.input.read(cx).focus_handle(cx).is_focused(window);
            if edit.name.as_ref().is_some_and(is) {
                return Some("name".into());
            }
            if let Some(i) = edit.rows.iter().position(is) {
                return Some(format!("input-{i}"));
            }
        }
        let f = self.splash.focus.as_ref()?;
        for (name, h) in [
            ("edit", &f.pencil),
            ("save", &f.save),
            ("cancel", &f.cancel),
            ("reset", &f.reset),
            ("add", &f.add),
            ("anchor", &f.anchor),
        ] {
            if h.is_focused(window) {
                return Some(name.into());
            }
        }
        f.trash
            .iter()
            .position(|h| h.is_focused(window))
            .map(|i| format!("remove-{i}"))
    }

    /// Types `text` into the name field (`None`) or row `row`'s, as a
    /// paste over its whole text would (tests).
    pub fn splash_type(
        &mut self,
        row: Option<usize>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(edit) = &self.splash.edit else {
            return;
        };
        let field = match row {
            None => edit.name.as_ref(),
            Some(i) => edit.rows.get(i),
        };
        let Some(input) = field.map(|f| f.input.clone()) else {
            return;
        };
        let text = text.to_owned();
        input.update(cx, |s, cx| {
            s.select_all(window, cx);
            s.replace(text, window, cx);
        });
    }

    /// The pencil: `startEdit`.
    fn splash_start_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.splash.edit.is_some() {
            return;
        }
        self.splash.edit = Some(Editor {
            draft: SplashDraft::start(&self.splash.data),
            name: None,
            rows: Vec::new(),
        });
        if let Some(f) = &self.splash.focus {
            if f.pencil.is_focused(window) {
                // The pencil's `<button>` is Save's now: the focus (and a
                // keyboard focus's ring) stays on it.
                let save = f.save.clone();
                window.focus(&save, cx);
            } else if f.anchor.is_focused(window)
                && self.splash.anchor_at == Some(Anchor::AfterPencil)
            {
                // (A press that didn't focus the pencil: VoiceOver's.)
                self.splash.anchor_at = Some(Anchor::On(Tool::Save));
            }
        }
        cx.notify();
    }

    /// Cancel: `cancelEdit`.
    fn splash_cancel_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.splash.saving {
            return;
        }
        self.splash_close(window, cx);
    }

    /// The editor closes. Save's `<button>` is the pencil's now, so a focus
    /// on Save stays on the pencil; one on Cancel or Reset, or the anchor
    /// standing for a toolbar button, is left after the pencil.
    fn splash_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.splash.edit = None;
        if let Some(f) = &self.splash.focus {
            if f.save.is_focused(window) {
                let pencil = f.pencil.clone();
                window.focus(&pencil, cx);
            } else if f.anchor.is_focused(window)
                && matches!(self.splash.anchor_at, Some(Anchor::On(_)))
            {
                self.splash.anchor_at = Some(Anchor::AfterPencil);
            }
        }
        self.splash_reanchor(
            |f| vec![&f.cancel, &f.reset],
            Anchor::AfterPencil,
            window,
            cx,
        );
        cx.notify();
    }

    /// A Save or Reset went out: a toolbar button that had the focus loses
    /// it, as a focused `<button>` does when it goes disabled, to the
    /// anchor standing for it.
    fn splash_disabled_under_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(f) = &self.splash.focus else { return };
        if let Some(tool) = [Tool::Save, Tool::Cancel, Tool::Reset]
            .into_iter()
            .find(|t| f.tool(*t).is_focused(window))
        {
            self.splash_stand_for(tool, window, cx);
        }
    }

    /// The anchor takes the focus where `tool` is, standing for it.
    fn splash_stand_for(&mut self, tool: Tool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(f) = &self.splash.focus else { return };
        let anchor = f.anchor.clone();
        self.splash.anchor_at = Some(Anchor::On(tool));
        window.focus(&anchor, cx);
        cx.notify();
    }

    /// When one of `handles` has the focus, the anchor takes it at `at`.
    fn splash_reanchor(
        &mut self,
        handles: impl FnOnce(&SplashFocus) -> Vec<&FocusHandle>,
        at: Anchor,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(f) = &self.splash.focus else { return };
        if handles(f).iter().any(|h| h.is_focused(window)) {
            let anchor = f.anchor.clone();
            self.splash.anchor_at = Some(at);
            window.focus(&anchor, cx);
        }
    }

    /// Save: `commitEdit`. The draft's rows trimmed, blanks left out, the
    /// name trimmed or `null`; the editor closes once the save lands.
    fn splash_commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.splash.saving {
            return;
        }
        let Some(edit) = &self.splash.edit else {
            return;
        };
        let Some(rx) = self.source.splash_save(&edit.draft.save()) else {
            // `fetch` rejects at once: the editor stays as it is.
            return;
        };
        self.splash.saving = true;
        self.splash_disabled_under_focus(window, cx);
        let life = self.splash.life;
        cx.spawn_in(window, async move |this, cx| {
            let outcome = rx
                .await
                .unwrap_or_else(|_| FetchOutcome::Failed(NO_TRANSPORT.into()));
            let _ = this.update_in(cx, |v, window, cx| {
                if v.splash.life != life {
                    return;
                }
                v.splash.saving = false;
                if v.splash.data.read_saved(&outcome) {
                    v.splash_close(window, cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// "Reset to defaults": `resetToDefaults`. Once the reset lands the
    /// editor holds the defaults and no name.
    fn splash_reset_defaults(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.splash.saving || self.splash.edit.is_none() {
            return;
        }
        let Some(rx) = self.source.splash_reset() else {
            return;
        };
        self.splash.saving = true;
        self.splash_disabled_under_focus(window, cx);
        let life = self.splash.life;
        // Reset going (neither customized nor named any more) can't take
        // the focus with it: it lost it when it went disabled, and the
        // anchor standing for it stays where it was, after Cancel.
        cx.spawn_in(window, async move |this, cx| {
            let outcome = rx
                .await
                .unwrap_or_else(|_| FetchOutcome::Failed(NO_TRANSPORT.into()));
            let _ = this.update(cx, |v, cx| {
                if v.splash.life != life {
                    return;
                }
                v.splash.saving = false;
                if v.splash.data.read_reset(&outcome)
                    && let Some(edit) = &mut v.splash.edit
                {
                    edit.draft.reset(&v.splash.data);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// A row's trash: `removeAt(i)`. The rows below move up a field; the
    /// last field goes, and its focus to the grid's end.
    fn splash_remove_row(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = &mut self.splash.edit else {
            return;
        };
        let last = edit.draft.examples.len().saturating_sub(1);
        edit.draft.remove_at(i);
        let gone_input = edit.rows.get(last).map(|f| f.input.clone());
        let input_focused =
            gone_input.is_some_and(|input| input.read(cx).focus_handle(cx).is_focused(window));
        if input_focused {
            if let Some(f) = &self.splash.focus {
                let anchor = f.anchor.clone();
                self.splash.anchor_at = Some(Anchor::GridEnd);
                window.focus(&anchor, cx);
            }
        } else {
            self.splash_reanchor(
                |f| f.trash.get(last).into_iter().collect(),
                Anchor::GridEnd,
                window,
                cx,
            );
        }
        cx.notify();
    }

    /// "Add suggestion": `addRow`. At the limit it goes, and its focus to
    /// the grid's end.
    fn splash_add_row(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = &mut self.splash.edit else {
            return;
        };
        if !edit.draft.add_row(&self.splash.data) {
            return;
        }
        if !self.splash.data.can_add(edit.draft.examples.len()) {
            self.splash_reanchor(|f| vec![&f.add], Anchor::GridEnd, window, cx);
        }
        cx.notify();
    }

    /// A field's `onChange`: the draft takes its text, cut to its
    /// `maxLength` as Chromium cuts an insertion.
    fn splash_typed(
        &mut self,
        which: Which,
        input: &Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let limits = self.splash.data.limits;
        let Some(edit) = &mut self.splash.edit else {
            return;
        };
        let (old, max) = match which {
            Which::Name => (&mut edit.draft.name, limits.name_max_len),
            Which::Row(i) => match edit.draft.examples.get_mut(i) {
                Some(s) => (s, limits.max_len),
                None => return,
            },
        };
        let max = splash::html_max_length(max).unwrap_or(usize::MAX);
        // What the field can't show stays until its text changes (GF772).
        let shown = in_field(old);
        if input.read(cx).value().as_ref() != shown {
            let next = claudius_gpui_theme::max_length::keep(input, &shown, max, window, cx);
            if next != shown {
                *old = next;
            }
        }
        cx.notify();
    }

    /// The editor's fields and the controls' focus handles, made and kept
    /// in step with the draft.
    fn splash_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focus = self.splash.focus.get_or_insert_with(|| SplashFocus {
            pencil: cx.focus_handle().tab_stop(true),
            save: cx.focus_handle().tab_stop(true),
            cancel: cx.focus_handle().tab_stop(true),
            reset: cx.focus_handle().tab_stop(true),
            add: cx.focus_handle().tab_stop(true),
            trash: Vec::new(),
            anchor: cx.focus_handle(),
        });
        let anchor_focused = focus.anchor.is_focused(window);
        if !anchor_focused {
            self.splash.anchor_at = None;
        }
        let placeholder =
            js_string::lossy(&splash::name_placeholder(&self.splash.data)).into_owned();
        let Some(edit) = &mut self.splash.edit else {
            return;
        };
        let rows = edit.draft.examples.len();
        focus
            .trash
            .resize_with(rows, || cx.focus_handle().tab_stop(true));
        let name = edit.draft.name.clone();
        match &mut edit.name {
            Some(f) => {
                // `displayNameFallback` landed (or changed) under the editor.
                if f.placeholder != placeholder {
                    f.placeholder = placeholder.clone();
                    f.input
                        .update(cx, |s, cx| s.set_placeholder(placeholder, window, cx));
                }
                sync_value(&f.input, &name, window, cx);
            }
            None => edit.name = Some(field(Which::Name, placeholder, name, window, cx)),
        }
        edit.rows.truncate(rows);
        for (i, text) in edit.draft.examples.clone().into_iter().enumerate() {
            match edit.rows.get(i) {
                Some(f) => sync_value(&f.input, &text, window, cx),
                None => edit.rows.push(field(
                    Which::Row(i),
                    splash::suggestion_placeholder(i),
                    text,
                    window,
                    cx,
                )),
            }
        }
    }

    /// The greeting, worked out again when the name (or a fixed clock)
    /// changed.
    fn splash_greeting(&mut self) -> String {
        let name = self.splash.data.display_name();
        let name = name.map(|n| js_string::lossy(n).into_owned());
        let fixed = self.now_ms;
        if let Some((n, f, g)) = &self.splash.greeting
            && *n == name
            && *f == fixed
        {
            return g.clone();
        }
        let g = splash::greeting_at(name.as_deref(), self.clock_ms());
        self.splash.greeting = Some((name, fixed, g.clone()));
        g
    }

    /// The mark in the theme's foreground (`color="var(--foreground)"`).
    fn splash_mark(&mut self, c: &Colors, cx: &mut App) -> Picture {
        if let Some((t, m)) = &self.splash.mark
            && *t == self.theme
        {
            return m.clone();
        }
        let [r, g, b, _] = c.foreground.to_rgba8();
        let svg = MARK_SVG.replace("fill=\"#000\"", &format!("fill=\"#{r:02x}{g:02x}{b:02x}\""));
        let image = Arc::new(Image::from_bytes(ImageFormat::Svg, svg.into_bytes()));
        let m = Picture::open(image, PictureFit::FULL, cx);
        self.splash.mark = Some((self.theme, m.clone()));
        m
    }

    /// The focus anchor, when it is drawn at `at`: no size, out of the
    /// layout's flow, so it moves nothing.
    fn splash_anchor(&self, at: Anchor) -> Option<AnyElement> {
        if self.splash.anchor_at != Some(at) {
            return None;
        }
        let f = self.splash.focus.as_ref()?;
        Some(
            div()
                .id("splash-focus-anchor")
                .debug_selector(|| "splash-focus-anchor".into())
                .absolute()
                .track_focus(&f.anchor)
                .into_any_element(),
        )
    }

    /// `SplashScreen` (SplashScreen.tsx:124-260): the mark, the greeting,
    /// the name row while editing, the grid, and the toolbar, across the
    /// splash column.
    pub(super) fn splash_head(
        &mut self,
        c: &Colors,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.splash_mount(cx);
        self.splash_fields(window, cx);
        let mark = self.splash_mark(c, cx);
        let greeting = self.splash_greeting();
        let cols = splash::columns(f32::from(window.viewport_size().width));
        let mut cells: Vec<AnyElement> = Vec::new();
        let mut add = None;
        match &self.splash.edit {
            Some(edit) => {
                for i in 0..edit.rows.len() {
                    cells.push(self.splash_edit_row(i, c, window, cx).into_any_element());
                }
                if self.splash.data.can_add(edit.rows.len()) {
                    add = Some(self.splash_add(c, cx).into_any_element());
                }
            }
            None => {
                for (i, text) in self.splash.data.examples.clone().iter().enumerate() {
                    cells.push(self.splash_chip(i, text, c, cx).into_any_element());
                }
            }
        }
        // The grid's end, before "Add suggestion" (or the grid's last
        // child without it).
        let mut grid_end = self.splash_anchor(Anchor::GridEnd);
        if let Some(add_el) = add {
            cells.push(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .children(grid_end.take())
                    .child(add_el)
                    .into_any_element(),
            );
        }
        // `grid … gap-3 sm:grid-cols-2`: rows of `cols` equal cells (no
        // padding of their own, so a chip's doesn't widen its column), each
        // row as tall as its tallest chip (the grid's `stretch`), a short
        // last row keeping its column width.
        let mut grid = div()
            .debug_selector(|| "splash-examples".into())
            .w_full()
            .max_w(px(splash::GRID_MAX_W))
            .flex()
            .flex_col()
            .gap(px(splash::GRID_GAP));
        let mut cells = cells.into_iter().peekable();
        while cells.peek().is_some() {
            let mut line = div().flex().gap(px(splash::GRID_GAP));
            let mut n = 0;
            for cell in cells.by_ref().take(cols) {
                line = line.child(div().flex_1().min_w_0().flex().child(cell));
                n += 1;
            }
            for _ in n..cols {
                line = line.child(div().flex_1());
            }
            grid = grid.child(line);
        }
        let grid = grid.children(grid_end);
        let name_row = self
            .splash
            .edit
            .is_some()
            .then(|| self.splash_name_row(c, window, cx));
        let toolbar = self.splash_toolbar(c, cx);
        div()
            .debug_selector(|| "splash".into())
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .child(
                // `role="img" aria-label="Claudius"`, `mb-4 opacity-80`.
                div()
                    .id("splash-mark")
                    .debug_selector(|| "splash-mark".into())
                    .role(AxRole::Image)
                    .aria_label(splash::MARK_LABEL)
                    .mb(px(splash::MARK_MB))
                    .opacity(splash::MARK_OPACITY)
                    .child(mark.img().w(px(splash::MARK_W)).h(px(splash::MARK_H)))
                    .a11y(),
            )
            .child(
                // The `<h1>`: `mb-6 text-3xl font-semibold tracking-tight`,
                // the letter-spacing in lines that wrap as Chromium's
                // (T07b2d2).
                div()
                    .id("splash-greeting")
                    .debug_selector(|| "splash-greeting".into())
                    .role(AxRole::Heading)
                    .aria_level(1)
                    .aria_label(greeting.clone())
                    .mb(px(splash::GREETING_MB))
                    .text_size(px(splash::GREETING_SIZE))
                    .line_height(px(splash::GREETING_LEADING))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_center()
                    .text_color(h(c.foreground))
                    .child(tracked_text(greeting, TRACKING_TIGHT))
                    .a11y(),
            )
            .children(name_row)
            .child(grid)
            .child(toolbar)
            .into_any_element()
    }

    /// One chip (SplashScreen.tsx:172-185): a button named by its text and
    /// described by its `title="Send as prompt"`, that sends it.
    fn splash_chip(
        &self,
        index: usize,
        text: &str,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let text = js_string::lossy(text).into_owned();
        let prompt = text.clone();
        let (accent, panel_2, fg) = (c.accent, c.panel_2, c.foreground);
        div()
            .id(("splash-example", index))
            .debug_selector(move || format!("splash-example-{index}"))
            .pressable(AxRole::Button, text.clone(), c.accent)
            // The `title`, which also describes the button.
            .aria_description(splash::CHIP_TITLE)
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .rounded(px(splash::CHIP_RADIUS))
            .border_1()
            .border_color(h(c.border))
            .bg(a(c.panel, 40.))
            .px(px(splash::CHIP_PX))
            .py(px(splash::CHIP_PY))
            .text_size(px(splash::CHIP_TEXT))
            .line_height(px(splash::CHIP_LEADING))
            .text_color(h(c.muted))
            .cursor_pointer()
            .hover(move |s| {
                s.border_color(a(accent, 60.))
                    .bg(a(panel_2, 60.))
                    .text_color(h(fg))
            })
            .tooltip(tip(splash::CHIP_TITLE.into()))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.row_action(RowAction::RunCommand(prompt.clone()), Some(window), cx)
            }))
            .child(div().flex_1().min_w_0().child(text))
            .a11y()
    }

    /// The editor's name row (SplashScreen.tsx:137-158): the label, and
    /// the field its `htmlFor` names; the row's border takes the accent
    /// while the field has the focus (`focus-within`).
    fn splash_name_row(&self, c: &Colors, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(input) = self
            .splash
            .edit
            .as_ref()
            .and_then(|e| e.name.as_ref())
            .map(|f| f.input.clone())
        else {
            return div().into_any_element();
        };
        let focused = input.read(cx).focus_handle(cx).is_focused(window);
        let label_input = input.clone();
        div()
            .debug_selector(|| "splash-name-row".into())
            .mb(px(splash::NAME_MB))
            .flex()
            .w_full()
            .max_w(px(splash::NAME_MAX_W))
            .items_center()
            .gap(px(splash::NAME_GAP))
            .rounded(px(splash::CHIP_RADIUS))
            .border_1()
            .border_color(within(focused, c))
            .bg(a(c.panel, 40.))
            .px(px(splash::NAME_PX))
            .py(px(splash::NAME_PY))
            .text_size(px(splash::CHIP_TEXT))
            .line_height(px(splash::CHIP_LEADING))
            .child(
                // A press on the `<label>` focuses its field.
                div()
                    .id("splash-name-label")
                    .debug_selector(|| "splash-name-label".into())
                    .flex_none()
                    .text_color(h(c.muted))
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        window.prevent_default();
                        label_input.update(cx, |s, cx| s.focus(window, cx));
                    })
                    .child(splash::NAME_LABEL),
            )
            .child(
                div()
                    .debug_selector(|| "splash-name-field".into())
                    .flex_1()
                    .min_w_0()
                    .child(
                        // `Styled::h`: `Input::h` is a multi-line field's.
                        Styled::h(
                            Input::new(&input)
                                .appearance(false)
                                .aria_label(splash::NAME_LABEL)
                                .text_size(px(splash::CHIP_TEXT))
                                .px(px(splash::NAME_INPUT_PX))
                                .py(px(splash::NAME_INPUT_PY)),
                            px(splash::CHIP_LEADING + 2. * splash::NAME_INPUT_PY),
                        ),
                    ),
            )
            .into_any_element()
    }

    /// One edit row (`EditRow`, SplashScreen.tsx:283-312): the field named
    /// by its placeholder ("Suggestion N"), and the trash button named by
    /// its `title`.
    fn splash_edit_row(
        &self,
        i: usize,
        c: &Colors,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let edit = self.splash.edit.as_ref().expect("the editor is open");
        let input = edit.rows[i].input.clone();
        let trash = self
            .splash
            .focus
            .as_ref()
            .and_then(|f| f.trash.get(i))
            .cloned()
            .unwrap_or_else(|| cx.focus_handle().tab_stop(true));
        let focused =
            input.read(cx).focus_handle(cx).is_focused(window) || trash.is_focused(window);
        let (panel_2, fg) = (c.panel_2, c.foreground);
        div()
            .id(("splash-row", i))
            .debug_selector(move || format!("splash-row-{i}"))
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(splash::ROW_GAP))
            .rounded(px(splash::CHIP_RADIUS))
            .border_1()
            .border_color(within(focused, c))
            .bg(a(c.panel, 40.))
            .px(px(splash::ROW_PX))
            .py(px(splash::ROW_PY))
            .child(
                div()
                    .debug_selector(move || format!("splash-input-{i}"))
                    .flex_1()
                    .min_w_0()
                    .child(Styled::h(
                        Input::new(&input)
                            .appearance(false)
                            .text_size(px(splash::CHIP_TEXT))
                            .px(px(splash::ROW_INPUT_PX))
                            .py(px(splash::ROW_INPUT_PY)),
                        px(splash::CHIP_LEADING + 2. * splash::ROW_INPUT_PY),
                    )),
            )
            .child(
                div()
                    .id(("splash-remove", i))
                    .debug_selector(move || format!("splash-remove-{i}"))
                    .pressable(AxRole::Button, splash::REMOVE_LABEL, c.accent)
                    .track_focus(&trash)
                    .flex_none()
                    .flex()
                    .rounded(px(splash::TRASH_RADIUS))
                    .p(px(splash::TRASH_P))
                    .text_color(h(c.muted))
                    .hover(move |s| s.bg(a(panel_2, 60.)).text_color(h(fg)))
                    .tooltip(tip(splash::REMOVE_LABEL.into()))
                    .on_click(
                        cx.listener(move |this, _, window, cx| {
                            this.splash_remove_row(i, window, cx)
                        }),
                    )
                    .children(glyph("Trash2", splash::TRASH_ICON))
                    .a11y(),
            )
    }

    /// "Add suggestion" (SplashScreen.tsx:188-198): dashed, its icon and
    /// text centered.
    fn splash_add(&self, c: &Colors, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let focus = self.splash.focus.as_ref().map(|f| f.add.clone());
        let (accent, fg) = (c.accent, c.foreground);
        div()
            .id("splash-add")
            .debug_selector(|| "splash-add".into())
            .pressable(AxRole::Button, splash::ADD_LABEL, c.accent)
            .when_some(focus, |d, f| d.track_focus(&f))
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .justify_center()
            .gap(px(splash::ADD_GAP))
            .rounded(px(splash::CHIP_RADIUS))
            .border_1()
            .border_dashed()
            .border_color(h(c.border))
            .px(px(splash::CHIP_PX))
            .py(px(splash::CHIP_PY))
            .text_size(px(splash::CHIP_TEXT))
            .line_height(px(splash::CHIP_LEADING))
            .text_color(h(c.muted))
            .hover(move |s| s.border_color(a(accent, 60.)).text_color(h(fg)))
            .on_click(cx.listener(|this, _, window, cx| this.splash_add_row(window, cx)))
            .children(glyph("Plus", splash::ADD_ICON))
            .child(splash::ADD_LABEL)
            .a11y()
    }

    /// The toolbar under the grid (SplashScreen.tsx:200-260): the pencil,
    /// or Save / Cancel / Reset and the count.
    fn splash_toolbar(&self, c: &Colors, cx: &mut Context<Self>) -> AnyElement {
        let bar = div()
            .debug_selector(|| "splash-toolbar".into())
            .mt(px(splash::TOOLBAR_MT))
            .flex()
            .items_center()
            .gap(px(splash::TOOLBAR_GAP))
            .text_size(px(splash::TOOLBAR_TEXT))
            .line_height(px(splash::TOOLBAR_LEADING))
            .text_color(h(c.muted));
        let Some(edit) = &self.splash.edit else {
            return bar
                .child(self.splash_pencil(c, cx))
                .children(self.splash_anchor(Anchor::AfterPencil))
                .into_any_element();
        };
        let rows = edit.draft.examples.len();
        let saving = self.splash.saving;
        let (accent, fg) = (c.accent, c.foreground);
        let label = if saving {
            splash::SAVING_LABEL
        } else {
            splash::SAVE_LABEL
        };
        let save = div()
            .id("splash-save")
            .debug_selector(|| "splash-save".into())
            .flex()
            .items_center()
            .gap(px(splash::TOOL_GAP))
            .rounded(px(splash::TOOL_RADIUS))
            .border_1()
            .border_color(h(c.border))
            .bg(a(c.panel_2, 60.))
            .px(px(splash::TOOL_PX))
            .py(px(splash::TOOL_PY))
            .hover(move |s| s.border_color(a(accent, 60.)).text_color(h(fg)))
            .when(saving, |d| d.opacity(0.5))
            .children(glyph("Check", splash::TOOL_ICON))
            .child(label);
        let save = self.splash_tool(save, Tool::Save, label, c, cx, Self::splash_commit);
        let cancel = div()
            .id("splash-cancel")
            .debug_selector(|| "splash-cancel".into())
            .flex()
            .items_center()
            .gap(px(splash::TOOL_GAP))
            .rounded(px(splash::TOOL_RADIUS))
            .border_1()
            .border_color(h(c.border))
            .px(px(splash::TOOL_PX))
            .py(px(splash::TOOL_PY))
            .hover(move |s| s.text_color(h(fg)))
            .when(saving, |d| d.opacity(0.5))
            .children(glyph("X", splash::TOOL_ICON))
            .child(splash::CANCEL_LABEL);
        let cancel = self.splash_tool(
            cancel,
            Tool::Cancel,
            splash::CANCEL_LABEL,
            c,
            cx,
            Self::splash_cancel_edit,
        );
        let reset = self.splash.data.can_reset().then(|| {
            let reset = div()
                .id("splash-reset")
                .debug_selector(|| "splash-reset".into())
                // The `title`, which also describes the button.
                .aria_description(splash::RESET_TITLE)
                .flex()
                .items_center()
                .gap(px(splash::TOOL_GAP))
                .rounded(px(splash::TOOL_RADIUS))
                .border_1()
                .border_color(gpui_kit::transparent_black())
                .px(px(splash::TOOL_PX))
                .py(px(splash::TOOL_PY))
                .hover(move |s| s.text_color(h(fg)))
                .when(saving, |d| d.opacity(0.5))
                .tooltip(tip(splash::RESET_TITLE.into()))
                .children(glyph("RotateCcw", splash::TOOL_ICON))
                .child(splash::RESET_LABEL);
            self.splash_tool(
                reset,
                Tool::Reset,
                splash::RESET_LABEL,
                c,
                cx,
                Self::splash_reset_defaults,
            )
        });
        bar.children(self.splash_anchor(Anchor::On(Tool::Save)))
            .child(save)
            .children(self.splash_anchor(Anchor::On(Tool::Cancel)))
            .child(cancel)
            // Reset's place, also once it went.
            .children(self.splash_anchor(Anchor::On(Tool::Reset)))
            .children(reset)
            .child(
                div()
                    .debug_selector(|| "splash-count".into())
                    .ml(px(splash::COUNT_ML))
                    .opacity(splash::COUNT_OPACITY)
                    .child(self.splash.data.count_label(rows)),
            )
            .into_any_element()
    }

    /// Save, Cancel or Reset, as `<button disabled={saving}>`
    /// (`clickable_or_disabled`). Enabled: a Button named `label`, over its
    /// focus handle (a Tab stop unless the anchor stands for it), that runs
    /// `press`. While a save is out: marked disabled, neither focusable nor
    /// clickable, and its handle no Tab stop, kept so a focus on it keeps
    /// its place and Tab and Shift-Tab go on from there (T07b2d6e). A left
    /// press on it leaves the focus to the anchor standing for it (Chromium
    /// blurs what had the focus and starts Tab from the button).
    fn splash_tool(
        &self,
        button: Stateful<Div>,
        tool: Tool,
        label: &'static str,
        c: &Colors,
        cx: &mut Context<Self>,
        press: fn(&mut Self, &mut Window, &mut Context<Self>),
    ) -> A11yExtra<Stateful<Div>> {
        let saving = self.splash.saving;
        let stop = !saving && self.splash.anchor_at != Some(Anchor::On(tool));
        let handle = self.splash.focus.as_ref().map(|f| f.tool(tool).clone());
        button
            .when(saving, |d| {
                // GPUI registers its focus transfer to the handle before
                // this, and the bubble phase runs listeners in reverse: this
                // goes first, and `prevent_default` skips the transfer.
                d.on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        window.prevent_default();
                        this.splash_stand_for(tool, window, cx);
                    }),
                )
            })
            .clickable_or_disabled(
                saving,
                AxRole::Button,
                label,
                c.accent,
                cx.listener(move |this, _, window, cx| press(this, window, cx)),
            )
            .when_some(handle, |d, f| d.track_focus(&f.tab_stop(stop)))
    }

    /// The pencil (SplashScreen.tsx:248-258): named and titled "Edit
    /// dashboard" (the `title` also describes it).
    fn splash_pencil(&self, c: &Colors, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let focus = self.splash.focus.as_ref().map(|f| f.pencil.clone());
        let (border, fg) = (c.border, c.foreground);
        div()
            .id("splash-edit")
            .debug_selector(|| "splash-edit".into())
            .pressable(AxRole::Button, splash::EDIT_LABEL, c.accent)
            .when_some(focus, |d, f| d.track_focus(&f))
            .aria_description(splash::EDIT_LABEL)
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(splash::TOOL_RADIUS))
            .border_1()
            .border_color(gpui_kit::transparent_black())
            .p(px(splash::PENCIL_P))
            .hover(move |s| s.border_color(h(border)).text_color(h(fg)))
            .tooltip(tip(splash::EDIT_LABEL.into()))
            .on_click(cx.listener(|this, _, window, cx| this.splash_start_edit(window, cx)))
            .children(glyph("Pencil", splash::PENCIL_ICON))
            .a11y()
    }
}

/// A row's border: the accent at 60% while it holds the focus.
fn within(focused: bool, c: &Colors) -> Hsla {
    if focused {
        a(c.accent, 60.)
    } else {
        h(c.border)
    }
}

/// A field over `text`, reporting its edits as `which`.
fn field(
    which: Which,
    placeholder: String,
    text: String,
    window: &mut Window,
    cx: &mut Context<TranscriptView>,
) -> Field {
    let input = cx.new(|cx| {
        // `placeholder:text-[var(--muted)]`, the name's and each
        // suggestion's (SplashScreen.tsx:150, :289, U43a2).
        InputState::new(window, cx)
            .placeholder(placeholder.clone())
            .placeholder_color(claudius_gpui_theme::placeholder_muted(100.))
            .default_value(in_field(&text))
    });
    let sub = cx.subscribe_in(
        &input,
        window,
        move |this: &mut TranscriptView, input, ev: &InputEvent, window, cx| match ev {
            InputEvent::Change => this.splash_typed(which, input, window, cx),
            InputEvent::Focus | InputEvent::Blur => cx.notify(),
            InputEvent::PressEnter { .. } => {}
        },
    );
    Field {
        input,
        placeholder,
        _sub: sub,
    }
}

/// Puts the draft's `text` in a field that shows something else (a row
/// moved up, a reset).
fn sync_value(input: &Entity<InputState>, text: &str, window: &mut Window, cx: &mut gpui_kit::App) {
    let text = in_field(text);
    if input.read(cx).value().as_ref() != text {
        input.update(cx, |s, cx| s.set_value(text, window, cx));
    }
}

/// `text` as a field holds it: half an emoji as U+FFFD, and on one line (one
/// that stayed different would be set again at every draw).
fn in_field(text: &str) -> String {
    js_string::lossy(text).replace(['\n', '\r'], "")
}
