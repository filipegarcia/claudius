//! `components/git/FileEditor.tsx`: the diff pane's editable working-tree
//! file. Its pure helpers (the added / removed line numbers the stripes
//! paint, the split view's line map, the "was here before" tooltips, the
//! line count) and [`FileEditor`], its state: the load, the edit, the save
//! with its dirty / error / read-only / binary states, and the split
//! view's old side.

use crate::changes::DiffMode;
use crate::diff::hunk_starts;
use crate::types::FilePayload;

/// The header lines git prints before a hunk (FileEditor.tsx:100), which
/// never count as lines.
const META_PREFIXES: [&str; 9] = [
    "diff --git ",
    "index ",
    "--- ",
    "+++ ",
    "new file",
    "deleted file",
    "rename ",
    "similarity ",
    "Binary files ",
];

fn is_meta(raw: &str) -> bool {
    META_PREFIXES.iter().any(|p| raw.starts_with(p))
}

/// A JS `Set<number>`: insertion order, no repeats.
fn add(set: &mut Vec<f64>, n: f64) {
    if !set.contains(&n) {
        set.push(n);
    }
}

/// `addedLineNumbers` (FileEditor.tsx:92): the new file's 1-based lines the
/// diff adds, in the order the diff lists them.
pub fn added_line_numbers(diff: &str) -> Vec<f64> {
    let mut out = Vec::new();
    if diff.is_empty() {
        return out;
    }
    let mut right = 0f64;
    for raw in diff.split('\n') {
        if is_meta(raw) {
            continue;
        }
        if let Some((_, r)) = hunk_starts(raw) {
            right = r;
            continue;
        }
        if raw.starts_with('+') {
            add(&mut out, right);
            right += 1.;
            continue;
        }
        if raw.starts_with(' ') {
            right += 1.;
        }
    }
    out
}

/// `removedLineNumbers` (FileEditor.tsx:138): the old file's lines the diff
/// removes.
pub fn removed_line_numbers(diff: &str) -> Vec<f64> {
    let mut out = Vec::new();
    if diff.is_empty() {
        return out;
    }
    let mut left = 0f64;
    for raw in diff.split('\n') {
        if is_meta(raw) {
            continue;
        }
        if let Some((l, _)) = hunk_starts(raw) {
            left = l;
            continue;
        }
        if raw.starts_with('-') {
            add(&mut out, left);
            left += 1.;
            continue;
        }
        if raw.starts_with(' ') {
            left += 1.;
        }
    }
    out
}

/// `Math.round`: halves toward +∞.
fn js_round(x: f64) -> f64 {
    let f = x.floor();
    if x - f >= 0.5 { f + 1. } else { f }
}

/// `buildLineMap` (FileEditor.tsx:197): the split view's old ↔ new line
/// pairing, anchored at every context line (and at (1, 1) and the two
/// line counts), linear between anchors.
#[derive(Clone, Debug, PartialEq)]
pub struct LineMap {
    anchors: Vec<(f64, f64)>,
}

impl LineMap {
    /// Every line of the diff is walked (no header skipping, as the TS):
    /// a `--- a/x` before the first hunk moves the old side by one, which
    /// the hunk header then resets.
    pub fn new(diff: &str, old_line_count: f64, new_line_count: f64) -> LineMap {
        let mut anchors = vec![(1., 1.)];
        let (mut left, mut right) = (0f64, 0f64);
        for raw in diff.split('\n') {
            if let Some((l, r)) = hunk_starts(raw) {
                left = l;
                right = r;
                continue;
            }
            if raw.starts_with(' ') {
                anchors.push((left, right));
                left += 1.;
                right += 1.;
                continue;
            }
            if raw.starts_with('+') {
                right += 1.;
                continue;
            }
            if raw.starts_with('-') {
                left += 1.;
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

/// `removedByNewLine` (FileEditor.tsx:268): each added line of a clump
/// (the `+` lines after some `-` lines, up to the next context line or
/// hunk) and the clump's removed lines, in the order the diff adds them.
/// The TS shares one array across a clump's `+` lines and keeps pushing
/// into it, so a `-` after a `+` in the same clump shows on that `+` too:
/// mirrored.
pub fn removed_by_new_line(diff: &str) -> Vec<(f64, Vec<String>)> {
    let mut out: Vec<(f64, Vec<String>)> = Vec::new();
    if diff.is_empty() {
        return out;
    }
    let mut right = 0f64;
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
    for raw in diff.split('\n') {
        if is_meta(raw) {
            continue;
        }
        if let Some((_, r)) = hunk_starts(raw) {
            right = r;
            removed = Vec::new();
            sharing.clear();
            continue;
        }
        if let Some(t) = raw.strip_prefix('-') {
            removed.push(t.to_owned());
            for k in &sharing {
                set(&mut out, *k, removed.clone());
            }
            continue;
        }
        if raw.starts_with('+') {
            if !removed.is_empty() {
                set(&mut out, right, removed.clone());
                if !sharing.contains(&right) {
                    sharing.push(right);
                }
            }
            right += 1.;
            continue;
        }
        if raw.starts_with(' ') {
            removed = Vec::new();
            sharing.clear();
            right += 1.;
        }
    }
    out
}

/// The gutter's tooltip (FileEditor.tsx:1040): the first 12 removed lines
/// and a count of the rest.
pub fn stripe_tooltip(removed: &[String]) -> Option<String> {
    if removed.is_empty() {
        return None;
    }
    Some(if removed.len() > 12 {
        let more = removed.len() - 12;
        format!(
            "Was here before:\n{}\n…and {more} more line{}",
            removed[..12].join("\n"),
            if more == 1 { "" } else { "s" }
        )
    } else {
        format!("Was here before:\n{}", removed.join("\n"))
    })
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

/// `split && mode !== "untracked"`: the side-by-side view is on.
pub fn shows_split(split: bool, mode: DiffMode) -> bool {
    split && mode != DiffMode::Untracked
}
