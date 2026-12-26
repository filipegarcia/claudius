//! [`encode`] for what claudius-chat's text drawn without markdown adds to
//! a block's tree (U22f4, U22f4c): a `<pre>` and a `title`. The markdown
//! kinds are covered by claudius-chat's `markdown_a11y` tests.

use claudius_a11y::Role;
use claudius_a11y::block::{A11yNode, Kind, Level, encode};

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

/// The tree a [`Plan::splice`] makes of `old`: the block keeps its first
/// `top` children, then the path's first container, then `rest`; each
/// container on the path keeps its first `keep` children, then the next
/// container (but the last), then its level's `after`.
fn spliced(old: &[A11yNode], top: usize, levels: &[Level], rest: &[A11yNode]) -> Vec<A11yNode> {
    fn container(node: &A11yNode, levels: &[Level]) -> A11yNode {
        let (level, deeper) = levels.split_first().expect("a level");
        let mut children = node.children[..level.keep].to_vec();
        if !deeper.is_empty() {
            children.push(container(&node.children[level.keep], deeper));
        }
        children.extend(level.after.iter().cloned());
        A11yNode {
            children,
            ..node.clone()
        }
    }
    let mut out = old[..top].to_vec();
    out.push(container(&old[top], levels));
    out.extend(rest.iter().cloned());
    out
}

/// A streaming list's tree (U22f2d): a paragraph, then a list whose last
/// item holds a quote with a paragraph, a formula and a nested list, then
/// a formula and a paragraph after the list; links and formulas in the
/// items before the path and in what follows it.
fn streaming() -> Vec<A11yNode> {
    let text = |t: &str| A11yNode::new(Kind::Text, t);
    let math = |t: &str, display| A11yNode::new(Kind::Math { display }, t);
    let link = |t: &str, url: &str| A11yNode::new(Kind::Link { url: url.into() }, t);
    let para = |t: &str| A11yNode::new(Kind::Paragraph, t).with(vec![text(t)]);
    let item = |n: usize, children: Vec<A11yNode>| {
        let mut c = vec![A11yNode::new(Kind::Marker, format!("{n}."))];
        c.extend(children);
        A11yNode::new(Kind::ListItem, "").with(c)
    };
    let list = |items| {
        A11yNode::new(
            Kind::List {
                ordered: true,
                start: 1,
            },
            "",
        )
        .with(items)
    };
    vec![
        para("intro"),
        list(vec![
            item(1, vec![text("one "), math("a", false)]),
            item(2, vec![link("two", "https://two")]),
            item(
                3,
                vec![
                    para("three"),
                    A11yNode::new(Kind::Quote, "").with(vec![
                        para("q1"),
                        math("b", true),
                        link("q2", "https://q2"),
                        list(vec![item(1, vec![text("x")]), item(2, vec![text("y")])]),
                    ]),
                ],
            ),
        ]),
        math("c", true),
        para("end"),
    ]
}

/// U22f2d: a spliced plan is the plan of the spliced tree, at every depth,
/// whatever it keeps (none of a container's children to all of them) and
/// whatever replaces the rest: more or fewer list items (each counts
/// them), formulas (their slots) and links (their nodes) dropped and
/// added; and a path the plan doesn't have leaves it as it was.
#[test]
fn a_spliced_plan_is_the_plan_of_the_spliced_tree() {
    let old = streaming();
    let whole = encode(&old);
    let item = |n: usize, t: &str| {
        A11yNode::new(Kind::ListItem, "").with(vec![
            A11yNode::new(Kind::Marker, format!("{n}.")),
            A11yNode::new(
                Kind::Link {
                    url: format!("https://{t}"),
                },
                t,
            ),
        ])
    };
    let blocks = |t: &str| {
        vec![
            A11yNode::new(Kind::Math { display: true }, t),
            A11yNode::new(Kind::Paragraph, t).with(vec![A11yNode::new(Kind::Text, t)]),
        ]
    };
    let rests: [Vec<A11yNode>; 3] = [Vec::new(), old[2..].to_vec(), blocks("r")];
    // Each path and the children its containers have: the list (3 items),
    // its last item (marker, paragraph, quote), the quote (4), the nested
    // list (2).
    let paths: &[&[usize]] = &[&[3], &[2, 3], &[2, 2, 4], &[2, 2, 3, 2]];
    let mut checked = 0;
    for path in paths {
        let depth = path.len();
        // Every keep at the deepest level, the containers above kept to the
        // path; afters of each kind.
        for keep in 0..=path[depth - 1] {
            for (a, after) in [
                Vec::new(),
                vec![item(9, "n")],
                vec![item(8, "m"), item(9, "n")],
                blocks("z"),
            ]
            .into_iter()
            .enumerate()
            {
                for rest in &rests {
                    let levels: Vec<Level> = (0..depth)
                        .map(|i| Level {
                            keep: if i + 1 == depth { keep } else { path[i] },
                            after: if i + 1 == depth || a % 2 == 0 {
                                after.clone()
                            } else {
                                Vec::new()
                            },
                        })
                        .collect();
                    let want = encode(&spliced(&old, 1, &levels, rest));
                    let mut plan = whole.clone();
                    assert!(plan.splice(1, &levels, rest), "{path:?} keep {keep}");
                    assert_eq!(plan, want, "{path:?} keep {keep} after {a}");
                    checked += 1;
                }
            }
        }
    }
    assert!(checked > 100, "{checked}");
    // Spliced again: the plan of the tree spliced twice.
    let levels = [Level {
        keep: 2,
        after: vec![item(3, "t"), item(4, "u")],
    }];
    let once = spliced(&old, 1, &levels, &[]);
    let mut plan = whole.clone();
    assert!(plan.splice(1, &levels, &[]));
    let again = [Level {
        keep: 3,
        after: vec![item(4, "v")],
    }];
    assert!(plan.splice(1, &again, &old[3..]));
    assert_eq!(plan, encode(&spliced(&once, 1, &again, &old[3..])));
    // No such path: a formula, a child past the end, keeping more than a
    // container has. The plan is left as it was.
    for (top, levels) in [
        (2, vec![Level::default()]),
        (4, vec![Level::default()]),
        (
            1,
            vec![Level {
                keep: 4,
                after: Vec::new(),
            }],
        ),
        (
            1,
            vec![
                Level {
                    keep: 5,
                    ..Level::default()
                },
                Level::default(),
            ],
        ),
        (
            0,
            vec![Level {
                keep: 2,
                ..Level::default()
            }],
        ),
    ] {
        let mut plan = whole.clone();
        assert!(!plan.splice(top, &levels, &[]), "{top} {levels:?}");
        assert_eq!(plan, whole);
    }
}
