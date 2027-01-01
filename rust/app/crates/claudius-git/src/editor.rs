//! `components/git/FileEditor.tsx`: the diff pane's editable working-tree
//! file. Its pure helpers (the added / removed line numbers the stripes
//! paint, the split view's line map, the "was here before" tooltips, the
//! line count) and [`FileEditor`], its state: the load, the edit, the save
//! with its dirty / error / read-only / binary states, and the split
//! view's old side.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::changes::DiffMode;
use crate::diff::{Line, parse_unified_diff};
use crate::types::FilePayload;

/// A JS `Set<number>` of `lines`: insertion order, no repeats.
fn unique(lines: impl Iterator<Item = f64>) -> Vec<f64> {
    let mut seen = HashSet::new();
    lines.filter(|n| seen.insert(n.to_bits())).collect()
}

/// `addedLineNumbers` (FileEditor.tsx:94, CC 2.1.335): the new file's 1-based
/// lines the diff adds, in the order the diff lists them, via the shared
/// hunk-aware parser.
pub fn added_line_numbers(diff: &str) -> Vec<f64> {
    added_lines(&parse_unified_diff(diff))
}

/// [`added_line_numbers`] of a parsed diff.
pub(crate) fn added_lines(rows: &[Line]) -> Vec<f64> {
    unique(rows.iter().filter_map(|row| match row {
        Line::Add { n, .. } => Some(*n),
        _ => None,
    }))
}

/// `removedLineNumbers` (FileEditor.tsx:112, CC 2.1.335): the old file's
/// lines the diff removes, via the shared hunk-aware parser.
pub fn removed_line_numbers(diff: &str) -> Vec<f64> {
    removed_lines(&parse_unified_diff(diff))
}

/// [`removed_line_numbers`] of a parsed diff.
pub(crate) fn removed_lines(rows: &[Line]) -> Vec<f64> {
    unique(rows.iter().filter_map(|row| match row {
        Line::Del { n, .. } => Some(*n),
        _ => None,
    }))
}

/// `Math.round`: halves toward +∞.
fn js_round(x: f64) -> f64 {
    let f = x.floor();
    if x - f >= 0.5 { f + 1. } else { f }
}

/// `buildLineMap` (FileEditor.tsx:141, CC 2.1.335): the split view's old ↔ new
/// line pairing, anchored at every context line (including `""` blank context
/// lines under `diff.suppressBlankEmpty`), linear between anchors.
#[derive(Clone, Debug, PartialEq)]
pub struct LineMap {
    anchors: Vec<(f64, f64)>,
}

impl LineMap {
    pub fn new(diff: &str, old_line_count: f64, new_line_count: f64) -> LineMap {
        LineMap::of(&parse_unified_diff(diff), old_line_count, new_line_count)
    }

    /// [`LineMap::new`] of a parsed diff.
    pub fn of(rows: &[Line], old_line_count: f64, new_line_count: f64) -> LineMap {
        let mut anchors = vec![(1., 1.)];
        for row in rows {
            if let Line::Ctx { ln, rn, .. } = row {
                anchors.push((*ln, *rn));
            }
        }
        anchors.push((old_line_count.max(1.), new_line_count.max(1.)));
        LineMap { anchors }
    }

    fn side(a: (f64, f64), i: usize) -> f64 {
        if i == 0 { a.0 } else { a.1 }
    }

    /// `map(line, fromIdx, toIdx)`: the rightmost anchor whose `from` side
    /// is at most `line` (a binary search over anchors that needn't be
    /// sorted, as the TS's), then the straight line to the next one.
    fn map(&self, line: f64, from: usize, to: usize) -> f64 {
        let a = &self.anchors;
        let (mut lo, mut hi) = (0usize, a.len() - 1);
        while lo < hi {
            let mid = (lo + hi).div_ceil(2); // (lo + hi + 1) >> 1
            if Self::side(a[mid], from) <= line {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        let hi_i = (lo + 1).min(a.len() - 1);
        let (x, y) = (a[lo], a[hi_i]);
        if lo == hi_i {
            return Self::side(x, to);
        }
        let from_span = Self::side(y, from) - Self::side(x, from);
        if from_span <= 0. {
            return Self::side(x, to);
        }
        let to_span = Self::side(y, to) - Self::side(x, to);
        let t = (line - Self::side(x, from)) / from_span;
        js_round(Self::side(x, to) + t * to_span)
    }

    /// `oldToNew`.
    pub fn old_to_new(&self, line: f64) -> f64 {
        self.map(Self::at_least_one(line), 0, 1)
    }

    /// `newToOld`.
    pub fn new_to_old(&self, line: f64) -> f64 {
        self.map(Self::at_least_one(line), 1, 0)
    }

    /// `Math.max(1, Math.floor(l))`, NaN staying NaN (Rust's `max` drops it).
    fn at_least_one(line: f64) -> f64 {
        let l = line.floor();
        if l.is_nan() { l } else { l.max(1.) }
    }
}

/// `removedByNewLine` (FileEditor.tsx:198, CC 2.1.335): each added line of a
/// clump (the `+` lines after some `-` lines, up to the next context line or
/// hunk) and the clump's removed lines, in the order the diff adds them.
/// The TS shares one array across a clump's `+` lines and keeps pushing
/// into it, so a `-` after a `+` in the same clump shows on that `+` too:
/// mirrored. The editor uses [`stripe_tooltips`]: this one copies the
/// clump's lines for each added line.
pub fn removed_by_new_line(diff: &str) -> Vec<(f64, Vec<String>)> {
    let mut out: Vec<(f64, Vec<String>)> = Vec::new();
    let mut removed: Vec<String> = Vec::new();
    // The keys holding the current clump's (shared) array.
    let mut sharing: Vec<f64> = Vec::new();
    let set = |out: &mut Vec<(f64, Vec<String>)>, k: f64, v: Vec<String>| match out
        .iter_mut()
        .find(|(n, _)| *n == k)
    {
        Some(e) => e.1 = v,
        None => out.push((k, v)),
    };
    for row in parse_unified_diff(diff) {
        match row {
            Line::Hunk { .. } | Line::Ctx { .. } => {
                removed = Vec::new();
                sharing.clear();
            }
            Line::Del { text, .. } => {
                removed.push(text);
                for k in &sharing {
                    set(&mut out, *k, removed.clone());
                }
            }
            Line::Add { n, .. } => {
                if !removed.is_empty() {
                    set(&mut out, n, removed.clone());
                    if !sharing.contains(&n) {
                        sharing.push(n);
                    }
                }
            }
            Line::Meta { .. } => {}
        }
    }
    out
}

/// How many removed lines a tooltip shows.
const TIP_LINES: usize = 12;

/// The gutter's tooltip (FileEditor.tsx:1040): the first 12 removed lines
/// and a count of the rest.
pub fn stripe_tooltip(removed: &[String]) -> Option<String> {
    let shown: Vec<&str> = removed.iter().take(TIP_LINES).map(String::as_str).collect();
    tooltip_text(&shown, removed.len())
}

/// The tooltip of `total` removed lines, of which `shown` are the first.
fn tooltip_text(shown: &[&str], total: usize) -> Option<String> {
    if total == 0 {
        return None;
    }
    let lines = shown.join("\n");
    Some(match total - shown.len() {
        0 => format!("Was here before:\n{lines}"),
        more => format!(
            "Was here before:\n{lines}\n…and {more} more line{}",
            if more == 1 { "" } else { "s" }
        ),
    })
}

/// [`removed_by_new_line`]'s lines with their [`stripe_tooltip`], in one
/// pass (GF875): the added lines of a clump share one text, as they share
/// one array in the TS, made at the clump's end from its first 12 removed
/// lines and their count.
pub fn stripe_tooltips(rows: &[Line]) -> Vec<(f64, Arc<str>)> {
    #[derive(Default)]
    struct Clump<'a> {
        shown: Vec<&'a str>,
        removed: usize,
        added: Vec<f64>,
    }
    let mut out: Vec<(f64, Arc<str>)> = Vec::new();
    let mut place: HashMap<u64, usize> = HashMap::new();
    let mut end = |clump: &mut Clump| {
        let clump = std::mem::take(clump);
        if clump.added.is_empty() {
            return;
        }
        let Some(text) = tooltip_text(&clump.shown, clump.removed) else {
            return;
        };
        let text: Arc<str> = text.into();
        for n in clump.added {
            // A line number that comes again keeps its place (`Map.set`).
            let at = *place.entry(n.to_bits()).or_insert(out.len());
            match out.get_mut(at) {
                Some(e) => e.1 = text.clone(),
                None => out.push((n, text.clone())),
            }
        }
    };
    let mut clump = Clump::default();
    for row in rows {
        match row {
            Line::Hunk { .. } | Line::Ctx { .. } => end(&mut clump),
            Line::Del { text, .. } => {
                if clump.shown.len() < TIP_LINES {
                    clump.shown.push(text);
                }
                clump.removed += 1;
            }
            Line::Add { n, .. } => {
                if clump.removed > 0 {
                    clump.added.push(*n);
                }
            }
            Line::Meta { .. } => {}
        }
    }
    end(&mut clump);
    out
}

/// The gutter's row text (FileEditor.tsx:1020): `N↤` when the line has a
/// "Was here before" tooltip, otherwise `N`.
pub fn gutter_label(line: usize, has_tooltip: bool) -> String {
    if has_tooltip {
        format!("{line}↤")
    } else {
        line.to_string()
    }
}

/// A minimap marker's tooltip (FileEditor.tsx:1102).
pub fn minimap_marker_title(line: usize) -> String {
    format!("Line {line} — click to jump")
}

/// Fractional vertical placement (0.0..=1.0) of one marker on the minimap
/// track (FileEditor.tsx:1091-1092).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MinimapMarker {
    pub line: usize,
    pub top_frac: f32,
    pub height_frac: f32,
}

/// Fractional placement of a 1-based `line` inside a `line_count`-line file.
pub fn minimap_marker(line: usize, line_count: usize) -> MinimapMarker {
    let denom = line_count.max(1) as f32;
    let top_frac = (line.saturating_sub(1) as f32 / denom).clamp(0., 1.);
    let height_frac = (1. / denom).clamp(0., 1.);
    MinimapMarker {
        line,
        top_frac,
        height_frac,
    }
}

/// Fractional vertical placement (0.0..=1.0) of the minimap's viewport box
/// (FileEditor.tsx:1106-1120).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MinimapViewport {
    pub top_frac: f32,
    pub height_frac: f32,
}

/// Returns the viewport box when the document overflows its viewport, or
/// `None` when the whole file fits (FileEditor.tsx:1106-1118).
pub fn minimap_viewport(
    scroll_top: f32,
    scroll_height: f32,
    client_height: f32,
) -> Option<MinimapViewport> {
    if scroll_height <= 0. || scroll_height <= client_height {
        return None;
    }
    let top_frac = (scroll_top / scroll_height).clamp(0., 1.);
    let height_frac = (client_height / scroll_height).clamp(0.04, 1.);
    Some(MinimapViewport {
        top_frac,
        height_frac,
    })
}

/// Scroll top when clicking the minimap at window coordinate `click_y`
/// (FileEditor.tsx:1072-1080).
pub fn minimap_jump_scroll_top(
    click_y: f32,
    track_top: f32,
    track_height: f32,
    scroll_height: f32,
    client_height: f32,
) -> f32 {
    if track_height <= 0. || scroll_height <= 0. {
        return 0.;
    }
    let ratio = ((click_y - track_top) / track_height).clamp(0., 1.);
    let max_scroll = (scroll_height - client_height).max(0.);
    (ratio * scroll_height - client_height / 2.).clamp(0., max_scroll)
}

/// Scroll top when jumping directly to a 1-based `line` (keyboard activation
/// of a minimap marker), centering that line in the viewport.
pub fn minimap_jump_to_line(
    line: usize,
    line_count: usize,
    scroll_height: f32,
    client_height: f32,
) -> f32 {
    if scroll_height <= 0. {
        return 0.;
    }
    let denom = line_count.max(1) as f32;
    let ratio = ((line.saturating_sub(1) as f32 + 0.5) / denom).clamp(0., 1.);
    let max_scroll = (scroll_height - client_height).max(0.);
    (ratio * scroll_height - client_height / 2.).clamp(0., max_scroll)
}

/// 1-based half-open line range visible in the gutter for the current scroll
/// position, with 2 rows of overscan.
pub fn visible_gutter_lines(
    line_count: usize,
    scroll_top: f32,
    line_height: f32,
    viewport_height: f32,
) -> std::ops::Range<usize> {
    if line_count == 0 {
        return 0..0;
    }
    if line_height <= 0. || viewport_height <= 0. {
        return 1..line_count.min(60) + 1;
    }
    let first = ((scroll_top / line_height).floor() as isize).max(0) as usize + 1;
    let visible = (viewport_height / line_height).ceil().max(1.) as usize + 2;
    let last = first.saturating_add(visible).min(line_count);
    first.min(line_count)..last + 1
}

/// The "+N" badge's title (FileEditor.tsx:717).
pub const ADDED_TITLE: &str =
    "Lines added since the diff base (HEAD or index, depending on the mode tab)";
/// The "−N" badge's title (FileEditor.tsx:725).
pub const REMOVED_TITLE: &str = "Lines removed since the diff base";

/// `countLines` (FileEditor.tsx:1128): 1 + the newlines, 1 for "".
pub fn count_lines(s: &str) -> f64 {
    if s.is_empty() {
        return 1.;
    }
    1. + s.bytes().filter(|b| *b == b'\n').count() as f64
}

/// The encoding notice's default text (FileEditor.tsx:494).
pub const READ_ONLY_DEFAULT: &str =
    "Read-only: this file's encoding isn't UTF-8, and saving would convert it.";

/// `saveButtonTitle` (BinaryFilePlaceholder.tsx:24) `?? "Save (⌘S)"`.
pub fn save_title(binary: bool, read_only: bool) -> &'static str {
    if binary {
        "Binary file — can't be edited here"
    } else if read_only {
        "Read-only — saving would convert this file's encoding"
    } else {
        "Save (⌘S)"
    }
}

/// `formatSize` (BinaryFilePlaceholder.tsx:5).
pub fn format_size(bytes: f64) -> String {
    if bytes < 1024. {
        return format!("{} B", crate::types::js_number(bytes));
    }
    if bytes < 1024. * 1024. {
        return format!("{} KB", to_fixed1(bytes / 1024.));
    }
    format!("{} MB", to_fixed1(bytes / (1024. * 1024.)))
}

/// `x.toFixed(1)` for the sizes it formats (finite, positive): an exact
/// tie rounds up, as `toFixed` does (`{:.1}` would round it to even).
fn to_fixed1(x: f64) -> String {
    format!("{:.1}", (x * 10.).round() / 10.)
}

/// The binary placeholder's caption: `name · size`.
pub fn binary_caption(path: &str, size: Option<f64>) -> String {
    let name = match path.rsplit('/').next() {
        Some(n) if !n.is_empty() => n,
        _ => path,
    };
    match size {
        Some(n) => format!("{name} · {}", format_size(n)),
        None => name.to_owned(),
    }
}

/// The split view's old side: `HEAD` for a staged diff, the index (`""`)
/// for an unstaged one (FileEditor.tsx:512).
pub fn old_ref(mode: DiffMode) -> &'static str {
    if mode == DiffMode::Staged { "HEAD" } else { "" }
}

/// The left pane's caption (FileEditor.tsx:793).
pub fn old_label(mode: DiffMode) -> &'static str {
    if mode == DiffMode::Staged {
        "HEAD"
    } else {
        "index"
    }
}

/// The editor's state (FileEditor.tsx:332).
#[derive(Clone, Debug, PartialEq)]
pub struct FileEditor {
    /// `relPath`: the file (repo-root relative).
    pub path: String,
    pub original: Option<String>,
    pub draft: String,
    pub loading: bool,
    pub saving: bool,
    pub error: Option<String>,
    pub saved_flash: bool,
    pub read_only_reason: Option<String>,
    pub binary_size: Option<f64>,
    pub old_content: Option<String>,
    pub old_loading: bool,
    /// `splitKey`: the layout and the diff base the old side was loaded
    /// for.
    pub split_key: (bool, DiffMode),
    /// Bumped when the model rewrites the draft (the load, Discard): the
    /// view copies it into its editor then.
    pub revision: u64,
    /// The file load / the old side's load in flight (an older answer is
    /// dropped, as the TS's aborted fetch).
    pub(crate) file_generation: u64,
    pub(crate) old_generation: u64,
    pub(crate) flash_generation: u64,
}

impl FileEditor {
    /// A freshly mounted editor for `path` (its first load is due). The
    /// old side's spinner starts off on a mount (`useState(false)`) and on
    /// on a later file switch.
    pub fn mount(path: &str, split: bool, mode: DiffMode) -> FileEditor {
        FileEditor {
            path: path.into(),
            original: None,
            draft: String::new(),
            loading: true,
            saving: false,
            error: None,
            saved_flash: false,
            read_only_reason: None,
            binary_size: None,
            old_content: None,
            old_loading: false,
            split_key: (split, mode),
            revision: 0,
            file_generation: 0,
            old_generation: 0,
            flash_generation: 0,
        }
    }

    /// The file changed under a mounted editor (FileEditor.tsx:438): the
    /// load, the draft, the notices and the old side reset.
    pub fn switch(&mut self, path: &str, split: bool, mode: DiffMode) {
        self.path = path.into();
        self.loading = true;
        self.error = None;
        self.original = None;
        self.draft.clear();
        self.read_only_reason = None;
        self.binary_size = None;
        self.old_content = None;
        self.old_loading = shows_split(split, mode);
        self.split_key = (split, mode);
        self.revision += 1;
        self.file_generation += 1;
        self.old_generation += 1;
    }

    /// The layout or the diff base changed (FileEditor.tsx:459): only the
    /// old side resets; the draft stays.
    pub fn resplit(&mut self, split: bool, mode: DiffMode) {
        self.split_key = (split, mode);
        self.old_content = None;
        self.old_loading = shows_split(split, mode);
        self.old_generation += 1;
    }

    /// `dirty`.
    pub fn dirty(&self) -> bool {
        self.original.as_deref().is_some_and(|o| o != self.draft)
    }

    /// `readOnly`.
    pub fn read_only(&self) -> bool {
        self.read_only_reason.is_some()
    }

    /// The file's answer (FileEditor.tsx:488).
    pub fn loaded(&mut self, r: Result<FilePayload, String>) {
        match r {
            Ok(d) => {
                self.binary_size = (d.binary == Some(true)).then_some(d.size_bytes);
                self.original = Some(d.content.clone());
                self.draft = d.content;
                self.read_only_reason = (d.editable == Some(false)).then(|| {
                    d.read_only_reason
                        .unwrap_or_else(|| READ_ONLY_DEFAULT.into())
                });
                self.revision += 1;
            }
            Err(e) => self.error = Some(e),
        }
        self.loading = false;
    }

    /// The old side's answer: a failure shows as no old version.
    pub fn old_loaded(&mut self, r: Result<String, String>) {
        self.old_content = Some(r.unwrap_or_default());
        self.old_loading = false;
    }

    /// A keystroke in the editable side (`setDraft`).
    pub fn edit(&mut self, text: &str) {
        if !self.read_only() {
            self.draft = text.to_owned();
        }
    }

    /// `onSave`'s gate (⌘S calls it too): the text to write, or nothing.
    pub fn begin_save(&mut self) -> Option<String> {
        if !self.dirty() || self.saving || self.read_only() {
            return None;
        }
        self.saving = true;
        self.error = None;
        Some(self.draft.clone())
    }

    /// The save answered: `saved` is the text that was written.
    pub fn saved(&mut self, saved: String, r: Result<(), String>) -> bool {
        self.saving = false;
        match r {
            Ok(()) => {
                self.original = Some(saved);
                self.saved_flash = true;
                self.flash_generation += 1;
                true
            }
            Err(e) => {
                self.error = Some(e);
                false
            }
        }
    }

    /// Discard edits (`onDiscard`): the draft back to the file.
    pub fn discard(&mut self) {
        if !self.dirty() {
            return;
        }
        self.draft = self.original.clone().unwrap_or_default();
        self.revision += 1;
    }

    /// The Save button: `!dirty || saving || loading || readOnly` disables.
    pub fn can_save(&self) -> bool {
        self.dirty() && !self.saving && !self.loading && !self.read_only()
    }

    /// The Discard button: `!dirty || saving` disables.
    pub fn can_discard(&self) -> bool {
        self.dirty() && !self.saving
    }
}

/// Over unsaved text whose file left the change list (GF366).
pub const LEFT_THE_LIST: &str = "This file is no longer in the change list: it was committed, reverted or moved. Your unsaved text is still here; Save writes it to the file.";

/// `split && mode !== "untracked"`: the side-by-side view is on.
pub fn shows_split(split: bool, mode: DiffMode) -> bool {
    split && mode != DiffMode::Untracked
}

/// What Tab types in the editable file (FileEditor.tsx:679-686): exactly
/// two spaces in place of the selection, on one line or many (no indent,
/// no tab stop), the caret after them.
pub const TAB_TEXT: &str = "  ";
