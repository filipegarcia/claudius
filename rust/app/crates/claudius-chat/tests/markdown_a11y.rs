//! U22f: the transcript's markdown as accessibility nodes
//! (`claudius_chat::markdown_a11y`), the pure part: GPUI's headless windows
//! build no accessibility tree, so what a block pushes is asserted here, on
//! the tree ([`markdown_a11y`], goldens) and on the AccessKit nodes made
//! from it ([`encode`]).
//!
//! - `fixtures/markdown_a11y_every_kind.txt`: a handwritten document with
//!   every block kind, nested lists and a link inside a list item.
//! - `fixtures/markdown_a11y_fixture_messages.txt`: every text block of the
//!   fixture transcripts ([`fixture::logs`]), as the rows show it.
//!
//! `UPDATE_GOLDEN=1 cargo test -p claudius-chat --test markdown_a11y`
//! rewrites both; read the diff.

use std::path::PathBuf;
use std::sync::Arc;

use claudius_chat::inline_code::InlineLinkBase;
use claudius_chat::markdown::{A11yCache, A11yStats, Shown};
use claudius_chat::markdown_a11y::{
    A11yNode, Kind, Plan, blocks, code_name, dump, encode, markdown_a11y, parse, plain, split,
    split_linked,
};
use claudius_chat::rows::{AssistantBlock, Row, UserSegment, ViewOptions, rows};
use claudius_chat::{fixture, script};
use gpui_kit::accesskit::{Action, NodeId, Rect, Role, Toggled};

/// Every block kind `markdown-rs` makes with the transcript's options, with
/// nested lists, a link inside a list item, a link reference, a task list,
/// a table with a link in a cell, both kinds of math and an image.
const EVERY_KIND: &str = r#"# Release notes

Plain text with *emphasis*, **strong**, ~~deleted~~ and `inline code`, a
soft break, a hard break\
and a [link to the docs](https://example.com/docs "Docs") in the middle.

## Lists

- First, with a [link in an item](https://example.com/item)
- Second
  1. Nested one
  2. Nested two
     - Deep
- Third

3. Starts at three
4. Then four

* [x] Done task
* [ ] Open task

+ A spread item

  with a second paragraph
+ Its tight sibling

### Code

```rust
fn main() {}
```

    indented code

> A quote with a paragraph.
>
> - and a list

| Name | Value |
| ---- | ----- |
| one  | [1](https://example.com/1) |
| two  | 2 |

Inline math $$x^2$$ and a price of $5 and $10.

$$
\frac{1}{2}
$$

```math
e^{i\pi}
```

![A diagram](diagram.png)

A [reference link][ref], an [undefined one][nope] and a footnote[^1].

[ref]: https://example.com/ref

[^1]: The note.

###### Deep heading with a [link](https://example.com/h)

---

<div>raw html stays text</div>

https://example.com/autolink
"#;

fn golden(name: &str, got: &str) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name);
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::write(&path, got).expect("the golden is written");
        return;
    }
    let want = std::fs::read_to_string(&path).unwrap_or_default();
    if want != got {
        let at = want
            .lines()
            .zip(got.lines())
            .position(|(a, b)| a != b)
            .unwrap_or_else(|| want.lines().count().min(got.lines().count()));
        panic!(
            "{name} differs at line {}:\n  want: {:?}\n  got:  {:?}\n(UPDATE_GOLDEN=1 rewrites it)",
            at + 1,
            want.lines().nth(at),
            got.lines().nth(at),
        );
    }
}

#[test]
fn every_block_kind_maps_to_its_nodes() {
    golden(
        "markdown_a11y_every_kind.txt",
        &dump(&blocks(EVERY_KIND, true)),
    );
}

#[test]
fn the_fixture_messages_map_to_their_nodes() {
    let mut out = String::new();
    let mut texts = 0;
    for (id, log) in fixture::logs() {
        // The synthetic history and the 6 KB reply repeat one paragraph.
        if id == "synthetic" || id == "long" {
            continue;
        }
        let state = fixture::replay(&id, &log);
        for row in rows(&state, &ViewOptions::default()).rows {
            let mut section = |who: &str, at: String, nodes: Vec<A11yNode>| {
                texts += 1;
                out.push_str(&format!("== {id} / {who} {at}\n{}", dump(&nodes)));
            };
            match row {
                Row::User(u) => {
                    for (n, seg) in u.body.iter().enumerate() {
                        match seg {
                            UserSegment::Markdown {
                                text,
                                too_deep: false,
                                ..
                            } => section("user", format!("segment {n}"), blocks(text, false)),
                            UserSegment::Markdown { text, .. } => section(
                                "user",
                                format!("segment {n} (too deep)"),
                                plain(text, Some(claudius_chat::markdown::TOO_DEEP_NOTE)),
                            ),
                            UserSegment::Plain { text } => {
                                section("user", format!("segment {n} (plain)"), plain(text, None))
                            }
                            _ => {}
                        }
                    }
                }
                Row::Assistant(m) => {
                    for b in &m.blocks {
                        if let AssistantBlock::Text {
                            index,
                            text,
                            too_deep,
                            math,
                            ..
                        } = b
                        {
                            let nodes = if *too_deep {
                                plain(text, Some(claudius_chat::markdown::TOO_DEEP_NOTE))
                            } else {
                                blocks(text, *math)
                            };
                            section("assistant", format!("block {index}"), nodes);
                        }
                    }
                }
                _ => {}
            }
        }
    }
    assert!(texts > 30, "the fixtures have text blocks: {texts}");
    golden("markdown_a11y_fixture_messages.txt", &out);
}

fn one(markdown: &str, math: bool) -> A11yNode {
    let mut nodes = blocks(markdown, math);
    assert_eq!(nodes.len(), 1, "{markdown:?}: {}", dump(&nodes));
    nodes.remove(0)
}

#[test]
fn a_heading_is_named_by_its_text_at_its_level() {
    for (level, md) in [(1, "# One"), (2, "## Two"), (6, "###### Six")] {
        let h = one(md, true);
        assert_eq!(h.kind, Kind::Heading { level });
        assert_eq!(h.text, md.trim_start_matches('#').trim());
        // Only text: no runs under it.
        assert!(h.children.is_empty());
    }
    // A link in a heading is a node under it.
    let h = one("## See [docs](https://d.example)", true);
    assert_eq!(h.text, "See docs");
    assert_eq!(
        h.children.iter().map(|c| &c.kind).collect::<Vec<_>>(),
        [
            &Kind::Text,
            &Kind::Link {
                url: "https://d.example".into()
            }
        ]
    );
}

#[test]
fn a_paragraph_has_its_whole_text_and_its_runs() {
    let p = one("One *two* **three** `four`\nfive", true);
    assert_eq!(p.kind, Kind::Paragraph);
    // The marks have no nodes, and a soft break is a space.
    assert_eq!(p.text, "One two three four five");
    assert_eq!(p.children.len(), 1);
    assert_eq!(
        (&p.children[0].kind, p.children[0].text.as_str()),
        (&Kind::Text, "One two three four five")
    );
    // A hard break is a line break; runs of spaces fold.
    assert_eq!(one("a\\\nb   c", true).text, "a\nb c");
}

#[test]
fn a_link_is_its_text_and_target_between_the_text_runs() {
    let p = one("Read [the *docs*](https://d.example/x?y=1) now.", true);
    assert_eq!(p.text, "Read the docs now.");
    let kinds: Vec<(&Kind, &str)> = p.children.iter().map(|c| (&c.kind, &*c.text)).collect();
    assert_eq!(
        kinds,
        [
            (&Kind::Text, "Read "),
            (
                &Kind::Link {
                    url: "https://d.example/x?y=1".into()
                },
                "the docs"
            ),
            (&Kind::Text, " now."),
        ]
    );
    // An autolink literal (GFM) is a link named by its URL.
    let p = one("https://example.com/a", true);
    assert_eq!(
        p.children[0].kind,
        Kind::Link {
            url: "https://example.com/a".into()
        }
    );
    // A reference resolves through its definition (the first one); without
    // one it is text, and no link.
    let nodes = blocks(
        "[a][r] and [b][missing]\n\n[r]: https://one.example\n[r]: https://two.example",
        true,
    );
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0].text, "a and [b][missing]");
    assert_eq!(
        nodes[0].children[0].kind,
        Kind::Link {
            url: "https://one.example".into()
        }
    );
    assert_eq!(
        (&nodes[0].children[1].kind, &*nodes[0].children[1].text),
        (&Kind::Text, " and [b][missing]")
    );
}

#[test]
fn lists_have_markers_items_nesting_and_task_states() {
    let l = one("- a\n- b\n  1. c\n  2. d", true);
    assert_eq!(
        l.kind,
        Kind::List {
            ordered: false,
            start: 1
        }
    );
    assert_eq!(l.children.len(), 2);
    let b = &l.children[1];
    assert_eq!(b.kind, Kind::ListItem);
    // The bullet, the tight item's text (no paragraph), the nested list.
    assert_eq!(
        (&b.children[0].kind, &*b.children[0].text),
        (&Kind::Marker, "\u{2022}")
    );
    assert_eq!(
        (&b.children[1].kind, &*b.children[1].text),
        (&Kind::Text, "b")
    );
    let nested = &b.children[2];
    assert_eq!(
        nested.kind,
        Kind::List {
            ordered: true,
            start: 1
        }
    );
    assert_eq!(nested.children[1].children[0].text, "2.");

    // `start` is kept (`Markdown.tsx:343-353`), and the markers count on.
    let l = one("7. x\n8. y", true);
    assert_eq!(
        l.kind,
        Kind::List {
            ordered: true,
            start: 7
        }
    );
    let marks: Vec<&str> = l.children.iter().map(|i| &*i.children[0].text).collect();
    assert_eq!(marks, ["7.", "8."]);

    // A task's checkbox follows the marker.
    let l = one("- [x] done\n- [ ] open", true);
    let boxes: Vec<&Kind> = l.children.iter().map(|i| &i.children[1].kind).collect();
    assert_eq!(
        boxes,
        [
            &Kind::CheckBox { checked: true },
            &Kind::CheckBox { checked: false }
        ]
    );
    assert_eq!(l.children[0].children[2].text, "done");

    // A loose list keeps its paragraphs, in every item (a blank line
    // inside one item, or between two).
    let kinds = |l: &A11yNode, i: usize| -> Vec<Kind> {
        l.children[i]
            .children
            .iter()
            .map(|c| c.kind.clone())
            .collect()
    };
    let l = one("- a\n\n  b\n- c", true);
    assert_eq!(
        kinds(&l, 0),
        [Kind::Marker, Kind::Paragraph, Kind::Paragraph]
    );
    assert_eq!(kinds(&l, 1), [Kind::Marker, Kind::Paragraph]);
    let l = one("- a\n\n- c", true);
    assert_eq!(kinds(&l, 0), [Kind::Marker, Kind::Paragraph]);
    assert_eq!(kinds(&l, 1), [Kind::Marker, Kind::Paragraph]);

    // A link inside an item is a node under the item.
    let l = one("- see [x](https://x.example)", true);
    assert_eq!(
        l.children[0].children[2].kind,
        Kind::Link {
            url: "https://x.example".into()
        }
    );
}

#[test]
fn a_code_block_has_its_language_and_code() {
    let c = one("```rust\nfn main() {}\n```", true);
    assert_eq!(
        c.kind,
        Kind::Code {
            lang: Some("rust".into())
        }
    );
    assert_eq!(c.text, "fn main() {}");
    assert_eq!(
        (&c.children[0].kind, &*c.children[0].text),
        (&Kind::Text, "fn main() {}")
    );
    assert_eq!(one("```\nx\n```", true).kind, Kind::Code { lang: None });
    assert_eq!(one("    indented", true).kind, Kind::Code { lang: None });
    assert_eq!(code_name(Some("rust")), "Code, rust");
    assert_eq!(code_name(None), "Code");
}

#[test]
fn quotes_tables_rules_and_images_have_their_nodes() {
    let q = one("> a\n>\n> b", true);
    assert_eq!(q.kind, Kind::Quote);
    assert_eq!(q.children.len(), 2);
    assert_eq!(q.children[1].text, "b");

    let t = one(
        "| A | B |\n|---|---|\n| 1 | [2](https://t.example) |\n| 3 | 4 |",
        true,
    );
    assert_eq!(
        t.kind,
        Kind::Table {
            rows: 3,
            columns: 2
        }
    );
    assert!(t.children.iter().all(|r| r.kind == Kind::Row));
    let cells = |r: usize| -> Vec<(&Kind, &str)> {
        t.children[r]
            .children
            .iter()
            .map(|c| (&c.kind, &*c.text))
            .collect()
    };
    assert_eq!(
        cells(0),
        [(&Kind::ColumnHeader, "A"), (&Kind::ColumnHeader, "B")]
    );
    assert_eq!(cells(1), [(&Kind::Cell, "1"), (&Kind::Cell, "2")]);
    // The cell's link is a node under it.
    assert_eq!(
        t.children[1].children[1].children[0].kind,
        Kind::Link {
            url: "https://t.example".into()
        }
    );

    let nodes = blocks("a\n\n---\n\nb", true);
    assert_eq!(nodes[1].kind, Kind::Rule);

    let p = one("See ![the alt](pic.png) here", true);
    assert_eq!(p.text, "See the alt here");
    assert_eq!(
        (&p.children[1].kind, &*p.children[1].text),
        (&Kind::Image, "the alt")
    );
}

#[test]
fn math_is_a_node_only_where_the_view_typesets_it() {
    // `$$…$$` in a line, a `$$` block and a `math` fence, with math on.
    let p = one("So $$x^2$$ holds", true);
    assert_eq!(p.text, "So x^2 holds");
    assert_eq!(
        (&p.children[1].kind, &*p.children[1].text),
        (&Kind::Math { display: false }, "x^2")
    );
    let m = one("$$\n\\frac12\n$$", true);
    assert_eq!(
        (&m.kind, &*m.text),
        (&Kind::Math { display: true }, "\\frac12")
    );
    let m = one("```math\ne^x\n```", true);
    assert_eq!((&m.kind, &*m.text), (&Kind::Math { display: true }, "e^x"));

    // A single dollar is never math: its literal source, and what it holds
    // is prose (gpui-base's fallback).
    let p = one("costs $5 and $10 today", true);
    assert_eq!(p.text, "costs $5 and $10 today");
    assert_eq!(p.children.len(), 1);
    let p = one("a $*b* [c](https://c.example)$ d", true);
    assert_eq!(p.text, "a $b c$ d");
    assert_eq!(
        p.children[1].kind,
        Kind::Link {
            url: "https://c.example".into()
        }
    );

    // A span whose markup parses to plain text keeps its literal source
    // (the escape stays as typed).
    let p = one("x $a \\& b$ y", true);
    assert_eq!(p.text, "x $a \\& b$ y");

    // With math off (a prompt, a text past the dollar-run cap) nothing is:
    // the inline source stays, a `$$` block and a `math` fence are code.
    let p = one("So $$x^2$$ holds", false);
    assert_eq!(p.text, "So $$x^2$$ holds");
    assert_eq!(p.children.len(), 1);
    assert_eq!(
        one("$$\n\\frac12\n$$", false).kind,
        Kind::Code { lang: None }
    );
    assert_eq!(
        one("```math\ne^x\n```", false).kind,
        Kind::Code {
            lang: Some("math".into())
        }
    );
}

#[test]
fn footnotes_definitions_and_plain_blocks() {
    // A definition draws nothing; a footnote is "[id]: …" as gpui-base
    // draws it, and its reference "[id]".
    let nodes = blocks("x[^n]\n\n[^n]: the *note*\n\n[r]: https://r.example", true);
    assert_eq!(nodes.len(), 2, "{}", dump(&nodes));
    assert_eq!(nodes[0].text, "x[n]");
    assert_eq!(
        (&nodes[1].kind, &*nodes[1].text),
        (&Kind::Paragraph, "[n]: the note")
    );
    assert_eq!(nodes[1].children.len(), 1);

    // Raw HTML is off in the transcript: text, and markdown inside a tag
    // is still markdown.
    let p = one("<b>bold</b> text", true);
    assert_eq!(p.text, "<b>bold</b> text");
    let nodes = blocks("<div>\n*not raw*\n</div>", true);
    assert_eq!(nodes.len(), 1, "{}", dump(&nodes));
    assert_eq!(nodes[0].text, "<div> not raw </div>");

    // The plain fallback: the text, then the note; blank ones are left out.
    let nodes = plain("- - - deep", Some("the note"));
    let texts: Vec<(&Kind, &str)> = nodes.iter().map(|n| (&n.kind, &*n.text)).collect();
    assert_eq!(
        texts,
        [
            (&Kind::Paragraph, "- - - deep"),
            (&Kind::Paragraph, "the note")
        ]
    );
    assert_eq!(plain("only", None).len(), 1);
    assert!(plain("  \n", None).is_empty());
    assert!(blocks("", true).is_empty());

    // `markdown_a11y` over a parsed root is what `blocks` gives.
    let root = parse(EVERY_KIND).expect("markdown-rs parses");
    assert_eq!(
        markdown_a11y(&root, EVERY_KIND, true),
        blocks(EVERY_KIND, true)
    );
}

/// The nodes `markdown-rs` never makes with the transcript's options (raw
/// HTML, front matter and MDX are off, and a reference without its
/// definition is already text), built by hand: the mapping is total over
/// the AST.
#[test]
fn nodes_the_parser_never_makes_still_map() {
    use markdown::mdast as md;
    let text = |v: &str| {
        md::Node::Text(md::Text {
            value: v.into(),
            position: None,
        })
    };
    let para = |children| {
        md::Node::Paragraph(md::Paragraph {
            children,
            position: None,
        })
    };
    let link_ref = |label: &str, identifier: &str| {
        md::Node::LinkReference(md::LinkReference {
            children: vec![text(label)],
            position: None,
            reference_kind: md::ReferenceKind::Full,
            identifier: identifier.into(),
            label: None,
        })
    };
    let image_ref = |alt: &str, identifier: &str| {
        md::Node::ImageReference(md::ImageReference {
            position: None,
            alt: alt.into(),
            reference_kind: md::ReferenceKind::Full,
            identifier: identifier.into(),
            label: None,
        })
    };
    let root = md::Node::Root(md::Root {
        position: None,
        children: vec![
            md::Node::Yaml(md::Yaml {
                value: "a: 1".into(),
                position: None,
            }),
            md::Node::Toml(md::Toml {
                value: "a = 1".into(),
                position: None,
            }),
            md::Node::Html(md::Html {
                value: "<hr>".into(),
                position: None,
            }),
            md::Node::MdxFlowExpression(md::MdxFlowExpression {
                value: "1 + 1".into(),
                position: None,
                stops: vec![],
            }),
            md::Node::ListItem(md::ListItem {
                children: vec![para(vec![text("stray")])],
                position: None,
                spread: false,
                checked: None,
            }),
            md::Node::TableCell(md::TableCell {
                children: vec![text("cell")],
                position: None,
            }),
            para(vec![
                link_ref("undefined", "nope"),
                image_ref("no picture", "nope"),
                link_ref(" defined", "yes"),
                image_ref("picture", "yes"),
                md::Node::MdxTextExpression(md::MdxTextExpression {
                    value: "{x}".into(),
                    position: None,
                    stops: vec![],
                }),
                md::Node::Html(md::Html {
                    value: "<b>".into(),
                    position: None,
                }),
                // No position, so no source to claim it from: its TeX.
                md::Node::InlineMath(md::InlineMath {
                    value: "y".into(),
                    position: None,
                }),
            ]),
            md::Node::Definition(md::Definition {
                position: None,
                url: "https://yes.example".into(),
                title: None,
                identifier: "yes".into(),
                label: None,
            }),
            text("bare text"),
        ],
    });
    assert_eq!(
        dump(&markdown_a11y(&root, "", true)),
        "code lang=yaml \"a: 1\"
  text ^
code lang=toml \"a = 1\"
  text ^
paragraph \"<hr>\"
  text ^
code \"1 + 1\"
  text ^
item
  marker \"\u{2022}\"
  text \"stray\"
paragraph \"cell\"
  text ^
paragraph \"undefined definedpicture{x}<b>y\"
  text \"undefined\"
  link <https://yes.example> \" defined\"
  image \"picture\"
  text \"{x}<b>y\"
paragraph \"bare text\"
  text ^
"
    );
}

/// The plan's nodes with fake ids (node `i` is id `100 + i`), by id.
fn realized(plan: &Plan) -> Vec<(NodeId, gpui_kit::accesskit::Node)> {
    let ids: Vec<NodeId> = (0..plan.len()).map(|i| NodeId(100 + i as u64)).collect();
    plan.realize(&ids, &[], None)
}

fn find(plan: &Plan, role: Role) -> Vec<&gpui_kit::accesskit::Node> {
    plan.nodes().iter().filter(|n| n.role() == role).collect()
}

#[test]
fn each_node_kind_becomes_its_accesskit_node() {
    let plan = encode(&blocks(EVERY_KIND, true));

    let headings = find(&plan, Role::Heading);
    assert_eq!(
        headings
            .iter()
            .map(|h| (h.label().unwrap(), h.level().unwrap()))
            .collect::<Vec<_>>(),
        [
            ("Release notes", 1),
            ("Lists", 2),
            ("Code", 3),
            ("Deep heading with a link", 6)
        ]
    );
    assert!(headings.iter().all(|h| h.value().is_none()));

    // A paragraph and a text run carry their text as the value, no label.
    let paragraphs = find(&plan, Role::Paragraph);
    assert!(
        paragraphs[0]
            .value()
            .unwrap()
            .starts_with("Plain text with emphasis")
    );
    assert!(
        paragraphs
            .iter()
            .all(|p| p.label().is_none() && p.value().is_some())
    );
    let texts = find(&plan, Role::Label);
    assert!(
        texts
            .iter()
            .all(|t| t.label().is_none() && t.value().is_some())
    );
    assert!(texts.iter().any(|t| t.value() == Some(" in the middle.")));

    // A link: its text, its URL, and Click.
    let links = find(&plan, Role::Link);
    assert_eq!(links[0].label(), Some("link to the docs"));
    assert_eq!(links[0].url(), Some("https://example.com/docs"));
    assert!(links.iter().all(|l| l.supports_action(Action::Click)));
    assert!(links.iter().all(|l| l.value().is_none()));
    assert_eq!(links.len(), plan.links().len());
    for (i, url) in plan.links() {
        assert_eq!(plan.nodes()[*i].role(), Role::Link);
        assert_eq!(plan.nodes()[*i].url(), Some(url.as_ref()));
    }
    // Nothing else is clickable.
    assert_eq!(
        plan.nodes()
            .iter()
            .filter(|n| n.supports_action(Action::Click))
            .count(),
        links.len()
    );

    // Lists: the set's size on the list and its items, each item's place.
    let lists = find(&plan, Role::List);
    assert_eq!(
        lists
            .iter()
            .map(|l| l.size_of_set().unwrap())
            .collect::<Vec<_>>(),
        [3, 2, 1, 2, 2, 2, 1]
    );
    let items = find(&plan, Role::ListItem);
    assert_eq!(
        items
            .iter()
            .take(3)
            .map(|i| (i.position_in_set().unwrap(), i.size_of_set().unwrap()))
            .collect::<Vec<_>>(),
        [(1, 3), (2, 3), (1, 2)]
    );
    let markers = find(&plan, Role::ListMarker);
    assert_eq!(markers[0].value(), Some("\u{2022}"));
    assert!(markers.iter().any(|m| m.value() == Some("3.")));
    assert!(markers.iter().any(|m| m.value() == Some("4.")));

    // Tasks: disabled checkboxes, checked or not.
    let boxes = find(&plan, Role::CheckBox);
    assert_eq!(
        boxes
            .iter()
            .map(|b| b.toggled().unwrap())
            .collect::<Vec<_>>(),
        [Toggled::True, Toggled::False]
    );
    assert!(boxes.iter().all(|b| b.is_disabled()));
    assert!(
        find(&plan, Role::Paragraph)
            .iter()
            .all(|p| !p.is_disabled())
    );

    // Code: "Code, <lang>" or "Code", the code as the value.
    let code = find(&plan, Role::Code);
    assert_eq!(
        code.iter()
            .map(|c| (c.label().unwrap(), c.value().unwrap()))
            .collect::<Vec<_>>(),
        [("Code, rust", "fn main() {}"), ("Code", "indented code")]
    );

    assert_eq!(find(&plan, Role::Blockquote).len(), 1);
    assert_eq!(find(&plan, Role::Splitter).len(), 1);
    let images = find(&plan, Role::Image);
    assert_eq!(images[0].label(), Some("A diagram"));

    // The table: counts, and each row's and cell's indices.
    let table = find(&plan, Role::Table)[0];
    assert_eq!(
        (table.row_count(), table.column_count()),
        (Some(3), Some(2))
    );
    assert_eq!(
        find(&plan, Role::Row)
            .iter()
            .map(|r| r.row_index().unwrap())
            .collect::<Vec<_>>(),
        [0, 1, 2]
    );
    assert_eq!(
        find(&plan, Role::ColumnHeader)
            .iter()
            .map(|c| (
                c.label().unwrap(),
                c.row_index().unwrap(),
                c.column_index().unwrap()
            ))
            .collect::<Vec<_>>(),
        [("Name", 0, 0), ("Value", 0, 1)]
    );
    assert_eq!(
        find(&plan, Role::Cell)
            .iter()
            .map(|c| (
                c.label().unwrap(),
                c.row_index().unwrap(),
                c.column_index().unwrap()
            ))
            .collect::<Vec<_>>(),
        [("one", 1, 0), ("1", 1, 1), ("two", 2, 0), ("2", 2, 1)]
    );
    // A cell's link has no indices of its own.
    assert!(
        links
            .iter()
            .all(|l| l.row_index().is_none() && l.column_index().is_none())
    );

    // No formula node: the math plugin draws those (U05l); the TeX stays
    // in the paragraph's value.
    assert!(find(&plan, Role::Math).is_empty());
    assert!(
        paragraphs
            .iter()
            .any(|p| p.value().unwrap().starts_with("Inline math x^2 and"))
    );
}

#[test]
fn the_pushed_nodes_are_one_tree_under_the_block() {
    let nodes = blocks(EVERY_KIND, true);
    let plan = encode(&nodes);
    assert!(!plan.is_empty());
    let pushed = realized(&plan);
    assert_eq!(pushed.len(), plan.len());
    // The block keeps the nodes its elements drew, then its top-level
    // nodes: one per top-level block that isn't a formula.
    let ids: Vec<NodeId> = pushed.iter().map(|(id, _)| *id).collect();
    let drawn = [NodeId(7), NodeId(8)];
    let top = plan.block_children(&drawn, &ids);
    assert_eq!(&top[..2], &drawn);
    let formulas = nodes
        .iter()
        .filter(|n| matches!(n.kind, Kind::Math { .. }))
        .count();
    assert_eq!(formulas, 2);
    assert_eq!(top.len() - 2, nodes.len() - formulas);
    assert_eq!(top[2], NodeId(100), "the first heading");
    // Every pushed node has exactly one parent: the block or another node.
    let mut parents = vec![0usize; plan.len()];
    for id in &top[2..] {
        parents[(id.0 - 100) as usize] += 1;
    }
    for (_, node) in &pushed {
        for child in node.children() {
            parents[(child.0 - 100) as usize] += 1;
        }
    }
    assert!(parents.iter().all(|&n| n == 1), "{parents:?}");
    // In document order: a child comes after its parent.
    for (id, node) in &pushed {
        assert!(node.children().iter().all(|c| c.0 > id.0));
    }
    // A paragraph's children are its runs, in order.
    let (_, first_paragraph) = pushed
        .iter()
        .find(|(_, n)| n.role() == Role::Paragraph)
        .unwrap();
    let roles: Vec<Role> = first_paragraph
        .children()
        .iter()
        .map(|c| pushed[(c.0 - 100) as usize].1.role())
        .collect();
    assert_eq!(roles, [Role::Label, Role::Link, Role::Label]);
    assert_eq!(plan.children(plan.top()[0]), Vec::<usize>::new());

    // The links' ids are their nodes'.
    let clicks = plan.clicks(&ids);
    assert_eq!(clicks.len(), plan.links().len());
    for (id, url) in &clicks {
        let node = &pushed[(id.0 - 100) as usize].1;
        assert_eq!((node.role(), node.url()), (Role::Link, Some(url.as_ref())));
    }

    // Every node takes the block's bounds, when it has them.
    assert!(pushed.iter().all(|(_, n)| n.bounds().is_none()));
    let b = Rect {
        x0: 1.,
        y0: 2.,
        x1: 3.,
        y1: 4.,
    };
    assert!(
        plan.realize(&ids, &[], Some(b))
            .iter()
            .all(|(_, n)| n.bounds() == Some(b))
    );

    // An empty text pushes nothing.
    let empty = encode(&[]);
    assert!(empty.is_empty() && empty.top().is_empty());
    assert_eq!(empty.block_children(&drawn, &[]), drawn);
}

#[test]
fn formulas_are_spliced_into_reading_order_when_drawn_count_matches() {
    // Inline math inside a paragraph, display math between blocks, and
    // nested formulas (heading, blockquote).
    let md = "# Title $$a$$\n\nBefore $$b$$ after.\n\n$$\nc\n$$\n\n> Quote\n>\n> ```math\n> d\n> ```\n\nTail.";
    let plan = encode(&blocks(md, true));
    assert_eq!(plan.formulas(), 4);

    let ids: Vec<NodeId> = (0..plan.len()).map(|i| NodeId(100 + i as u64)).collect();
    let drawn = [NodeId(10), NodeId(11), NodeId(12), NodeId(13)];
    let pushed = plan.realize(&ids, &drawn, None);
    let top = plan.block_children(&drawn, &ids);

    // Top-level reading order: Heading, Paragraph, display math `c`, Quote, Paragraph("Tail.").
    assert_eq!(top.len(), 5);
    let node_by_id = |id: NodeId| {
        pushed
            .iter()
            .find(|(nid, _)| *nid == id)
            .map(|(_, n)| n)
            .expect("synthetic node")
    };
    assert_eq!(node_by_id(top[0]).role(), Role::Heading);
    assert_eq!(node_by_id(top[1]).role(), Role::Paragraph);
    assert_eq!(
        top[2],
        NodeId(12),
        "display math `c` between paragraph and quote"
    );
    assert_eq!(node_by_id(top[3]).role(), Role::Blockquote);
    assert_eq!(node_by_id(top[4]).value(), Some("Tail."));

    // Heading: [Label("Title "), drawn[0]].
    let heading_children = node_by_id(top[0]).children();
    assert_eq!(heading_children.len(), 2);
    assert_eq!(node_by_id(heading_children[0]).value(), Some("Title "));
    assert_eq!(heading_children[1], NodeId(10));

    // Paragraph: [Label("Before "), drawn[1], Label(" after.")].
    let para_children = node_by_id(top[1]).children();
    assert_eq!(para_children.len(), 3);
    assert_eq!(node_by_id(para_children[0]).value(), Some("Before "));
    assert_eq!(para_children[1], NodeId(11));
    assert_eq!(node_by_id(para_children[2]).value(), Some(" after."));

    // Quote: [Paragraph("Quote"), drawn[3]].
    let quote_children = node_by_id(top[3]).children();
    assert_eq!(quote_children.len(), 2);
    assert_eq!(node_by_id(quote_children[0]).value(), Some("Quote"));
    assert_eq!(quote_children[1], NodeId(13));

    // Every synthetic node AND every drawn formula has exactly one parent.
    let mut synth_parents = vec![0usize; plan.len()];
    let mut drawn_parents = vec![0usize; drawn.len()];
    let mut count_parent = |id: NodeId| {
        if let Some(d) = drawn.iter().position(|&x| x == id) {
            drawn_parents[d] += 1;
        } else {
            synth_parents[(id.0 - 100) as usize] += 1;
        }
    };
    for &id in &top {
        count_parent(id);
    }
    for (_, node) in &pushed {
        for &child in node.children() {
            count_parent(child);
        }
    }
    assert!(synth_parents.iter().all(|&n| n == 1), "{synth_parents:?}");
    assert!(drawn_parents.iter().all(|&n| n == 1), "{drawn_parents:?}");

    // Mismatched drawn count (e.g. a formula errored in RaTeX): safe fallback
    // keeps all drawn nodes ahead of top-level synthetic nodes without losing
    // or duplicating any id.
    let partial = [NodeId(10), NodeId(11)];
    let fallback_pushed = plan.realize(&ids, &partial, None);
    let fallback_top = plan.block_children(&partial, &ids);
    assert_eq!(&fallback_top[..2], &partial);
    for (_, node) in &fallback_pushed {
        assert!(node.children().iter().all(|c| !partial.contains(c)));
    }
}

#[test]
fn every_kind_splices_all_three_formulas_with_unique_parents() {
    let plan = encode(&blocks(EVERY_KIND, true));
    assert_eq!(plan.formulas(), 3);
    let ids: Vec<NodeId> = (0..plan.len()).map(|i| NodeId(100 + i as u64)).collect();
    let drawn = [NodeId(7), NodeId(8), NodeId(9)];
    let pushed = plan.realize(&ids, &drawn, None);
    let top = plan.block_children(&drawn, &ids);

    // Inline math `x^2` is inside its paragraph between its two text runs.
    let (_, math_para) = pushed
        .iter()
        .find(|(_, n)| {
            n.role() == Role::Paragraph
                && n.value()
                    .is_some_and(|v| v.starts_with("Inline math x^2 and"))
        })
        .expect("inline math paragraph");
    assert_eq!(math_para.children().len(), 3);
    assert_eq!(math_para.children()[1], NodeId(7));

    // The two display formulas follow that paragraph in top-level reading order.
    let para_pos = top
        .iter()
        .position(|&id| {
            pushed
                .iter()
                .find(|(nid, _)| *nid == id)
                .is_some_and(|(_, n)| n == math_para)
        })
        .expect("paragraph in top");
    assert_eq!(&top[para_pos + 1..para_pos + 3], &[NodeId(8), NodeId(9)]);

    // Every synthetic node and every drawn formula has exactly one parent.
    let mut synth_parents = vec![0usize; plan.len()];
    let mut drawn_parents = vec![0usize; drawn.len()];
    for &id in &top {
        if let Some(d) = drawn.iter().position(|&x| x == id) {
            drawn_parents[d] += 1;
        } else {
            synth_parents[(id.0 - 100) as usize] += 1;
        }
    }
    for (_, node) in &pushed {
        for &child in node.children() {
            if let Some(d) = drawn.iter().position(|&x| x == child) {
                drawn_parents[d] += 1;
            } else {
                synth_parents[(child.0 - 100) as usize] += 1;
            }
        }
    }
    assert!(synth_parents.iter().all(|&n| n == 1), "{synth_parents:?}");
    assert!(drawn_parents.iter().all(|&n| n == 1), "{drawn_parents:?}");
}

#[test]
fn table_indices_and_counts_handle_ragged_rows_and_multiple_tables() {
    // Ragged table: header has 2 columns, first body row has 1 cell, second has 3.
    let ragged = "| H1 | H2 |\n|---|---|\n| a |\n| b | c | d |";
    let plan = encode(&blocks(ragged, true));
    let table = find(&plan, Role::Table)[0];
    assert_eq!(
        (table.row_count(), table.column_count()),
        (Some(3), Some(3))
    );
    assert_eq!(
        find(&plan, Role::Row)
            .iter()
            .map(|r| (r.row_index(), r.column_index()))
            .collect::<Vec<_>>(),
        [(Some(0), None), (Some(1), None), (Some(2), None)]
    );
    assert_eq!(
        find(&plan, Role::ColumnHeader)
            .iter()
            .map(|c| (
                c.label().unwrap(),
                c.row_index(),
                c.column_index(),
                c.row_span(),
                c.column_span(),
            ))
            .collect::<Vec<_>>(),
        [
            ("H1", Some(0), Some(0), None, None),
            ("H2", Some(0), Some(1), None, None),
        ]
    );
    assert_eq!(
        find(&plan, Role::Cell)
            .iter()
            .map(|c| (
                c.label().unwrap(),
                c.row_index(),
                c.column_index(),
                c.row_span(),
                c.column_span(),
            ))
            .collect::<Vec<_>>(),
        [
            ("a", Some(1), Some(0), None, None),
            ("b", Some(2), Some(0), None, None),
            ("c", Some(2), Some(1), None, None),
            ("d", Some(2), Some(2), None, None),
        ]
    );

    // Header-only table followed by a second table: indices reset for the second table.
    let two_tables = "| X | Y |\n|---|---|\n\n| P |\n|---|\n| q |";
    let plan = encode(&blocks(two_tables, true));
    let tables = find(&plan, Role::Table);
    assert_eq!(tables.len(), 2);
    assert_eq!(
        (tables[0].row_count(), tables[0].column_count()),
        (Some(1), Some(2))
    );
    assert_eq!(
        (tables[1].row_count(), tables[1].column_count()),
        (Some(2), Some(1))
    );
    assert_eq!(
        find(&plan, Role::Row)
            .iter()
            .map(|r| r.row_index().unwrap())
            .collect::<Vec<_>>(),
        [0, 0, 1]
    );
    assert_eq!(
        find(&plan, Role::ColumnHeader)
            .iter()
            .map(|c| (
                c.label().unwrap(),
                c.row_index().unwrap(),
                c.column_index().unwrap(),
            ))
            .collect::<Vec<_>>(),
        [("X", 0, 0), ("Y", 0, 1), ("P", 0, 0)]
    );
    assert_eq!(
        find(&plan, Role::Cell)
            .iter()
            .map(|c| (
                c.label().unwrap(),
                c.row_index().unwrap(),
                c.column_index().unwrap(),
            ))
            .collect::<Vec<_>>(),
        [("q", 1, 0)]
    );
}

/// Texts that grow in the ways markdown makes hard to follow a delta at a
/// time (U22f2): a block that changes kind as lines come (a setext
/// heading, a table, a list turning loose), blocks that swallow what
/// follows (an open fence or `$$`, lazy lines), definitions that reach
/// back, line endings, and characters of every width.
const GROWING: &[&str] = &[
    "A paragraph\nthat continues\n===\n\nAnother\n---\n\nthen\n\n---\n\nend",
    "Intro line\n| a | b |\n| - | :-: |\n| 1 | 2 |\nloose row\n\nafter",
    "- one\n- two\nlazy\n\n- three\n\n  inner para\n  1. deep\n  2. deeper\n\nout\n\n2. not interrupting\n1. ordered\n3) paren\n- [ ] task\n- [x] done",
    "```rust\nfn a() {}\n````\nstill code\n`````\n\n~~~\ntilde\n~~~\n\n    indented\n    code\n\npara\n    lazy, not code\n\n```\nopen to the end\n\n# not a heading",
    "> quoted\nlazy\n> - item\n>   more\n\n> second\n>\n> > nested\n\nplain\n> 1. in a quote\n>\n>    loose",
    "Price $5 and $10, $$x^2$$ inline and $y$.\n\n$$\n\\frac{1}{2}\n$$\n\n```math\ne^x\n```\n\n- item $$z$$\n\n$$\nopen",
    "# Title\r\n\r\npara one  \r\nhard break\r\n\r\n- a\r\n- b\r\rlone cr\r\n\tindented by a tab\r\n\r\n    code\r\n",
    "Some *emph\nacross* lines, a [link](https://e.com \"t\"), <https://auto.link>, www.example.com, [unclosed and `code\nspans` &amp; caf\u{e9} \u{65e5}\u{672c} \u{1f600}.\n\n[undefined ref] and [^nofoot], ~~gone~~ and 3~5.",
    "# h1 #\n## h2\n###### h6\n####### seven\n***\n___\n* * *\n<div>html</div>\n\n<!-- comment -->\n\n#hashtag\n\n![alt](a.png) and ![ref][r]",
    "See [the docs][d] and a note[^n].\n\nMore text.\n\n[d]: https://example.com/d\n\n[^n]: The note.\n\nAfter [d] and [d][].",
    "\n\n   \n  para after spaces\n\n#",
    "Term\n\n1. one\n\n   ```\n   code in an item\n   ```\n2. two\n\n| x |\n|---|\n\n> quote\n---\n- a\n---",
    "Text.\n\n  - indented item\n\n          code in the item\n\n  - next\n\n   1. deep\n\n          code\n\n   > quoted\n   >     code in the quote\n\n\t- tabbed\n\n\t\tcode?\n\n  ```\n  fence\n    kept\n  ```",
];

/// `text` handed to an [`A11yCache`] block `step` characters at a time,
/// from its first `from` characters on: at every step the plan is the one
/// a whole build of the text so far makes. The cache's stats at the end.
fn stream_into_cache(text: &str, math: bool, step: usize, from: usize) -> A11yStats {
    let mut cuts: Vec<usize> = text.char_indices().map(|(i, _)| i).skip(1).collect();
    cuts.push(text.len());
    let mut cache = A11yCache::default();
    let mut at = from.min(cuts.len() - 1);
    loop {
        let so_far = &text[..cuts[at]];
        let shown: Arc<str> = Arc::from(so_far);
        let plan = cache.get("t:m:0", &shown, Shown::Markdown { math });
        assert_eq!(
            *plan,
            encode(&blocks(so_far, math)),
            "after {so_far:?} (math {math}, {step} at a time)\n{}",
            dump(&blocks(so_far, math))
        );
        if at == cuts.len() - 1 {
            return cache.stats();
        }
        at = (at + step).min(cuts.len() - 1);
    }
}

/// U22f2: a growing block's plan is extended, its open part parsed again,
/// and at every delta it is the plan a whole build makes: the same nodes,
/// names, roles, child lists, formula slots (spliced in reading order, as
/// U22f3 does) and link nodes, so VoiceOver reads the same tree. Deltas of
/// one character to many, from several starts.
#[test]
fn a_growing_texts_plan_is_a_whole_builds_at_every_delta() {
    for (n, text) in GROWING.iter().chain([&EVERY_KIND]).enumerate() {
        for math in [true, false] {
            for (step, from) in [(1, 0), (2, 1), (3, 0), (7, 2), (16, 5), (64, 0)] {
                let stats = stream_into_cache(text, math, step, from);
                // Built as it first shows, then only extended; but a text
                // with a definition is built whole once it has one.
                if !text.contains("]:") {
                    assert_eq!(stats.built, 1, "text {n}: {stats:?}");
                    assert!(stats.extended > 0, "text {n}: {stats:?}");
                }
            }
        }
    }
}

/// U22f2: every text block of the fixture transcripts, streamed a word at
/// a time as a reply streams, is at every delta a whole build's plan.
#[test]
fn the_fixture_messages_streamed_are_whole_builds_at_every_delta() {
    let mut texts = 0;
    for (id, log) in fixture::logs() {
        if id == "synthetic" {
            continue;
        }
        let state = fixture::replay(&id, &log);
        for row in rows(&state, &ViewOptions::default()).rows {
            let mut stream = |text: &str, math: bool| {
                texts += 1;
                let mut cache = A11yCache::default();
                let mut so_far = String::new();
                for word in script::word_chunks(text) {
                    so_far.push_str(&word);
                    let shown: Arc<str> = Arc::from(so_far.as_str());
                    let plan = cache.get("t:m:0", &shown, Shown::Markdown { math });
                    assert_eq!(*plan, encode(&blocks(&so_far, math)), "{id}: {so_far:?}");
                }
            };
            match row {
                Row::User(u) => {
                    for seg in &u.body {
                        if let UserSegment::Markdown {
                            text,
                            too_deep: false,
                            ..
                        } = seg
                        {
                            stream(text, false);
                        }
                    }
                }
                Row::Assistant(m) => {
                    for b in &m.blocks {
                        if let AssistantBlock::Text {
                            text,
                            too_deep: false,
                            math,
                            ..
                        } = b
                        {
                            stream(text, *math);
                        }
                    }
                }
                _ => {}
            }
        }
    }
    assert!(texts > 30, "the fixtures have text blocks: {texts}");
}

/// U22f2: the work a delta costs is bounded by the block it lands in, not
/// the reply: a 24 KB reply of 150 sections, streamed a word at a time,
/// is built once and then only extended, and no delta parses more than
/// about one block (the reply's longest is under 90 bytes), where a whole
/// build per delta parsed the whole text so far (12 KB on average).
#[test]
fn a_long_streaming_reply_parses_only_its_open_block_on_each_delta() {
    let section = |n: usize| {
        format!(
            "## Part {n}\n\nPart {n} says *why*, with a [link](https://example.com/{n}).\n\n\
             - first point\n- second point, with `code`\n\n\
             ```rust\nfn part_{n}() -> usize {{\n    {n}\n}}\n```\n\n"
        )
    };
    let reply: String = (0..150).map(section).collect();
    let mut cache = A11yCache::default();
    let (mut text, mut parsed, mut most, mut whole) = (String::new(), 0, 0, 0);
    let words = script::word_chunks(&reply);
    for word in &words {
        text.push_str(word);
        let shown: Arc<str> = Arc::from(text.as_str());
        cache.get("t:m:0", &shown, Shown::Markdown { math: true });
        let now = cache.stats().parsed;
        most = most.max(now - parsed);
        parsed = now;
        whole += text.len();
    }
    let stats = cache.stats();
    assert!(text.len() > 24_000, "{}", text.len());
    assert_eq!((stats.built, stats.extended), (1, words.len() - 1));
    assert!(most < 120, "a delta parsed {most} bytes");
    assert!(
        stats.parsed * 50 < whole,
        "{} bytes parsed in all, {whole} for a whole build per delta",
        stats.parsed
    );
    assert_eq!(
        *cache.plan("t:m:0").expect("the plan"),
        encode(&blocks(&text, true))
    );
}

/// U22f2: a definition reaches back (the reference before it becomes a
/// link as it comes), so once a text has one it is parsed whole on every
/// delta; until then it is extended.
#[test]
fn a_text_with_a_definition_is_parsed_whole() {
    let text = "See [the docs][d] first.\n\nThen more.\n\n[d]: https://example.com/d\n\nAnd after.";
    let mut cache = A11yCache::default();
    let mut so_far = String::new();
    let mut linked = None;
    for (n, word) in script::word_chunks(text).iter().enumerate() {
        so_far.push_str(word);
        let before = cache.stats();
        let plan = cache.get(
            "t:m:0",
            &Arc::from(so_far.as_str()),
            Shown::Markdown { math: false },
        );
        assert_eq!(*plan, encode(&blocks(&so_far, false)), "{so_far:?}");
        let after = cache.stats();
        let defined = so_far.contains("[d]: https://");
        if defined && linked.is_none() {
            // The first paragraph's reference is a link now.
            assert_eq!(plan.links().len(), 1, "{so_far:?}");
            linked = Some(n);
        }
        if n > 0 {
            let (built, extended) = (after.built - before.built, after.extended - before.extended);
            assert_eq!(
                (built, extended),
                if defined { (1, 0) } else { (0, 1) },
                "{so_far:?}"
            );
        }
    }
    assert!(linked.is_some());
}

/// U22f2: [`split`] tells the closed blocks from the open part, which
/// starts on the last top-level block's line, or earlier when that block
/// comes right after the one before or after a list.
#[test]
fn a_texts_open_part_is_its_last_block_from_its_line_start() {
    let check = |text: &str, closed: usize, open: usize, whole: bool| {
        let s = split(text, true);
        assert_eq!(s.nodes, blocks(text, true), "{text:?}");
        assert_eq!(
            (s.closed, s.open, s.whole),
            (closed, open, whole),
            "{text:?}"
        );
    };
    // A heading and a paragraph closed, the list open.
    check("# A\n\npara\n\n- x\n- y", 2, 11, false);
    // An indented paragraph: its line, not its first character.
    check("# A\n\n   para\nmore", 1, 5, false);
    check("# A\n\n   para", 1, 5, false);
    // Without a blank line before it, the block before is open too: a line
    // right after a paragraph's parses as one that would interrupt it.
    check("plain\n> 1.\n", 0, 0, false);
    check("# A\npara\n\n- x\n- y\n> q\n", 2, 10, false);
    // After a list, even past a blank line: the list closes on the next
    // block's first line, which changes how its second parses, and that
    // line may yet join it.
    check("1. a\n\n2", 0, 0, false);
    check("- a\n\np\n1.", 0, 0, false);
    check("# A\n\n- a\n\np\n1.", 1, 5, false);
    check("a\n \t \nb\n", 1, 6, false);
    // One block that changed kind: all of it is open.
    check("one\ntwo\n---", 0, 0, false);
    // A fence still open takes the rest of the text.
    check("a\n\n```\ncode\n\n# no", 1, 3, false);
    // Nothing but blank lines: all of it, nothing closed.
    check("", 0, 0, false);
    check("\n \n", 0, 0, false);
    // CRLF and lone CR line endings.
    check("a\r\n\r\nb", 1, 5, false);
    check("a\r\rb", 1, 3, false);
    // A formula block closes as any block does.
    check("$$\nx\n$$\n\nend", 1, 9, false);
    // Definitions reach across blocks: parsed whole. (A definition has
    // no node.)
    check("[x]: /u\n\ntext", 0, 9, true);
    check("a[^1]\n\n[^1]: note", 1, 7, true);
    // A `]:` that isn't a definition doesn't.
    check("`a[0]: b` and x]: y", 0, 0, false);
}

/// The lines markdown's block structure turns on: list markers of every
/// kind (empty, ordered from 1 or not, nested, tab-indented), quotes,
/// fences and tables in and out of containers, `$$`, setext underlines and
/// rules, headings, indented code, definitions, blank and whitespace-only
/// lines, and plain text.
const LINES: &[&str] = &[
    "",
    "",
    " ",
    "text",
    "more text",
    "- a",
    "* b",
    "+ c",
    "-",
    "1.",
    "1. one",
    "2. two",
    "3) three",
    "  - nested",
    "   1. deep",
    "    code",
    "\tcode",
    "> quote",
    ">",
    "> - q",
    "> > deep",
    "> 1.",
    "- > x",
    "```",
    "```rust",
    "~~~",
    "````",
    "$$",
    "$$x$$",
    "---",
    "===",
    "***",
    "# h",
    "## h ##",
    "#",
    "| a | b |",
    "|---|---|",
    "| - |",
    "a | b",
    "[x]: /u",
    "see [x]",
    "[^1]: note",
    "a[^1]",
    "<div>",
    "  text",
    "- [ ] task",
    "-  ",
    "1.  x",
    "*emph",
    "emph*",
    "`code",
    "line  ",
    "www.x.com",
    "$y$ and $$z$$",
    "- ```",
    "> ```",
    "  ```",
    "1. ```",
    "> | a |",
    "- | a |",
    "\t- tab",
    "-\ttab",
    "*",
    "* * *",
    "1)",
    "  >",
    "- # h",
    "> ---",
    "    - not a list",
    "10.",
    "  2.",
    "> $$",
    "\t",
];

/// `count` texts of up to `lines` [`LINES`] each, from `seed`: a fixed
/// xorshift, so a failure is the same on every run.
fn random_texts(mut seed: u64, count: usize, lines: usize) -> Vec<String> {
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    (0..count)
        .map(|_| {
            let n = 1 + (next() % lines as u64) as usize;
            let mut text = String::new();
            for i in 0..n {
                if i > 0 {
                    text.push_str(match next() % 16 {
                        0 | 1 => "\r\n",
                        2 => "\r",
                        _ => "\n",
                    });
                }
                text.push_str(LINES[(next() % LINES.len() as u64) as usize]);
            }
            text
        })
        .collect()
}

/// U22f2: random texts of those lines, grown a few characters at a time,
/// are whole builds at every delta. `A11Y_RANDOM_TEXTS=n` runs `n` of them
/// (the default keeps the test quick) and `A11Y_RANDOM_SEED` draws others.
#[test]
fn random_texts_grow_into_whole_builds() {
    let env = |name: &str, default: u64| {
        std::env::var(name)
            .ok()
            .and_then(|n| n.parse().ok())
            .unwrap_or(default)
    };
    let count = env("A11Y_RANDOM_TEXTS", 150) as usize;
    let seed = env("A11Y_RANDOM_SEED", 0x5eed_022f2);
    let mut skipped = 0;
    for (n, text) in random_texts(seed, count, 14).iter().enumerate() {
        // markdown-rs panics on some of them, whole (fewer since PR #267,
        // I45a; `parse` takes the panic as no tree, I45): no plan to
        // compare with, but the cache takes them as plain text, and no
        // panic gets out of it.
        let cuts = text.char_indices().map(|(i, _)| i).skip(1);
        if cuts
            .chain([text.len()])
            .any(|c| parse(&text[..c]).is_none())
        {
            let mut cache = A11yCache::default();
            for (c, _) in text.char_indices().skip(1) {
                cache.get(
                    "t:m:0",
                    &Arc::from(&text[..c]),
                    Shown::Markdown { math: true },
                );
            }
            skipped += 1;
            continue;
        }
        let math = n % 2 == 0;
        // A character at a time mostly: each delta starts from the open
        // part the one before left.
        let step = [1, 1, 1, 2, 3, 5][n % 6];
        let stats = stream_into_cache(text, math, step, n % 2);
        if !text.contains("]:") && text.len() > 1 {
            assert_eq!(stats.built, 1, "{text:?}: {stats:?}");
        }
    }
    assert!(skipped * 5 < count, "{skipped} of {count} panic the parser");
}

/// U22f2: markdown-rs panics on these texts, whole (1.0.0 with PR #267,
/// I45a: a link definition before an empty item, and a setext underline
/// that doesn't take); the cache takes each as one that didn't parse, its
/// source as a paragraph, parsed whole on each change, so neither a whole
/// build nor an open part panics.
#[test]
fn a_text_the_parser_panics_on_is_its_plain_text() {
    for text in ["[a]: b\n- \na\n=", "*emph\n-\n---\n  text\n-"] {
        // `parse` takes the panic as no tree (I45).
        assert!(parse(text).is_none());
        let s = split(text, true);
        assert_eq!(
            (s.nodes, s.closed, s.open, s.whole),
            (plain(text, None), 0, 0, true)
        );
        let mut cache = A11yCache::default();
        let mut so_far = String::new();
        for c in text.chars() {
            so_far.push(c);
            cache.get(
                "t:m:0",
                &Arc::from(so_far.as_str()),
                Shown::Markdown { math: true },
            );
        }
        assert_eq!(
            *cache.plan("t:m:0").expect("a plan"),
            encode(&plain(text, None))
        );
    }
}

/// U21p11: under a workspace, the inline code that reads as one of its
/// files is a link (`InlineCode`'s `<Link>`): named by its text, pointing at
/// the Files page at the line, described by the title; other code stays a
/// text run, and so does all of it without a workspace.
#[test]
fn an_inline_code_file_link_is_a_link_node_with_its_title() {
    let base = InlineLinkBase {
        workspace_id: "ws1".into(),
        cwd: "/repo".into(),
        agent_cwd: None,
    };
    let text =
        "It's covered in `README.md:84` \u{2014} run `npm run build` or *see `/elsewhere/a.ts`*.";
    let split = split_linked(text, true, Some(&base));
    let [p] = split.nodes.as_slice() else {
        panic!("{}", dump(&split.nodes))
    };
    assert_eq!(
        dump(&split.nodes),
        "paragraph \"It's covered in README.md:84 \u{2014} run npm run build or see /elsewhere/a.ts.\"\n\
         \x20 text \"It's covered in \"\n\
         \x20 link </ws1/files?path=README.md&line=84> \"README.md:84\" desc=\"Open in Files at line 84\"\n\
         \x20 text \" \u{2014} run npm run build or see /elsewhere/a.ts.\"\n"
    );
    assert_eq!(p.text, blocks(text, true)[0].text);
    // Without the workspace: no link, the nodes `blocks` makes.
    assert_eq!(split_linked(text, true, None).nodes, blocks(text, true));
    // In a heading, a list item and a link's text too, as the view claims
    // them there; with no line, "Open in Files".
    let nodes = split_linked("# `src/a.ts`\n\n- `b.rs#L3`", false, Some(&base)).nodes;
    assert_eq!(
        dump(&nodes),
        "heading 1 \"src/a.ts\"\n\
         \x20 link </ws1/files?path=src%2Fa.ts> ^ desc=\"Open in Files\"\n\
         list\n\
         \x20 item\n\
         \x20   marker \"\u{2022}\"\n\
         \x20   link </ws1/files?path=b.rs&line=3> \"b.rs#L3\" desc=\"Open in Files at line 3\"\n"
    );
    // The encoded node: a link with the URL, the name and the description;
    // its Click arrives as the URL.
    let plan = encode(&split.nodes);
    let link = find(&plan, Role::Link);
    assert_eq!(link.len(), 1);
    assert_eq!(link[0].label(), Some("README.md:84"));
    assert_eq!(link[0].description(), Some("Open in Files at line 84"));
    assert_eq!(link[0].url(), Some("/ws1/files?path=README.md&line=84"));
    assert_eq!(
        plan.links()[0].1.as_ref(),
        "/ws1/files?path=README.md&line=84"
    );
}

/// U21p11: the cache's markdown plans follow the links' base: a new base
/// (another workspace, a `cd`) builds them again with its links, the same
/// base keeps them, a plain text's plan stays.
#[test]
fn the_cached_plans_follow_the_links_base() {
    let base = |cwd: &str| InlineLinkBase {
        workspace_id: "ws1".into(),
        cwd: cwd.into(),
        agent_cwd: None,
    };
    let text: Arc<str> = Arc::from("See `src/a.ts:3`.");
    let mut cache = A11yCache::default();
    let unlinked = cache.get("t:a:0", &text, Shown::Markdown { math: false });
    assert!(unlinked.links().is_empty());
    cache.get_str("plain:x", "plain", Shown::TooDeep);
    cache.set_links(Some(&base("/repo")));
    assert!(cache.plan("t:a:0").is_none() && cache.plan("plain:x").is_some());
    let linked = cache.get("t:a:0", &text, Shown::Markdown { math: false });
    assert_eq!(
        linked.links()[0].1.as_ref(),
        "/ws1/files?path=src%2Fa.ts&line=3"
    );
    cache.set_links(Some(&base("/repo")));
    let again = cache.get("t:a:0", &text, Shown::Markdown { math: false });
    assert!(Arc::ptr_eq(&linked, &again));
    // A grown text extends with the links.
    let grown = cache.get(
        "t:a:0",
        &Arc::from("See `src/a.ts:3`.\n\nAnd `b.md`."),
        Shown::Markdown { math: false },
    );
    assert_eq!(grown.links().len(), 2);
    assert_eq!(cache.stats().extended, 1);
    // Under another root, an absolute path of the first is no file.
    cache.set_links(Some(&base("/other")));
    let abs = cache.get(
        "t:a:0",
        &Arc::from("`/repo/x.ts`"),
        Shown::Markdown { math: false },
    );
    assert!(abs.links().is_empty());
    cache.set_links(None);
    assert!(cache.plan("t:a:0").is_none());
}

/// Fences as a stream brings them (U22f2a): open to the end or closed by a
/// longer, indented or whitespace-trailed line, closing lines that aren't
/// (four spaces, an info string, the other marker, too short), the opening
/// fence's indent stripped from each line, tabs where markdown-rs counts
/// columns, info strings with escapes and references, `$$` and `math`
/// fences, CRLF and lone CR, a fence right after a paragraph, a list, a
/// quote, a heading or a table, fences inside containers, a byte order mark,
/// and texts where a fence holds what would otherwise be a definition.
const FENCES: &[&str] = &[
    "```rust\nfn a() {}\n",
    "```rust\nfn a() {}\n```\n\nafter *it*",
    "````\n```\nnot closed by three\n`````\nclosed by five\n\npara",
    "~~~\n```\n~~\n~~~~ x\n~~~ \t\n\nafter",
    "```\n   ```\nafter the three-space close",
    "```\n    ```\nstill open: four spaces are content",
    "```\n\t```\na tab before the sequence",
    "```\n \t```\n  \t~~~\n   \t```\nstill?",
    " ```\n x\n  y\n   z\n\tw\n \tv\n  ```\nend",
    "   ~~~ js meta\n   a\n  b\n c\nd\n    e\n\t f\n  \tg\n   ~~~\n",
    "  ```\n \t tab inside the strip\n",
    "  ```\n  \t tab past the strip\n   \tmore\n",
    "```js`\nnot a fence, inline code",
    "``` a&amp;b\\* meta here\ncode &amp; more",
    "``` math\ne^x\n```",
    "```math\n\\frac12\n",
    "~~~math\nx",
    "$$\n\\frac12\n$$\n\nafter",
    "$$ meta\nx\n$$$ \n",
    "$$$\nx\n$$\n$$$x\n$$$\nafter",
    "$$x$$\nnot a block",
    "$$ a $ b\nnot a block either",
    "```py\r\nprint(1)\r\n\r\n```\r\nafter\r\n",
    "~~~\rcode\r\r~~~\rafter",
    "```\r\ncr\r\rmixed\n\r\nend\r",
    "  ```\r\n  a\r   b\r\n\r\n",
    "para\n```\ncode\n```\npara two\n```\nopen at the end",
    "para\n```js`x\nnot a fence: the paragraph takes it",
    "para\n$$\nx\n$$\nafter",
    "- item\n```\ncode after a list",
    "- item\n  ```\n  in the item\n- next\n```\ntop",
    "1. step\n\n   ```diff\n- a\n+ b\n   ```\n2. next",
    "> ```\n> quoted\n```\ntop level",
    "> quote\n```\nnot lazy",
    "1. ```\n-",
    "```\ncode\n```x\nnot closed",
    "```\n\n\n  \n\ncode\n\n\n",
    "```\ncaf\u{e9} \u{65e5}\u{672c} \u{1f600}\n",
    "~~~~\n~~~\n~~~~~~\n",
    "```",
    "```\n",
    "\t```\nindented code, not a fence",
    "  \t```\nindented code too",
    "    ```\nindented",
    "```markdown\n~~~\ninner\n~~~\n```\nafter",
    "text\n\n```\n[x]: /not-a-definition\n```\n\n[x]",
    "```\n[x]: /u\n```\n\n[x]\n\n[x]: /u",
    "| a |\n| - |\n```\ncode",
    "# h\n```\ncode",
    "a\n===\n```\n",
    "```\n```\n```\n```",
    "\u{feff}```\ncode",
    "a\n\n\u{feff}```\ncode",
    "``\n``\nshort",
    "~~~ ```\ninfo with backticks is fine for tildes",
    "```\n\u{0}nul and \u{7f}\n",
    "```\na\n```\n- list right after\n  more",
    "```\na\n```\nsetext right after\n---",
    "```\na\n```\n\n\n> after blank lines",
];

/// A small xorshift (as `markdown_panic.rs`'s): the same texts and cuts
/// every run.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

/// `markdown_panic.rs`'s generated texts (I45: list markers, fences, `$$`,
/// quotes, indents, blank lines, definitions), with fence pieces of every
/// kind and line endings and tabs added.
fn generated(rng: &mut Rng) -> String {
    const PIECES: &[&str] = &[
        "- ", "1. ", "* ", "+ ", "2) ", "> ", "```", "~~~", "$$", "   ", "  ", " ", "\n", "\n\n",
        "a", "a\n", "step ", "# ", "=", "---", "\n- ", "\n1. ", "\n> ", "\n   ", "[a]: b",
        "[^1]: ", "\\", "`", "*", "<div>",
        // U22f2a: fences opened, closed and nearly closed.
        "\n```", "\n~~~", "\n$$", "\n````", "```js", "~~~ x y", "\n```\n", "math", "\r\n", "\r",
        "\t", "    ", "&amp;", "\u{e9}",
    ];
    let len = 1 + rng.below(16);
    (0..len).map(|_| PIECES[rng.below(PIECES.len())]).collect()
}

/// `text` handed to an [`A11yCache`] block in deltas of 1 to `most`
/// characters, cut where `rng` says. At every delta the plan is the one a
/// whole build of the text so far makes, and so are [`split`]'s nodes of
/// it. The cache's stats at the end.
fn stream_at_random_cuts(text: &str, math: bool, rng: &mut Rng, most: usize) -> A11yStats {
    let mut cuts: Vec<usize> = text.char_indices().map(|(i, _)| i).skip(1).collect();
    cuts.push(text.len());
    let mut cache = A11yCache::default();
    let mut at = rng.below(most.min(cuts.len()));
    loop {
        let so_far = &text[..cuts[at]];
        let whole = blocks(so_far, math);
        let plan = cache.get("t:m:0", &Arc::from(so_far), Shown::Markdown { math });
        assert_eq!(
            *plan,
            encode(&whole),
            "after {so_far:?} of {text:?} (math {math})\n{}",
            dump(&whole)
        );
        assert_eq!(split(so_far, math).nodes, whole, "{so_far:?} (math {math})");
        if at == cuts.len() - 1 {
            return cache.stats();
        }
        at = (at + 1 + rng.below(most)).min(cuts.len() - 1);
    }
}

/// Whether markdown-rs panics on some prefix of `text` (I45): no whole
/// build to compare with there.
fn some_prefix_panics(text: &str) -> bool {
    text.char_indices()
        .map(|(i, _)| i)
        .skip(1)
        .chain([text.len()])
        .any(|c| parse(&text[..c]).is_none())
}

/// U22f2a: streamed at random cuts, texts are whole builds at every delta,
/// with an open fence taken without a parse: the fence cases above, the
/// growing corpus, the fixture of every block kind, [`LINES`]' random
/// texts and `markdown_panic.rs`'s generated ones. `A11Y_FENCE_TEXTS=n`
/// streams `n` generated texts (default 600, and a fifth as many random
/// ones) and `A11Y_FENCE_SEED` cuts others.
#[test]
fn texts_streamed_at_random_cuts_are_whole_builds_at_every_delta() {
    let env = |name: &str, default: u64| {
        std::env::var(name)
            .ok()
            .and_then(|n| n.parse().ok())
            .unwrap_or(default)
    };
    let mut rng = Rng(env("A11Y_FENCE_SEED", 0x022f_2a5e_ed00_0001));
    for text in FENCES {
        for math in [true, false] {
            for most in [1, 2, 5] {
                stream_at_random_cuts(text, math, &mut rng, most);
            }
        }
    }
    for text in GROWING.iter().chain([&EVERY_KIND]) {
        for most in [5, 24] {
            stream_at_random_cuts(text, true, &mut rng, most);
        }
    }
    let mut skipped = 0;
    let count = env("A11Y_FENCE_TEXTS", 600) as usize;
    let random = random_texts(rng.next(), count / 5, 14);
    let generated: Vec<String> = (0..count).map(|_| generated(&mut rng)).collect();
    for text in random.iter().chain(&generated) {
        if some_prefix_panics(text) {
            skipped += 1;
            continue;
        }
        let math = rng.below(2) == 0;
        let most = 1 + rng.below(6);
        stream_at_random_cuts(text, math, &mut rng, most);
    }
    assert!(skipped * 20 < count, "{skipped} texts panic the parser");
}

/// U22f2a: a fence is an edge of the open part: past its opening line,
/// the blocks before it are closed even with no blank line between them,
/// and a fence before the last block is closed (it ends at its closing
/// line, and the parser starts afresh after it). Before its opening line
/// ends, a character more may make the line no fence, so the paragraph
/// before stays open with it.
#[test]
fn a_fence_is_an_edge_of_the_open_part() {
    let check = |text: &str, closed: usize, open: usize| {
        let s = split(text, true);
        assert_eq!(s.nodes, blocks(text, true), "{text:?}");
        assert_eq!(
            (s.closed, s.open, s.whole),
            (closed, open, false),
            "{text:?}"
        );
    };
    // Right after a paragraph, a list, a quote and a heading.
    check("para\n```\ncode", 1, 5);
    check("- a\n- b\n~~~\ncode", 1, 8);
    check("> q\n$$\nx", 1, 4);
    check("# h\n   ```js\nx\n", 1, 4);
    // The opening line not ended yet: one paragraph would take it.
    check("para\n```js", 0, 0);
    // Ended by a lone CR, which a `\n` may still follow.
    check("para\r```\r", 1, 5);
    // A closed fence before the last block, with no blank line after it.
    check("```\na\n```\npara", 1, 10);
    check("p\n\n~~~\na\n~~~~\n- x\n- y", 2, 14);
    // Indented code is no fence: the paragraph after it isn't split off.
    check("    code\npara", 0, 0);
    // A fence in a list item is the list's, which stays open with the
    // paragraph after it.
    check("- ```\ncode", 0, 0);
    // markdown-rs drops a byte order mark only at the start of a text: a
    // block whose line starts with one can't be parsed alone (U22f2 split
    // it off, and the mark went missing from its paragraph).
    check("a\n\n\u{feff}b", 0, 0);
    check("\u{feff}a\n\nb", 1, 6);
}

/// U22f2a: a long fence that never closes (the bench's worst case) is
/// parsed only as far as its opening line on each delta: the cache's open
/// part is the fence's line (the paragraph before it closed), and a text
/// from there is split without parsing its content. Lines that look like
/// closing ones but aren't (an info string, four spaces of indent, the
/// other marker, too short) keep it open; the plan stays a whole build's,
/// and it is read whole once a real closing line comes.
#[test]
fn a_long_open_fence_parses_only_its_opening_line() {
    let code: String = (0..200)
        .map(|n| {
            format!("fn f{n}() -> usize {{ {n} }}\n```not closing\n    ````\n~~~\n``\n \t// {n}\n")
        })
        .collect();
    let text = format!("Intro, then the code:\n````rust\n{code}");
    assert!(text.len() > 12_000, "{}", text.len());
    let fence_at = text.find("````rust").expect("the fence");
    let s = split(&text, true);
    assert_eq!((s.closed, s.open, s.whole), (1, fence_at, false));
    assert_eq!(s.nodes, blocks(&text, true));
    let mut cache = A11yCache::default();
    let mut so_far = String::new();
    // Deltas of 41 bytes (the text is ASCII), so a closing-looking line
    // arrives split across two of them as often as not.
    for (n, delta) in text.as_bytes().chunks(41).enumerate() {
        so_far.push_str(std::str::from_utf8(delta).expect("ASCII"));
        let plan = cache.get(
            "t:m:0",
            &Arc::from(so_far.as_str()),
            Shown::Markdown { math: true },
        );
        if so_far.len() > fence_at + "````rust\n".len() {
            let tail = split(&so_far[fence_at..], true);
            assert_eq!(
                tail.parsed,
                "````rust".len(),
                "after {} bytes",
                so_far.len()
            );
            assert_eq!((tail.closed, tail.open, tail.whole), (0, 0, false));
            if n % 7 == 0 {
                assert_eq!(*plan, encode(&blocks(&so_far, true)), "{n}");
                assert_eq!(tail.nodes, blocks(&so_far[fence_at..], true), "{n}");
            }
        }
    }
    assert_eq!(cache.stats().built, 1, "{:?}", cache.stats());
    assert_eq!(
        *cache.plan("t:m:0").expect("the plan"),
        encode(&blocks(&so_far, true))
    );
    let [_, code_node] = blocks(&so_far, true)
        .try_into()
        .expect("a paragraph and a code block");
    assert_eq!(
        code_node.kind,
        Kind::Code {
            lang: Some("rust".into())
        }
    );
    assert_eq!(code_node.text, code.trim_end_matches('\n'));
    // Closed, the fence is parsed again, whole, and after it only the
    // block that follows.
    let closed = format!("{so_far}````\nAfter.");
    let s = split(&closed[fence_at..], true);
    assert_eq!(s.parsed, closed.len() - fence_at);
    assert_eq!(
        (s.closed, s.open),
        (1, closed.len() - fence_at - "After.".len())
    );
    let grown = cache.get(
        "t:m:0",
        &Arc::from(closed.as_str()),
        Shown::Markdown { math: true },
    );
    assert_eq!(*grown, encode(&blocks(&closed, true)));
}

/// Lists and quotes as a stream brings them (U22f2b): long lists, items
/// holding paragraphs, code, nested lists and quotes; tight lists turning
/// loose (a blank line between two items, or between an item's children)
/// and blank lines that don't (trailing ones, two of them in a row, inside a
/// fence); lazy lines; ordered lists, their starts and delimiters; another
/// marker starting another list; task items, and an item's paragraph that
/// starts with `[`; items that start blank, empty items; quotes with lazy
/// lines, nested quotes and lists in quotes, quotes in items; content
/// indents of every width (the widest a bullet's or a number's opening line
/// can't give); tabs; CRLF; the bench's reply shapes; and what made the
/// rules (a line a paragraph lets interrupt it, quotes opened before
/// indented code, a list a line joins past a blank one).
const CONTAINERS: &[&str] = &[
    "- one\n- two\n- three\n\n- four, loose now\n- five\n\nafter\n\n- tight again\n- yes",
    "1. a\n1. b\n1. c\n\n   para in c\n2. d\n10. e\n\n3) other delimiter\n4) x\n\n7. seven\n8. eight",
    "5. start at five\n6. six\n7. seven\n- a bullet list now\n- more\n+ a plus list\n+ more\n* star\n* * *\n- after the rule",
    "- a\n  indented, still a\nlazy line\n- b\n\n  para\n\n  ```js\n  code\n\n  more code\n  ```\n\n  - nested\n  - nested two\n\n    nested para\n\n  > quote in item\n  > more\nlazy quote\n\n  back in item\n- c",
    "> quote\n> more\nlazy\n>\n> second para\n>\n> - list in quote\n> - two\n>\n>   para in item\n>\n> > nested quote\n> > more\n>\n> after nested\n\nout",
    "- [ ] task one\n- [x] task two\n- item\n\n  [ ] not a task: a second paragraph\n\n  [also not]\n- [ ]\n- [x]\n  [ ] lazy\n- last",
    "- a\n- b\n\n\n- c after two blanks\n-\n- an empty one above\n\n-\n\n  after an empty one\n- d\n\n\n  two blanks inside d\n- e",
    "- a\n  - b\n    - c\n      - d\n\n        para d\n\n      para c\n\n    para b\n\n  para a\n\n- e\n  - f\n\n- g",
    "-   four\n\n    para\n\n-    five\n\n     para\n\n  -  two before\n\n     para\n\n10.  ten\n\n     para\n\n123456789. big\n\n           para\n\n   -    seven wide\n\n        para",
    "-\ttab\n\n\tpara\n\n- a\n\n\t\tcode?\n\n>\tquote tab\n>\n>\tmore\n\n1.\tx\n\n\ty",
    "- a\r\n- b\r\n\r\n  para\r\n\r\n> q\r\n>\r\n> r\r\n\r\n- c\r- d\r\r  e\r",
    "- Here is how:\n  \n  - Each **x** is `y`.\n  - Only y\n  - While z\n  \n  ```ts\n  export function f(): boolean {\n    return true;\n  }\n  ```\n  \n  That's it.Here again:\n  \n  - Each\n  - Only\n  \n  ```ts\n  more\n  ```\n  \n  Done.",
    "> Here is how:\n> \n> - Each **x** is `y`.\n> - Only y\n> - While z\n> \n> ```ts\n> export function f(): boolean {\n>   return true;\n> }\n> ```\n> \n> That's it.Here again:\n> \n> - Each\n> \n> ```ts\n> more\n> ```\n> \n> Done.",
    "-\n  starts on the next line\n\n  para\n-\n\n  not in the item\n-\n- \n  x",
    "- para\n  ```\n  code\n  ```\n  after\n- b\n  ~~~\n  open\n\n  still code",
    "- > - a\n  > - b\n  >\n  >   para\n  > - c\n- d\n\n  > e\n  >\n  > f\n  > - g\n  >\n  > h",
    "para\n- a list interrupts\n- two\n\npara\n2. no: a 2 can't interrupt\n1. but a 1 can\n2. and then 2\n\n-\n\nempty item",
    "- a\n  ===\n- b\n\n  c | d\n  --|--\n  1 | 2\n- e\n  ---\n- f\n\n  g\n  ---",
    "- $$\n  x\n  $$\n\n  para $y$ and $$z$$\n- `code`\n\n> $$\n> z\n> $$\n>\n> after",
    "- a\n\n  ***\n\n  b\n- ---\n- c\n\n  # heading\n\n      indented code\n\n  d",
    "> ```\n> code\nnot lazy\n> new quote\n>\n> ~~~\n> open fence\n>\n> still",
    "1. one\n\n   ```\n   code\n   ```\n2. two\n\n   - a\n   - b\n\n   after\n3. three\n\n   > q\n\n   after q",
    "* a\n\n    * b\n\n        * c\n\n            indented code in c?\n\n    back in b?",
    "> > > deep\n> > >\n> > > deeper para\n> >\n> > mid\n>\n> top\n\n> - a\n>\n>   - b\n>\n>     c\n>\n>   d",
    "- a\n\n      code in a\n\n  b\n\n       more code?\n\n- \tc\n\n  d",
    "+ x\n+ y\n\n  + nested\n  + nested\n\n    para\n\n  back\n+ z\n\n- other list",
    // A paragraph's next line is one that would interrupt it, in an item
    // too: these quotes hold a paragraph (alone, a list).
    "- a\n\n  p\n  > 2. x\n  > 3. y\n\n  q\n  > -\n  > z\n",
    // Indented code in a quote that opened on a line before (on its own
    // line, two code blocks).
    "> > p\n> >\n> >     code\n> >     c\n>\n> - a\n>\n>   > b\n>   >\n>   >     code\n>   >     d",
    // A list takes a line past a blank one, inside a quote or an item.
    "> 1. a\n>\n> 2. b\n>\n> 3\n\n- x\n\n  1. a\n\n  2. b\n\n  3",
    // A blank line before an item whose line hasn't ended: the list may
    // end there (a rule, a paragraph), and the blank line then makes it no
    // looser.
    "- a\n- b\n\n- - -\n\n* c\n* d\n\n*x\n\n> - e\n> - f\n>\n> - - -",
    // Unless the items before make it loose anyway (a blank line after a
    // paragraph, or inside an item), or may not (after a bare marker, an
    // empty quote).
    "- a\n\n  a2\n- b\n\n- - -\n\n* c\n\n* d\n\n*x\n\n+\n\n+ e\n\n+x\n\n1. >\n\n2. f\n\n3.x",
];

/// The containers [`containers`] puts lines in: how its first line starts,
/// how a line inside it does, and its blank line. Lists of every marker,
/// delimiter and content indent (the widest a bullet's opening line gives,
/// and past it), quotes, both nested either way, tabs, and no container.
const CONTEXTS: &[(&str, &str, &str)] = &[
    ("- ", "  ", ""),
    ("* ", "  ", "  "),
    ("+ ", "  ", ""),
    ("1. ", "   ", ""),
    ("2) ", "   ", "   "),
    ("10. ", "    ", ""),
    ("-   ", "    ", ""),
    ("   -  ", "      ", ""),
    ("-     ", "  ", ""),
    ("> ", "> ", ">"),
    ("> ", "> ", "> "),
    ("> > ", "> > ", "> >"),
    ("> - ", ">   ", ">"),
    ("> 1. ", ">    ", ">"),
    ("- > ", "  > ", "  >"),
    ("- - ", "    ", ""),
    ("1. - ", "     ", ""),
    ("  - ", "    ", ""),
    ("-\t", "\t", ""),
    ("-", "  ", ""),
    ("", "", ""),
];
const BODIES: &[&str] = &[
    "text",
    "text",
    "more text",
    "[ ] task",
    "[x] done",
    "[link",
    "```",
    "~~~",
    "$$",
    "# h",
    "---",
    "***",
    "===",
    "| a |",
    "|---|",
    "    code",
    "- nested",
    "1. nested",
    "2. nested",
    "*emph",
    "`code`",
    "<div>",
    "a $b$ c",
    "> q",
    "",
    " ",
];

/// `count` texts from `rng` (U22f2b): runs of lines in one of
/// [`CONTEXTS`] (its first line, then lines inside it, blank lines, lazy
/// lines without its marks, and its first line again: a sibling item),
/// each line one of [`BODIES`], the runs one line or a blank one apart, the
/// line endings mixed.
fn containers(rng: &mut Rng, count: usize) -> Vec<String> {
    (0..count)
        .map(|_| {
            let mut text = String::new();
            for run in 0..1 + rng.below(4) {
                if run > 0 {
                    text.push_str(if rng.below(3) == 0 { "\n" } else { "\n\n" });
                }
                let (first, inside, blank) = CONTEXTS[rng.below(CONTEXTS.len())];
                for line in 0..1 + rng.below(9) {
                    if line > 0 {
                        text.push_str(match rng.below(20) {
                            0 => "\r\n",
                            1 => "\r",
                            _ => "\n",
                        });
                    }
                    let body = BODIES[rng.below(BODIES.len())];
                    match (line, rng.below(8)) {
                        (0, _) | (_, 0) => text.push_str(first),
                        (_, 1 | 2) => {
                            text.push_str(blank);
                            continue;
                        }
                        (_, 3) => {}
                        _ => text.push_str(inside),
                    }
                    text.push_str(body);
                }
            }
            text
        })
        .collect()
}

/// U22f2b: lists and quotes streamed at random cuts are whole builds at
/// every delta, their open part split inside them: [`CONTAINERS`], and
/// [`containers`]' random texts. `A11Y_CONTAINER_TEXTS=n` streams `n` of
/// them (default 400) and `A11Y_CONTAINER_SEED` draws others.
#[test]
fn lists_and_quotes_streamed_at_random_cuts_are_whole_builds_at_every_delta() {
    let env = |name: &str, default: u64| {
        std::env::var(name)
            .ok()
            .and_then(|n| n.parse().ok())
            .unwrap_or(default)
    };
    let mut rng = Rng(env("A11Y_CONTAINER_SEED", 0x022f_2b5e_ed00_0001));
    for text in CONTAINERS {
        for math in [true, false] {
            for most in [1, 3, 9] {
                let stats = stream_at_random_cuts(text, math, &mut rng, most);
                // Built as it first shows, then only extended.
                assert_eq!(stats.built, 1, "{text:?}: {stats:?}");
            }
        }
        stream_into_cache(text, true, 1, 0);
    }
    let count = env("A11Y_CONTAINER_TEXTS", 400) as usize;
    let (mut skipped, mut inside, mut deep) = (0, 0, 0);
    for text in containers(&mut rng, count) {
        if some_prefix_panics(&text) {
            skipped += 1;
            continue;
        }
        let math = rng.below(2) == 0;
        let most = 1 + rng.below(6);
        stream_at_random_cuts(&text, math, &mut rng, most);
        // How deep its open part ever starts, a line at a time.
        let depth = text
            .match_indices('\n')
            .map(|(i, _)| split(&text[..=i], math).path.depth())
            .max()
            .unwrap_or(0);
        inside += usize::from(depth > 0);
        deep += usize::from(depth > 2);
    }
    assert!(skipped * 20 < count, "{skipped} texts panic the parser");
    // The texts do split inside lists and quotes, some of them deep.
    assert!(
        inside * 3 > count && deep * 20 > count,
        "{inside} of {count} split inside, {deep} deeper than two"
    );
}

/// U22f2b, found by U22f2e's stress run: from every cut of [`CONTAINERS`],
/// a delta of up to 6 characters brings the plan to a whole build's. In a
/// quote markdown-rs ends an item past a blank line's `>`, so the blank line
/// before a last item whose line hadn't ended went unseen from the item's
/// end, and `> - e\n> - f\n>\n> -` then ` - -` (the item a rule) kept the
/// list's items drawn loose.
#[test]
fn from_every_cut_a_short_delta_extends_into_a_whole_build() {
    let math = Shown::Markdown { math: true };
    for text in CONTAINERS {
        let mut cuts: Vec<usize> = text.char_indices().map(|(i, _)| i).skip(1).collect();
        cuts.push(text.len());
        for (n, &a) in cuts.iter().enumerate() {
            for &b in cuts[n + 1..].iter().take(6) {
                let mut cache = A11yCache::default();
                cache.get("t:m:0", &Arc::from(&text[..a]), math);
                let plan = cache.get("t:m:0", &Arc::from(&text[..b]), math);
                assert_eq!(
                    *plan,
                    encode(&blocks(&text[..b], true)),
                    "{:?} then {:?}",
                    &text[..a],
                    &text[a..b]
                );
            }
        }
    }
}

/// U22f2b: when the open part's last block is a list or a quote, it starts
/// inside it: on its last item's line once that line has ended, after a
/// blank line inside an item or a quote (on its next child's line), deeper
/// still in nested ones; and not where that wouldn't parse alone.
#[test]
fn a_list_or_a_quote_is_split_inside() {
    let check = |text: &str, closed: usize, open: usize, depth: usize| {
        let s = split(text, true);
        assert_eq!(s.nodes, blocks(text, true), "{text:?}");
        assert_eq!(
            (s.closed, s.open, s.path.depth(), s.whole),
            (closed, open, depth, false),
            "{text:?}"
        );
    };
    // A list's last item, once its line has ended; until then the last
    // two (a delta that ends a line starts the next item), but the list
    // when a blank line comes before the last (it may end there, and then
    // the blank line makes it no looser); for one item, the list.
    check("# A\n\n- x\n- y\n- z\n", 1, 13, 1);
    check("# A\n\n- x\n- y\n- z", 1, 9, 1);
    check("- x\n\n- y\n- z", 0, 5, 1);
    check("- x\n- y\n\n- z", 0, 0, 0);
    // Unless the closed items make the list loose anyway: a blank line
    // after a paragraph between two of them, or one inside one.
    check("- x\n\n- y\n\n- z", 0, 5, 1);
    check("- x\n\n  more\n- y\n\n- z", 0, 12, 1);
    // Only after a paragraph: after a bare marker the list (left to the
    // parse); an empty quote's item takes the blank line, and is loose.
    check("+\n\n+ y\n\n+ z", 0, 0, 0);
    check("1. >\n\n2. y\n\n3. z", 0, 6, 1);
    // A delta that ends an item's line, adds a blank one and starts an item,
    // past items already closed: the list may still end there (a rule), so
    // the blank line doesn't close the open part's first item yet.
    let mut cache = A11yCache::default();
    for text in [
        "- a\n- b\n- c",
        "- a\n- b\n- c\n\n- -",
        "- a\n- b\n- c\n\n- - -",
    ] {
        let plan = cache.get("t:m:0", &Arc::from(text), Shown::Markdown { math: true });
        assert_eq!(*plan, encode(&blocks(text, true)), "{text:?}");
    }
    assert_eq!(cache.stats().built, 1);
    check("- x\n- y", 0, 0, 0);
    // A number's item: its own number in the list's run.
    check("3. x\n4. y\n", 0, 5, 1);
    // Inside the last item, after a blank line: the list frame, the item's.
    check("- x\n- y\n\n  more\n", 0, 9, 2);
    // Its first child is a paragraph, then a list: inside that list too.
    check("- x\n\n  - a\n  - b\n", 0, 11, 3);
    // A quote's child after a blank quote line, and a quote in a quote.
    check("> a\n>\n> b", 0, 6, 1);
    check("> a\n>\n> > b\n> >\n> > c", 0, 16, 2);
    // A list in a quote.
    check("> - a\n> - b\n", 0, 6, 2);
    // No blank line between an item's children: the item's own line.
    check("- x\n- y\n  ```\n  code", 0, 4, 1);
    // A paragraph starting with `[` would be the opened item's check box.
    check("- x\n- y\n\n  [ ] z", 0, 4, 1);
    // A tab before an item's content: no opening line for it.
    check("-\tx\n\n\ty", 0, 0, 0);
    // Five spaces or more after the marker: the content indent is the
    // marker's and one (here indented code, then a paragraph).
    check("-      a\n\n  b\n\n  c", 0, 15, 2);
    // A content indent wider than an opening line can give: a bullet's
    // past 5 (three spaces, the marker, four), a number's past 14.
    check("   -    x\n\n        y", 0, 0, 0);
    check("   123456789.  x\n\n               y", 0, 0, 0);
    check("   123456789. x\n\n              y", 0, 17, 2);
    // A list after a paragraph with no blank line is open with it.
    check("p\n- a\n- b\n", 0, 0, 0);
    // A definition: parsed whole.
    let s = split("[d]: /u\n\n- a\n- b\n", true);
    assert!(s.whole);
}

/// U22f2b: the work a delta costs inside one long list or quote is bounded
/// by the block it lands in, not the list: a 24 KB reply streamed a word at
/// a time as a list of many items (tight, then loose, then ordered; and
/// with each line's end in the delta that starts the next item), as one
/// item holding it all, as one quote, and as a list in a quote, is built
/// once and then only extended, and no delta parses more than about one
/// block and its opening lines, where before U22f2b a delta in it parsed
/// all of it (the bench's `BENCH_ONE_BLOCK=list` and `=quote`). Nor does
/// one encode more than that block's nodes (U22f2d), where before a delta
/// encoded the whole list or quote again.
#[test]
fn a_long_list_or_quote_parses_only_its_open_block_on_each_delta() {
    let section = |n: usize| {
        format!(
            "Part {n} says *why*, with a [link](https://example.com/{n}).\n\n\
             - first point\n- second point, with `code`\n\n\
             ```rust\nfn part_{n}() -> usize {{\n    {n}\n}}\n```\n\n"
        )
    };
    let reply: String = (0..150).map(section).collect();
    let indented = |first: &str, rest: &str| {
        let body = reply.trim_end().replace('\n', &format!("\n{rest}"));
        format!("{first}{body}")
    };
    let item = |n: usize, marker: &str, gap: &str| {
        format!(
            "{marker} Item {n} says *why*, with a [link](https://example.com/{n}) and `code`.\n{gap}"
        )
    };
    let tight: String = (0..300).map(|n| item(n, "-", "")).collect();
    let loose: String = (0..300).map(|n| item(n, "*", "\n")).collect();
    let ordered: String = (1..300).map(|n| item(n, &format!("{n}."), "")).collect();
    let quoted_list: String = (0..300)
        .map(|n| format!("> {}", item(n, "+", "")))
        .collect();
    // A delta that ends a line also starts the next one (the bench's
    // `=items`): the last item's line never ends at a delta.
    let merged = |words: Vec<String>| {
        let mut out: Vec<String> = Vec::new();
        for w in words {
            match out.last_mut() {
                Some(last) if last.ends_with('\n') => last.push_str(&w),
                _ => out.push(w),
            }
        }
        out
    };
    let shapes = [
        ("tight items", tight.clone(), false),
        ("loose items", loose.clone(), false),
        ("ordered items", ordered, false),
        ("one item", indented("- ", "  "), false),
        ("one quote", indented("> ", "> "), false),
        ("a list in a quote", quoted_list, false),
        (
            "tight items, a line's end with the next's start",
            tight,
            true,
        ),
        (
            "loose items, a line's end with the next's start",
            loose,
            true,
        ),
    ];
    for (name, text, merge) in shapes {
        let mut cache = A11yCache::default();
        let (mut so_far, mut parsed, mut most, mut whole) = (String::new(), 0, 0, 0);
        let (mut encoded, mut most_encoded) = (0, 0);
        let words = script::word_chunks(&text);
        let words = if merge { merged(words) } else { words };
        for (n, word) in words.iter().enumerate() {
            so_far.push_str(word);
            let shown: Arc<str> = Arc::from(so_far.as_str());
            let plan = cache.get("t:m:0", &shown, Shown::Markdown { math: true });
            let now = cache.stats().parsed;
            most = most.max(now - parsed);
            parsed = now;
            whole += so_far.len();
            if n > 0 {
                most_encoded = most_encoded.max(cache.stats().encoded - encoded);
            }
            encoded = cache.stats().encoded;
            if n % 97 == 0 {
                assert_eq!(*plan, encode(&blocks(&so_far, true)), "{name}: {so_far:?}");
            }
        }
        let stats = cache.stats();
        assert!(so_far.len() > 20_000, "{name}: {}", so_far.len());
        assert_eq!(
            (stats.built, stats.extended),
            (1, words.len() - 1),
            "{name}"
        );
        assert!(most < 200, "{name}: a delta parsed {most} bytes");
        // About 10 to 15 nodes; the plans hold 1,500 to 2,000.
        assert!(
            most_encoded < 60,
            "{name}: a delta encoded {most_encoded} nodes"
        );
        assert!(
            stats.parsed * 50 < whole,
            "{name}: {} bytes parsed in all, {whole} for a whole build per delta",
            stats.parsed
        );
        assert_eq!(
            *cache.plan("t:m:0").expect("the plan"),
            encode(&blocks(&so_far, true)),
            "{name}"
        );
    }
}

/// U22f2c: the cache's `parsed` counts what markdown-rs was handed: a delta
/// in a long open fence costs its opening line (U22f2a), not the fence so
/// far; one in an item's paragraph, the paragraph after the line that opens
/// the item (U22f2b).
#[test]
fn the_cache_counts_the_bytes_markdown_rs_parsed() {
    let math = Shown::Markdown { math: true };
    let mut cache = A11yCache::default();
    let mut text = String::from("Intro.\n\n````rust\n");
    cache.get("t:m:0", &Arc::from(text.as_str()), math);
    assert_eq!(cache.stats().parsed, text.len());
    for n in 0..40 {
        text.push_str(&format!("let x{n} = {n};\n"));
        let before = cache.stats().parsed;
        let plan = cache.get("t:m:0", &Arc::from(text.as_str()), math);
        assert_eq!(cache.stats().parsed - before, "````rust".len(), "{n}");
        assert_eq!(*plan, encode(&blocks(&text, true)), "{n}");
    }
    let mut cache = A11yCache::default();
    let mut text = String::from("- a\n\n  b");
    cache.get("t:m:0", &Arc::from(text.as_str()), math);
    for word in [" c", " d", " e"] {
        text.push_str(word);
        let before = cache.stats().parsed;
        cache.get("t:m:0", &Arc::from(text.as_str()), math);
        // `-\n`, then `  b c…`.
        assert_eq!(
            cache.stats().parsed - before,
            2 + text.len() - "- a\n\n".len(),
            "{text:?}"
        );
    }
    assert_eq!(cache.stats().built, 1);
}

/// The TS pipeline's trees (`rust/scripts/markdown-structure-golden.mjs`,
/// compared with markdown-rs's in `markdown_panic.rs`): its `tables`.
const STRUCTURE: &str = include_str!("fixtures/markdown_structure_golden.json");

/// Each table's rows' cells' names, in document order.
fn table_cells(nodes: &[A11yNode]) -> Vec<Vec<Vec<String>>> {
    fn walk(n: &A11yNode, out: &mut Vec<Vec<Vec<String>>>) {
        if matches!(n.kind, Kind::Table { .. }) {
            out.push(
                n.children
                    .iter()
                    .map(|row| row.children.iter().map(|c| c.text.clone()).collect())
                    .collect(),
            );
        } else {
            n.children.iter().for_each(|c| walk(c, out));
        }
    }
    let mut out = Vec::new();
    nodes.iter().for_each(|n| walk(n, &mut out));
    out
}

/// U22f2e: after a head row that ends in `|` and a line that is lazy or
/// opens a container, a table whose head row starts with `|` is a table,
/// as micromark makes it (the vendored markdown-rs resets the table
/// construct's `seen` there; 1.0.0 read a paragraph, which U22f2b worked
/// around by parsing such a text whole once its open part had a `|`). The
/// nodes have the TS's tables and cells (the fixture's `tables.texts`),
/// and a text streamed in is built once and only extended, a whole build
/// at every delta, its generated table texts too.
#[test]
fn a_table_after_a_row_ending_in_a_pipe_is_a_table_and_split() {
    let fixture: serde_json::Value = serde_json::from_str(STRUCTURE).expect("the fixture");
    let texts = fixture["tables"]["texts"].as_array().expect("table texts");
    assert!(texts.len() > 10, "re-record the fixture");
    for case in texts {
        let text = case["in"].as_str().expect("in");
        let ts: Vec<Vec<Vec<String>>> =
            serde_json::from_value(case["cells"].clone()).expect("cells");
        assert!(!ts.is_empty(), "{text:?}");
        for math in [true, false] {
            assert_eq!(table_cells(&blocks(text, math)), ts, "{text:?}");
            for (step, from) in [(1, 0), (2, 1), (5, 0), (9, 3)] {
                let stats = stream_into_cache(text, math, step, from);
                assert_eq!(stats.built, 1, "{text:?}: {stats:?}");
            }
        }
    }
    let mut rng = Rng(0x022f_2e5e_ed00_0002);
    let cases = fixture["tables"]["cases"].as_array().expect("table cases");
    let mut skipped = 0;
    for case in cases {
        let text = case["in"].as_str().expect("in");
        if some_prefix_panics(text) {
            skipped += 1;
            continue;
        }
        let math = rng.below(2) == 0;
        let most = 1 + rng.below(6);
        let stats = stream_at_random_cuts(text, math, &mut rng, most);
        assert_eq!(stats.built, 1, "{text:?}: {stats:?}");
    }
    assert!(
        skipped * 20 < cases.len(),
        "{skipped} texts panic the parser"
    );
    for text in [
        "> x |\n\n# h\n\n- a\n- b\n\nSome text.\n\n- c\n",
        "| a |\n|-|\n| 1 |\n\n- x\n- y\n\n> q\n\n| b |\n|-|\n| 2 |\n",
        "- x\n\n  | a |\n  |-|\n  | 1 |\n\n- y\n\n  | b |\n  |-|\n",
    ] {
        let stats = stream_into_cache(text, true, 1, 0);
        assert_eq!(stats.built, 1, "{text:?}: {stats:?}");
    }
}

/// GF277: a link to a file outside the workspace is its text, not a link; its
/// title is the web page's.
#[test]
fn a_link_outside_the_workspace_has_no_link_node() {
    let base = InlineLinkBase {
        workspace_id: "ws1".into(),
        cwd: "/repo".into(),
        agent_cwd: None,
    };
    let text = "See [the log](file:///var/x.log) or [a](file:///repo/a.md).";
    let plan = encode(&split_linked(text, false, Some(&base)).nodes);
    let names: Vec<_> = find(&plan, Role::Link)
        .iter()
        .map(|n| n.label().map(str::to_owned))
        .collect();
    assert_eq!(names, [Some("a".to_owned())]);
    assert_eq!(
        base.outside(" file:///var/x.log ").as_deref(),
        Some("/var/x.log \u{2014} outside this workspace, not linked")
    );
    for linked in ["file:///repo/a.md", "https://example.com", "a.md", "#x"] {
        assert_eq!(base.outside(linked), None, "{linked}");
    }
    // A reference link, and a chat without a workspace.
    let text = "[the log][l] or [a].\n\n[l]: file:///var/x.log\n[a]: file:///repo/a.md";
    for (base, links) in [(base, 1), (InlineLinkBase::nowhere(), 0)] {
        let plan = encode(&split_linked(text, false, Some(&base)).nodes);
        assert_eq!(find(&plan, Role::Link).len(), links, "{base:?}");
    }
}
