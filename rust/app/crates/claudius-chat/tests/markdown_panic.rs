//! I45: markdown-rs 1.0.0 panics on some short, realistic texts (a list
//! item that opens a code fence, then a line of the other kind of list item:
//! "mismatched (non-jsx): ListOrdered / ListUnordered"). gpui-base parses a
//! small text on the UI thread and a large or streamed one on its
//! background parser, so such a reply or prompt took the app down. Now a
//! panic is a failed parse: gpui-base shows the text as it is, the
//! transcript puts `MarkdownErrorBoundary`'s note under it (the TS's
//! react-markdown never throws on these texts; its boundary is what a
//! throwing parser gets), and the accessibility and find layers read the
//! text plain.
//!
//! I45a: the app's markdown-rs is 1.0.0 with upstream PR
//! wooorm/markdown-rs#267 (`rust/app/vendor/markdown-1.0.0`), so those
//! realistic texts parse, into the tree the TS's micromark builds
//! (`fixtures/markdown_structure_golden.json`, recorded by
//! `rust/scripts/markdown-structure-golden.mjs`), and format. Fuzzing's
//! link-definition texts still panic, and still fall back.
//!
//! U22f2e: the vendored copy also resets the table construct's `seen` on a
//! lazy or container-opening line (issue wooorm/markdown-rs#298), so a table
//! after a head row ending in `|` there is a table, drawn and read as one
//! (the fixture's `tables`).
//!
//! `I45_FUZZ_COUNT` scales the generated texts of
//! `generated_texts_never_panic_through_the_fixed_paths` (default 3000).
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_chat::TranscriptView;
use claudius_chat::fixture::{DEMO_START_MS, EventLine, FixtureTranscripts};
use claudius_chat::markdown::UNFORMATTABLE_NOTE;
use claudius_chat::markdown_a11y::{self, blocks, encode, plain, split};
use claudius_chat::rows::{AssistantBlock, Fold, Row, UserSegment};
use claudius_chat::script::{self, Script};
use claudius_gpui_theme::ThemeName;
use gpui::{AppContext as _, Entity, TestAppContext, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;
use gpui_kit::accesskit::Role;
use gpui_kit::component::text::TextViewState;
use markdown::ParseOptions;
use markdown::mdast::Node;

/// Texts markdown-rs 1.0.0 panicked on that a reply writes: a step opening
/// a fence (or `$$`) and a line of the other kind of list item, a numbered
/// step whose diff lines aren't indented ("mismatched (non-jsx):
/// ListOrdered / ListUnordered", wooorm/markdown-rs#299). PR #267 (I45a)
/// parses them; the fixture's first five `texts`.
const FORMATTED_NOW: &[&str] = &[
    "1. ```\n-",
    "- ```\n1. step",
    "1. Apply this:\n\n   ```diff\n- a\n+ b\n   ```",
    "1. a\n   ```\n- b",
    "1. $$\n-",
];

/// Texts markdown-rs panics on even with PR #267: fuzzing's link-definition
/// cases ("Cannot push to non-parent", "mismatched (non-jsx): document /
/// Paragraph"; about 5 in 1M generated texts). The fixture's last two
/// `texts`.
const PANICKING: &[&str] = &["[a]: b\n- \na\n=", "[a]: ba\n- \n   a$$* \n- \n   - "];

/// gpui-base's parse options with the transcript's `raw_html(false)`.
fn transcript_options() -> ParseOptions {
    markdown_a11y::parse_options()
}

/// gpui-base's default `MarkdownExtensions::parse_options` (raw HTML on):
/// what a `TextViewState` parses with until a `TextView` sets its own.
fn default_options() -> ParseOptions {
    let mut o = ParseOptions::gfm();
    o.constructs.math_text = true;
    o.constructs.math_flow = true;
    o
}

fn panics(text: &str, options: &ParseOptions) -> bool {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        markdown::to_mdast(text, options)
    }))
    .is_err()
}

fn app() -> TestAppContext {
    let cx = TestAppContext::build_with_text_system(
        gpui::TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
    });
    cx
}

fn settle(cx: &mut VisualTestContext) {
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
    cx.run_until_parked();
}

fn open<'a>(
    app: &'a mut TestAppContext,
    lines: &[EventLine],
    height: f32,
) -> (Entity<TranscriptView>, &'a mut VisualTestContext) {
    let src = FixtureTranscripts::new();
    src.insert("s", lines);
    let source: Arc<dyn claudius_chat::TranscriptSource> = Arc::new(src);
    let (view, cx) = app.add_window_view(|_, cx| {
        let mut v = TranscriptView::new(source, "s", ThemeName::Dark, cx);
        v.set_now(DEMO_START_MS + 3_600_000.0, cx);
        v
    });
    cx.simulate_resize(size(px(900.), px(height)));
    settle(cx);
    (view, cx)
}

/// Each reply's text block: its uuid, its index and the text it shows.
fn reply_texts(v: &TranscriptView) -> Vec<(String, usize, Arc<str>)> {
    v.transcript()
        .rows
        .iter()
        .filter_map(|r| match r {
            Row::Assistant(m) => Some(m),
            _ => None,
        })
        .flat_map(|m| {
            m.blocks.iter().filter_map(|b| match b {
                AssistantBlock::Text {
                    index, text, fold, ..
                } => {
                    assert!(matches!(fold, Fold::Whole), "{fold:?}");
                    Some((m.uuid.clone(), *index, text.clone()))
                }
                _ => None,
            })
        })
        .collect()
}

/// The premise: markdown-rs (1.0.0, the latest release, with PR #267)
/// still panics on each definition text, with the transcript's options and
/// gpui-base's defaults. When a release stops, this fails, and the
/// fallback can go.
#[test]
fn markdown_rs_panics_on_each_text() {
    for text in PANICKING {
        assert!(panics(text, &transcript_options()), "{text:?}");
        assert!(panics(text, &default_options()), "{text:?}");
    }
}

/// I45a: with PR #267 the texts 1.0.0 panicked on parse, with either
/// option set, into lists that end where micromark ends them.
#[test]
fn the_texts_1_0_0_panicked_on_parse() {
    for text in FORMATTED_NOW {
        assert!(!panics(text, &transcript_options()), "{text:?}");
        assert!(!panics(text, &default_options()), "{text:?}");
        assert!(markdown_a11y::parse(text).is_some(), "{text:?}");
    }
    // `1. ```\n-`: an ordered list whose item is the opened (empty) code
    // block, then a bullet list of one empty item.
    let root = markdown::to_mdast(FORMATTED_NOW[0], &transcript_options()).expect("no MDX");
    let [Node::List(steps), Node::List(bullets)] = root.children().expect("a root").as_slice()
    else {
        panic!("{root:?}");
    };
    assert!(steps.ordered && !bullets.ordered, "{root:?}");
    let [Node::ListItem(step)] = steps.children.as_slice() else {
        panic!("{steps:?}");
    };
    assert!(
        matches!(step.children.as_slice(), [Node::Code(c)] if c.value.is_empty()),
        "{step:?}"
    );
    let [Node::ListItem(bullet)] = bullets.children.as_slice() else {
        panic!("{bullets:?}");
    };
    assert!(bullet.children.is_empty(), "{bullet:?}");
    // The numbered step with an unindented diff: the step holds its
    // paragraph and the opened `diff` fence; `- a` and `+ b` are lists of
    // their own, the last holding the fence's closing line (a new fence).
    let root = markdown::to_mdast(FORMATTED_NOW[2], &transcript_options()).expect("no MDX");
    assert_eq!(
        tree(&root),
        "root[list(ordered=true,start=1,spread=false)[listItem(spread=true,checked=null)\
         [paragraph[text(\"Apply this:\")],code(lang=\"diff\",meta=null,value=\"\")]],\
         list(ordered=false,start=null,spread=false)[listItem(spread=false,checked=null)\
         [paragraph[text(\"a\")]]],\
         list(ordered=false,start=null,spread=false)[listItem(spread=false,checked=null)\
         [paragraph[text(\"b\")],code(lang=null,meta=null,value=\"\")]]]"
    );
}

/// The TS pipeline's trees: `rust/scripts/markdown-structure-golden.mjs`.
const STRUCTURE: &str = include_str!("fixtures/markdown_structure_golden.json");

/// The recorder's `tree`: a node without positions, `type(fields)[children]`,
/// strings as JSON.
fn tree(node: &Node) -> String {
    fn json(s: &str) -> String {
        serde_json::to_string(s).expect("a string")
    }
    fn opt(s: Option<&String>) -> String {
        s.map_or_else(|| "null".to_owned(), |s| json(s))
    }
    let mut out = match node {
        Node::List(l) => format!(
            "list(ordered={},start={},spread={})",
            l.ordered,
            l.start.map_or_else(|| "null".to_owned(), |n| n.to_string()),
            l.spread
        ),
        Node::ListItem(i) => format!(
            "listItem(spread={},checked={})",
            i.spread,
            i.checked
                .map_or_else(|| "null".to_owned(), |c| c.to_string())
        ),
        Node::Code(c) => format!(
            "code(lang={},meta={},value={})",
            opt(c.lang.as_ref()),
            opt(c.meta.as_ref()),
            json(&c.value)
        ),
        Node::Math(m) => format!(
            "math(meta={},value={})",
            opt(m.meta.as_ref()),
            json(&m.value)
        ),
        Node::Text(t) => format!("text({})", json(&t.value)),
        Node::InlineCode(t) => format!("inlineCode({})", json(&t.value)),
        Node::InlineMath(t) => format!("inlineMath({})", json(&t.value)),
        Node::Html(t) => format!("html({})", json(&t.value)),
        Node::Heading(h) => format!("heading({})", h.depth),
        Node::Definition(d) => format!("definition({},{})", json(&d.identifier), json(&d.url)),
        Node::FootnoteDefinition(d) => format!("footnoteDefinition({})", json(&d.identifier)),
        Node::FootnoteReference(d) => format!("footnoteReference({})", json(&d.identifier)),
        Node::Root(_) => "root".to_owned(),
        Node::Blockquote(_) => "blockquote".to_owned(),
        Node::Break(_) => "break".to_owned(),
        Node::Delete(_) => "delete".to_owned(),
        Node::Emphasis(_) => "emphasis".to_owned(),
        Node::Strong(_) => "strong".to_owned(),
        Node::Image(_) => "image".to_owned(),
        Node::ImageReference(_) => "imageReference".to_owned(),
        Node::Link(_) => "link".to_owned(),
        Node::LinkReference(_) => "linkReference".to_owned(),
        Node::Table(_) => "table".to_owned(),
        Node::TableRow(_) => "tableRow".to_owned(),
        Node::TableCell(_) => "tableCell".to_owned(),
        Node::ThematicBreak(_) => "thematicBreak".to_owned(),
        Node::Paragraph(_) => "paragraph".to_owned(),
        Node::Toml(_) => "toml".to_owned(),
        Node::Yaml(_) => "yaml".to_owned(),
        Node::MdxJsxFlowElement(_)
        | Node::MdxjsEsm(_)
        | Node::MdxTextExpression(_)
        | Node::MdxJsxTextElement(_)
        | Node::MdxFlowExpression(_) => format!("mdx?{node:?}"),
    };
    if let Some(children) = node.children().filter(|c| !c.is_empty()) {
        out.push('[');
        for (n, child) in children.iter().enumerate() {
            if n > 0 {
                out.push(',');
            }
            out.push_str(&tree(child));
        }
        out.push(']');
    }
    out
}

/// `text`'s tree as the transcript parses it, `None` on a panic.
fn native_tree(text: &str) -> Option<String> {
    let root = std::panic::catch_unwind(|| markdown::to_mdast(text, &transcript_options())).ok()?;
    Some(tree(&root.expect("no MDX")))
}

/// A tree without the lists' and items' `spread` (which gpui-base doesn't
/// read: a list draws the same tight or loose).
fn shape(tree: &str) -> String {
    tree.replace(",spread=true", "")
        .replace(",spread=false", "")
        .replace("(spread=true,", "(")
        .replace("(spread=false,", "(")
}

/// The fixture's generated texts whose tree isn't micromark's beyond
/// `spread`, by index: markdown-rs 1.0.0's other differences, none in
/// where a list item that ends in an open fence or `$$` ends (#267's).
/// `# # a`'s content loses its `#` (34, 188, 220, 264, 416, 978, 1027); an
/// empty item (`-`, `1.`) after a paragraph, a definition or indented code
/// is a list, where micromark keeps it text (357, 712, 981, 1483, 1583,
/// 1899); a `-` under a paragraph is a list, not a setext underline (1221,
/// 1975); `- *` is an empty nested list, where micromark has `*` (159,
/// 964); a `---` after a definition in a quote is text (121). With 1.0.0
/// alone 41 more texts differed: 20 panicked, 21 nested a list in the item
/// before it.
const TREE_DIFFERENCES: &[usize] = &[
    34, 121, 159, 188, 220, 264, 357, 416, 712, 964, 978, 981, 1027, 1221, 1483, 1583, 1899, 1975,
];

/// The fixture's generated texts whose tree differs from micromark's only
/// in `spread`: mostly markdown-rs counting two or more blank lines after
/// a list's last item into it (`* x\n\n\n`).
const SPREAD_DIFFERENCES: usize = 43;

/// I45a: the transcript's parse builds the TS pipeline's trees (micromark
/// with gfm and math, the same options): exactly for the texts 1.0.0
/// panicked on; still not for the definition texts (they panic: the
/// fallback); and for markdown_panic.rs's generated texts, but for
/// markdown-rs's pinned differences elsewhere.
#[test]
fn native_trees_are_the_ts_pipeline_s() {
    let fixture: serde_json::Value = serde_json::from_str(STRUCTURE).expect("the fixture");
    let case = |c: &serde_json::Value| {
        (
            c["in"].as_str().expect("in").to_owned(),
            c["tree"].as_str().expect("tree").to_owned(),
        )
    };
    let texts: Vec<_> = fixture["texts"]
        .as_array()
        .expect("texts")
        .iter()
        .map(case)
        .collect();
    let expected: Vec<&str> = FORMATTED_NOW.iter().chain(PANICKING).copied().collect();
    let recorded: Vec<&str> = texts.iter().map(|(t, _)| t.as_str()).collect();
    assert_eq!(recorded, expected, "re-record the fixture");
    for (text, ts) in &texts[..FORMATTED_NOW.len()] {
        assert_eq!(native_tree(text).as_deref(), Some(ts.as_str()), "{text:?}");
    }
    for (text, _) in &texts[FORMATTED_NOW.len()..] {
        assert_eq!(native_tree(text), None, "{text:?} parses: compare it");
    }

    let cases: Vec<_> = fixture["generated"]["cases"]
        .as_array()
        .expect("cases")
        .iter()
        .map(case)
        .collect();
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let (mut tree_differences, mut spread_differences) = (Vec::new(), 0);
    for (n, (text, ts)) in cases.iter().enumerate() {
        // Each step of the fuzz test draws a text, then a tail.
        let ours = generated(&mut rng);
        let _tail = generated(&mut rng);
        assert_eq!(*text, ours, "case {n}: re-record the fixture");
        let native = native_tree(text).unwrap_or_else(|| "panicked".to_owned());
        if native == *ts {
            continue;
        }
        if shape(&native) == shape(ts) {
            spread_differences += 1;
        } else {
            eprintln!("{n} {text:?}\n  ts     {ts}\n  native {native}");
            tree_differences.push(n);
        }
    }
    assert_eq!(tree_differences, TREE_DIFFERENCES);
    assert_eq!(spread_differences, SPREAD_DIFFERENCES);
}

/// The fixture's `tables` (U22f2e): its handwritten `texts` or generated
/// `cases`, as `(in, tree)`.
fn table_cases(fixture: &serde_json::Value, key: &str) -> Vec<(String, String)> {
    fixture["tables"][key]
        .as_array()
        .expect("table cases")
        .iter()
        .map(|c| {
            (
                c["in"].as_str().expect("in").to_owned(),
                c["tree"].as_str().expect("tree").to_owned(),
            )
        })
        .collect()
}

/// The fixture's generated table texts whose tree isn't micromark's beyond
/// `spread`, by index (U22f2e): markdown-rs's other differences, those
/// [`TREE_DIFFERENCES`] pins, none in a table. `# # a`'s content loses its
/// `#` (138, 535, 1498, 1690); a `-` under a paragraph is a list, not a
/// setext underline (192, 214, 1005, 1941); an empty item after indented
/// code, or in a quote opened right after a paragraph, is a list where
/// micromark keeps it text (893, 1163); indented code in a quote opened
/// right after a paragraph is a paragraph (401). With 1.0.0's table
/// construct 5 more differed, a table read as a paragraph (40, 885, 1331,
/// 1887, 1919).
const TABLE_TREE_DIFFERENCES: &[usize] =
    &[138, 192, 214, 401, 535, 893, 1005, 1163, 1498, 1690, 1941];

/// The fixture's generated table texts whose tree differs from micromark's
/// only in `spread` (as [`SPREAD_DIFFERENCES`]).
const TABLE_SPREAD_DIFFERENCES: usize = 26;

/// U22f2e: after a head row that ends in `|` and a line that is lazy or
/// opens a container, a table whose head row starts with `|` is a table,
/// as micromark makes it (markdown-rs 1.0.0 left the table construct's
/// `seen` set there and read it as a paragraph, issue
/// wooorm/markdown-rs#298; the vendored copy resets it): the handwritten
/// texts' trees are the TS pipeline's exactly, and the generated texts of
/// table and container pieces' but for markdown-rs's pinned differences.
/// CC 2.1.353's `urlEndBeforeCjkAfterPort` (gpui-base's port, which the
/// parse runs): tests/unit/cc-parity-2.1.353-cjk-url-boundary.test.ts's
/// cases, and a few edges.
#[test]
fn cc_2_1_353_the_url_ends_at_a_port_cjk_text_follows() {
    use gpui_kit::base::text::url_end_before_cjk_after_port as end_of;
    let end = |u: &'static str| end_of(u).map(|e| &u[..e]);
    for (url, want) in [
        (
            "http://localhost:3000\u{3067}\u{52d5}\u{3044}\u{3066}",
            "http://localhost:3000",
        ),
        ("http://127.0.0.1:8080\u{c744}", "http://127.0.0.1:8080"),
        ("https://example.com:443\u{3002}", "https://example.com:443"),
        ("http://localhost:5173\u{ff0c}ok", "http://localhost:5173"),
        (
            "http://user:pass@host:3000\u{3067}",
            "http://user:pass@host:3000",
        ),
    ] {
        assert_eq!(end(url), Some(want), "{url:?}");
    }
    for url in [
        "http://localhost:3000",
        "http://localhost:3000/path",
        "https://example.com/\u{9875}\u{9762}",
        "http://localhost:3000/\u{4e2d}\u{6587}",
        "http://localhost:3000?q=\u{4e2d}\u{6587}",
        "not a url",
        "http://host:\u{3067}",
        // Full-width digits aren't `\d`.
        "http://localhost:\u{ff13}\u{3067}",
    ] {
        assert_eq!(end(url), None, "{url:?}");
    }
}

/// A tree's links, `[url, text]` (the recorder's `links`).
fn links_of(node: &Node, out: &mut Vec<(String, String)>) {
    fn text_of(node: &Node) -> String {
        match node {
            Node::Text(t) => t.value.clone(),
            Node::InlineCode(t) => t.value.clone(),
            _ => node
                .children()
                .map(|c| c.iter().map(text_of).collect())
                .unwrap_or_default(),
        }
    }
    if let Node::Link(l) = node {
        out.push((l.url.clone(), text_of(node)));
    }
    for child in node.children().into_iter().flatten() {
        links_of(child, out);
    }
}

/// CC 2.1.353: an autolink with CJK text glued to its port ends at the port
/// (`remarkCjkUrlBoundary` after remark-gfm), in the parse the
/// accessibility tree reads (and gpui-base's, which splits the same way):
/// the TS pipeline's trees and links (the fixture's `cjkUrls`).
#[test]
fn cc_2_1_353_cjk_text_after_a_port_ends_the_link_as_the_ts_pipeline_ends_it() {
    let fixture: serde_json::Value = serde_json::from_str(STRUCTURE).expect("the fixture");
    let cases = fixture["cjkUrls"]
        .as_array()
        .expect("re-record the fixture");
    assert!(cases.len() > 15);
    for c in cases {
        let text = c["in"].as_str().unwrap();
        let root = markdown_a11y::parse(text).expect("it parses");
        assert_eq!(tree(&root), c["tree"].as_str().unwrap(), "{text:?}");
        let mut links = Vec::new();
        links_of(&root, &mut links);
        let want: Vec<(String, String)> =
            serde_json::from_value(c["links"].clone()).expect("[url, text] pairs");
        assert_eq!(links, want, "{text:?}");
    }
}

#[test]
fn tables_after_a_row_ending_in_a_pipe_are_the_ts_pipeline_s() {
    let fixture: serde_json::Value = serde_json::from_str(STRUCTURE).expect("the fixture");
    let texts = table_cases(&fixture, "texts");
    assert!(texts.len() > 10, "re-record the fixture");
    for (text, ts) in &texts {
        assert!(ts.contains("table["), "{text:?}: {ts}");
        assert_eq!(native_tree(text).as_deref(), Some(ts.as_str()), "{text:?}");
    }
    let cases = table_cases(&fixture, "cases");
    let (mut tree_differences, mut spread_differences, mut tables) = (Vec::new(), 0, 0);
    for (n, (text, ts)) in cases.iter().enumerate() {
        tables += usize::from(ts.contains("table["));
        let native = native_tree(text).unwrap_or_else(|| "panicked".to_owned());
        if native == *ts {
            continue;
        }
        if shape(&native) == shape(ts) {
            spread_differences += 1;
        } else {
            eprintln!("{n} {text:?}\n  ts     {ts}\n  native {native}");
            tree_differences.push(n);
        }
    }
    assert!(
        tables * 20 > cases.len(),
        "{tables} of {} make a table",
        cases.len()
    );
    assert_eq!(tree_differences, TABLE_TREE_DIFFERENCES);
    assert_eq!(spread_differences, TABLE_SPREAD_DIFFERENCES);
}

/// The fixture's handwritten table texts (U22f2e), each with its tables'
/// rows' cells as the TS pipeline has them.
type Cells = Vec<Vec<Vec<String>>>;

fn table_texts(fixture: &serde_json::Value) -> Vec<(String, Cells)> {
    fixture["tables"]["texts"]
        .as_array()
        .expect("table texts")
        .iter()
        .map(|c| {
            let cells = serde_json::from_value(c["cells"].clone()).expect("cells");
            (c["in"].as_str().expect("in").to_owned(), cells)
        })
        .collect()
}

/// U22f2e: those tables are drawn and read as tables. Each handwritten text
/// as a reply: gpui-base's text has each of the TS's tables, a line per row
/// of its cells (1.0.0 drew the head row's source in a paragraph), and the
/// block's nodes are a whole build's, with the TS's rows and cells.
#[test]
fn tables_after_a_row_ending_in_a_pipe_draw_and_read_as_tables() {
    let fixture: serde_json::Value = serde_json::from_str(STRUCTURE).expect("the fixture");
    let cases = table_texts(&fixture);
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    s.user("Show me.");
    for (n, (text, _)) in cases.iter().enumerate() {
        s.text(&format!("msg_t{n}"), text);
    }
    let mut app = app();
    let (view, cx) = open(&mut app, &s.lines(), 6000.);
    cx.update(|_, cx| view.update(cx, |v, cx| v.set_a11y_always(true, cx)));
    settle(cx);
    let texts = cx.update(|_, cx| reply_texts(view.read(cx)));
    assert_eq!(texts.len(), cases.len(), "{texts:?}");
    for ((uuid, index, shown), (text, ts)) in texts.iter().zip(&cases) {
        // The reply's pre-passes may touch its math (`$b$`), not a table.
        let (failed, drawn, plan) = cx.update(|_, cx| {
            let v = view.read(cx);
            let state = v.markdown_state(uuid, *index).expect("a drawn block");
            let state = state.read(cx);
            let plan = v.a11y_plan(&format!("t:{uuid}:{index}"));
            (
                state.parse_failed(),
                state.rendered_text().as_str().to_owned(),
                plan,
            )
        });
        assert!(!failed, "{text:?}");
        // Drawn: each table's rows, in order, a line each.
        let lines: Vec<&str> = drawn.lines().collect();
        let mut from = 0;
        for table in ts {
            let rows: Vec<String> = table.iter().map(|r| r.join(" ")).collect();
            let at = (from..lines.len())
                .find(|&i| lines.get(i..i + rows.len()).is_some_and(|l| l == rows))
                .unwrap_or_else(|| panic!("{text:?}: no table {rows:?} in {drawn:?}"));
            from = at + rows.len();
        }
        // Read: a whole build's nodes, with the TS's tables.
        let plan = plan.expect("the block's nodes");
        assert_eq!(*plan, encode(&blocks(shown, true)), "{text:?}");
        let role = |r: Role| plan.nodes().iter().filter(|n| n.role() == r).count();
        assert_eq!(role(Role::Table), ts.len(), "{text:?}");
        assert_eq!(
            role(Role::Row),
            ts.iter().map(Vec::len).sum::<usize>(),
            "{text:?}"
        );
        let named: Vec<&str> = plan
            .nodes()
            .iter()
            .filter(|n| matches!(n.role(), Role::ColumnHeader | Role::Cell))
            .map(|n| n.label().unwrap_or_default())
            .collect();
        let want: Vec<&str> = ts.iter().flatten().flatten().map(String::as_str).collect();
        assert_eq!(named, want, "{text:?}");
    }
}

/// The accessibility and find layers' parse takes a panic as a text that
/// didn't parse: its nodes are its source as one paragraph.
#[test]
fn the_app_s_own_parse_takes_a_panic_as_no_tree() {
    for text in PANICKING {
        assert!(markdown_a11y::parse(text).is_none(), "{text:?}");
        assert_eq!(blocks(text, false), plain(text, None), "{text:?}");
        assert_eq!(blocks(text, true), plain(text, None), "{text:?}");
        let s = split(text, true);
        assert!(s.whole, "{text:?}");
        assert_eq!(s.nodes, plain(text, None), "{text:?}");
    }
    // A text that parses still does.
    assert!(markdown_a11y::parse("1. ```\nnpm i\n```\n- next").is_some());
}

/// The text a state shows (its plain copy), without the line break after
/// its last block.
fn shown(s: &TextViewState) -> String {
    let text = s.rendered_text();
    text.as_str().trim_end_matches('\n').to_owned()
}

/// gpui-base's state: the text it parses on the UI thread (small), on its
/// background parser (large), or appended (a stream), shows as it is and
/// says so; text that parses again formats again. The texts 1.0.0
/// panicked on (I45a) format on each path.
#[test]
fn a_text_view_state_shows_a_text_the_parser_panics_on_as_it_is() {
    let mut cx = app();
    for text in PANICKING {
        // Small: parsed as it's set, then again by the background parser.
        let state = cx.new(|cx| TextViewState::markdown(text, cx));
        cx.run_until_parked();
        cx.update(|cx| {
            let s = state.read(cx);
            assert!(s.parse_failed(), "{text:?}");
            assert_eq!(shown(s), *text, "{text:?}");
        });
        // Replaced by text that parses: formatted.
        state.update(&mut cx, |s, cx| s.set_text("fine **bold**", cx));
        cx.run_until_parked();
        cx.update(|cx| {
            let s = state.read(cx);
            assert!(!s.parse_failed(), "{text:?}");
            assert_eq!(shown(s), "fine bold");
        });

        // Large: past 4 KB the parse runs on the background parser.
        let large = format!("{}\n\n{text}", "word ".repeat(1000));
        let state = cx.new(|cx| TextViewState::markdown(&large, cx));
        cx.run_until_parked();
        cx.update(|cx| {
            let s = state.read(cx);
            assert!(s.parse_failed(), "{text:?}");
            assert_eq!(shown(s), large, "{text:?}");
        });
    }
    for text in FORMATTED_NOW {
        let state = cx.new(|cx| TextViewState::markdown(text, cx));
        let large = format!("{}\n\n{text}", "word ".repeat(1000));
        let large = cx.new(|cx| TextViewState::markdown(&large, cx));
        cx.run_until_parked();
        cx.update(|cx| {
            assert!(!state.read(cx).parse_failed(), "{text:?}");
            assert!(!large.read(cx).parse_failed(), "{text:?}");
        });
    }

    // Streamed, a numbered step with an unindented diff: formatted at each
    // delta (I45a; 1.0.0 panicked from the `- a` line on).
    let state = cx.new(|cx| TextViewState::markdown("# Plan\n\n1. Apply this:\n\n", cx));
    cx.run_until_parked();
    for delta in ["   ```diff\n", "- a\n", "+ b\n", "   ```\n"] {
        state.update(&mut cx, |s, cx| s.push_str(delta, cx));
        cx.run_until_parked();
        cx.update(|cx| assert!(!state.read(cx).parse_failed(), "{delta:?}"));
    }

    // I45c: the boundary falls back for the entire message, even when
    // earlier blocks have already been formatted.
    let state = cx.new(|cx| TextViewState::markdown("# Plan\n\nIntro.\n\n", cx));
    cx.run_until_parked();
    state.update(&mut cx, |s, cx| s.push_str("[a]: b\n- \na\n=", cx));
    cx.run_until_parked();
    cx.update(|cx| {
        let s = state.read(cx);
        assert!(s.parse_failed());
        let source = "# Plan\n\nIntro.\n\n[a]: b\n- \na\n=";
        assert_eq!(s.rendered_text().source(), source);
        assert_eq!(shown(s), source);
    });
    // A text that parses formats again: what the whole text parses to.
    state.update(&mut cx, |s, cx| s.set_text("# Plan\n\n1. Apply it.\n", cx));
    cx.run_until_parked();
    cx.update(|cx| assert!(!state.read(cx).parse_failed()));
}

#[test]
fn streamed_definitions_match_a_full_parse_at_each_character() {
    let mut cx = app();
    for text in PANICKING {
        let mut source = String::from("# Plan\n\n");
        let state = cx.new(|cx| TextViewState::markdown(&source, cx));
        cx.run_until_parked();
        for ch in text.chars().chain("more".chars()) {
            source.push(ch);
            state.update(&mut cx, |s, cx| s.push_str(&ch.to_string(), cx));
            let full = cx.new(|cx| TextViewState::markdown(&source, cx));
            cx.run_until_parked();
            cx.update(|cx| {
                let (stream, full) = (state.read(cx), full.read(cx));
                assert_eq!(stream.rendered_text().source(), source.as_str());
                assert_eq!(stream.parse_failed(), full.parse_failed(), "{source:?}");
                assert_eq!(shown(stream), shown(full), "{source:?}");
            });
        }
    }
}

/// I45a: replies 1.0.0 panicked on format, with no note: their nodes are
/// their blocks', and no block falls back.
#[test]
fn replies_1_0_0_panicked_on_format() {
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    s.user("Show me.");
    for (n, text) in FORMATTED_NOW.iter().enumerate() {
        s.text(&format!("msg_f{n}"), text);
    }
    let mut app = app();
    let (view, cx) = open(&mut app, &s.lines(), 4000.);
    cx.update(|_, cx| view.update(cx, |v, cx| v.set_a11y_always(true, cx)));
    settle(cx);
    assert!(cx.debug_bounds("markdown-plain-fallback").is_none());
    let texts = cx.update(|_, cx| reply_texts(view.read(cx)));
    assert_eq!(texts.len(), FORMATTED_NOW.len(), "{texts:?}");
    for (uuid, index, text) in &texts {
        let key = format!("t:{uuid}:{index}");
        let (failed, plan) = cx.update(|_, cx| {
            let v = view.read(cx);
            let state = v.markdown_state(uuid, *index).expect("a drawn block");
            (state.read(cx).parse_failed(), v.a11y_plan(&key))
        });
        assert!(!failed, "{text:?}");
        let plan = plan.expect("the block's nodes");
        // A reply is `<Markdown math>`.
        assert_eq!(*plan, encode(&blocks(text, true)), "{text:?}");
        assert_ne!(*plan, encode(&plain(text, Some(UNFORMATTABLE_NOTE))));
    }
}

/// Replies the parser panics on: each is its text and the note (the
/// accessibility nodes say what the view shows), no panic, and the reply
/// before them still formats.
#[test]
fn a_reply_the_parser_panics_on_is_its_text_and_the_note() {
    let normal = "A normal reply with a list:\n\n1. one\n2. two";
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    s.user("Show me.");
    s.text("msg_normal", normal);
    for (n, text) in PANICKING.iter().enumerate() {
        s.text(&format!("msg_p{n}"), text);
    }
    let mut app = app();
    let (view, cx) = open(&mut app, &s.lines(), 4000.);
    cx.update(|_, cx| view.update(cx, |v, cx| v.set_a11y_always(true, cx)));
    settle(cx);
    assert!(cx.debug_bounds("markdown-plain-fallback").is_some());
    let texts = cx.update(|_, cx| reply_texts(view.read(cx)));
    assert_eq!(texts.len(), PANICKING.len() + 1, "{texts:?}");
    let mut fell_back = 0;
    for (uuid, index, text) in &texts {
        let key = format!("t:{uuid}:{index}");
        let (failed, plan) = cx.update(|_, cx| {
            let v = view.read(cx);
            let state = v.markdown_state(uuid, *index).expect("a drawn block");
            (state.read(cx).parse_failed(), v.a11y_plan(&key))
        });
        let plan = plan.expect("the block's nodes");
        if **text == *normal {
            assert!(!failed);
            assert_eq!(*plan, encode(&blocks(text, false)));
            continue;
        }
        // The pre-passes may touch the text (`$$`), not the panic.
        assert!(panics(text, &transcript_options()), "{text:?}");
        assert!(failed, "{text:?}");
        assert_eq!(*plan, encode(&plain(text, Some(UNFORMATTABLE_NOTE))));
        fell_back += 1;
    }
    assert_eq!(fell_back, PANICKING.len());
}

/// A prompt goes through `user_markdown` first; whatever it turns these
/// texts into, the view doesn't panic, and falls back exactly when the
/// parser would.
#[test]
fn a_prompt_the_parser_panics_on_never_panics() {
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    for text in PANICKING {
        s.user(&format!("Why does this break?\n\n{text}"));
    }
    let mut app = app();
    let (view, cx) = open(&mut app, &s.lines(), 4000.);
    cx.update(|_, cx| view.update(cx, |v, cx| v.set_a11y_always(true, cx)));
    settle(cx);
    let prompts: Vec<(String, Arc<str>)> = cx.update(|_, cx| {
        view.read(cx)
            .transcript()
            .rows
            .iter()
            .filter_map(|r| match r {
                Row::User(u) => match u.body.first() {
                    Some(UserSegment::Markdown {
                        text,
                        too_deep: false,
                        ..
                    }) => Some((format!("u:{}:0", u.uuid), text.clone())),
                    _ => None,
                },
                _ => None,
            })
            .collect()
    });
    assert_eq!(prompts.len(), PANICKING.len());
    let mut fell_back = 0;
    for (key, text) in &prompts {
        let plan = cx
            .update(|_, cx| view.read(cx).a11y_plan(key))
            .expect("the prompt's nodes");
        if panics(text, &transcript_options()) {
            assert_eq!(*plan, encode(&plain(text, Some(UNFORMATTABLE_NOTE))));
            fell_back += 1;
        } else {
            assert_eq!(*plan, encode(&blocks(text, false)), "{text:?}");
        }
    }
    assert!(fell_back > 0, "no prompt panics the parser");
}

/// Streams `chunks` into a transcript as a reply: the number of events,
/// and of the events after which the reply's block fell back (each such
/// block's nodes are its text and the note).
fn stream_reply(chunks: &[String]) -> (usize, usize) {
    let mut s = Script::new("s", DEMO_START_MS);
    s.user("Fix it.").running(true);
    let history = s.take();
    s.stream("msg_stream", chunks, 16.0);
    s.result().running(false);
    let stream = s.lines();

    let mut cx = app();
    let src = Arc::new(FixtureTranscripts::new());
    src.insert_streaming("s", &history, stream);
    let source: Arc<dyn claudius_chat::TranscriptSource> = src.clone();
    let (view, vcx) =
        cx.add_window_view(|_, cx| TranscriptView::new(source, "s", ThemeName::Dark, cx));
    vcx.simulate_resize(size(px(900.), px(900.)));
    vcx.update(|_, cx| view.update(cx, |v, cx| v.set_a11y_always(true, cx)));
    settle(vcx);
    let (mut steps, mut failed_steps) = (0, 0);
    while src.advance("s") {
        steps += 1;
        settle(vcx);
        let block = vcx.update(|_, cx| {
            let v = view.read(cx);
            let (uuid, index, text) = reply_texts(v).into_iter().last()?;
            let state = v.markdown_state(&uuid, index)?;
            let plan = v.a11y_plan(&format!("t:{uuid}:{index}"))?;
            Some((state.read(cx).parse_failed(), plan, text))
        });
        let Some((failed, plan, text)) = block else {
            continue;
        };
        if failed {
            failed_steps += 1;
            assert_eq!(*plan, encode(&plain(&text, Some(UNFORMATTABLE_NOTE))));
        }
    }
    (steps, failed_steps)
}

/// I45a: a reply streamed through a numbered step with an unindented diff
/// fence formats at every delta (1.0.0's background parser panicked on the
/// step at some of them).
#[test]
fn a_reply_streamed_through_an_unindented_diff_step_formats_throughout() {
    let reply = "Here's the plan:\n\n1. Open the file.\n2. Apply this:\n\n   ```diff\n- old\n+ new\n   ```\n3. Save it.";
    let (steps, failed_steps) = stream_reply(&script::word_chunks(reply));
    assert!(steps > 10, "{steps} events");
    assert_eq!(failed_steps, 0);
}

/// A reply streamed through a text the parser panics on: the background
/// parser panics at the delta that brings the definition, and nothing
/// escapes; the block says so, its nodes follow, and the next delta, which
/// makes a text that parses, formats it again.
#[test]
fn a_reply_streamed_through_a_panicking_text_never_panics() {
    let mut chunks = script::word_chunks("Here's the plan:\n\n");
    let words = chunks.len();
    chunks.extend(["[a]: b\n- \na\n=".to_owned(), " More.".to_owned()]);
    let (steps, failed_steps) = stream_reply(&chunks);
    assert!(steps > words, "{steps} events");
    assert_eq!(failed_steps, 1, "the stream never reached a panicking text");
}

/// I45c: the definition leaves the tail before the failing delta.
#[test]
fn a_split_definition_shows_the_same_note_as_the_accessibility_tree() {
    let chunks = ["# Plan\n\n[a]", ": b\n", "- \n", "a\n", "=", " More."].map(String::from);
    let (_, failed_steps) = stream_reply(&chunks);
    assert_eq!(failed_steps, 1);
}

/// Find reads a block it never drew through the app's own parse: a reply
/// the parser panics on, scrolled far above the viewport, is its text.
#[test]
fn find_reads_a_panicking_reply_it_never_drew() {
    let text = PANICKING[0];
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    s.user("First.");
    s.text("msg_panic", text);
    for n in 0..40 {
        s.user(&format!("Prompt {n}."));
        s.text(&format!("msg_{n}"), &format!("Reply {n}, a line of text."));
    }
    let mut app = app();
    let (view, cx) = open(&mut app, &s.lines(), 300.);
    let rows = cx.update(|_, cx| {
        let v = view.read(cx);
        let (uuid, index, _) = reply_texts(v).into_iter().next().expect("the reply");
        assert!(
            v.markdown_state(&uuid, index).is_none(),
            "the reply was drawn"
        );
        v.searchable_rows(cx)
    });
    assert!(
        rows.iter().any(|r| r.segments.iter().any(|s| s == text)),
        "{rows:?}"
    );
}

/// A small xorshift: the same texts every run.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn pick<'a>(&mut self, of: &[&'a str]) -> &'a str {
        of[(self.next() % of.len() as u64) as usize]
    }
}

/// Short texts of list markers, fences, `$$`, quotes, indents and blank
/// lines.
fn generated(rng: &mut Rng) -> String {
    const PIECES: &[&str] = &[
        "- ", "1. ", "* ", "+ ", "2) ", "> ", "```", "~~~", "$$", "   ", "  ", " ", "\n", "\n\n",
        "a", "a\n", "step ", "# ", "=", "---", "\n- ", "\n1. ", "\n> ", "\n   ", "[a]: b",
        "[^1]: ", "\\", "`", "*", "<div>",
    ];
    let len = 1 + (rng.next() % 12) as usize;
    (0..len).map(|_| rng.pick(PIECES)).collect()
}

/// Generated texts through every fixed path: the app's own parse and
/// split, and gpui-base's state (a parse as it's set, then an append),
/// whose flag says exactly when markdown-rs panicked on the whole text.
#[test]
fn generated_texts_never_panic_through_the_fixed_paths() {
    let count = std::env::var("I45_FUZZ_COUNT")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(3000usize);
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let mut cx = app();
    let (mut raw_panics, mut flagged) = (0, 0);
    for _ in 0..count {
        let text = generated(&mut rng);
        let tail = generated(&mut rng);
        let panicked = panics(&text, &transcript_options());
        raw_panics += usize::from(panicked);
        assert_eq!(markdown_a11y::parse(&text).is_none(), panicked, "{text:?}");
        let _ = blocks(&text, true);
        let s = split(&text, true);
        if !s.whole {
            let _ = split(&format!("{}{tail}", &text[s.open..]), true);
        }
        let state = cx.new(|cx| TextViewState::markdown(&text, cx));
        cx.run_until_parked();
        let failed = cx.update(|cx| state.read(cx).parse_failed());
        assert_eq!(failed, panics(&text, &default_options()), "{text:?}");
        flagged += usize::from(failed);
        state.update(&mut cx, |s, cx| s.push_str(&tail, cx));
        cx.run_until_parked();
        cx.update(|cx| {
            let rendered = state.read(cx).rendered_text();
            assert_eq!(rendered.source(), format!("{text}{tail}"), "{text:?}");
        });
    }
    // 1.0.0 panicked on about 1 in 100 of these texts (#299's lists); with
    // PR #267 (I45a) none of the first 100,000 panic it (the definition
    // texts are rarer), so `PANICKING`'s tests reach the fallback.
    if count <= 100_000 {
        assert_eq!(raw_panics, 0, "{flagged} states fell back");
    }
    eprintln!("{count} texts: {raw_panics} panicked markdown-rs, {flagged} states fell back");
}
