//! [`encode`] for what claudius-chat's text drawn without markdown adds to
//! a block's tree (U22f4, U22f4c): a `<pre>` and a `title`. The markdown
//! kinds are covered by claudius-chat's `markdown_a11y` tests.

use claudius_a11y::Role;
use claudius_a11y::block::{A11yNode, Kind, encode};

#[test]
fn a_pre_is_a_section_holding_its_text_and_a_title_is_a_description() {
    let mut out = A11yNode::new(Kind::Text, "ok\n");
    out.description = Some("stdout".into());
    let plan = encode(&[
        A11yNode::new(Kind::Pre, "").with(vec![out]),
        A11yNode::new(Kind::Text, "(no output)"),
    ]);
    assert_eq!(plan.len(), 3);
    assert_eq!(plan.top(), vec![0, 2]);
    assert_eq!(plan.children(0), vec![1]);
    let nodes = plan.nodes();
    // AccessKit has no `pre`: a section (an AXGroup, as Chromium's `kPre`),
    // with no name, value or description of its own.
    assert_eq!(nodes[0].role(), Role::Section);
    assert_eq!(nodes[0].label(), None);
    assert_eq!(nodes[0].value(), None);
    assert_eq!(nodes[0].description(), None);
    // Its text, described by its title.
    assert_eq!(nodes[1].role(), Role::Label);
    assert_eq!(nodes[1].value(), Some("ok\n"));
    assert_eq!(nodes[1].description(), Some("stdout"));
    // `A11yNode::new` gives none, and so the markdown blocks have none.
    assert_eq!(A11yNode::new(Kind::Text, "x").description, None);
    assert_eq!(nodes[2].value(), Some("(no output)"));
    assert_eq!(nodes[2].description(), None);
}

/// A block's tree with a node of each shape [`Plan::truncate`] and
/// [`Plan::extend`] must keep in step: formulas at the top and inside
/// paragraphs and items (their slots are numbered in document order),
/// links at several depths (their node indices), and lists and tables
/// (their items, rows and cells count their siblings).
fn doc() -> Vec<A11yNode> {
    let text = |t: &str| A11yNode::new(Kind::Text, t);
    let math = |t: &str, display| A11yNode::new(Kind::Math { display }, t);
    let link = |t: &str, url: &str| A11yNode::new(Kind::Link { url: url.into() }, t);
    let item = |children| A11yNode::new(Kind::ListItem, "").with(children);
    vec![
        math("a", true),
        A11yNode::new(Kind::Heading { level: 1 }, "Title"),
        A11yNode::new(Kind::Paragraph, "See a and y then b").with(vec![
            text("See "),
            link("a", "https://a"),
            text(" and "),
            math("y", false),
            text(" then "),
            link("b", "https://b"),
        ]),
        A11yNode::new(
            Kind::List {
                ordered: true,
                start: 3,
            },
            "",
        )
        .with(vec![
            item(vec![
                A11yNode::new(Kind::Marker, "3."),
                text("one "),
                math("z", false),
            ]),
            item(vec![
                A11yNode::new(Kind::Marker, "4."),
                link("c", "https://c"),
            ]),
        ]),
        math("w", true),
        math("v", true),
        A11yNode::new(
            Kind::Table {
                rows: 2,
                columns: 2,
            },
            "",
        )
        .with(vec![
            A11yNode::new(Kind::Row, "").with(vec![
                A11yNode::new(Kind::ColumnHeader, "A"),
                A11yNode::new(Kind::ColumnHeader, "B"),
            ]),
            A11yNode::new(Kind::Row, "").with(vec![
                A11yNode::new(Kind::Cell, "1"),
                A11yNode::new(Kind::Cell, "2").with(vec![link("2", "https://2")]),
            ]),
        ]),
        A11yNode::new(
            Kind::Code {
                lang: Some("rust".into()),
            },
            "fn main() {}",
        )
        .with(vec![text("fn main() {}")]),
        A11yNode::new(Kind::Rule, ""),
        A11yNode::new(Kind::Paragraph, "end").with(vec![text("end")]),
    ]
}

/// U22f2: a streaming block keeps its closed blocks' nodes and drops the
/// rest; what is left is the plan of the nodes it keeps.
#[test]
fn a_truncated_plan_is_the_plan_of_the_nodes_it_keeps() {
    let d = doc();
    let whole = encode(&d);
    assert_eq!((whole.formulas(), whole.links().len()), (5, 4));
    for k in 0..=d.len() + 1 {
        let mut plan = whole.clone();
        plan.truncate(k);
        assert_eq!(plan, encode(&d[..k.min(d.len())]), "the first {k}");
    }
}

/// U22f2: the open tail's new nodes, appended to the closed blocks', make
/// the plan of the whole: the same nodes in the same order, child lists,
/// formula slots and link nodes, so GPUI's ids and VoiceOver's reading
/// order are a fresh plan's.
#[test]
fn an_extended_plan_is_the_plan_of_both() {
    let d = doc();
    for k in 0..=d.len() {
        let mut plan = encode(&d[..k]);
        plan.extend(&d[k..]);
        assert_eq!(plan, encode(&d), "{k} then the rest");
        // A tail that changed: truncated, then extended by other nodes.
        let other: Vec<A11yNode> = d.iter().rev().cloned().collect();
        let mut plan = encode(&d);
        plan.truncate(k);
        plan.extend(&other);
        let want: Vec<A11yNode> = d[..k].iter().chain(&other).cloned().collect();
        assert_eq!(plan, encode(&want), "the first {k}, then another tail");
    }
}
