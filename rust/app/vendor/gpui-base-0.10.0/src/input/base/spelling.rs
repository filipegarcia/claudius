//! Claudius U18c1b: spelling in the inputs, as Chromium's spell checker in a
//! `<textarea>` or `<input>` under Electron.
//!
//! The app sets a [`SpellChecker`] with [`set_spell_checker`] (Claudius:
//! `NSSpellChecker`); without one nothing is checked. An input checks its
//! words while it has the focus, as Blink's idle checker only checks the
//! focused editable, and marks each misspelt word with Blink's macOS
//! spelling underline ([`mac_marks`]). A single-line input drops its marks
//! when it loses the focus (`DidEndEditingOnTextField`); a multi-line one
//! keeps them until its text changes. After an edit the marks move with the
//! text (one the edit touches goes) and the input checks again once
//! [`CHECK_IDLE`] passes without another edit. The word a keystroke is
//! still typing is not marked until the caret leaves it, or a second passes
//! without another keystroke (Blink's hot mode skips it; its cold mode, a
//! second later, does not).
//!
//! A right click on a marked word selects it (`SelectClosestMisspelling`),
//! and on macOS a right click on any other word selects that word
//! (`ShouldSelectOnContextualMenuClick`). [`InputBaseState::select_misspelling`]
//! is Chromium's `SelectMisspellingAsync`, which the menu reads its
//! misspelt word from; [`ReplaceMisspelling`] and [`AddToDictionary`] are
//! its items' actions.
//!
//! Not modelled: Blink's user-activation gates (its idle checker waits for
//! a user-initiated focus or edit), and the wave other platforms draw.

use std::{ops::Range, rc::Rc, time::Duration};

use futures::channel::oneshot;
use gpui::{
    Action, App, Bounds, Context, Global, Hsla, PaintQuad, Pixels, Point, Rgba, Task, Window, fill,
    point, px, size,
};
use ropey::Rope;

use super::{InputBaseState, InputModeKind, layout::LastLayout, undo_manager::EditIntent};

/// How long a word being typed stays unmarked without another keystroke
/// (Blink's cold-mode timer, `ColdModeSpellCheckRequester`).
const TYPING_IDLE: Duration = Duration::from_millis(1000);

/// How long an edited input waits for the next edit before it checks its
/// words again (Blink's idle checker, `IdleSpellCheckController`'s 200 ms
/// request timeout).
pub const CHECK_IDLE: Duration = Duration::from_millis(200);

/// The spelling service an input checks its words with.
pub trait SpellChecker: 'static {
    /// The misspelt words of `text`, as UTF-8 byte ranges, in order and
    /// apart. Called on the main thread, outside a draw; the answer may
    /// come later and from any thread (Claudius GF914).
    fn check(&self, text: String) -> oneshot::Receiver<Vec<Range<usize>>>;
    /// Corrections for the misspelt `word`, best first.
    fn suggestions(&self, word: &str) -> Vec<String>;
    /// Stops flagging `word` ("Add to Dictionary").
    fn learn(&self, word: &str);
}

#[derive(Default)]
struct Speller {
    checker: Option<Rc<dyn SpellChecker>>,
    /// Bumped whenever what the checker says may have changed.
    generation: u64,
}

impl Global for Speller {}

/// Sets (or, with `None`, drops) the spelling service of every input, and
/// redraws the windows.
pub fn set_spell_checker(checker: Option<Rc<dyn SpellChecker>>, cx: &mut App) {
    let generation = generation(cx).wrapping_add(1);
    cx.set_global(Speller {
        checker,
        generation,
    });
    cx.refresh_windows();
}

/// The spelling service, if the app set one.
pub fn spell_checker(cx: &App) -> Option<Rc<dyn SpellChecker>> {
    cx.try_global::<Speller>()
        .and_then(|speller| speller.checker.clone())
}

/// Says the dictionary changed (a word learnt): every input checks its
/// words again, and the windows redraw.
pub fn spelling_changed(cx: &mut App) {
    let speller = cx.default_global::<Speller>();
    speller.generation = speller.generation.wrapping_add(1);
    cx.refresh_windows();
}

fn generation(cx: &App) -> u64 {
    cx.try_global::<Speller>()
        .map_or(0, |speller| speller.generation)
}

/// A spelling suggestion picked from the menu: the misspelt word under the
/// selection becomes `word` (Electron's `webContents.replaceMisspelling`).
#[derive(Clone, Debug, PartialEq, Action)]
#[action(namespace = input, no_json)]
pub struct ReplaceMisspelling {
    pub word: String,
}

/// "Add to Dictionary": the spelling service learns `word`
/// (`session.addWordToSpellCheckerDictionary`), and no input marks it.
#[derive(Clone, Debug, PartialEq, Action)]
#[action(namespace = input, no_json)]
pub struct AddToDictionary {
    pub word: String,
}

/// An input's spelling: its `spellcheck` attribute and the words it marks.
pub(crate) struct Spelling {
    /// The `spellcheck` attribute: on unless the input turns it off.
    enabled: bool,
    /// What [`Self::misspelled`] holds: the text's revision it fits and
    /// the checker's generation. Set when the check for them is asked for;
    /// the marks before it stay until its answer.
    checked: Option<(u64, u64)>,
    misspelled: Vec<Range<usize>>,
    /// The text [`Self::misspelled`] fits.
    text: Rope,
    /// Whether the marks were moved by an edit and the idle check is due.
    due: bool,
    _idle_check: Option<Task<()>>,
    /// Whether a check is out: the next one waits for its answer.
    asking: bool,
    _answer: Option<Task<()>>,
    /// The text's revision the last refresh saw.
    seen: Option<u64>,
    /// Whether the last edit was a keystroke (typing or deleting), set as
    /// the edit is recorded.
    pub(super) typed: bool,
    /// The caret a keystroke left, while the word it touches is unmarked.
    typing: Option<usize>,
    _typing_idle: Option<Task<()>>,
    /// Whether the last right press landed on the caret.
    pub(super) press_on_caret: bool,
    /// The marks the last paint drew.
    painted: Vec<SpellingMark>,
}

impl Default for Spelling {
    fn default() -> Self {
        Self {
            enabled: true,
            checked: None,
            misspelled: Vec::new(),
            text: Rope::new(),
            due: false,
            _idle_check: None,
            asking: false,
            _answer: None,
            seen: None,
            typed: false,
            typing: None,
            _typing_idle: None,
            press_on_caret: false,
            painted: Vec::new(),
        }
    }
}

impl Spelling {
    fn clear(&mut self) {
        self.checked = None;
        self.misspelled.clear();
        self.text = Rope::new();
        self.due = false;
        self._idle_check = None;
        self.asking = false;
        self._answer = None;
        self.typing = None;
        self._typing_idle = None;
    }

    /// Moves the marks from [`Self::text`] to `text`, as Blink's document
    /// markers follow an edit: a mark before the changed span stays, one
    /// after it shifts, one the span overlaps goes, and so does one whose
    /// word the change runs into (a letter typed against it).
    fn follow_edit(&mut self, text: &Rope) {
        let old = &self.text;
        let prefix = old
            .bytes()
            .zip(text.bytes())
            .take_while(|(a, b)| a == b)
            .count();
        let suffix = old
            .bytes_at(old.len())
            .reversed()
            .zip(text.bytes_at(text.len()).reversed())
            .take(old.len().min(text.len()) - prefix)
            .take_while(|(a, b)| a == b)
            .count();
        let (old_end, new_end) = (old.len() - suffix, text.len() - suffix);
        let wordy = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '\'');
        self.misspelled.retain_mut(|range| {
            if range.end <= prefix {
                range.end < prefix || !wordy(text.chars_at(range.end).next())
            } else if range.start >= old_end {
                *range = range.start - old_end + new_end..range.end - old_end + new_end;
                range.start > new_end || !wordy(text.chars_at(range.start).prev())
            } else {
                false
            }
        });
        self.text = text.clone();
    }
}

impl<M: InputModeKind> InputBaseState<M> {
    /// The `spellcheck` attribute: whether this input marks misspelt words
    /// and offers corrections for them. On by default, as in Chromium; a
    /// masked input, a code editor and an input the user can't edit never
    /// do.
    pub fn spellcheck(mut self, enabled: bool) -> Self {
        self.spelling.enabled = enabled;
        self
    }

    /// Sets the `spellcheck` attribute; see [`Self::spellcheck`].
    pub fn set_spellcheck(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.spelling.enabled != enabled {
            self.spelling.enabled = enabled;
            self.spelling.clear();
            cx.notify();
        }
    }

    /// The `spellcheck` attribute.
    pub fn spellcheck_enabled(&self) -> bool {
        self.spelling.enabled
    }

    fn spelling_applies(&self) -> bool {
        self.spelling.enabled && !M::CODE_EDITOR && !self.masked && self.is_editable()
    }

    /// Brings the marks up to date with the text, the focus, the caret and
    /// the dictionary. The text element calls it before it paints them.
    pub(super) fn refresh_spelling(&mut self, focused: bool, cx: &mut Context<Self>) {
        let checker = spell_checker(cx).filter(|_| self.spelling_applies());
        let Some(checker) = checker else {
            self.spelling.clear();
            return;
        };
        let revision = self.document_revision;
        let key = (revision, generation(cx));
        if !focused {
            self.spelling.seen = Some(revision);
            self.spelling.typing = None;
            self.spelling._typing_idle = None;
            self.spelling.due = false;
            self.spelling._idle_check = None;
            let checked_text = self.spelling.checked.map(|(revision, _)| revision);
            if !M::MULTI_LINE || checked_text != Some(revision) {
                self.spelling.clear();
            } else if self.spelling.checked != Some(key) {
                // A word learnt meanwhile loses its mark; nothing gains one.
                self.ask_spelling(checker, key, true, cx);
            }
            return;
        }

        let selection = *self.active_selection();
        if self.spelling.seen != Some(revision) {
            self.spelling.seen = Some(revision);
            self.spelling.typing =
                (self.spelling.typed && selection.is_empty()).then_some(selection.start);
            self.spelling._typing_idle = self.spelling.typing.map(|caret| {
                let timer = cx.background_executor().timer(TYPING_IDLE);
                cx.spawn(async move |this, cx| {
                    timer.await;
                    _ = this.update(cx, |this, cx| {
                        if this.spelling.typing == Some(caret) {
                            this.spelling.typing = None;
                            cx.notify();
                        }
                    });
                })
            });
        } else if self
            .spelling
            .typing
            .is_some_and(|caret| !selection.is_empty() || selection.start != caret)
        {
            self.spelling.typing = None;
            self.spelling._typing_idle = None;
        }

        if let Some((old, generation)) = self.spelling.checked
            && old != revision
        {
            // An edit: the marks follow it, and the words are checked
            // again once the edits pause.
            self.spelling.follow_edit(&self.text);
            self.spelling.checked = Some((revision, generation));
            self.spelling.due = false;
            let timer = cx.background_executor().timer(CHECK_IDLE);
            self.spelling._idle_check = Some(cx.spawn(async move |this, cx| {
                timer.await;
                _ = this.update(cx, |this, cx| {
                    this.spelling.due = true;
                    cx.notify();
                });
            }));
        }
        let waiting = self.spelling._idle_check.is_some() && !self.spelling.due;
        // A changed dictionary doesn't wait for the pause.
        let learnt = self
            .spelling
            .checked
            .is_some_and(|(_, generation)| generation != key.1);
        if learnt || (!waiting && (self.spelling.checked != Some(key) || self.spelling.due)) {
            self.ask_spelling(checker, key, false, cx);
        }
    }

    /// Asks for the words of the text as it is now (Claudius GF914). The
    /// answer is applied if the text is still that one, and dropped if not;
    /// `only_drop`: it can take marks away, not add any. One check is out at
    /// a time: while one is, nothing is asked, and its answer redraws, which
    /// asks again.
    fn ask_spelling(
        &mut self,
        checker: Rc<dyn SpellChecker>,
        key: (u64, u64),
        only_drop: bool,
        cx: &mut Context<Self>,
    ) {
        if self.spelling.asking {
            return;
        }
        if self.spelling.checked.is_none() {
            self.spelling.text = self.text.clone();
        }
        self.spelling.checked = Some(key);
        self.spelling.due = false;
        self.spelling._idle_check = None;
        self.spelling.asking = true;
        let text = self.text.clone();
        self.spelling._answer = Some(cx.spawn(async move |this, cx| {
            let answer = checker.check(text.to_string()).await;
            _ = this.update(cx, |this, cx| {
                let spelling = &mut this.spelling;
                spelling.asking = false;
                if let Ok(found) = answer
                    && spelling.checked == Some(key)
                    && !spelling.due
                {
                    if only_drop {
                        spelling.misspelled.retain(|range| {
                            found
                                .binary_search_by_key(&range.start, |r| r.start)
                                .is_ok_and(|i| found[i] == *range)
                        });
                    } else {
                        spelling.misspelled = found;
                    }
                }
                cx.notify();
            });
        }));
    }

    /// The misspelt words this input marks, as UTF-8 byte ranges: none
    /// until it has checked its current text.
    pub fn misspellings(&self) -> Vec<Range<usize>> {
        if !self.spelling_applies()
            || self.spelling.checked.map(|(revision, _)| revision) != Some(self.document_revision)
        {
            return Vec::new();
        }
        let typing = self.spelling.typing;
        let marked = self.ime_marked_range.map(|range| range.start..range.end);
        self.spelling
            .misspelled
            .iter()
            .filter(|range| {
                // Blink's `AdjacentWordIfExists`: the word before the caret,
                // up to its end.
                !typing.is_some_and(|caret| range.start < caret && caret <= range.end)
                    && !marked
                        .as_ref()
                        .is_some_and(|m| range.start <= m.end && m.start <= range.end)
            })
            .cloned()
            .collect()
    }

    /// The underline marks the last paint drew, in window pixels.
    pub fn spelling_marks(&self) -> &[SpellingMark] {
        &self.spelling.painted
    }

    /// Lays out and records the marks of [`Self::misspellings`] for a paint.
    pub(super) fn paint_spelling(
        &mut self,
        last_layout: &LastLayout,
        origin: Point<Pixels>,
        scale: f32,
    ) -> &[SpellingMark] {
        self.spelling.painted = layout_marks(&self.misspellings(), last_layout, origin, scale);
        &self.spelling.painted
    }

    /// The marked word at `offset`, its ends included.
    fn misspelling_at(&self, offset: usize) -> Option<Range<usize>> {
        self.misspellings()
            .into_iter()
            .find(|range| range.start <= offset && offset <= range.end)
    }

    /// The marked word the selection (or the caret) lies in.
    fn misspelling_under_selection(&self) -> Option<Range<usize>> {
        let selection = self.selected_range();
        self.misspellings()
            .into_iter()
            .find(|range| range.start <= selection.start && selection.end <= range.end)
    }

    /// Chromium's `SelectMisspellingAsync`, as a menu opens: when the
    /// selection (or the caret) lies in one marked word, selects that word
    /// and returns it.
    pub fn select_misspelling(&mut self, cx: &mut Context<Self>) -> Option<String> {
        let range = self.misspelling_under_selection()?;
        if self.selected_range() != range {
            self.select_range_for_menu(range.clone());
            cx.notify();
        }
        Some(self.text.slice(range).to_string())
    }

    fn select_range_for_menu(&mut self, range: Range<usize>) {
        self.undo_manager.break_transaction_coalescing();
        self.selections.remove_all_but_active();
        self.set_selection(range.start, range.end);
        self.active_selection_mut().reversed = false;
        self.selected_word_range = None;
    }

    /// Blink's `UpdateSelectionForContextMenuEvent` for a right click at
    /// `offset`: inside the selection, nothing; on a marked word, that
    /// word; on the caret, nothing; else, on macOS, the word there.
    pub(super) fn select_for_context_menu(
        &mut self,
        offset: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let on_caret = std::mem::take(&mut self.spelling.press_on_caret);
        if self.active_selection().contains(offset) {
            return;
        }
        self.move_to(offset, None, cx);
        if let Some(range) = self.misspelling_at(offset) {
            self.select_range_for_menu(range);
            cx.notify();
            return;
        }
        if !on_caret && cfg!(target_os = "macos") {
            self.select_word(offset, window, cx);
            self.selected_word_range = None;
        }
    }

    pub(super) fn replace_misspelling(
        &mut self,
        action: &ReplaceMisspelling,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.is_editable() {
            return;
        }
        let Some(range) = self.misspelling_under_selection() else {
            return;
        };
        self.select_range_for_menu(range);
        self.undo_manager.set_pending_intent(EditIntent::Atomic);
        self.replace_text_in_range_silent(None, &action.word, window, cx);
    }

    pub(super) fn add_to_dictionary(
        &mut self,
        action: &AddToDictionary,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(checker) = spell_checker(cx) {
            checker.learn(&action.word);
            // Its marks go now, not with the next check's answer.
            let text = &self.spelling.text;
            self.spelling
                .misspelled
                .retain(|range| text.slice(range.clone()) != action.word.as_str());
            spelling_changed(cx);
        }
    }
}

/// One mark of a misspelt word's underline, in window pixels: a bar, or a
/// dot (a circle as wide as the bounds).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpellingMark {
    pub bounds: Bounds<Pixels>,
    pub round: bool,
}

/// The spelling underline's colour on macOS (`LayoutThemeMac::
/// PlatformSpellingMarkerUnderlineColor`, WebKit's): rgba(255, 59, 48, 191).
pub fn spelling_mark_color() -> Hsla {
    Rgba {
        r: 1.,
        g: 59. / 255.,
        b: 48. / 255.,
        a: 191. / 255.,
    }
    .into()
}

impl SpellingMark {
    pub(super) fn quad(&self) -> PaintQuad {
        let quad = fill(self.bounds, spelling_mark_color());
        if self.round {
            quad.corner_radii(self.bounds.size.width / 2.)
        } else {
            quad
        }
    }
}

/// Blink's spelling-error underline on macOS over one run of a marked
/// word, in device pixels (`text_decoration_info.cc`,
/// `decoration_line_painter.cc`, `styled_stroke_data.cc`): `x0..x1` is the
/// run's advance, `baseline` its baseline, `zoom` the effective zoom (the
/// scale factor, which Chromium folds into the zoom). The line is
/// `2 * zoom` thick, `max(1, ceil(zoom))` under the baseline; up to 3
/// device pixels thick it is dashes as long as it is thick, with gaps as
/// long (one bar when short); thicker, it is round dots spread evenly.
/// Returns `(x, y, width, height, round)` boxes in device pixels.
pub fn mac_marks(x0: f32, x1: f32, baseline: f32, zoom: f32) -> Vec<(f32, f32, f32, f32, bool)> {
    let mut marks = Vec::new();
    if x1 - x0 <= 0. {
        return marks;
    }
    let thickness = 2. * zoom;
    // `ComputeUnderlineOffset` (auto): ascent + gap from the text's top.
    let gap = (thickness / 2.).ceil().max(1.);
    let rect_y = baseline + gap;
    // `GetSnappedPointsForTextLine`: whole-pixel ends, the middle floored.
    let start = x0.trunc();
    let end = x1.trunc();
    let mid = (rect_y + (thickness / 2.).max(0.5)).floor();
    let whole = thickness.round();
    let length = end - start;
    if length <= 0. {
        return marks;
    }
    let y = if whole % 2. == 1. { mid + 0.5 } else { mid };
    if whole <= 3. {
        // `StrokeIsDashed`: butt-capped dashes, dash = gap = the width.
        let dash = whole;
        let top = y - thickness / 2.;
        let mut bar =
            |from: f32, to: f32| marks.push((start + from, top, to - from, thickness, false));
        if length <= dash * 2. {
            bar(0., length);
        } else if length <= dash * 3. {
            // Exactly two dashes, scaled to fit.
            let scale = length / (dash * 3.);
            bar(0., dash * scale);
            bar(dash * 2. * scale, length);
        } else {
            let mut from = 0.;
            while from < length {
                bar(from, (from + dash).min(length));
                from += dash * 2.;
            }
        }
    } else {
        // Zero-length dashes with round caps, the ends pulled in by half
        // the width, spread by `SelectBestDashGap`.
        let first = start + whole / 2.;
        let last = end - whole / 2.;
        let step = if length < whole * 2. {
            f32::INFINITY
        } else {
            select_best_dash_gap(length, whole, whole) + whole - 1.0e-2
        };
        let radius = thickness / 2.;
        let mut at = 0.;
        while at <= (last - first).max(0.) {
            marks.push((first + at - radius, y - radius, thickness, thickness, true));
            at += step;
        }
    }
    marks
}

/// `SelectBestDashGap` for an open path.
fn select_best_dash_gap(length: f32, dash: f32, gap: f32) -> f32 {
    let min_dashes = ((length + gap) / (dash + gap)).floor();
    let max_dashes = min_dashes + 1.;
    let min_gap = (length - min_dashes * dash) / (min_dashes - 1.);
    let max_gap = (length - max_dashes * dash) / (max_dashes - 1.);
    if max_gap <= 0. || (min_gap - gap).abs() < (max_gap - gap).abs() {
        min_gap
    } else {
        max_gap
    }
}

/// The marks of `ranges` over the laid-out rows, `origin` the rows' origin
/// in the window, `scale` the window's scale factor.
fn layout_marks(
    ranges: &[Range<usize>],
    last_layout: &LastLayout,
    origin: Point<Pixels>,
    scale: f32,
) -> Vec<SpellingMark> {
    let mut marks = Vec::new();
    if ranges.is_empty() {
        return marks;
    }
    // The marks before the first row drawn aren't looked at again for each row.
    let first = last_layout.visible_line_byte_offsets.first();
    let above = ranges.partition_point(|range| first.is_some_and(|first| range.end <= *first));
    let ranges = &ranges[above..];
    let mut y = last_layout.visible_top;
    for (&line_offset, line) in last_layout
        .visible_line_byte_offsets
        .iter()
        .zip(last_layout.lines.iter())
    {
        let mut offset = line_offset;
        let alignment = last_layout.alignment_offset(line.longest_width);
        for (row, shaped) in line.wrapped_lines.iter().enumerate() {
            let end = offset + shaped.len;
            let indent = if row == 0 { px(0.) } else { line.wrap_indent };
            let (ascent, descent) = shaped.ascent_descent();
            // gpui's `line_baseline`, where the row's glyphs sit.
            let baseline =
                origin.y + y + (last_layout.line_height + ascent.round() - descent.round()) / 2.;
            let left = origin.x + alignment + indent;
            for range in ranges {
                if range.start >= end {
                    break;
                }
                let (from, to) = (range.start.max(offset), range.end.min(end));
                if from >= to {
                    continue;
                }
                let x0 = left + shaped.x_for_index(from - offset);
                let x1 = left + shaped.x_for_index(to - offset);
                marks.extend(
                    mac_marks(
                        f32::from(x0) * scale,
                        f32::from(x1) * scale,
                        f32::from(baseline) * scale,
                        scale,
                    )
                    .into_iter()
                    .map(|(x, y, w, h, round)| SpellingMark {
                        bounds: Bounds::new(
                            point(px(x / scale), px(y / scale)),
                            size(px(w / scale), px(h / scale)),
                        ),
                        round,
                    }),
                );
            }
            offset = end;
            y += last_layout.line_height;
        }
    }
    marks
}
