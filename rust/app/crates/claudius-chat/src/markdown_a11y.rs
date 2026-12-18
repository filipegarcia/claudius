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

use gpui_kit::SharedString;
use gpui_kit::accesskit::{self, Action, NodeId, Rect, Role, Toggled};
use markdown::ParseOptions;
use markdown::mdast::Node as Md;

/// What a node is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    /// `<h1>`…`<h6>`: the text names it.
    Heading { level: u8 },
    /// `<p>`: the text is its whole content; the children are its runs.
    Paragraph,
    /// A run of plain text.
    Text,
    /// `<a>`: the text names it; a click opens `url`.
    Link { url: String },
    /// `<ul>` / `<ol start>`.
    List { ordered: bool, start: u32 },
    /// `<li>`.
    ListItem,
    /// The item's bullet or number (the CSS `::marker`).
    Marker,
    /// A task item's disabled checkbox.
    CheckBox { checked: bool },
    /// A fenced or indented code block: the text is the code.
    Code { lang: Option<String> },
    /// `<blockquote>`.
    Quote,
    /// `<table>`.
    Table { rows: usize, columns: usize },
    /// `<tr>`.
    Row,
    /// `<th>`: the text names it.
    ColumnHeader,
    /// `<td>`: the text names it.
    Cell,
    /// A typeset formula: the text is its TeX.
    Math { display: bool },
    /// `<img>`: the text is its alt.
    Image,
    /// `<hr>`.
    Rule,
}

/// One node of a block's accessibility tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct A11yNode {
    pub kind: Kind,
    pub text: String,
    pub children: Vec<A11yNode>,
}

impl A11yNode {
    fn new(kind: Kind, text: impl Into<String>) -> A11yNode {
        A11yNode {
            kind,
            text: text.into(),
            children: Vec::new(),
        }
    }

    fn with(mut self, children: Vec<A11yNode>) -> A11yNode {
        self.children = children;
        self
    }
}

/// gpui-base's `MarkdownExtensions::parse_options` with the transcript's
/// `raw_html(false)`: GFM, math text (single dollars on) and math flow, no
/// raw HTML, no front matter.
pub fn parse_options() -> ParseOptions {
    let mut o = ParseOptions::gfm();
    o.constructs.math_text = true;
    o.constructs.math_flow = true;
    o.constructs.html_flow = false;
    o.constructs.html_text = false;
    o
}

/// `text`'s mdast, as gpui-base parses the transcript's markdown.
/// `markdown-rs` only fails on MDX, which is off: `None` never happens.
pub fn parse(text: &str) -> Option<Md> {
    markdown::to_mdast(text, &parse_options()).ok()
}

/// A markdown block's nodes: [`parse`] then [`markdown_a11y`]. A text that
/// doesn't parse is one paragraph of its source.
pub fn blocks(text: &str, math: bool) -> Vec<A11yNode> {
    match parse(text) {
        Some(root) => markdown_a11y(&root, text, math),
        None => plain(text, None),
    }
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
    let mut cx = Cx {
        source,
        math,
        defs: HashMap::new(),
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
    Link { text: String, url: String },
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
            Run::Link { text, url } => A11yNode::new(Kind::Link { url }, text),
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
        if let Ok(Md::Root(root)) = markdown::to_mdast(literal, &prose)
            && let [Md::Paragraph(p)] = root.children.as_slice()
            && !p.children.iter().all(|c| matches!(c, Md::Text(_)))
        {
            let inner = Cx {
                source: literal,
                math: false,
                defs: cx.defs.clone(),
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
        Md::InlineCode(c) => push_text(runs, &c.value),
        Md::Break(_) => push_text(runs, "\n"),
        Md::Link(l) => {
            let text = text_of(&inlines(&l.children, cx));
            runs.push(Run::Link {
                text,
                url: l.url.clone(),
            });
        }
        Md::LinkReference(l) => {
            let inner = inlines(&l.children, cx);
            match cx.defs.get(&l.identifier) {
                Some(url) => runs.push(Run::Link {
                    text: text_of(&inner),
                    url: url.clone(),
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
/// its text (`^` when it is its parent's).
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
        );
        if !silent {
            if parent == Some(n.text.as_str()) {
                out.push_str(" ^");
            } else {
                out.push_str(&format!(" {:?}", n.text));
            }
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

/// One child slot in a [`Plan`]: either a pushed synthetic node, or a formula
/// drawn by the view's math plugin (`drawn[slot]` in document order).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Child {
    Node(usize),
    Formula(usize),
}

/// A block's AccessKit nodes, ready to push: in document order (a parent
/// before its children), without ids, bounds or child lists, which
/// [`Plan::realize`] adds once GPUI has given the ids.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    nodes: Vec<accesskit::Node>,
    /// Each node's children, in reading order (synthetic nodes and formula
    /// slots).
    children: Vec<Vec<Child>>,
    /// The block's own children, in reading order.
    top: Vec<Child>,
    /// How many formulas (`Kind::Math`) the tree has, in document order.
    formulas: usize,
    /// The link nodes and where a click on each goes.
    links: Vec<(usize, SharedString)>,
}

/// A code block's name: "Code, rust", or "Code" without a language.
pub fn code_name(lang: Option<&str>) -> String {
    match lang {
        Some(l) => format!("Code, {l}"),
        None => "Code".to_owned(),
    }
}

/// The AccessKit nodes of a block's tree.
///
/// - A heading, a link, an image, a column header and a cell are named by
///   their text (a label); a heading has its level.
/// - A paragraph, a text run, a list marker and a code block carry their
///   text as the value (AccessKit's static text is a `Label` with a value);
///   a code block is named [`code_name`].
/// - A link takes `Click`; a task's checkbox is disabled and checked or
///   not; a list and its items have the set's size and each item's place
///   in it; a table has its row and column counts, a row and a cell their
///   indices.
/// - A formula has no synthetic node here: the view's math plugin draws each
///   one as a `Role::Math` element named by its TeX (U05l). Its slot is
///   recorded in document order so [`Plan::realize`] and
///   [`Plan::block_children`] splice the drawn formula nodes into reading
///   order; its TeX also stays in its paragraph's value.
pub fn encode(nodes: &[A11yNode]) -> Plan {
    let mut plan = Plan::default();
    plan.top = encode_into(nodes, None, &mut plan);
    plan
}

/// `nodes` (siblings) and their subtrees appended to `plan`; their child slots.
/// `in_row`: the table row their parent is, or is in (its cells read it).
fn encode_into(nodes: &[A11yNode], in_row: Option<usize>, plan: &mut Plan) -> Vec<Child> {
    let items = nodes.iter().filter(|n| n.kind == Kind::ListItem).count();
    let (mut item, mut row, mut column) = (0, 0, 0);
    let mut ids = Vec::new();
    for n in nodes {
        // 1-based place among the list's items; the table row; the column.
        let (mut at, mut at_row, mut at_column) = (None, None, None);
        let role = match &n.kind {
            Kind::Heading { .. } => Role::Heading,
            Kind::Paragraph => Role::Paragraph,
            Kind::Text => Role::Label,
            Kind::Link { .. } => Role::Link,
            Kind::List { .. } => Role::List,
            Kind::ListItem => {
                item += 1;
                at = Some(item);
                Role::ListItem
            }
            Kind::Marker => Role::ListMarker,
            Kind::CheckBox { .. } => Role::CheckBox,
            Kind::Code { .. } => Role::Code,
            Kind::Quote => Role::Blockquote,
            Kind::Table { .. } => Role::Table,
            Kind::Row => {
                at_row = Some(row);
                row += 1;
                Role::Row
            }
            Kind::ColumnHeader | Kind::Cell => {
                at_row = in_row;
                at_column = Some(column);
                column += 1;
                if n.kind == Kind::ColumnHeader {
                    Role::ColumnHeader
                } else {
                    Role::Cell
                }
            }
            // Drawn by the math plugin as its own node; record its reading-order slot.
            Kind::Math { .. } => {
                let slot = plan.formulas;
                plan.formulas += 1;
                ids.push(Child::Formula(slot));
                continue;
            }
            Kind::Image => Role::Image,
            Kind::Rule => Role::Splitter,
        };
        let mut node = accesskit::Node::new(role);
        match &n.kind {
            Kind::Heading { level } => {
                node.set_label(n.text.clone());
                node.set_level(usize::from(*level));
            }
            Kind::Paragraph | Kind::Text | Kind::Marker => node.set_value(n.text.clone()),
            Kind::Link { url } => {
                node.set_label(n.text.clone());
                node.set_url(url.clone());
                node.add_action(Action::Click);
                node.add_action(Action::ShowContextMenu);
                plan.links
                    .push((plan.nodes.len(), SharedString::from(url.clone())));
            }
            Kind::Image | Kind::ColumnHeader | Kind::Cell => node.set_label(n.text.clone()),
            Kind::CheckBox { checked } => {
                node.set_toggled(if *checked {
                    Toggled::True
                } else {
                    Toggled::False
                });
                node.set_disabled();
            }
            Kind::Code { lang } => {
                node.set_label(code_name(lang.as_deref()));
                node.set_value(n.text.clone());
            }
            Kind::List { .. } => node.set_size_of_set(n.children.len()),
            Kind::Table { rows, columns } => {
                node.set_row_count(*rows);
                node.set_column_count(*columns);
            }
            Kind::ListItem | Kind::Quote | Kind::Row | Kind::Math { .. } | Kind::Rule => {}
        }
        if let Some(at) = at {
            node.set_position_in_set(at);
            node.set_size_of_set(items);
        }
        if let Some(r) = at_row {
            node.set_row_index(r);
        }
        if let Some(c) = at_column {
            node.set_column_index(c);
        }
        let index = plan.nodes.len();
        plan.nodes.push(node);
        plan.children.push(Vec::new());
        ids.push(Child::Node(index));
        let below = encode_into(&n.children, at_row, plan);
        plan.children[index] = below;
    }
    ids
}

impl Plan {
    /// How many nodes the block pushes.
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// How many formulas (`Kind::Math`) the block's tree contains, in document
    /// order.
    pub fn formulas(&self) -> usize {
        self.formulas
    }

    /// The nodes in push order, without ids or child lists (the tests).
    pub fn nodes(&self) -> &[accesskit::Node] {
        &self.nodes
    }

    /// Node `i`'s synthetic children, as indices into [`Self::nodes`].
    pub fn children(&self, i: usize) -> Vec<usize> {
        self.children[i]
            .iter()
            .filter_map(|&c| match c {
                Child::Node(idx) => Some(idx),
                Child::Formula(_) => None,
            })
            .collect()
    }

    /// The block's own synthetic children, as indices into [`Self::nodes`].
    pub fn top(&self) -> Vec<usize> {
        self.top
            .iter()
            .filter_map(|&c| match c {
                Child::Node(idx) => Some(idx),
                Child::Formula(_) => None,
            })
            .collect()
    }

    /// The link nodes (indices into [`Self::nodes`]) and their URLs.
    pub fn links(&self) -> &[(usize, SharedString)] {
        &self.links
    }

    /// Whether `drawn` matches the plan's formula slots 1-to-1 and can be
    /// spliced into reading order.
    fn splices_formulas(&self, drawn: &[NodeId]) -> bool {
        !drawn.is_empty() && drawn.len() == self.formulas
    }

    fn resolve(&self, children: &[Child], ids: &[NodeId], drawn: &[NodeId]) -> Vec<NodeId> {
        let splice = self.splices_formulas(drawn);
        children
            .iter()
            .filter_map(|&c| match c {
                Child::Node(idx) => Some(ids[idx]),
                Child::Formula(slot) => splice.then(|| drawn[slot]),
            })
            .collect()
    }

    /// The nodes to push, node `i` under `ids[i]`: each with its children's
    /// ids (splicing `drawn` formulas into reading order when their count
    /// matches [`Self::formulas`]) and `bounds` (the block's: GPUI lays the
    /// text out inside gpui-kit, which doesn't say where each block of it is).
    pub fn realize(
        &self,
        ids: &[NodeId],
        drawn: &[NodeId],
        bounds: Option<Rect>,
    ) -> Vec<(NodeId, accesskit::Node)> {
        self.nodes
            .iter()
            .enumerate()
            .map(|(i, n)| {
                let mut n = n.clone();
                if let Some(b) = bounds {
                    n.set_bounds(b);
                }
                let child_ids = self.resolve(&self.children[i], ids, drawn);
                if !child_ids.is_empty() {
                    n.set_children(child_ids);
                }
                (ids[i], n)
            })
            .collect()
    }

    /// The block node's children once the nodes are pushed: when `drawn`
    /// matches [`Self::formulas`], top-level formulas are spliced in reading
    /// order and inline/nested formulas live under their parent nodes;
    /// otherwise `drawn` stays ahead of the block's top-level nodes so no
    /// drawn node is lost or duplicated. GPUI's `push_child` appends every
    /// pushed node to the block, nested ones too, so the view writes this
    /// list back.
    pub fn block_children(&self, drawn: &[NodeId], ids: &[NodeId]) -> Vec<NodeId> {
        if self.splices_formulas(drawn) {
            self.resolve(&self.top, ids, drawn)
        } else {
            drawn
                .iter()
                .copied()
                .chain(self.resolve(&self.top, ids, &[]))
                .collect()
        }
    }

    /// Each link's node id and URL.
    pub fn clicks(&self, ids: &[NodeId]) -> Vec<(NodeId, SharedString)> {
        self.links
            .iter()
            .map(|(i, url)| (ids[*i], url.clone()))
            .collect()
    }
}
