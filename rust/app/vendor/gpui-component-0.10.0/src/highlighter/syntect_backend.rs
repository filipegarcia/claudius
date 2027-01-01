//! Syntax highlighting from syntect and bat's syntax collection.
//!
//! The lighter of the two highlighters: about two hundred languages for a few
//! megabytes, where the full tree-sitter set costs tens. It is regex-based and
//! line-oriented, so there is no syntax tree behind it — folding is by braces
//! and editing decisions use the default `Code` context. An application that
//! needs a structural editor enables `tree-sitter` instead.
//!
//! Syntect names what it matched with TextMate scopes (`keyword.control.rust`,
//! `string.quoted.double`). Those are mapped onto the highlight names the
//! theme already defines (`keyword`, `string`), so colors keep following the
//! application's theme rather than a syntect theme.

use std::{
    cell::RefCell, collections::HashMap, ops::Range, rc::Rc, sync::LazyLock, time::Duration,
};

use gpui::{HighlightStyle, SharedString, Task};
use gpui_base::input::{
    EditorState, FoldRange, HighlightStyleResolver, InputEdit, InputHighlighter,
    InputHighlighterFactory,
};
use ropey::Rope;
use syntect::{
    parsing::{ParseState, Scope, ScopeStack, SyntaxReference, SyntaxSet},
    util::LinesWithEndings,
};

/// Deserializing the syntax set takes tens of milliseconds, so it happens once,
/// on the first highlight, and is shared by every highlighter after that.
static SYNTAXES: LazyLock<SyntaxSet> = LazyLock::new(two_face::syntax::extra_newlines);

/// Documents up to this size are parsed on the keystroke, from the line that
/// changed (Claudius GF921); larger ones keep
/// their shifted highlights until a background parse catches up.
const SYNC_PARSE_MAX_BYTES: usize = 64 * 1024;
const PARSE_DEBOUNCE: Duration = Duration::from_millis(150);

/// Highlight names, ordered and non-overlapping.
type Highlights = Vec<(Range<usize>, &'static str)>;

pub(crate) fn input_highlighter_factory() -> InputHighlighterFactory {
    Rc::new(|language| {
        find_syntax(language)
            .map(|syntax| Box::new(SyntectInputHighlighter::new(language, syntax)) as _)
    })
}

/// Styles for one code block of a text view, or nothing for a language
/// syntect does not know.
///
/// Claudius U05u: a text view highlights a block again whenever its code
/// changes, which for a fence still streaming in is every delta, and parsing
/// the whole block each time made syntect most of the frame. Syntect parses
/// line by line from a state that depends only on the lines before, so each
/// thread keeps the last few blocks' parser states at line starts
/// ([`CodeBlockParses`]), and a block that begins with the same lines as one
/// of them is parsed only from the first line that changed. The styles are
/// the same as parsing the whole block.
pub fn highlight_code(
    language: &str,
    code: &str,
    resolver: &dyn HighlightStyleResolver,
) -> Vec<(Range<usize>, HighlightStyle)> {
    let Some(syntax) = find_syntax(language) else {
        return Vec::new();
    };
    CODE_BLOCKS.with(|parses| match parses.try_borrow_mut() {
        Ok(mut parses) => {
            resolve_styles(parses.highlights(syntax, code), &(0..code.len()), resolver)
        }
        // Only if the resolver highlights a code block itself.
        Err(_) => resolve_styles(&parse(syntax, code), &(0..code.len()), resolver),
    })
}

thread_local! {
    /// Claudius U05u: this thread's kept code block parses.
    static CODE_BLOCKS: RefCell<CodeBlockParses> = RefCell::default();
}

/// Claudius U05u: how many code blocks each thread keeps parsed. A streaming
/// fence is highlighted on every delta; any other block only when a text view
/// builds a new one for it, so a few cover the fence and its neighbours.
const CODE_BLOCKS_KEPT: usize = 4;

/// Claudius U05u: the most parser states kept for one block. Past it every
/// other one is dropped and the spacing between them doubles, so a long block
/// costs at most this many states and re-parses fewer unchanged lines than the
/// spacing before the one that changed.
const RESUMES_KEPT: usize = 1024;

/// Claudius GF921: a parser state inside more scopes than this isn't kept, a
/// limit on the size of a kept state. Parsing resumes from an earlier one.
const KEPT_SCOPES_MAX: usize = 128;

/// Claudius U05u: the last few code blocks a thread highlighted, most recent
/// first, with the scope names they looked up.
#[derive(Default)]
struct CodeBlockParses {
    blocks: Vec<CodeBlockParse>,
    names: HashMap<Scope, Option<&'static str>>,
    lines_parsed: u64,
}

/// Claudius U05u: one code block's parse and its parser states at line starts.
struct CodeBlockParse {
    syntax: &'static SyntaxReference,
    code: String,
    /// The parse at the end of `code`.
    parse: Parse,
    /// States at the start of every `spacing`-th line, by line, from line 0.
    resumes: Vec<Resume>,
    spacing: usize,
}

/// Claudius U05u: syntect's state at the start of a line, and the highlights
/// before it.
struct Resume {
    line: usize,
    offset: usize,
    parser: ParseState,
    scopes: ScopeStack,
    /// How many highlights there were.
    highlights: usize,
    /// Where the last of them ended: the line's first highlight is joined to
    /// it when it carries on with the same name.
    last_end: usize,
}

/// Claudius U05u: what a new version of a block shares with a parsed one.
struct Shared {
    /// The bytes at the start that are the same.
    bytes: usize,
    /// The whole lines among them, and where the first line after them starts.
    lines: usize,
    line_start: usize,
    /// The new version is the parsed code.
    same: bool,
}

impl CodeBlockParses {
    /// The highlights of `code`, parsed from the first line it doesn't share
    /// with the kept block it shares the most whole lines with.
    fn highlights(&mut self, syntax: &'static SyntaxReference, code: &str) -> &Highlights {
        let mut best: Option<(usize, Shared)> = None;
        for (index, block) in self.blocks.iter().enumerate() {
            if !std::ptr::eq(block.syntax, syntax) {
                continue;
            }
            let shared = block.shared(code);
            if best.as_ref().is_none_or(|(_, most)| {
                (shared.line_start, shared.bytes) > (most.line_start, most.bytes)
            }) {
                best = Some((index, shared));
            }
        }
        let block = match best {
            Some((index, shared)) if shared.same || shared.bytes > 0 => {
                let mut block = self.blocks.remove(index);
                if !shared.same {
                    self.lines_parsed += block.update(code, shared.lines, &mut self.names);
                }
                block
            }
            _ => {
                self.blocks.truncate(CODE_BLOCKS_KEPT - 1);
                let mut block = CodeBlockParse::new(syntax);
                self.lines_parsed += block.update(code, 0, &mut self.names);
                block
            }
        };
        self.blocks.insert(0, block);
        &self.blocks[0].parse.highlights
    }
}

impl CodeBlockParse {
    fn new(syntax: &'static SyntaxReference) -> Self {
        let parse = Parse::new(syntax);
        Self {
            syntax,
            code: String::new(),
            resumes: vec![Resume::at(0, &parse)],
            parse,
            spacing: 1,
        }
    }

    fn shared(&self, code: &str) -> Shared {
        let (old, new) = (self.code.as_bytes(), code.as_bytes());
        let len = old.len().min(new.len());
        let mut bytes = 0;
        // Slices compare with `memcmp`; the last few bytes one by one.
        while bytes + 64 <= len && old[bytes..bytes + 64] == new[bytes..bytes + 64] {
            bytes += 64;
        }
        while bytes < len && old[bytes] == new[bytes] {
            bytes += 1;
        }
        let prefix = &old[..bytes];
        Shared {
            bytes,
            lines: prefix.iter().filter(|&&byte| byte == b'\n').count(),
            line_start: prefix
                .iter()
                .rposition(|&byte| byte == b'\n')
                .map_or(0, |newline| newline + 1),
            same: bytes == self.code.len() && bytes == code.len(),
        }
    }

    /// Parses `code`, whose first `lines` lines are the parsed code's, from
    /// the last state kept at or before line `lines`. Returns the lines
    /// parsed.
    fn update(
        &mut self,
        code: &str,
        lines: usize,
        names: &mut HashMap<Scope, Option<&'static str>>,
    ) -> u64 {
        let at = self.resumes.partition_point(|resume| resume.line <= lines) - 1;
        self.resumes.truncate(at + 1);
        let resume = &self.resumes[at];
        resume.restore(&mut self.parse);
        let (mut line, from) = (resume.line, resume.offset);
        self.code.truncate(from);
        self.code.push_str(&code[from..]);
        let mut parsed = 0;
        for text in LinesWithEndings::from(&code[from..]) {
            self.keep(line);
            self.parse.line(text, names);
            parsed += 1;
            line += 1;
        }
        // The line after a final newline starts at the end: appending to the
        // code resumes there.
        if code.ends_with('\n') {
            self.keep(line);
        }
        parsed
    }

    /// Keeps the state at the start of `line`, the next line to parse.
    fn keep(&mut self, line: usize) {
        if line % self.spacing != 0
            || self.resumes.last().is_some_and(|last| last.line >= line)
            || self.parse.scopes.len() > KEPT_SCOPES_MAX
        {
            return;
        }
        self.resumes.push(Resume::at(line, &self.parse));
        if self.resumes.len() > RESUMES_KEPT {
            self.spacing *= 2;
            let spacing = self.spacing;
            self.resumes.retain(|resume| resume.line % spacing == 0);
        }
    }
}

impl Resume {
    fn at(line: usize, parse: &Parse) -> Self {
        Self {
            line,
            offset: parse.offset,
            parser: parse.parser.clone(),
            scopes: parse.scopes.clone(),
            highlights: parse.highlights.len(),
            last_end: parse.highlights.last().map_or(0, |(range, _)| range.end),
        }
    }

    fn restore(&self, parse: &mut Parse) {
        parse.parser.clone_from(&self.parser);
        parse.scopes.clone_from(&self.scopes);
        parse.highlights.truncate(self.highlights);
        if let Some((range, _)) = parse.highlights.last_mut() {
            range.end = self.last_end;
        }
        parse.offset = self.offset;
    }
}

/// Claudius U05u: hooks for tests outside the crate, not a stable API.
#[doc(hidden)]
pub mod code_block_testing {
    use super::*;

    /// [`highlight_code`] as it was before blocks were kept: syntect over the
    /// whole block.
    pub fn highlight_code_uncached(
        language: &str,
        code: &str,
        resolver: &dyn HighlightStyleResolver,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        let Some(syntax) = find_syntax(language) else {
            return Vec::new();
        };
        resolve_styles(&parse(syntax, code), &(0..code.len()), resolver)
    }

    /// The lines syntect has parsed for [`highlight_code`] on this thread.
    pub fn lines_parsed() -> u64 {
        CODE_BLOCKS.with(|parses| parses.borrow().lines_parsed)
    }

    /// How many blocks this thread keeps, and their parser states in all.
    pub fn kept() -> (usize, usize) {
        CODE_BLOCKS.with(|parses| {
            let parses = parses.borrow();
            let resumes = parses.blocks.iter().map(|block| block.resumes.len());
            (parses.blocks.len(), resumes.sum())
        })
    }

    /// Forgets this thread's blocks.
    pub fn clear() {
        CODE_BLOCKS.with(|parses| parses.borrow_mut().blocks.clear());
    }
}

/// Highlight names for `text`, for presentations that resolve styles later.
pub(crate) fn capture_names(language: &str, text: &str) -> Vec<(Range<usize>, SharedString)> {
    let Some(syntax) = find_syntax(language) else {
        return Vec::new();
    };
    parse(syntax, text)
        .into_iter()
        .map(|(range, name)| (range, SharedString::new_static(name)))
        .collect()
}

/// The syntax for a code fence or editor language name.
///
/// Syntect matches a token against extensions and syntax names. Most of the
/// names the rest of the library uses are already one of those; the few that
/// are not are spelled here the way syntect knows them.
fn find_syntax(language: &str) -> Option<&'static SyntaxReference> {
    let syntaxes = &*SYNTAXES;
    let canonical = super::language_name(language);
    let alias = match canonical.as_ref() {
        "text" => return None,
        "csharp" => "cs",
        "make" => "Makefile",
        "markdown_inline" => "md",
        "embedded_template" | "ejs" => "erb",
        other => other,
    };
    [language, canonical.as_ref(), alias]
        .into_iter()
        .find_map(|token| syntaxes.find_syntax_by_token(token))
        .filter(|syntax| syntax.name != "Plain Text")
}

/// Runs syntect over `text` and keeps the spans that map to a highlight name.
fn parse(syntax: &SyntaxReference, text: &str) -> Highlights {
    let mut names = HashMap::<Scope, Option<&'static str>>::new();
    let mut parse = Parse::new(syntax);
    for line in LinesWithEndings::from(text) {
        parse.line(line, &mut names);
    }
    parse.highlights
}

/// Syntect partway through a text: its state at `offset`, and the highlights
/// before it. Claudius U05u: a struct so a code block's parse can be kept and
/// resumed ([`CodeBlockParse`]).
struct Parse {
    parser: ParseState,
    scopes: ScopeStack,
    highlights: Highlights,
    /// Claudius GF921: the highlights before this one are never joined to a
    /// new one. A code block leaves it at 0; an editor sets it at each line,
    /// so that no highlight crosses a line start.
    floor: usize,
    offset: usize,
}

impl Parse {
    fn new(syntax: &SyntaxReference) -> Self {
        Self {
            parser: ParseState::new(syntax),
            scopes: ScopeStack::new(),
            highlights: Highlights::new(),
            floor: 0,
            offset: 0,
        }
    }

    /// Parses `line`, which starts at `offset` and ends with its newline
    /// unless it is the text's last.
    fn line(&mut self, line: &str, names: &mut HashMap<Scope, Option<&'static str>>) {
        let offset = self.offset;
        // A line syntect cannot parse keeps the scopes it started with; the
        // next line starts over from them rather than losing the document.
        if let Ok(operations) = self.parser.parse_line(line, &SYNTAXES) {
            let mut cursor = 0;
            for (index, operation) in operations {
                push(
                    offset + cursor..offset + index,
                    &self.scopes,
                    names,
                    &mut self.highlights,
                    self.floor,
                );
                let _ = self.scopes.apply(&operation);
                cursor = index;
            }
            push(
                offset + cursor..offset + line.len(),
                &self.scopes,
                names,
                &mut self.highlights,
                self.floor,
            );
        }
        self.offset += line.len();
    }
}

/// Adds `range` under the highlight name of `scopes`, joined to the last
/// highlight when that ends where it starts with the same name (and isn't
/// one of the first `floor`).
fn push(
    range: Range<usize>,
    scopes: &ScopeStack,
    names: &mut HashMap<Scope, Option<&'static str>>,
    highlights: &mut Highlights,
    floor: usize,
) {
    if range.is_empty() {
        return;
    }
    // The innermost scope that names something wins, so the quotes of a
    // string — `punctuation.definition.string` inside `string` — color as
    // the string rather than as punctuation.
    let name = scopes
        .scopes
        .iter()
        .rev()
        .find_map(|scope| *names.entry(*scope).or_insert_with(|| semantic_name(*scope)));
    if let Some(name) = name {
        match highlights[floor..].last_mut() {
            Some((last, last_name)) if last.end == range.start && *last_name == name => {
                last.end = range.end;
            }
            _ => highlights.push((range, name)),
        }
    }
}

/// The theme's highlight name for a TextMate scope, or `None` to let an
/// enclosing scope decide.
fn semantic_name(scope: Scope) -> Option<&'static str> {
    let scope = scope.build_string();
    let is = |prefix: &str| {
        scope == prefix
            || scope
                .strip_prefix(prefix)
                .is_some_and(|rest| rest.starts_with('.'))
    };

    let name = if is("punctuation.definition.string")
        || is("punctuation.definition.comment")
        || is("invalid")
        || is("meta")
        || is("source")
        || is("text")
    {
        // Delimiters belong to what they delimit; the rest are containers
        // with no color of their own.
        return None;
    } else if is("comment.block.documentation") || is("comment.line.documentation") {
        "comment.doc"
    } else if is("comment") {
        "comment"
    } else if is("constant.character.escape") {
        "string.escape"
    } else if is("string.regexp") {
        "string.regex"
    } else if is("string") {
        "string"
    } else if is("constant.numeric") {
        "number"
    } else if is("constant.language.boolean") {
        "boolean"
    } else if is("constant") || is("support.constant") || is("entity.name.constant") {
        "constant"
    } else if is("keyword.operator") {
        "operator"
    } else if is("keyword.control.import") || is("meta.preprocessor") {
        "preproc"
    } else if is("keyword") || is("storage.modifier") {
        "keyword"
    } else if is("storage.type") {
        // `fn`, `class` and `let` are declarations, `int` and `bool` are types.
        if [
            "class",
            "enum",
            "function",
            "impl",
            "interface",
            "module",
            "namespace",
            "struct",
            "trait",
            "type",
            "let",
            "var",
            "const",
        ]
        .iter()
        .any(|word| scope.contains(word))
        {
            "keyword"
        } else {
            "type"
        }
    } else if is("entity.name.function")
        || is("support.function")
        || is("variable.function")
        || is("meta.function-call")
    {
        "function"
    } else if is("entity.name.type")
        || is("entity.name.class")
        || is("entity.name.struct")
        || is("entity.name.enum")
        || is("entity.name.trait")
        || is("entity.name.interface")
        || is("entity.other.inherited-class")
        || is("support.type")
        || is("support.class")
    {
        "type"
    } else if is("entity.name.tag") {
        "tag"
    } else if is("entity.other.attribute-name") {
        "attribute"
    } else if is("entity.name.label") {
        "label"
    } else if is("entity.name.section") || is("markup.heading") {
        "title"
    } else if is("variable.language") {
        "variable.special"
    } else if is("variable.other.member")
        || is("variable.other.property")
        || is("support.variable.property")
        || is("meta.mapping.key")
    {
        "property"
    } else if is("variable") {
        "variable"
    } else if is("markup.bold") {
        "emphasis.strong"
    } else if is("markup.italic") {
        "emphasis"
    } else if is("markup.underline.link") {
        "link_uri"
    } else if is("markup.raw") {
        "text.literal"
    } else if is("markup.list") {
        "punctuation.list_marker"
    } else if is("punctuation.section") || is("punctuation.definition.block") {
        "punctuation.bracket"
    } else if is("punctuation.separator") || is("punctuation.terminator") {
        "punctuation.delimiter"
    } else if is("punctuation") {
        "punctuation"
    } else {
        return None;
    };
    Some(name)
}

/// Turns the highlights overlapping `range` into gap-free style runs.
///
/// `highlights` is ordered and non-overlapping, so the first candidate is found
/// by binary search instead of scanning the whole document on every frame.
fn resolve_styles(
    highlights: &[(Range<usize>, &'static str)],
    range: &Range<usize>,
    resolver: &dyn HighlightStyleResolver,
) -> Vec<(Range<usize>, HighlightStyle)> {
    let first = highlights.partition_point(|(highlight, _)| highlight.end <= range.start);
    let mut runs = Vec::new();
    let mut cursor = range.start;

    for (highlight, name) in &highlights[first..] {
        if highlight.start >= range.end {
            break;
        }
        let start = highlight.start.max(range.start);
        let end = highlight.end.min(range.end);
        if start >= end || end <= cursor {
            continue;
        }
        if cursor < start {
            runs.push((cursor..start, HighlightStyle::default()));
        }
        runs.push((start..end, resolver.style(name).unwrap_or_default()));
        cursor = end;
    }

    if cursor < range.end {
        runs.push((cursor..range.end, HighlightStyle::default()));
    }
    runs
}

/// Moves the highlights after an edit by its length and drops the ones it
/// touched, so the text that did not change keeps its colors while a
/// background parse catches up.
fn shift(highlights: &mut Highlights, edit: &InputEdit) {
    let delta = edit.new_end_byte as isize - edit.old_end_byte as isize;
    highlights.retain_mut(|(range, _)| {
        if range.end <= edit.start_byte {
            true
        } else if range.start >= edit.old_end_byte {
            range.start = range.start.saturating_add_signed(delta);
            range.end = range.end.saturating_add_signed(delta);
            true
        } else {
            false
        }
    });
}

/// Claudius GF921: how many parser states an editor's text keeps at least
/// room for: one each `len / EDITOR_STATES` bytes, at a line start. Past twice
/// as many (edits add some), every other one is dropped.
const EDITOR_STATES: usize = 1024;

/// Claudius GF921: an editor's parse, which goes on from an edit instead of
/// starting over. Syntect parses line by line from a state that depends only
/// on the text before the line, so an edit is parsed from the last state kept
/// before it to the first one after it that comes out the same: from there on
/// the text and the state are as they were, and so are the colors.
///
/// The highlights themselves are the caller's, moved by [`shift`]. None
/// crosses a line start.
struct EditorParse {
    syntax: &'static SyntaxReference,
    names: HashMap<Scope, Option<&'static str>>,
    /// Kept states by offset, the first at 0; none before the first parse.
    states: Vec<LineState>,
    /// The text changed since the last [`Self::settle`], in the coordinates of
    /// the text as it is now: ascending, apart from each other.
    changed: Vec<Range<usize>>,
    /// The length of the text the edits lead to.
    len: usize,
}

/// Claudius GF921: syntect's state at the start of a line.
struct LineState {
    offset: usize,
    parser: ParseState,
    scopes: ScopeStack,
}

impl LineState {
    /// The state of `parse`, or `None` when it is too large to keep.
    fn at(parse: &Parse) -> Option<Self> {
        (parse.scopes.len() <= KEPT_SCOPES_MAX).then(|| Self {
            offset: parse.offset,
            parser: parse.parser.clone(),
            scopes: parse.scopes.clone(),
        })
    }

    fn is(&self, parse: &Parse) -> bool {
        self.offset == parse.offset && self.scopes == parse.scopes && self.parser == parse.parser
    }
}

impl EditorParse {
    fn new(syntax: &'static SyntaxReference) -> Self {
        Self {
            syntax,
            names: HashMap::new(),
            states: Vec::new(),
            changed: Vec::new(),
            len: 0,
        }
    }

    /// Forgets the text: the next [`Self::settle`] parses all of it.
    fn clear(&mut self) {
        self.states.clear();
        self.changed.clear();
        self.len = 0;
    }

    /// Moves what is kept by `edit`, without parsing. The highlights are moved
    /// by [`shift`].
    fn edited(&mut self, edit: &InputEdit) {
        let (start, old_end, new_end) = (edit.start_byte, edit.old_end_byte, edit.new_end_byte);
        let moved = |at: usize| at - old_end + new_end;
        self.len = (self.len + new_end).saturating_sub(old_end);
        self.states.retain_mut(|state| {
            if state.offset > old_end {
                state.offset = moved(state.offset);
                true
            } else {
                state.offset <= start
            }
        });
        // An end inside the edit goes to the edit's own.
        let mut all = start..new_end;
        let mut changed = Vec::with_capacity(self.changed.len() + 1);
        for range in self.changed.drain(..) {
            if range.end < start {
                changed.push(range);
            } else if range.start > old_end {
                changed.push(moved(range.start)..moved(range.end));
            } else {
                all.start = all.start.min(range.start);
                if range.end > old_end {
                    all.end = all.end.max(moved(range.end));
                }
            }
        }
        let at = changed.partition_point(|range| range.start < all.start);
        changed.insert(at, all);
        self.changed = changed;
    }

    /// Parses what changed in `text`, or all of it when nothing is kept, and
    /// puts the colors in `highlights`. Returns the lines parsed.
    fn settle(&mut self, text: &str, highlights: &mut Highlights) -> u64 {
        if self.states.is_empty() || self.len != text.len() {
            self.clear();
            highlights.clear();
            self.states.extend(LineState::at(&Parse::new(self.syntax)));
            self.len = text.len();
            self.changed.push(0..text.len());
        }
        let spacing = text.len() / EDITOR_STATES;
        let mut lines_parsed = 0;
        let changed = std::mem::take(&mut self.changed);
        let mut changed = changed.into_iter().peekable();
        while let Some(range) = changed.next() {
            let mut reach = range.end;
            // The first state is at 0, so there is always one.
            let from = self
                .states
                .partition_point(|state| state.offset <= range.start)
                - 1;
            let resume = &self.states[from];
            let start = resume.offset;
            let mut parse = Parse::new(self.syntax);
            parse.parser.clone_from(&resume.parser);
            parse.scopes.clone_from(&resume.scopes);
            parse.offset = start;

            let mut fresh = Vec::new();
            let mut kept_at = start;
            // The next old state to meet.
            let mut old = from + 1;
            for line in LinesWithEndings::from(&text[start..]) {
                parse.floor = parse.highlights.len();
                parse.line(line, &mut self.names);
                lines_parsed += 1;
                let end = parse.offset;
                while let Some(next) = changed.next_if(|next| next.start < end) {
                    reach = reach.max(next.end);
                }
                while self.states.get(old).is_some_and(|state| state.offset < end) {
                    old += 1;
                }
                if end >= reach && self.states.get(old).is_some_and(|state| state.is(&parse)) {
                    break;
                }
                // Not at the end of a last line without its newline: text
                // added there is still that line's.
                if line.ends_with('\n')
                    && end - kept_at >= spacing
                    && let Some(state) = LineState::at(&parse)
                {
                    kept_at = end;
                    fresh.push(state);
                }
            }

            let end = parse.offset;
            let first = highlights.partition_point(|(range, _)| range.start < start);
            let last = highlights.partition_point(|(range, _)| range.start < end);
            highlights.splice(first..last, std::mem::take(&mut parse.highlights));
            // A state at `end` is the one that matched, or, at the end of the
            // text, one that `fresh` holds or that isn't kept.
            let matched = self.states.get(old).is_some_and(|state| state.is(&parse));
            if matched && fresh.last().is_some_and(|state| state.offset == end) {
                fresh.pop();
            }
            let until = if matched {
                old
            } else {
                self.states.partition_point(|state| state.offset <= end)
            };
            self.states.splice(from + 1..until, fresh);
        }
        if self.states.len() > EDITOR_STATES * 2 {
            let mut index = 0;
            self.states.retain(|_| {
                index += 1;
                index % 2 == 1
            });
        }
        EDITOR_LINES_PARSED.with(|lines| lines.set(lines.get() + lines_parsed));
        lines_parsed
    }
}

thread_local! {
    /// Claudius GF921: the lines parsed for editors on this thread.
    static EDITOR_LINES_PARSED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Claudius GF921: hooks for tests outside the crate, not a stable API.
#[doc(hidden)]
pub mod editor_testing {
    use super::*;

    /// The lines syntect has parsed for editors on this thread, in the
    /// background ones' case none.
    pub fn lines_parsed() -> u64 {
        EDITOR_LINES_PARSED.with(std::cell::Cell::get)
    }

    /// An editor's parse without its window.
    pub struct Editor {
        parse: EditorParse,
        text: String,
        highlights: Highlights,
    }

    impl Editor {
        pub fn new(language: &str, text: &str) -> Option<Self> {
            let mut editor = Self {
                parse: EditorParse::new(find_syntax(language)?),
                text: text.to_owned(),
                highlights: Highlights::new(),
            };
            editor.settle();
            Some(editor)
        }

        /// Replaces `range` with `new`, without parsing.
        pub fn edit(&mut self, range: Range<usize>, new: &str) {
            let at = gpui_base::input::Point::new(0, 0);
            let edit = InputEdit {
                start_byte: range.start,
                old_end_byte: range.end,
                new_end_byte: range.start + new.len(),
                start_position: at,
                old_end_position: at,
                new_end_position: at,
            };
            self.text.replace_range(range, new);
            shift(&mut self.highlights, &edit);
            self.parse.edited(&edit);
        }

        /// Parses what the edits changed. Returns the lines parsed.
        pub fn settle(&mut self) -> u64 {
            self.parse.settle(&self.text, &mut self.highlights)
        }

        pub fn text(&self) -> &str {
            &self.text
        }

        pub fn highlights(&self) -> &[(Range<usize>, &'static str)] {
            &self.highlights
        }

        pub fn kept_states(&self) -> usize {
            self.parse.states.len()
        }
    }

    /// The highlights of `text` parsed whole, joined across lines.
    pub fn whole(language: &str, text: &str) -> Vec<(Range<usize>, &'static str)> {
        find_syntax(language).map_or_else(Vec::new, |syntax| parse(syntax, text))
    }
}

struct SyntectInputHighlighter {
    language: SharedString,
    parse: EditorParse,
    highlights: Rc<RefCell<Highlights>>,
    folds: Rc<RefCell<Vec<FoldRange>>>,
    parse_task: Option<Task<()>>,
}

impl SyntectInputHighlighter {
    fn new(language: &str, syntax: &'static SyntaxReference) -> Self {
        Self {
            language: language.to_owned().into(),
            parse: EditorParse::new(syntax),
            highlights: Rc::default(),
            folds: Rc::default(),
            parse_task: None,
        }
    }
}

impl InputHighlighter for SyntectInputHighlighter {
    fn language(&self) -> SharedString {
        self.language.clone()
    }

    fn update(
        &mut self,
        edit: Option<InputEdit>,
        text: &Rope,
        folding: bool,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<EditorState>,
    ) {
        match edit {
            Some(edit) => self.edited(&edit),
            None => self.parse.clear(),
        }
        self.settle(text, folding, window, cx);
    }

    /// Claudius GF921: one parse for all of them.
    fn update_batch(
        &mut self,
        edits: &[(InputEdit, Rope)],
        folding: bool,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<EditorState>,
    ) {
        for (edit, _) in edits {
            self.edited(edit);
        }
        if let Some((_, text)) = edits.last() {
            self.settle(text, folding, window, cx);
        }
    }

    fn styles(
        &self,
        range: &Range<usize>,
        resolver: &dyn HighlightStyleResolver,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        resolve_styles(&self.highlights.borrow(), range, resolver)
    }

    fn fold_ranges(&self, _: &Rope) -> Vec<FoldRange> {
        self.folds.borrow().clone()
    }
}

impl SyntectInputHighlighter {
    fn edited(&mut self, edit: &InputEdit) {
        shift(&mut self.highlights.borrow_mut(), edit);
        self.parse.edited(edit);
    }

    /// Colors `text`, which the edits led to.
    fn settle(
        &mut self,
        text: &Rope,
        folding: bool,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<EditorState>,
    ) {
        if text.len() <= SYNC_PARSE_MAX_BYTES {
            // Claudius GF921: from the last line that is as it was to the next
            // one ([`EditorParse`]); the whole text only the first time.
            self.parse_task = None;
            let text = text.to_string();
            self.parse.settle(&text, &mut self.highlights.borrow_mut());
            *self.folds.borrow_mut() = if folding {
                brace_fold_ranges(&text)
            } else {
                Vec::new()
            };
            return;
        }

        // The background parse keeps no states: a text that shrinks below the
        // limit again is parsed whole once.
        self.parse.clear();
        let syntax = self.parse.syntax;
        let highlights = self.highlights.clone();
        let folds = self.folds.clone();
        let text = text.clone();
        // Replacing the task drops the previous one, which cancels a parse
        // still waiting out its debounce.
        self.parse_task = Some(cx.spawn_in(window, async move |entity, cx| {
            cx.background_executor().timer(PARSE_DEBOUNCE).await;
            let (parsed, folded) = cx
                .background_executor()
                .spawn(async move {
                    let text = text.to_string();
                    let folded = if folding {
                        brace_fold_ranges(&text)
                    } else {
                        Vec::new()
                    };
                    (parse(syntax, &text), folded)
                })
                .await;
            *highlights.borrow_mut() = parsed;
            *folds.borrow_mut() = folded.clone();
            let _ = entity.update(cx, |state, cx| {
                state.apply_highlighter_fold_candidates(folded, cx);
            });
        }));
    }
}

/// Fold candidates from matching braces outside strings and line comments.
///
/// Without a syntax tree this is the structure most languages share; a
/// language that nests by indentation alone gets no candidates.
fn brace_fold_ranges(text: &str) -> Vec<FoldRange> {
    let mut starts = Vec::new();
    let mut ranges = Vec::new();

    for (line_number, line) in text.lines().enumerate() {
        let mut chars = line.chars().peekable();
        let mut quote = None;
        let mut escaped = false;
        while let Some(character) = chars.next() {
            match quote {
                Some(open) => {
                    if escaped {
                        escaped = false;
                    } else if character == '\\' {
                        escaped = true;
                    } else if character == open {
                        quote = None;
                    }
                }
                None => match character {
                    '/' if chars.peek() == Some(&'/') => break,
                    '#' => break,
                    '"' | '\'' | '`' => quote = Some(character),
                    '{' => starts.push(line_number),
                    '}' => {
                        if let Some(start) = starts.pop()
                            && line_number.saturating_sub(start) >= 2
                        {
                            ranges.push(FoldRange::new(start, line_number));
                        }
                    }
                    _ => {}
                },
            }
        }
    }
    ranges.sort_by_key(|range| range.start_line);
    ranges.dedup_by_key(|range| range.start_line);
    ranges
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(language: &str, code: &str) -> Vec<(&'static str, String)> {
        let syntax = find_syntax(language).expect("a known language");
        parse(syntax, code)
            .into_iter()
            .map(|(range, name)| (name, code[range].to_owned()))
            .collect()
    }

    #[test]
    fn common_fence_names_find_a_syntax() {
        for language in [
            "rust",
            "rs",
            "toml",
            "typescript",
            "ts",
            "tsx",
            "javascript",
            "js",
            "python",
            "py",
            "bash",
            "sh",
            "yaml",
            "yml",
            "json",
            "jsonc",
            "markdown",
            "md",
            "go",
            "c",
            "cpp",
            "csharp",
            "java",
            "kotlin",
            "swift",
            "ruby",
            "html",
            "css",
            "sql",
            "diff",
            "make",
            "dockerfile",
            "zig",
            "lua",
            "php",
        ] {
            assert!(
                find_syntax(language).is_some(),
                "`{language}` has no syntax"
            );
        }
        assert!(
            find_syntax("text").is_none(),
            "plain text is not highlighted"
        );
        assert!(find_syntax("no-such-language").is_none());
    }

    #[test]
    fn scopes_map_onto_the_themes_highlight_names() {
        let toml = names(
            "toml",
            "[package]\nname = \"demo\" # the name\nversion = 1\n",
        );
        assert!(
            toml.contains(&("string", "\"demo\"".to_owned())),
            "{toml:?}"
        );
        assert!(
            toml.iter()
                .any(|(name, text)| *name == "comment" && text.contains("the name"))
        );
        assert!(toml.contains(&("number", "1".to_owned())), "{toml:?}");

        let rust = names("rust", "fn main() { let x = 42; }\n");
        assert!(rust.contains(&("keyword", "fn".to_owned())), "{rust:?}");
        assert!(rust.contains(&("function", "main".to_owned())), "{rust:?}");
        assert!(rust.contains(&("number", "42".to_owned())), "{rust:?}");
    }

    #[test]
    fn style_runs_cover_the_range_without_gaps() {
        struct Named;
        impl HighlightStyleResolver for Named {
            fn style(&self, _: &str) -> Option<HighlightStyle> {
                Some(HighlightStyle::default())
            }
        }
        let runs = resolve_styles(&[(2..4, "keyword"), (6..8, "string")], &(0..10), &Named);
        let ranges: Vec<_> = runs.into_iter().map(|(range, _)| range).collect();
        assert_eq!(ranges, vec![0..2, 2..4, 4..6, 6..8, 8..10]);
    }

    #[test]
    fn an_edit_shifts_later_highlights_and_drops_touched_ones() {
        let mut highlights: Highlights =
            vec![(0..2, "keyword"), (4..6, "string"), (8..10, "number")];
        shift(
            &mut highlights,
            &InputEdit {
                start_byte: 5,
                old_end_byte: 5,
                new_end_byte: 8,
                start_position: gpui_base::input::Point::new(0, 0),
                old_end_position: gpui_base::input::Point::new(0, 0),
                new_end_position: gpui_base::input::Point::new(0, 0),
            },
        );
        assert_eq!(highlights, vec![(0..2, "keyword"), (11..13, "number")]);
    }

    #[test]
    fn braces_outside_strings_and_comments_fold() {
        let folds = brace_fold_ranges("fn a() {\n  let s = \"{\";\n  // }\n}\n");
        assert_eq!(folds, vec![FoldRange::new(0, 3)]);
    }
}
