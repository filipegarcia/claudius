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

use std::collections::HashMap;

pub use claudius_a11y::block::{A11yNode, Kind, Plan, code_name, encode};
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
/// is.
pub fn parse(text: &str) -> Option<Md> {
    std::panic::catch_unwind(|| markdown::to_mdast(text, &parse_options()))
        .ok()?
        .ok()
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
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Split {
    /// The text's nodes: [`blocks`]'s.
    pub nodes: Vec<A11yNode>,
    /// How many of `nodes`, from the first, are the closed blocks'.
    pub closed: usize,
    /// Where the open part starts, a line start: the text from here on,
    /// grown or not, parses alone to the nodes from `nodes[closed]` on.
    pub open: usize,
    /// The text has to be parsed whole when it grows: it has a link or
    /// footnote definition, or a top-level node whose place counts its
    /// siblings (a list item outside a list: never from the parser), or
    /// the parser panicked on it (its nodes are then its source as one
    /// paragraph).
    pub whole: bool,
    /// How many bytes of the text markdown-rs was handed: all of it, or
    /// for a text that is one open fence only its opening line (U22f2a).
    pub parsed: usize,
}

/// [`blocks`] of `text`, with its open part (U22f2).
pub fn split(text: &str, math: bool) -> Split {
    split_linked(text, math, None)
}

/// [`split`], the inline code that reads as a file under `links` a link
/// to the Files page (U21p11, `InlineCode`): the nodes of a transcript
/// that draws those links ([`crate::inline_code`]).
pub fn split_linked(text: &str, math: bool, links: Option<&InlineLinkBase>) -> Split {
    let mut cx = Cx {
        source: text,
        math,
        defs: HashMap::new(),
        links,
    };
    if let Some((nodes, parsed)) = open_fence(text, &cx) {
        return Split {
            nodes,
            closed: 0,
            open: 0,
            whole: false,
            parsed,
        };
    }
    let all_open = |nodes| Split {
        nodes,
        closed: 0,
        open: 0,
        whole: true,
        parsed: text.len(),
    };
    // markdown-rs 1.0.0 panics on some texts (a list item opening a fence,
    // then a line of another kind of list item: `1. ```diff\n- a`): taken
    // by [`parse`] as a text that didn't parse, as `math` takes a panic in
    // RaTeX, so an open part parsed alone never panics where its whole text
    // wouldn't.
    let Some(tree) = parse(text) else {
        return all_open(plain(text, None));
    };
    let Md::Root(root) = &tree else {
        return all_open(markdown_a11y_linked(&tree, text, math, links));
    };
    definitions(&tree, &mut cx.defs);
    let (first, open) = open_part(&root.children, text);
    let mut nodes = Vec::new();
    root.children[..first]
        .iter()
        .for_each(|c| block(c, &cx, &mut nodes));
    let closed = nodes.len();
    root.children[first..]
        .iter()
        .for_each(|c| block(c, &cx, &mut nodes));
    let whole = has_definition(&tree)
        || nodes.iter().any(|n| {
            matches!(
                n.kind,
                Kind::ListItem | Kind::Row | Kind::ColumnHeader | Kind::Cell
            )
        });
    Split {
        nodes,
        closed,
        open,
        whole,
        parsed: text.len(),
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

/// Whether the top-level `block` is a fence: a `$$` block, or code whose
/// line starts with up to three spaces and a fence sequence (indented code
/// starts with four columns of spaces or a tab).
fn fenced(block: &Md, text: &str) -> bool {
    match block {
        Md::Math(_) => true,
        Md::Code(_) => block.position().is_some_and(|p| {
            let line = &text.as_bytes()[line_start(text, p.start.offset)..];
            let indent = line.iter().take_while(|&&b| b == b' ').count();
            indent <= 3 && matches!(line.get(indent), Some(b'`' | b'~'))
        }),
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

fn definitions(node: &Md, defs: &mut HashMap<String, String>) {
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
            let text = text_of(&inlines(&l.children, cx));
            runs.push(Run::Link {
                text,
                url: l.url.clone(),
                title: None,
            });
        }
        Md::LinkReference(l) => {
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
    let mut children = vec![A11yNode::new(Kind::Marker, mark)];
    let (checked, blocks): (Option<bool>, &[Md]) = match node {
        Md::ListItem(i) => (i.checked, &i.children),
        other => (None, std::slice::from_ref(other)),
    };
    if let Some(checked) = checked {
        children.push(A11yNode::new(Kind::CheckBox { checked }, ""));
    }
    for b in blocks {
        match b {
            // A tight list's paragraph is its runs (`<li>text</li>`).
            Md::Paragraph(p) if !loose => {
                children.extend(inlines(&p.children, cx).into_iter().map(Run::node));
            }
            other => block(other, cx, &mut children),
        }
    }
    A11yNode::new(Kind::ListItem, "").with(children)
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
            let loose = l.spread
                || l.children
                    .iter()
                    .any(|c| matches!(c, Md::ListItem(i) if i.spread));
            let items = l
                .children
                .iter()
                .zip(start..)
                .map(|(c, n)| item(c, marker(l.ordered, n), loose, cx))
                .collect();
            out.push(
                A11yNode::new(
                    Kind::List {
                        ordered: l.ordered,
                        start,
                    },
                    "",
                )
                .with(items),
            );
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
