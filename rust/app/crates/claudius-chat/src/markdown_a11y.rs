//! The transcript's text for a screen reader (U22f): gpui-kit's `TextView`
//! writes no accessibility nodes, so each markdown block's text reaches
//! VoiceOver as the nodes built here, pushed under the block by
//! [`crate::view`]'s `block_a11y` element (GPUI's synthetic children).
//!
//! Three pure steps, no GPUI:
//!
//! 1. [`parse`]: the text's mdast, parsed as gpui-base parses the
//!    transcript's `TextView` (`markdown-rs` with gpui-base's
//!    `MarkdownExtensions::parse_options` and the transcript's
//!    `raw_html(false)`).
//! 2. [`markdown_a11y`]: the mdast as a tree of [`A11yNode`]s, one mapping
//!    per block kind. The reference is what a browser exposes for
//!    `components/chat/Markdown.tsx`'s elements:
//!
//!    | mdast | node | `Markdown.tsx` |
//!    |---|---|---|
//!    | heading | [`Kind::Heading`], named by its text | `h1`…`h6`, :361-369 |
//!    | paragraph | [`Kind::Paragraph`], its text as the value, its runs as children | `p`, :329-335 |
//!    | text, emphasis, strong, delete, inline code, break | [`Kind::Text`] runs (no node of their own) | default `em` / `strong` / `del`; `InlineCode`, :40-68 |
//!    | inline code a file link claims (U21p11, [`split_linked`]) | [`Kind::Link`] to its Files URL, named by its text, described by its title | `InlineCode`'s `<Link title>`, :51-63 |
//!    | link, resolved link reference | [`Kind::Link`], named by its text | `a` → `MarkdownLink`, :90-128 |
//!    | list | [`Kind::List`] | `ul` :336-342, `ol` with `start` :343-353 |
//!    | list item | [`Kind::ListItem`]: a [`Kind::Marker`], then a [`Kind::CheckBox`] for a task, then its blocks (a tight list's paragraphs are unwrapped, as mdast-util-to-hast does) | default `li`; remark-gfm's disabled `<input type="checkbox">` |
//!    | code | [`Kind::Code`] "Code, <lang>" / "Code", the code as the value | `code` in `pre` :295-306 → `CodeBlock.tsx:136-187` |
//!    | block quote | [`Kind::Quote`] | `blockquote`, :377-381 |
//!    | table | [`Kind::Table`] → [`Kind::Row`] → [`Kind::ColumnHeader`] / [`Kind::Cell`] | `table` :370-374, `th` :375, `td` :376 |
//!    | math (`$$…$$`, a `$$` block, a `math` fence, with `math` on) | [`Kind::Math`], its TeX | rehype-katex's MathML, :440-443 |
//!    | image | [`Kind::Image`], named by its alt | `img` → `MarkdownFilePreview`'s `<img alt>`, :261-265 |
//!    | thematic break | [`Kind::Rule`] | default `hr` |
//!    | footnote definition | a paragraph "[id]: …", as gpui-base draws it | remark-gfm's footnote section |
//!    | definition | nothing | nothing |
//!
//! 3. [`encode`]: the tree as AccessKit nodes ([`Plan`]), which the view
//!    pushes with ids GPUI derives.
//!
//! Where the native rendering and the TS differ, the nodes follow what the
//! native view draws (they describe it): a link is whatever gpui-base makes
//! clickable, an unclaimed `$…$` is its literal source.

use std::borrow::Cow;
use std::collections::HashMap;

pub use claudius_a11y::block::{A11yNode, Kind, Level, Plan, code_name, encode};
use markdown::ParseOptions;
use markdown::mdast::Node as Md;

use crate::inline_code::InlineLinkBase;

/// gpui-base's `MarkdownExtensions::parse_options` with the transcript's
/// `raw_html(false)`: GFM, math text (single dollars on) and math flow, no
/// raw HTML, no front matter.
pub fn parse_options() -> ParseOptions {
    let mut o = ParseOptions::gfm();
    // CC 2.1.329 — single tilde (`3~5 days … 7~10 days`) is not strikethrough.
    o.gfm_strikethrough_single_tilde = false;
    o.constructs.math_text = true;
    o.constructs.math_flow = true;
    o.constructs.html_flow = false;
    o.constructs.html_text = false;
    o
}

/// `text`'s mdast, as gpui-base parses the transcript's markdown.
/// `markdown-rs` only fails on MDX, which is off, but 1.0.0 panics on some
/// texts (I45; with PR #267, vendored for I45a, rare link-definition ones,
/// `[a]: b\n- \na\n=`): `None` then, as gpui-base shows such a text as it
/// is. An autolink with CJK text glued to its port ends at the port
/// (CC 2.1.353, `remarkCjkUrlBoundary`), as gpui-base's parse ends it.
pub fn parse(text: &str) -> Option<Md> {
    let mut root = std::panic::catch_unwind(|| markdown::to_mdast(text, &parse_options()))
        .ok()?
        .ok()?;
    gpui_kit::base::text::split_cjk_port_autolinks(&mut root);
    Some(root)
}

/// A markdown block's nodes: [`parse`] then [`markdown_a11y`]. A text that
/// doesn't parse is one paragraph of its source.
pub fn blocks(text: &str, math: bool) -> Vec<A11yNode> {
    match parse(text) {
        Some(root) => markdown_a11y(&root, text, math),
        None => plain(text, None),
    }
}

/// A markdown text's nodes ([`blocks`]'s), with the part that text appended
/// to it may change told apart (U22f2: a streaming reply grows a delta at a
/// time, and parsing it whole on each one cost +3 ms a frame at 48 KB).
///
/// Markdown's blocks close as the lines after them come: once a top-level
/// block is followed by another one, no text appended later reaches back
/// into it (but for a list, below). So only the last top-level block (a fence
/// still open, a list still growing, a paragraph a `---` would make a
/// heading) and what follows it are parsed again, from the start of its
/// line: after a blank line outside any container the parser starts as
/// it does at the top of a text, so that text parses alone as it does
/// after the blocks before it. Two cases take in the block before too:
///
/// - no blank line comes between them: a line right after a paragraph's is
///   parsed as one that would interrupt it, even inside a container it
///   opens (`p\n> 1.` quotes a paragraph `1.`, `> 1.` alone quotes a list);
/// - the block before is a list: its last item takes in the blank lines
///   after it, so it closes on the next block's first line, and closing
///   it lets that block's next line interrupt it (after a list, `p\n1.` is
///   a paragraph and a list; alone, one paragraph). A list is also the one
///   block a line past a blank one can still join (`1. a\n\n2` is a list
///   and a paragraph, `1. a\n\n2.` one list).
///
/// A fence (```` ``` ````, `~~~`, `$$`) is a hard edge both ways (U22f2a):
/// once its opening line has ended, every line after it is its content
/// until one closes it, so the blocks before it are closed even without a
/// blank line (the fence interrupted them); and a fence before the last
/// block is closed by its own line, after which the parser starts afresh.
/// While the fence stays open, a text that starts with it is not parsed
/// past its opening line (`open_fence`): a long code block streaming in
/// costs a scan and a copy per delta, not a parse.
///
/// A definition is the one thing that reaches across blocks (a reference
/// before or after it links only with it, and the parser decides that), so
/// a text with one is parsed whole.
///
/// When the last block is a list or a quote, the open part starts inside it
/// (U22f2b: a long list is one top-level block, and was parsed whole on
/// each delta): its children close as the top level's do (the same rules a
/// level down, a blank line being one with only the containers' `>` on it),
/// and a list's items when the next one's first line has ended. The closed
/// children's nodes are kept in the [`Path`]'s frames, and the open part
/// from its line on is parsed after lines that open the containers around
/// it ([`Path`]), then merged into them, so the nodes are a whole build's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Split {
    /// The text's nodes: [`blocks`]'s.
    pub nodes: Vec<A11yNode>,
    /// How many of `nodes`, from the first, are the closed blocks'.
    pub closed: usize,
    /// Where the open part starts, a line start: the text from here on,
    /// grown or not, parses alone (after `path`'s opening lines) to the
    /// nodes from `nodes[closed]` on (merged into `path`'s frames).
    pub open: usize,
    /// The text has to be parsed whole when it grows: it has a link or
    /// footnote definition, or a top-level node whose place counts its
    /// siblings (a list item outside a list: never from the parser), or
    /// the parser panicked on it (its nodes are then its source as one
    /// paragraph).
    pub whole: bool,
    /// How many bytes markdown-rs was handed: the text (after `path`'s
    /// opening lines), or for a text that is one open fence only its
    /// opening line (U22f2a).
    pub parsed: usize,
    /// The containers the open part starts inside of (U22f2b), with their
    /// closed children's nodes: the next [`split_open`]'s.
    pub path: Path,
    /// U22f2d: for a text that grew inside the containers of the path it
    /// was split with ([`split_open`]), the change to the last split's
    /// plan from its top container on ([`Plan::splice`] at that container,
    /// the last split's `closed`): each container keeps its closed children
    /// (the frames', which the plan has, not copied or encoded again) and
    /// takes what follows them. `nodes` then leaves that container out
    /// (`closed` counts it). `None`: `nodes` are all of them.
    pub splice: Option<Vec<Level>>,
}

/// [`blocks`] of `text`, with its open part (U22f2).
pub fn split(text: &str, math: bool) -> Split {
    split_linked(text, math, None)
}

/// [`split`], the inline code that reads as a file under `links` a link
/// to the Files page (U21p11, `InlineCode`): the nodes of a transcript
/// that draws those links ([`crate::inline_code`]).
pub fn split_linked(text: &str, math: bool, links: Option<&InlineLinkBase>) -> Split {
    split_open(text, Path::default(), math, links)
}

/// The next split of a text that grew (U22f2b): `tail` is the text from
/// the last split's [`Split::open`] on and `path` its [`Split::path`]. The
/// tail is parsed after the lines that open `path`'s containers, and its
/// tree merged into them: the nodes are those of the text from the last
/// split's `closed` top-level node on, as a whole build makes them, the
/// first one (the path's top container) as a [`Split::splice`] of the last
/// split's (U22f2d). `open` is relative to `tail`. With no path,
/// [`split_linked`] of `tail`.
///
/// `whole`, with no nodes, when the tail doesn't parse alone as it does
/// after the text before it: the tree doesn't fit the path's frames.
pub fn split_open(tail: &str, path: Path, math: bool, links: Option<&InlineLinkBase>) -> Split {
    let Path { mut frames } = path;
    let cx = Cx {
        source: tail,
        math,
        defs: HashMap::new(),
        links,
    };
    if frames.is_empty()
        && let Some((nodes, parsed)) = open_fence(tail, &cx)
    {
        return Split {
            nodes,
            closed: 0,
            open: 0,
            whole: false,
            parsed,
            path: Path::default(),
            splice: None,
        };
    }
    let lines = Path::opening_lines(&frames);
    let source = if lines.is_empty() {
        Cow::Borrowed(tail)
    } else {
        Cow::Owned(lines + tail)
    };
    let plen = source.len() - tail.len();
    let all_open = |nodes| Split {
        nodes,
        closed: 0,
        open: 0,
        whole: true,
        parsed: source.len(),
        path: Path::default(),
        splice: None,
    };
    // markdown-rs 1.0.0 panics on some texts (a list item opening a fence,
    // then a line of another kind of list item: `1. ```diff\n- a`): taken
    // by [`parse`] as a text that didn't parse, as `math` takes a panic in
    // RaTeX, so an open part parsed alone never panics where its whole text
    // wouldn't.
    let Some(tree) = parse(&source) else {
        return all_open(plain(tail, None));
    };
    let Md::Root(root) = &tree else {
        return all_open(markdown_a11y_linked(&tree, tail, math, links));
    };
    let mut cx = Cx {
        source: &source,
        ..cx
    };
    definitions(&tree, &mut cx.defs);
    let blocks = &root.children;
    // Each top-level block's nodes, the first one merged into the frames:
    // as a splice of the last split's plan (U22f2d), so not in `nodes`.
    let mut nodes = Vec::new();
    let mut ends = Vec::with_capacity(blocks.len());
    let mut splice = None;
    for (n, b) in blocks.iter().enumerate() {
        if n == 0 && !frames.is_empty() {
            let mut levels = Vec::with_capacity(frames.len());
            if splice_spine(&frames, b, &cx, &mut levels).is_none() {
                return all_open(Vec::new());
            }
            mark_drawn(&mut frames, b);
            splice = Some(levels);
        } else {
            block(b, &cx, &mut nodes);
        }
        ends.push(nodes.len() + usize::from(splice.is_some()));
    }
    let whole = has_definition(&tree)
        || nodes.iter().any(|n| {
            matches!(
                n.kind,
                Kind::ListItem | Kind::Row | Kind::ColumnHeader | Kind::Cell
            )
        });
    let (first, open) = open_part(blocks, &source);
    let t = Tail {
        s: &source,
        cx: &cx,
    };
    let moved = if frames.is_empty() || first > 0 {
        // The open part starts on a top-level block of the text (past the
        // frames' container, which closed): inside it, when it is the last
        // one and a list or a quote that can be split.
        let closed = first.checked_sub(1).map_or(0, |b| ends[b]);
        let inner = (first + 1 == blocks.len())
            .then(|| descend(&blocks[first], &t))
            .flatten();
        Some(match inner {
            Some((frames, at)) => (closed, at, frames),
            None => (closed, open, Vec::new()),
        })
    } else if let [only] = blocks.as_slice() {
        // The frames' container is all the tree: further inside it, maybe.
        advance(&mut frames, only, &t).map(|(frames, at)| (0, at, frames))
    } else {
        // It is open with the blocks after it (a list a line may still
        // join): where it was.
        None
    };
    let (closed, at, frames) = moved.unwrap_or((0, plen, frames));
    Split {
        nodes,
        closed,
        open: at.saturating_sub(plen),
        whole,
        parsed: source.len(),
        path: Path { frames },
        splice,
    }
}

/// The open part of a text whose top-level blocks are `blocks`: its first
/// block and where its line starts. The last block is open, and so is each
/// block before an open one, unless it isn't a list and a blank line comes
/// between them, or it is a fence ([`Split`]); a last block that is a fence
/// past its opening line is open alone. Without blocks, or without
/// positions, the whole text is open.
fn open_part(blocks: &[Md], text: &str) -> (usize, usize) {
    let Some(mut first) = blocks.len().checked_sub(1) else {
        return (0, 0);
    };
    let Some(mut open) = blocks[first]
        .position()
        .map(|p| line_start(text, p.start.offset))
    else {
        return (0, 0);
    };
    // Until its opening line ends, a character more may make it no fence
    // (```` ```js` ````) and join it to the paragraph before.
    if fenced(&blocks[first], text)
        && text.as_bytes()[open..]
            .iter()
            .any(|&b| matches!(b, b'\n' | b'\r'))
    {
        return (first, open);
    }
    while first > 0 {
        let Some(p) = blocks[first - 1].position() else {
            return (0, 0);
        };
        if p.end.offset <= open
            && (fenced(&blocks[first - 1], text)
                || (blank_before(text, open) && !matches!(blocks[first - 1], Md::List(_))))
        {
            break;
        }
        first -= 1;
        open = open.min(line_start(text, p.start.offset));
    }
    // markdown-rs drops a byte order mark that starts the text it parses:
    // a line that starts with one parses alone otherwise.
    if text[open..].starts_with('\u{feff}') {
        return (0, 0);
    }
    (first, open)
}

/// Whether `block` is a fence: a `$$` block, or code that starts with a
/// fence sequence (markdown-rs starts a fence's position at its sequence,
/// past the indent, and indented code's at its indent, a space or a tab;
/// so this holds inside containers too, U22f2b).
fn fenced(block: &Md, text: &str) -> bool {
    match block {
        Md::Math(_) => true,
        Md::Code(_) => block
            .position()
            .is_some_and(|p| matches!(text.as_bytes().get(p.start.offset), Some(b'`' | b'~'))),
        _ => false,
    }
}

/// U22f2a: the nodes of a text whose first line opens a fence (```` ``` ````,
/// `~~~`, `$$`; up to three spaces before it, so outside any container)
/// and that has no line closing it yet, and the bytes parsed: the fence
/// takes all the text, so its nodes are one code block (or formula) of the
/// text after the opening line, and only that line is parsed (alone it
/// tells a fence from inline code, ```` ``` a` ````, and gives the language
/// as the parser decodes it). The value is taken as markdown-rs takes it:
/// each line with up to the opening fence's indent of spaces stripped, the
/// line endings kept, the first and last one dropped (`trim_eol`).
///
/// `None`, for the caller to parse, for anything else: the opening line not
/// ended yet, a line that closes the fence (or may: a tab in its indent),
/// and a tab where the opening fence's indent is stripped (markdown-rs
/// reads it as columns, and drops a tab it takes part of).
fn open_fence(text: &str, cx: &Cx) -> Option<(Vec<A11yNode>, usize)> {
    let bytes = text.as_bytes();
    let indent = bytes.iter().take_while(|&&b| b == b' ').count();
    let marker = *bytes
        .get(indent)
        .filter(|&&b| indent <= 3 && matches!(b, b'`' | b'~' | b'$'))?;
    let size = bytes[indent..].iter().take_while(|&&b| b == marker).count();
    let eol = bytes.iter().position(|&b| matches!(b, b'\n' | b'\r'))?;
    let Md::Root(root) = parse(&text[..eol])? else {
        return None;
    };
    let mut fence = match <[Md; 1]>::try_from(root.children) {
        Ok([fence @ Md::Code(_)]) if marker != b'$' => fence,
        Ok([fence @ Md::Math(_)]) if marker == b'$' => fence,
        _ => return None,
    };
    let space_or_tab = |b: &u8| matches!(b, b' ' | b'\t');
    let mut stripped = String::new();
    for (line, ending) in Lines::after(text, eol) {
        // A closing line: up to three columns of indent (so at most three
        // bytes; one that is a tab may count more, and that line is left
        // to the parser), the marker at least as many times as it opened,
        // spaces or tabs.
        let b = line.as_bytes();
        let ws = b.iter().take_while(|b| space_or_tab(b)).count();
        let run = b[ws..].iter().take_while(|&&c| c == marker).count();
        if ws <= 3 && run >= size && b[ws + run..].iter().all(space_or_tab) {
            return None;
        }
        if indent > 0 {
            let spaces = b.iter().take(indent).take_while(|&&c| c == b' ').count();
            if spaces < indent && b.get(spaces) == Some(&b'\t') {
                return None;
            }
            stripped.push_str(&line[spaces..]);
            stripped.push_str(ending);
        }
    }
    let value = if indent == 0 {
        trim_eol(&text[eol..]).to_owned()
    } else {
        let first = &text[eol..eol + line_ending_len(bytes, eol)];
        trim_eol(&format!("{first}{stripped}")).to_owned()
    };
    match &mut fence {
        Md::Code(c) => c.value = value,
        Md::Math(m) => m.value = value,
        _ => return None,
    }
    let mut out = Vec::new();
    block(&fence, cx, &mut out);
    Some((out, eol))
}

/// How long the line ending at `at` is: `\r\n` is two bytes, `\n` or a lone
/// `\r` one.
fn line_ending_len(bytes: &[u8], at: usize) -> usize {
    if bytes.get(at) == Some(&b'\r') && bytes.get(at + 1) == Some(&b'\n') {
        2
    } else {
        1
    }
}

/// markdown-rs's `trim_eol(value, true, true)`: a code block's value
/// without the line ending that starts it and the one that ends it.
fn trim_eol(value: &str) -> &str {
    let value = value
        .strip_prefix("\r\n")
        .or_else(|| value.strip_prefix(['\n', '\r']))
        .unwrap_or(value);
    value
        .strip_suffix("\r\n")
        .or_else(|| value.strip_suffix(['\n', '\r']))
        .unwrap_or(value)
}

/// The lines after the line ending at a byte offset, as markdown-rs splits
/// them (at `\n`, `\r\n` or a lone `\r`): each line without its ending, and
/// the ending (empty for the last line). Breaks are found with `str::find`
/// (a `memchr`) when the text has no `\r`.
struct Lines<'a> {
    text: &'a str,
    /// The line ending the next line comes after, or `None` once the last
    /// line is out.
    at: Option<usize>,
    cr: bool,
}

impl<'a> Lines<'a> {
    fn after(text: &'a str, eol: usize) -> Self {
        Lines {
            text,
            at: Some(eol),
            cr: text.as_bytes()[eol..].contains(&b'\r'),
        }
    }
}

impl<'a> Iterator for Lines<'a> {
    type Item = (&'a str, &'a str);

    fn next(&mut self) -> Option<Self::Item> {
        let bytes = self.text.as_bytes();
        let at = self.at?;
        let start = at + line_ending_len(bytes, at);
        let next = if self.cr {
            bytes[start..]
                .iter()
                .position(|&b| matches!(b, b'\n' | b'\r'))
        } else {
            self.text[start..].find('\n')
        };
        match next {
            Some(n) => {
                let end = start + n;
                self.at = Some(end);
                let ending = &self.text[end..end + line_ending_len(bytes, end)];
                Some((&self.text[start..end], ending))
            }
            None => {
                self.at = None;
                Some((&self.text[start..], ""))
            }
        }
    }
}

/// The start of the line `at` is on (after a `\n`, a `\r` or both).
fn line_start(text: &str, at: usize) -> usize {
    text.get(..at)
        .and_then(|t| t.rfind(['\n', '\r']))
        .map_or(0, |i| i + 1)
}

/// Whether the line before the one starting at `at` is blank: nothing but
/// spaces and tabs (a list's last item takes in the blank lines after it,
/// so the text between two blocks can't tell).
fn blank_before(text: &str, at: usize) -> bool {
    let Some(before) = text.get(..at) else {
        return false;
    };
    let Some(before) = before
        .strip_suffix('\n')
        .map(|b| b.strip_suffix('\r').unwrap_or(b))
        .or_else(|| before.strip_suffix('\r'))
    else {
        return false;
    };
    before[line_start(before, before.len())..]
        .bytes()
        .all(|b| b == b' ' || b == b'\t')
}

/// U22f2b: the containers the open part starts inside of, from the top
/// level down: the last top-level block when it is a list or a quote, then
/// a list's last item, an item's or a quote's last child, and so on. Each
/// frame keeps its closed children's nodes; the open part, from its line
/// on, is parsed after lines that open the same containers
/// ([`Path::opening_lines`]), and its tree merged into the frames
/// ([`spine`]).
///
/// Why that parses as the whole text does: the open part's first line is
/// a container line (its `>`s and indents), and each container is stateless
/// past its first line but for an item's content indent, which the opening
/// line repeats (with its marker, so the items after it join its list).
/// The open part starts after a blank line inside the containers (or a
/// fence, as at the top level), so the parser starts it afresh, as after
/// the opening lines; or on a list item's own line, which the parser takes
/// for an item there as it did after the item before (alone it has fewer
/// constraints: none that a paragraph before puts on interrupting it). A
/// list's looseness reaches back (a blank line later makes all of its
/// items keep their paragraphs), so a list frame keeps its closed items
/// drawn both ways, and what decides it.
///
/// markdown-rs carries no state past a closed block but the parser's. Its
/// table construct did (`seen` left set by a head row that ends in `|`
/// when the next line is lazy or opens a container): fixed in the vendored
/// copy (U22f2e, `rust/app/vendor/README.md`), on which this relies.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Path {
    frames: Vec<Frame>,
}

impl Path {
    /// How many containers deep the open part starts: 0 at the top level.
    pub fn depth(&self) -> usize {
        self.frames.len()
    }

    /// The lines the open part is parsed after: one per frame that opens
    /// its container, so that the open part's first line continues each of
    /// them, as it does in the text (markdown-rs doesn't always parse a
    /// line that opens a container as one that continues it:
    /// `> >     code\n> >     c` is two code blocks, one when the quotes
    /// opened on a line before). A quote opens with a blank line in it; an
    /// item with nothing after its marker (its content indent is then the
    /// marker's width plus one, and the next line can't be blank, which the
    /// open part's isn't); a list with its item, or on the open part's line
    /// when that is its item's. Nothing for no quote or item.
    fn opening_lines(frames: &[Frame]) -> String {
        let (mut lines, mut cont) = (String::new(), String::new());
        for f in frames {
            match &f.kind {
                FrameKind::Quote => {
                    lines.push_str(&cont);
                    lines.push_str(">\n");
                    cont.push_str("> ");
                }
                FrameKind::List { .. } => {}
                FrameKind::Item { size, opener, .. } => {
                    lines.push_str(&cont);
                    lines.push_str(opener);
                    lines.push('\n');
                    cont.extend(std::iter::repeat_n(' ', *size));
                }
            }
        }
        lines
    }
}

/// One container of a [`Path`].
#[derive(Clone, Debug, PartialEq, Eq)]
struct Frame {
    kind: FrameKind,
    /// The nodes of its closed children: a quote's blocks; a list's items
    /// (as a loose list draws them); an item's marker, check box and
    /// blocks.
    closed: Vec<A11yNode>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum FrameKind {
    Quote,
    List {
        ordered: bool,
        start: u32,
        /// The closed part makes the list loose: a blank line between its
        /// items (up to the last) or inside a closed one. With the rest
        /// (the last item's and the items' after it), its looseness.
        fixed: bool,
        /// The closed items as a tight list draws them (left empty once
        /// `fixed`: never drawn then).
        tight: Vec<A11yNode>,
        /// How the split's nodes draw the list: loose or not (U22f2d: a
        /// splice keeps its closed items as the plan has them, so only
        /// while the next split draws it the same).
        drawn: bool,
    },
    /// A list's last item, which the open part is inside of.
    Item {
        /// Its content indent (markdown-rs's container `size`).
        size: usize,
        /// The line that opens an item as indented ([`item_opener`]).
        opener: String,
        /// A blank line comes between two of its children before the open
        /// part, which makes its list loose.
        spread: bool,
    },
}

impl Frame {
    fn spread(&self) -> bool {
        matches!(self.kind, FrameKind::Item { spread: true, .. })
    }
}

/// `frame`, then `below`.
fn prepend(frame: Frame, below: Vec<Frame>) -> Vec<Frame> {
    let mut frames = Vec::with_capacity(below.len() + 1);
    frames.push(frame);
    frames.extend(below);
    frames
}

/// The node of `node`, the tree's first top-level block or a container's
/// first child, merged into the frame of its container (`frames[0]`) and
/// the ones below: each container's closed children from its frame, then
/// the tree's. `None` when the tree doesn't continue the frames'
/// containers (never seen: the text is then parsed whole).
fn spine(frames: &[Frame], node: &Md, cx: &Cx) -> Option<A11yNode> {
    let (frame, deeper) = frames.split_first()?;
    match (&frame.kind, node) {
        (FrameKind::Quote, Md::Blockquote(q)) => {
            let mut children = frame.closed.clone();
            render(deeper, &q.children, None, cx, &mut children)?;
            Some(A11yNode::new(Kind::Quote, "").with(children))
        }
        (
            FrameKind::List {
                ordered,
                start,
                fixed,
                tight,
                ..
            },
            Md::List(l),
        ) if l.ordered == *ordered => {
            let (item_frame, below) = item_frame(deeper)?;
            let loose = *fixed || item_frame.is_some_and(Frame::spread) || list_loose(l);
            let mut items = if loose {
                frame.closed.clone()
            } else {
                tight.clone()
            };
            let mut rest = l.children.as_slice();
            if let Some(item_frame) = item_frame {
                let (first, others) = rest.split_first()?;
                items.push(merged_item(item_frame, below, first, loose, cx)?);
                rest = others;
            }
            for c in rest {
                let n = start + items.len() as u32;
                items.push(item(c, marker(*ordered, n), loose, cx));
            }
            Some(list_node(*ordered, *start, items))
        }
        _ => None,
    }
}

/// U22f2d: [`spine`] as a change to the last split's plan, which drew the
/// frames' containers with their closed children: one [`Level`] per
/// container from `frames[0]`'s down, keeping those children (not copied
/// or encoded again) and holding what follows them (after the next
/// container, but on the last level). A list the plan drew loose and the
/// tree now draws tight, or the other way, is the last level, keeping none
/// of its items. `None` where [`spine`] is.
fn splice_spine(frames: &[Frame], node: &Md, cx: &Cx, levels: &mut Vec<Level>) -> Option<()> {
    let (frame, deeper) = frames.split_first()?;
    let at = levels.len();
    let keep = |f: &Frame| Level {
        keep: f.closed.len(),
        after: Vec::new(),
    };
    match (&frame.kind, node) {
        (FrameKind::Quote, Md::Blockquote(q)) => {
            levels.push(keep(frame));
            splice_rest(deeper, &q.children, None, cx, levels, at)
        }
        (
            FrameKind::List {
                ordered,
                start,
                fixed,
                drawn,
                ..
            },
            Md::List(l),
        ) if l.ordered == *ordered => {
            let (item_frame, below) = item_frame(deeper)?;
            let loose = *fixed || item_frame.is_some_and(Frame::spread) || list_loose(l);
            if loose != *drawn {
                let list = spine(frames, node, cx)?;
                levels.push(Level {
                    keep: 0,
                    after: list.children,
                });
                return Some(());
            }
            levels.push(keep(frame));
            let mut rest = l.children.as_slice();
            let mut n = frame.closed.len();
            if let Some(item_frame) = item_frame {
                // [`merged_item`]'s.
                let (Md::ListItem(i), others) = rest.split_first()? else {
                    return None;
                };
                if i.checked.is_some() {
                    return None;
                }
                levels.push(keep(item_frame));
                splice_rest(below, &i.children, Some(loose), cx, levels, at + 1)?;
                rest = others;
                n += 1;
            }
            for c in rest {
                let mark = marker(*ordered, start + n as u32);
                levels[at].after.push(item(c, mark, loose, cx));
                n += 1;
            }
            Some(())
        }
        _ => None,
    }
}

/// [`render`] for [`splice_spine`]: a container's children `blocks`, the
/// first into `frames` (further levels) when there are any, the others
/// pushed to level `at`'s `after`.
fn splice_rest(
    frames: &[Frame],
    blocks: &[Md],
    loose: Option<bool>,
    cx: &Cx,
    levels: &mut Vec<Level>,
    at: usize,
) -> Option<()> {
    let rest = if frames.is_empty() {
        blocks
    } else {
        let (first, rest) = blocks.split_first()?;
        splice_spine(frames, first, cx, levels)?;
        rest
    };
    let mut after = Vec::new();
    for b in rest {
        match loose {
            Some(loose) => item_child(b, loose, cx, &mut after),
            None => block(b, cx, &mut after),
        }
    }
    levels[at].after.extend(after);
    Some(())
}

/// Sets each list frame's `drawn` to how this split draws its list
/// (U22f2d), down the tree as [`spine`] merges it.
fn mark_drawn(frames: &mut [Frame], node: &Md) {
    let Some((frame, deeper)) = frames.split_first_mut() else {
        return;
    };
    match (&mut frame.kind, node) {
        (FrameKind::Quote, Md::Blockquote(q)) => {
            if let Some(first) = q.children.first() {
                mark_drawn(deeper, first);
            }
        }
        (FrameKind::List { fixed, drawn, .. }, Md::List(l)) => {
            let spread = deeper.first().is_some_and(Frame::spread);
            *drawn = *fixed || spread || list_loose(l);
            if let Some((item, below)) = deeper.split_first_mut()
                && matches!(item.kind, FrameKind::Item { .. })
                && let Some(Md::ListItem(i)) = l.children.first()
                && let Some(first) = i.children.first()
            {
                mark_drawn(below, first);
            }
        }
        _ => {}
    }
}

/// A list frame's next frames, `deeper`, split into its last item's frame
/// (when the open part is inside that item) and the ones below it. `None`
/// when the next frame isn't an item's.
fn item_frame(deeper: &[Frame]) -> Option<(Option<&Frame>, &[Frame])> {
    match deeper.split_first() {
        None => Some((None, deeper)),
        Some((
            f @ Frame {
                kind: FrameKind::Item { .. },
                ..
            },
            below,
        )) => Some((Some(f), below)),
        Some(_) => None,
    }
}

/// [`item_frame`], to change them ([`advance`]).
fn item_frame_mut(deeper: &mut [Frame]) -> Option<(Option<&mut Frame>, &mut [Frame])> {
    match deeper
        .first()
        .map(|f| matches!(f.kind, FrameKind::Item { .. }))
    {
        None => Some((None, deeper)),
        Some(true) => {
            let (f, below) = deeper.split_first_mut()?;
            Some((Some(f), below))
        }
        Some(false) => None,
    }
}

/// `frame`, moved out (U22f2d: [`advance`] moves the frames it keeps into
/// the next path rather than copying their closed children; what it leaves
/// is never read again).
fn take_frame(frame: &mut Frame) -> Frame {
    std::mem::replace(
        frame,
        Frame {
            kind: FrameKind::Quote,
            closed: Vec::new(),
        },
    )
}

/// The item `node` (the tree's first item, which the opening lines made),
/// merged into its frame and the ones `below` it.
fn merged_item(
    frame: &Frame,
    below: &[Frame],
    node: &Md,
    loose: bool,
    cx: &Cx,
) -> Option<A11yNode> {
    let Md::ListItem(i) = node else {
        return None;
    };
    // The opening line has no check box ([`inside`]).
    if i.checked.is_some() {
        return None;
    }
    let mut children = frame.closed.clone();
    render(below, &i.children, Some(loose), cx, &mut children)?;
    Some(A11yNode::new(Kind::ListItem, "").with(children))
}

/// `blocks`, the tree's top-level blocks or a container's children, pushed
/// to `out`: the first merged into `frames` when there are any. `loose`:
/// they are an item's, in a list that loose or not.
fn render(
    frames: &[Frame],
    blocks: &[Md],
    loose: Option<bool>,
    cx: &Cx,
    out: &mut Vec<A11yNode>,
) -> Option<()> {
    let rest = if frames.is_empty() {
        blocks
    } else {
        let (first, rest) = blocks.split_first()?;
        out.push(spine(frames, first, cx)?);
        rest
    };
    for b in rest {
        match loose {
            Some(loose) => item_child(b, loose, cx, out),
            None => block(b, cx, out),
        }
    }
    Some(())
}

/// The parsed text the frames are found in: the opening lines, then the
/// open part.
struct Tail<'a> {
    s: &'a str,
    cx: &'a Cx<'a>,
}

/// Frames into `node`, a list or a quote that is the last block of the open
/// part (or of a frame's container), and where the open part starts in
/// `t.s` inside it. `None` when it can't start inside it.
fn descend(node: &Md, t: &Tail) -> Option<(Vec<Frame>, usize)> {
    match node {
        Md::Blockquote(q) => {
            let ch = &q.children;
            let f = open_child(ch, t.s, false);
            let mut closed = Vec::new();
            ch[..f].iter().for_each(|c| block(c, t.cx, &mut closed));
            let frame = Frame {
                kind: FrameKind::Quote,
                closed,
            };
            let (below, at) = inside(ch, f, false, t)?;
            Some((prepend(frame, below), at))
        }
        Md::List(l) => {
            let items = &l.children;
            let last = items.last()?;
            let (f, gap) = items_closed(items, t.s);
            if f == 0 && items.len() > 1 {
                return None;
            }
            let start = l.start.unwrap_or(1);
            // Loose for good: a closed item is, or a blank line comes between
            // two of them; but a blank line before a last item whose line
            // hasn't ended may not stay between items, and when only it would
            // make the list loose, nothing closes yet.
            let fixed = items[..f].iter().any(item_spread)
                || if gap {
                    (0..f).any(|k| loose_gap(items, k, t.s))
                } else {
                    l.spread
                };
            if gap && !fixed {
                return None;
            }
            let (closed, tight) = closed_items(&items[..f], l.ordered, start, fixed, t.cx);
            let frame = Frame {
                kind: FrameKind::List {
                    ordered: l.ordered,
                    start,
                    fixed,
                    tight,
                    drawn: list_loose(l),
                },
                closed,
            };
            // Into the last item when it is the open part's only one.
            let mark = marker(l.ordered, start + f as u32);
            let found = (f + 1 == items.len())
                .then(|| descend_item(last, mark, list_loose(l), t))
                .flatten();
            match found {
                Some((below, at)) => Some((prepend(frame, below), at)),
                None if f > 0 => Some((
                    vec![frame],
                    line_start(t.s, items[f].position()?.start.offset),
                )),
                None => None,
            }
        }
        _ => None,
    }
}

/// [`descend`] into a list's last item `node`, its marker `mark`, in a list
/// that is `loose` (so far).
fn descend_item(node: &Md, mark: String, loose: bool, t: &Tail) -> Option<(Vec<Frame>, usize)> {
    let Md::ListItem(i) = node else {
        return None;
    };
    let (size, opener) = item_opener(node, t.s)?;
    let ch = &i.children;
    let f = open_child(ch, t.s, true);
    // A blank line between two of its children makes it loose.
    if f > 0 && !loose {
        return None;
    }
    let mut closed = item_head(mark, i.checked);
    ch[..f]
        .iter()
        .for_each(|c| item_child(c, loose, t.cx, &mut closed));
    let frame = Frame {
        kind: FrameKind::Item {
            size,
            opener,
            spread: f > 0,
        },
        closed,
    };
    let (below, at) = inside(ch, f, true, t)?;
    Some((prepend(frame, below), at))
}

/// Where the open part starts among a container's children `ch`, `f` the
/// first open one: inside the last, a list or a quote, when it can; else
/// on `f`'s line, when a child closed before it. In an item (`item`), not
/// on a paragraph that starts with `[`: after the opening line it would be
/// the item's first paragraph, where the parser takes `[ ]` for a task's
/// check box.
fn inside(ch: &[Md], f: usize, item: bool, t: &Tail) -> Option<(Vec<Frame>, usize)> {
    if f + 1 == ch.len()
        && let Some(found) = descend(&ch[f], t)
    {
        return Some(found);
    }
    if f == 0 {
        return None;
    }
    let start = ch[f].position()?.start.offset;
    if item && t.s.as_bytes().get(start) == Some(&b'[') {
        return None;
    }
    Some((Vec::new(), line_start(t.s, start)))
}

/// How many of a list's `items` are closed: those before an item whose
/// first line has ended (until then a character more may make it no item,
/// `- - -` a rule, or no item of this list). So all but the last once its
/// line has ended, else all but the last two: a stream's delta that ends a
/// line most often starts the next item too. And whether a blank line comes
/// before a last item whose line hasn't ended: whether that one makes the
/// list loose isn't known yet (the list may end there), and the list's
/// looseness (`List::spread`) counts it, so the caller decides from the
/// closed items' ([`loose_gap`]).
fn items_closed(items: &[Md], s: &str) -> (usize, bool) {
    let Some(last) = items.len().checked_sub(1).filter(|&n| n > 0) else {
        return (0, false);
    };
    let line_of = |k: usize| items[k].position().map(|p| line_start(s, p.start.offset));
    let Some(at) = line_of(last) else {
        return (0, false);
    };
    let (f, gap) = if s[at..].bytes().any(|b| matches!(b, b'\n' | b'\r')) {
        (last, false)
    } else {
        let Some(p) = items[last - 1].position() else {
            return (0, false);
        };
        // The line before the last item's: the item before may take in its
        // container marks (in a quote markdown-rs ends it past the blank
        // line's `>`), so not from its end. A blank line inside that item
        // (a quote's `>` in it) counts too: the caller then closes no more
        // than it may (U22f2e's stress, `> - e\n> - f\n>\n> -`).
        (last - 1, blank_line_before(s, p.start.offset, at))
    };
    // markdown-rs drops a byte order mark that starts the text it parses:
    // the open part can't start with one.
    match line_of(f) {
        Some(open) if !s[open..].starts_with('\u{feff}') => (f, gap),
        _ => (0, false),
    }
}

/// Whether the blank line between `items[k]` and the next one surely makes
/// their list loose: it comes after a paragraph (markdown-rs's `list_loose`
/// leaves out one right after an item's marker or an empty quote's `>`;
/// only a paragraph is taken here).
fn loose_gap(items: &[Md], k: usize, s: &str) -> bool {
    let (Some(item @ Md::ListItem(i)), Some(next)) = (items.get(k), items.get(k + 1)) else {
        return false;
    };
    matches!(i.children.last(), Some(Md::Paragraph(_)))
        && item
            .position()
            .zip(next.position())
            .is_some_and(|(p, n)| blank_line_before(s, p.end.offset, line_start(s, n.start.offset)))
}

/// The nodes of a list's closed `items` from its first, as a loose list
/// draws them and, unless the list is `fixed` loose, as a tight one does.
fn closed_items(
    items: &[Md],
    ordered: bool,
    start: u32,
    fixed: bool,
    cx: &Cx,
) -> (Vec<A11yNode>, Vec<A11yNode>) {
    let draw = |loose| {
        items
            .iter()
            .zip(start..)
            .map(|(c, n)| item(c, marker(ordered, n), loose, cx))
            .collect()
    };
    (draw(true), if fixed { Vec::new() } else { draw(false) })
}

/// A list item's content indent as markdown-rs counts it (its container's
/// `size`: the indent before the marker, the marker, and the one to four
/// spaces after it; one when the rest of the line is blank or starts with
/// five), and a line that opens an item as indented with nothing after its
/// marker: `-`, `  *`, `11.` (the item's bullet or delimiter, so the items
/// after it join its list; the number is any). `None` for a tab before the
/// content, a first line not ended yet, or an indent no such line has (a
/// bullet's past 5, a number's past 14).
fn item_opener(node: &Md, s: &str) -> Option<(usize, String)> {
    let b = s.as_bytes().get(node.position()?.start.offset..)?;
    let indent = b.iter().take_while(|&&c| c == b' ').count();
    let digits = b[indent..]
        .iter()
        .take_while(|c| c.is_ascii_digit())
        .count();
    let marker = *b.get(indent + digits)?;
    let ordered = digits > 0;
    if indent > 3
        || digits > 9
        || !matches!(
            (ordered, marker),
            (false, b'-' | b'*' | b'+') | (true, b'.' | b')')
        )
    {
        return None;
    }
    let after = indent + digits + 1;
    let eol = after
        + b[after..]
            .iter()
            .position(|&c| matches!(c, b'\n' | b'\r'))?;
    let line = &b[after..eol];
    let spaces = line.iter().take_while(|&&c| c == b' ').count();
    if line.get(spaces) == Some(&b'\t') {
        return None;
    }
    let size = if spaces == line.len() || spaces > 4 {
        after + 1
    } else {
        after + spaces
    };
    // Up to three spaces before the marker (four would be indented code),
    // up to nine digits.
    let opener = if ordered {
        let pad = size.saturating_sub(11);
        let d = size.checked_sub(2 + pad).filter(|d| (1..=9).contains(d))?;
        if pad > 3 {
            return None;
        }
        format!("{}{}{}", " ".repeat(pad), "1".repeat(d), marker as char)
    } else {
        let pad = size.checked_sub(2).filter(|&p| p <= 3)?;
        format!("{}{}", " ".repeat(pad), marker as char)
    };
    Some((size, opener))
}

/// The first open one of a container's children `blocks` (U22f2b):
/// [`open_part`]'s rules a level down, a blank line being one with nothing
/// but the containers' marks on it (`>`, spaces, tabs). In an item (`item`)
/// a blank line has to come before the open part, after a fence too: two of
/// an item's children with one between make its list loose, which its
/// frames count on. 0 when all of them are open.
fn open_child(blocks: &[Md], text: &str, item: bool) -> usize {
    let Some(mut first) = blocks.len().checked_sub(1) else {
        return 0;
    };
    let Some(mut open) = blocks[first]
        .position()
        .map(|p| line_start(text, p.start.offset))
    else {
        return 0;
    };
    let blank_after = |b: &Md, open: usize| {
        b.position()
            .is_some_and(|p| p.end.offset <= open && blank_line_before(text, p.end.offset, open))
    };
    let fence_alone = fenced(&blocks[first], text)
        && text.as_bytes()[open..]
            .iter()
            .any(|&b| matches!(b, b'\n' | b'\r'))
        && (!item || (first > 0 && blank_after(&blocks[first - 1], open)));
    while first > 0 && !fence_alone {
        let prev = &blocks[first - 1];
        let Some(p) = prev.position() else {
            return 0;
        };
        let list = matches!(prev, Md::List(_));
        let closed = if item {
            !list && blank_after(prev, open)
        } else {
            p.end.offset <= open && (fenced(prev, text) || (!list && blank_after(prev, open)))
        };
        if closed {
            break;
        }
        first -= 1;
        open = open.min(line_start(text, p.start.offset));
    }
    if text[open..].starts_with('\u{feff}') {
        return 0;
    }
    first
}

/// Whether the line before the one starting at `open` is blank inside
/// containers (nothing but `>`, spaces and tabs) and starts at or after
/// `end`, where the block before ends.
fn blank_line_before(text: &str, end: usize, open: usize) -> bool {
    let Some(before) = text.get(..open) else {
        return false;
    };
    let Some(before) = before
        .strip_suffix('\n')
        .map(|b| b.strip_suffix('\r').unwrap_or(b))
        .or_else(|| before.strip_suffix('\r'))
    else {
        return false;
    };
    let start = line_start(before, before.len());
    start >= end
        && before[start..]
            .bytes()
            .all(|b| matches!(b, b' ' | b'\t' | b'>'))
}

/// The next frames of a tail parsed after `frames`' opening lines
/// (U22f2b), `node` being the tree's container for `frames[0]`, and where
/// the open part starts in `t.s`: the frames kept, their closed children
/// grown by the tree's that closed, and new ones where it now starts
/// further in. `None` when it starts no further on than before, `frames`
/// then as they were; else what they kept is moved out of them (U22f2d),
/// once nothing can fail.
fn advance(frames: &mut [Frame], node: &Md, t: &Tail) -> Option<(Vec<Frame>, usize)> {
    let (frame, deeper) = frames.split_first_mut()?;
    match (&frame.kind, node) {
        (FrameKind::Quote, Md::Blockquote(q)) => {
            advance_children(frame, deeper, &q.children, None, t)
        }
        (
            &FrameKind::List {
                ordered,
                start,
                fixed,
                ..
            },
            Md::List(l),
        ) => {
            let items = &l.children;
            let (item_frame, below) = item_frame_mut(deeper)?;
            let loose = fixed || item_frame.as_deref().is_some_and(Frame::spread) || list_loose(l);
            let done = frame.closed.len();
            let (f, gap) = items_closed(items, t.s);
            if f == 0 {
                // Further inside its last item, maybe.
                let [only] = items.as_slice() else {
                    return None;
                };
                let (below, at) = match item_frame {
                    Some(item_frame) => {
                        let Md::ListItem(i) = only else {
                            return None;
                        };
                        advance_children(item_frame, below, &i.children, Some(loose), t)?
                    }
                    None => descend_item(only, marker(ordered, start + done as u32), loose, t)?,
                };
                return Some((prepend(take_frame(frame), below), at));
            }
            // The items before the open part's (the last, or the last two)
            // closed: drawn both ways (the merged one too) unless that makes
            // the list loose for good (as in [`descend`]).
            let item_frame = item_frame.as_deref();
            let spine_spread = item_frame.is_some_and(Frame::spread) || item_spread(&items[0]);
            let fixed = fixed
                || spine_spread
                || items[1..f].iter().any(item_spread)
                || if gap {
                    (0..f).any(|k| loose_gap(items, k, t.s))
                } else {
                    l.spread
                };
            if gap && !fixed {
                return None;
            }
            let (mut closed, mut tight) = (Vec::with_capacity(f), Vec::new());
            for (k, c) in items[..f].iter().enumerate() {
                let n = start + (done + k) as u32;
                let draw = |loose| match item_frame.filter(|_| k == 0) {
                    Some(item_frame) => merged_item(item_frame, below, c, loose, t.cx),
                    None => Some(item(c, marker(ordered, n), loose, t.cx)),
                };
                closed.push(draw(true)?);
                if !fixed {
                    tight.push(draw(false)?);
                }
            }
            let open = &items[f];
            let line = line_start(t.s, open.position()?.start.offset);
            let mark = marker(ordered, start + (done + f) as u32);
            let found = (f + 1 == items.len())
                .then(|| descend_item(open, mark, loose, t))
                .flatten();
            // The frame's closed items, and the ones that closed now.
            let Frame {
                kind,
                closed: mut kept,
            } = take_frame(frame);
            kept.extend(closed);
            let tight = match kind {
                FrameKind::List {
                    tight: mut before, ..
                } if !fixed => {
                    before.extend(tight);
                    before
                }
                _ => Vec::new(),
            };
            let kept = Frame {
                kind: FrameKind::List {
                    ordered,
                    start,
                    fixed,
                    tight,
                    drawn: loose,
                },
                closed: kept,
            };
            Some(match found {
                Some((below, at)) => (prepend(kept, below), at),
                None => (vec![kept], line),
            })
        }
        _ => None,
    }
}

/// [`advance`] at a quote's or an item's children `ch` (`loose`: an item's,
/// in a list that loose or not), `frame` being the container's.
fn advance_children(
    frame: &mut Frame,
    deeper: &mut [Frame],
    ch: &[Md],
    loose: Option<bool>,
    t: &Tail,
) -> Option<(Vec<Frame>, usize)> {
    let item = loose.is_some();
    let f = open_child(ch, t.s, item);
    if f == 0 {
        // Further inside its one child, maybe.
        let [only] = ch else {
            return None;
        };
        let (below, at) = if deeper.is_empty() {
            descend(only, t)?
        } else {
            advance(deeper, only, t)?
        };
        return Some((prepend(take_frame(frame), below), at));
    }
    if loose == Some(false) {
        return None;
    }
    let mut closed = Vec::new();
    let mut rest = &ch[..f];
    if !deeper.is_empty() {
        // The child the frames below were for closed: its merged node.
        closed.push(spine(deeper, &ch[0], t.cx)?);
        rest = &rest[1..];
    }
    for c in rest {
        match loose {
            Some(loose) => item_child(c, loose, t.cx, &mut closed),
            None => block(c, t.cx, &mut closed),
        }
    }
    let (below, at) = inside(ch, f, item, t)?;
    // The frame's closed children, and the ones that closed now.
    let Frame {
        kind,
        closed: mut kept,
    } = take_frame(frame);
    let kind = match kind {
        FrameKind::Item { size, opener, .. } => FrameKind::Item {
            size,
            opener,
            spread: true,
        },
        other => other,
    };
    kept.extend(closed);
    Some((prepend(Frame { kind, closed: kept }, below), at))
}

/// Whether `node` is or holds a link or footnote definition.
fn has_definition(node: &Md) -> bool {
    matches!(node, Md::Definition(_) | Md::FootnoteDefinition(_))
        || node
            .children()
            .is_some_and(|c| c.iter().any(has_definition))
}

/// A block shown without markdown (`PlainMarkdownFallback`,
/// `Markdown.tsx:389-398`): the text as one paragraph, then the note under
/// it.
pub fn plain(text: &str, note: Option<&str>) -> Vec<A11yNode> {
    [Some(text), note]
        .into_iter()
        .flatten()
        .filter(|t| !t.trim().is_empty())
        .map(|t| paragraph(vec![Run::Text(t.to_owned())]))
        .collect()
}

/// The accessibility tree of a parsed markdown text. `source` is the text
/// `root` was parsed from; `math` is `<Markdown math>` (the formulas the
/// view's plugins typeset, [`crate::math::claim`]).
pub fn markdown_a11y(root: &Md, source: &str, math: bool) -> Vec<A11yNode> {
    markdown_a11y_linked(root, source, math, None)
}

/// [`markdown_a11y`] with the inline-code file links under `links`
/// ([`split_linked`]).
pub fn markdown_a11y_linked(
    root: &Md,
    source: &str,
    math: bool,
    links: Option<&InlineLinkBase>,
) -> Vec<A11yNode> {
    let mut cx = Cx {
        source,
        math,
        defs: HashMap::new(),
        links,
    };
    definitions(root, &mut cx.defs);
    let mut out = Vec::new();
    match root {
        Md::Root(r) => r.children.iter().for_each(|c| block(c, &cx, &mut out)),
        other => block(other, &cx, &mut out),
    }
    out
}

struct Cx<'a> {
    source: &'a str,
    math: bool,
    /// The link definitions by identifier, the first one winning (as
    /// gpui-base's `collect_definitions`).
    defs: HashMap<String, String>,
    /// The inline-code file links' base (U21p11), when they are drawn.
    links: Option<&'a InlineLinkBase>,
}

pub(crate) fn definitions(node: &Md, defs: &mut HashMap<String, String>) {
    if let Md::Definition(d) = node {
        defs.entry(d.identifier.clone())
            .or_insert_with(|| d.url.clone());
    }
    for child in node.children().into_iter().flatten() {
        definitions(child, defs);
    }
}

/// A piece of inline content.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Run {
    Text(String),
    /// `title`: the description (an inline-code file link's, U21p11).
    Link {
        text: String,
        url: String,
        title: Option<String>,
    },
    Image(String),
    Math(String),
}

impl Run {
    fn text(&self) -> &str {
        match self {
            Run::Text(t) | Run::Image(t) | Run::Math(t) => t,
            Run::Link { text, .. } => text,
        }
    }

    fn node(self) -> A11yNode {
        match self {
            Run::Text(t) => A11yNode::new(Kind::Text, t),
            Run::Link { text, url, title } => {
                let mut node = A11yNode::new(Kind::Link { url }, text);
                node.description = title;
                node
            }
            Run::Image(alt) => A11yNode::new(Kind::Image, alt),
            Run::Math(tex) => A11yNode::new(Kind::Math { display: false }, tex),
        }
    }
}

fn push_text(runs: &mut Vec<Run>, text: &str) {
    if text.is_empty() {
        return;
    }
    match runs.last_mut() {
        Some(Run::Text(t)) => t.push_str(text),
        _ => runs.push(Run::Text(text.to_owned())),
    }
}

fn text_of(runs: &[Run]) -> String {
    runs.iter().map(Run::text).collect()
}

/// A paragraph of `runs`: its whole text as the value, each run a child.
fn paragraph(runs: Vec<Run>) -> A11yNode {
    A11yNode::new(Kind::Paragraph, text_of(&runs)).with(runs.into_iter().map(Run::node).collect())
}

/// A node its text names (a heading, a cell): the runs are children only
/// when one of them is more than text.
fn named(kind: Kind, runs: Vec<Run>) -> A11yNode {
    let node = A11yNode::new(kind, text_of(&runs));
    if runs.iter().all(|r| matches!(r, Run::Text(_))) {
        return node;
    }
    node.with(runs.into_iter().map(Run::node).collect())
}

/// gpui-base's text runs: a soft break is a space, and runs of spaces and
/// tabs fold to one (`white-space: normal`).
fn collapse(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut space = false;
    for ch in text.chars() {
        let ch = if matches!(ch, '\n' | '\r' | '\t') {
            ' '
        } else {
            ch
        };
        if ch == ' ' && space {
            continue;
        }
        space = ch == ' ';
        out.push(ch);
    }
    out
}

fn node_source<'a>(node: &Md, source: &'a str) -> Option<&'a str> {
    let p = node.position()?;
    source.get(p.start.offset..p.end.offset)
}

/// gpui-base's gate before it re-parses an unclaimed math span as prose.
fn may_hold_inline_markup(literal: &str) -> bool {
    literal.bytes().any(|b| {
        matches!(
            b,
            b'<' | b'*' | b'_' | b'[' | b'`' | b'~' | b'\\' | b'!' | b'&'
        )
    }) || literal.contains("://")
        || literal.contains("www.")
}

/// An unclaimed `$…$` span: its literal source, parsed as prose when it
/// holds markup (gpui-base's `flatten_unclaimed_math`).
fn unclaimed_math(literal: &str, cx: &Cx, runs: &mut Vec<Run>) {
    if may_hold_inline_markup(literal) {
        let mut prose = parse_options();
        prose.constructs.math_text = false;
        prose.constructs.math_flow = false;
        // I45: a literal markdown-rs panics on stays literal, as gpui-base's.
        if let Ok(Ok(Md::Root(root))) =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                markdown::to_mdast(literal, &prose)
            }))
            && let [Md::Paragraph(p)] = root.children.as_slice()
            && !p.children.iter().all(|c| matches!(c, Md::Text(_)))
        {
            let inner = Cx {
                source: literal,
                math: false,
                defs: cx.defs.clone(),
                links: cx.links,
            };
            p.children.iter().for_each(|c| inline(c, &inner, runs));
            return;
        }
    }
    push_text(runs, literal);
}

fn inline(node: &Md, cx: &Cx, runs: &mut Vec<Run>) {
    match node {
        Md::Text(t) => push_text(runs, &collapse(&t.value)),
        Md::InlineCode(c) => match cx.links.and_then(|l| l.link(&c.value)) {
            Some(link) => runs.push(Run::Link {
                text: link.text,
                url: link.href,
                title: Some(link.title),
            }),
            None => push_text(runs, &c.value),
        },
        Md::Break(_) => push_text(runs, "\n"),
        Md::Link(l) => {
            // Drawn as plain text: a file outside the workspace (GF277).
            if let Some((_, text)) = cx.links.and_then(|b| b.outside_link(&l.url, &l.children)) {
                return push_text(runs, &text);
            }
            let text = text_of(&inlines(&l.children, cx));
            runs.push(Run::Link {
                text,
                url: l.url.clone(),
                title: None,
            });
        }
        Md::LinkReference(l) => {
            let outside = cx
                .links
                .zip(cx.defs.get(&l.identifier))
                .and_then(|(b, url)| b.outside_link(url, &l.children));
            if let Some((_, text)) = outside {
                return push_text(runs, &text);
            }
            let inner = inlines(&l.children, cx);
            match cx.defs.get(&l.identifier) {
                Some(url) => runs.push(Run::Link {
                    text: text_of(&inner),
                    url: url.clone(),
                    title: None,
                }),
                // Not a link without its definition: its text.
                None => inner.into_iter().for_each(|r| match r {
                    Run::Text(t) => push_text(runs, &t),
                    other => runs.push(other),
                }),
            }
        }
        Md::Image(i) => runs.push(Run::Image(i.alt.clone())),
        Md::ImageReference(i) => {
            // gpui-base draws it only with its definition.
            if cx.defs.contains_key(&i.identifier) {
                runs.push(Run::Image(i.alt.clone()));
            }
        }
        Md::InlineMath(m) => {
            let source = node_source(node, cx.source);
            if cx.math && crate::math::claim(node, source).is_some() {
                runs.push(Run::Math(m.value.clone()));
            } else {
                match source {
                    Some(literal) => unclaimed_math(literal, cx, runs),
                    None => push_text(runs, &m.value),
                }
            }
        }
        Md::FootnoteReference(f) => push_text(runs, &format!("[{}]", f.identifier)),
        Md::Html(h) => push_text(runs, &h.value),
        Md::MdxTextExpression(e) => push_text(runs, &e.value),
        Md::Code(c) => push_text(runs, &c.value),
        Md::Math(m) => push_text(runs, &m.value),
        // Emphasis, strong and delete have no node of their own; anything
        // else that reaches here contributes its text.
        other => {
            for child in other.children().into_iter().flatten() {
                inline(child, cx, runs);
            }
        }
    }
}

fn inlines(children: &[Md], cx: &Cx) -> Vec<Run> {
    let mut runs = Vec::new();
    children.iter().for_each(|c| inline(c, cx, &mut runs));
    runs
}

fn code(lang: Option<&str>, value: &str) -> A11yNode {
    let lang = lang.filter(|l| !l.is_empty()).map(str::to_owned);
    A11yNode::new(Kind::Code { lang }, value).with(vec![A11yNode::new(Kind::Text, value)])
}

/// The marker a browser draws for item `n` of a list: Tailwind's
/// `list-disc` and `list-decimal` (`Markdown.tsx:338`, `:349`).
fn marker(ordered: bool, n: u32) -> String {
    if ordered {
        format!("{n}.")
    } else {
        "\u{2022}".to_owned()
    }
}

/// A list item. `loose`: its list has a blank line between or inside its
/// items, so every item keeps its paragraphs (mdast-util-to-hast's
/// `listLoose`).
fn item(node: &Md, mark: String, loose: bool, cx: &Cx) -> A11yNode {
    let (checked, blocks): (Option<bool>, &[Md]) = match node {
        Md::ListItem(i) => (i.checked, &i.children),
        other => (None, std::slice::from_ref(other)),
    };
    let mut children = item_head(mark, checked);
    for b in blocks {
        item_child(b, loose, cx, &mut children);
    }
    A11yNode::new(Kind::ListItem, "").with(children)
}

/// An item's first nodes: its marker, then a task's check box.
fn item_head(mark: String, checked: Option<bool>) -> Vec<A11yNode> {
    let mut head = vec![A11yNode::new(Kind::Marker, mark)];
    if let Some(checked) = checked {
        head.push(A11yNode::new(Kind::CheckBox { checked }, ""));
    }
    head
}

/// One of an item's blocks, `b`: a tight list's paragraph is its runs
/// (`<li>text</li>`).
fn item_child(b: &Md, loose: bool, cx: &Cx, out: &mut Vec<A11yNode>) {
    match b {
        Md::Paragraph(p) if !loose => {
            out.extend(inlines(&p.children, cx).into_iter().map(Run::node))
        }
        other => block(other, cx, out),
    }
}

/// Whether a list is loose: a blank line between its items, or between two
/// of an item's children (mdast-util-to-hast's `listLoose`).
fn list_loose(l: &markdown::mdast::List) -> bool {
    l.spread || l.children.iter().any(item_spread)
}

/// Whether `node` is an item with a blank line between two of its children.
fn item_spread(node: &Md) -> bool {
    matches!(node, Md::ListItem(i) if i.spread)
}

/// A list's node, its `items` drawn.
fn list_node(ordered: bool, start: u32, items: Vec<A11yNode>) -> A11yNode {
    A11yNode::new(Kind::List { ordered, start }, "").with(items)
}

fn block(node: &Md, cx: &Cx, out: &mut Vec<A11yNode>) {
    match node {
        Md::Root(r) => r.children.iter().for_each(|c| block(c, cx, out)),
        Md::Paragraph(p) => {
            let runs = inlines(&p.children, cx);
            if !runs.is_empty() {
                out.push(paragraph(runs));
            }
        }
        Md::Heading(h) => out.push(named(
            Kind::Heading { level: h.depth },
            inlines(&h.children, cx),
        )),
        Md::Blockquote(q) => {
            let mut children = Vec::new();
            q.children.iter().for_each(|c| block(c, cx, &mut children));
            out.push(A11yNode::new(Kind::Quote, "").with(children));
        }
        Md::List(l) => {
            let start = l.start.unwrap_or(1);
            let loose = list_loose(l);
            let items = l
                .children
                .iter()
                .zip(start..)
                .map(|(c, n)| item(c, marker(l.ordered, n), loose, cx))
                .collect();
            out.push(list_node(l.ordered, start, items));
        }
        // An item outside a list (the parser never makes one).
        Md::ListItem(i) => out.push(item(node, marker(false, 1), i.spread, cx)),
        Md::Code(c) => {
            if cx.math && crate::math::claim(node, None).is_some() {
                out.push(A11yNode::new(Kind::Math { display: true }, &*c.value));
            } else {
                out.push(code(c.lang.as_deref(), &c.value));
            }
        }
        Md::Math(m) => {
            if cx.math {
                out.push(A11yNode::new(Kind::Math { display: true }, &*m.value));
            } else {
                // Unclaimed, gpui-base draws a code block of its TeX.
                out.push(code(None, &m.value));
            }
        }
        Md::ThematicBreak(_) => out.push(A11yNode::new(Kind::Rule, "")),
        Md::Table(t) => {
            let rows: Vec<A11yNode> = t
                .children
                .iter()
                .enumerate()
                .map(|(r, row)| {
                    let cells = row
                        .children()
                        .into_iter()
                        .flatten()
                        .map(|cell| {
                            let kind = if r == 0 {
                                Kind::ColumnHeader
                            } else {
                                Kind::Cell
                            };
                            let runs = cell.children().map_or_else(Vec::new, |c| inlines(c, cx));
                            named(kind, runs)
                        })
                        .collect();
                    A11yNode::new(Kind::Row, "").with(cells)
                })
                .collect();
            let columns = rows.iter().map(|r| r.children.len()).max().unwrap_or(0);
            out.push(
                A11yNode::new(
                    Kind::Table {
                        rows: rows.len(),
                        columns,
                    },
                    "",
                )
                .with(rows),
            );
        }
        // A row or a cell outside a table (the parser never makes one):
        // its text.
        Md::TableRow(_) | Md::TableCell(_) => {
            let runs = inlines(std::slice::from_ref(node), cx);
            if !runs.is_empty() {
                out.push(paragraph(runs));
            }
        }
        Md::FootnoteDefinition(d) => {
            let mut runs = vec![Run::Text(format!("[{}]: ", d.identifier))];
            d.children.iter().for_each(|c| inline(c, cx, &mut runs));
            out.push(paragraph(merge(runs)));
        }
        Md::Definition(_) => {}
        Md::Yaml(y) => out.push(code(Some("yaml"), &y.value)),
        Md::Toml(t) => out.push(code(Some("toml"), &t.value)),
        Md::MdxFlowExpression(e) => out.push(code(None, &e.value)),
        // Raw HTML and MDX are off in the transcript; an inline node at
        // block level never comes from the parser. Their text, as one
        // paragraph.
        other => {
            let runs = inlines(std::slice::from_ref(other), cx);
            if !runs.is_empty() {
                out.push(paragraph(runs));
            }
        }
    }
}

/// `runs` with neighbouring text runs joined.
fn merge(runs: Vec<Run>) -> Vec<Run> {
    let mut out = Vec::with_capacity(runs.len());
    for r in runs {
        match r {
            Run::Text(t) => push_text(&mut out, &t),
            other => out.push(other),
        }
    }
    out
}

/// The tree as indented lines, for the goldens: the kind, its properties,
/// its text (`^` when it is its parent's), its description.
pub fn dump(nodes: &[A11yNode]) -> String {
    fn line(n: &A11yNode, parent: Option<&str>, depth: usize, out: &mut String) {
        let head = match &n.kind {
            Kind::Heading { level } => format!("heading {level}"),
            Kind::Paragraph => "paragraph".to_owned(),
            Kind::Text => "text".to_owned(),
            Kind::Link { url } => format!("link <{url}>"),
            Kind::List {
                ordered: true,
                start,
            } => format!("list ordered start={start}"),
            Kind::List { ordered: false, .. } => "list".to_owned(),
            Kind::ListItem => "item".to_owned(),
            Kind::Marker => "marker".to_owned(),
            Kind::CheckBox { checked: true } => "checkbox checked".to_owned(),
            Kind::CheckBox { checked: false } => "checkbox".to_owned(),
            Kind::Code { lang: Some(l) } => format!("code lang={l}"),
            Kind::Code { lang: None } => "code".to_owned(),
            Kind::Quote => "quote".to_owned(),
            Kind::Table { rows, columns } => format!("table {rows}x{columns}"),
            Kind::Row => "row".to_owned(),
            Kind::ColumnHeader => "header".to_owned(),
            Kind::Cell => "cell".to_owned(),
            Kind::Math { display: true } => "math display".to_owned(),
            Kind::Math { display: false } => "math".to_owned(),
            Kind::Image => "image".to_owned(),
            Kind::Rule => "rule".to_owned(),
            Kind::Pre => "pre".to_owned(),
        };
        out.push_str(&"  ".repeat(depth));
        out.push_str(&head);
        let silent = matches!(
            n.kind,
            Kind::List { .. }
                | Kind::ListItem
                | Kind::CheckBox { .. }
                | Kind::Quote
                | Kind::Table { .. }
                | Kind::Row
                | Kind::Rule
                | Kind::Pre
        );
        if !silent {
            if parent == Some(n.text.as_str()) {
                out.push_str(" ^");
            } else {
                out.push_str(&format!(" {:?}", n.text));
            }
        }
        if let Some(d) = &n.description {
            out.push_str(&format!(" desc={d:?}"));
        }
        out.push('\n');
        for c in &n.children {
            line(c, Some(&n.text), depth + 1, out);
        }
    }
    let mut out = String::new();
    for n in nodes {
        line(n, None, 0, &mut out);
    }
    out
}
