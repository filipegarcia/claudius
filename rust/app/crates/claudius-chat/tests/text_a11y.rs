//! U22f4: the transcript's text drawn without markdown as accessibility
//! nodes (`claudius_chat::text_a11y`), the pure part: each DOM shape's
//! nodes, the list text's encoding, and the AccessKit nodes made from them
//! ([`encode`]); a `title` as a description (U22f4c) and inline runs
//! (U22f4a). Which texts the view draws with which shape, and under which
//! row, is `tests/text_a11y_view.rs`.

use claudius_chat::markdown::{A11yCache, Shown};
use claudius_chat::markdown_a11y::{A11yNode, Kind, dump, encode, plain};
use claudius_chat::text_a11y::{
    FIELD, TITLE, TextShape, list_text, runs_text, text_nodes, titled, titled_list_text,
};
use gpui_kit::accesskit::Role;

fn text(t: &str) -> A11yNode {
    A11yNode {
        kind: Kind::Text,
        text: t.to_owned(),
        children: Vec::new(),
        description: None,
    }
}

fn group(kind: Kind, children: Vec<A11yNode>) -> A11yNode {
    A11yNode {
        kind,
        text: String::new(),
        children,
        description: None,
    }
}

fn desc(mut n: A11yNode, d: &str) -> A11yNode {
    n.description = Some(d.to_owned());
    n
}

#[test]
fn a_titled_spans_text_is_described_by_its_title() {
    // ToolCall.tsx:315-323: `<span title="Held for review — …">Staged</span>`.
    let title = "Held for review \u{2014} the file was not written to disk";
    let both = titled("Staged", title);
    assert_eq!(both, format!("Staged{TITLE}{title}"));
    assert_eq!(
        text_nodes(&both, TextShape::Titled),
        vec![desc(text("Staged"), title)]
    );
    assert_eq!(
        dump(&text_nodes(&both, TextShape::Titled)),
        format!("text \"Staged\" desc={title:?}\n")
    );
    // A separator inside either is a space, so neither can move the
    // split; a blank title is none.
    let odd = titled(&format!("a{TITLE}b"), &format!("c{FIELD}d"));
    assert_eq!(
        text_nodes(&odd, TextShape::Titled),
        vec![desc(text("a b"), "c d")]
    );
    assert_eq!(
        text_nodes(&titled("Staged", " "), TextShape::Titled),
        vec![text("Staged")]
    );
    // No text, no node, whatever the title says.
    assert_eq!(
        text_nodes(&titled(" ", title), TextShape::Titled),
        Vec::new()
    );
    // An untitled text keeps a separator it holds as it is (it is no
    // title): only a titled shape splits.
    let raw = format!("out{TITLE}put");
    assert_eq!(text_nodes(&raw, TextShape::Text), vec![text(&raw)]);
}

#[test]
fn runs_are_a_static_text_each() {
    // SystemPill.tsx:440-449: `<span>Tools called before this summary:</span>`
    // then a `<code>` per tool; SpinnerTip.tsx:140-145: "Tip:" then the text.
    let runs = runs_text(["Tools called before this summary:", "Read", " ", "Bash"]);
    assert_eq!(
        runs,
        format!("Tools called before this summary:{FIELD}Read{FIELD} {FIELD}Bash")
    );
    assert_eq!(
        text_nodes(&runs, TextShape::Runs),
        vec![
            text("Tools called before this summary:"),
            text("Read"),
            text("Bash")
        ]
    );
    // A run keeps its line breaks; a separator inside it is a space.
    let runs = runs_text(["Tip:", &format!("two\nlines{FIELD}{TITLE}")]);
    assert_eq!(
        text_nodes(&runs, TextShape::Runs),
        vec![text("Tip:"), text("two\nlines  ")]
    );
}

#[test]
fn a_titled_list_items_title_describes_the_item() {
    // ToolCall.tsx:471-476: `<li title={link.description ?? link.uri}>`.
    let (odd, odd_title) = (format!("a{TITLE}b"), format!("c{TITLE}\nd"));
    let items = titled_list_text([
        (["notes.md"], Some("file:///tmp/notes.md")),
        (["diagram.png"], None),
        ([odd.as_str()], Some(odd_title.as_str())),
    ]);
    assert_eq!(
        items,
        format!("notes.md{TITLE}file:///tmp/notes.md\ndiagram.png\na b{TITLE}c  d")
    );
    let nodes = text_nodes(&items, TextShape::List { ordered: false });
    assert_eq!(
        nodes[0].children,
        vec![
            desc(
                group(Kind::ListItem, vec![text("notes.md")]),
                "file:///tmp/notes.md"
            ),
            group(Kind::ListItem, vec![text("diagram.png")]),
            desc(group(Kind::ListItem, vec![text("a b")]), "c  d"),
        ]
    );
    // An untitled list is `list_text`'s, and a title separator in a text
    // can't make one.
    assert_eq!(
        list_text([[format!("x{TITLE}y")]]),
        titled_list_text([([format!("x{TITLE}y")], None::<&str>)])
    );
    assert_eq!(list_text([[format!("x{TITLE}y")]]), "x y");
}

#[test]
fn a_description_is_the_nodes_accesskit_description() {
    let plan = encode(&text_nodes(
        &titled("Staged", "Held for review"),
        TextShape::Titled,
    ));
    assert_eq!(plan.len(), 1);
    let n = &plan.nodes()[0];
    assert_eq!(n.role(), Role::Label);
    assert_eq!(n.value(), Some("Staged"));
    assert_eq!(n.description(), Some("Held for review"));
    // A list item's, on the item.
    let plan = encode(&text_nodes(
        &titled_list_text([(["notes.md"], Some("file:///tmp/notes.md"))]),
        TextShape::List { ordered: false },
    ));
    assert_eq!(plan.nodes()[1].role(), Role::ListItem);
    assert_eq!(plan.nodes()[1].description(), Some("file:///tmp/notes.md"));
    assert_eq!(plan.nodes()[2].description(), None);
    // Without a title, none (U22f4's nodes are unchanged).
    let plan = encode(&text_nodes("Staged", TextShape::Text));
    assert_eq!(plan.nodes()[0].description(), None);
}

#[test]
fn a_spans_text_is_one_static_text_as_drawn() {
    // ThinkingBlock.tsx:76-77: the body's `{text}`, newlines and all
    // (`whitespace-pre-wrap`).
    let body = "First, read the file.\n\n  Then the  tests.";
    assert_eq!(text_nodes(body, TextShape::Text), vec![text(body)]);
    assert_eq!(dump(&text_nodes("#1", TextShape::Text)), "text \"#1\"\n");
}

#[test]
fn a_paragraph_is_a_paragraph_of_one_run() {
    let note = "Declared phases. Per-agent progress runs out-of-band.";
    let nodes = text_nodes(note, TextShape::Para);
    assert_eq!(nodes, plain(note, None));
    assert_eq!(dump(&nodes), format!("paragraph {note:?}\n  text ^\n"));
}

#[test]
fn a_pre_is_a_group_holding_its_text() {
    let out = "total 0\ndrwxr-xr-x  2 me  staff  64 Dec 17 09:00 .\n";
    let nodes = text_nodes(out, TextShape::Pre);
    assert_eq!(nodes, vec![group(Kind::Pre, vec![text(out)])]);
    assert_eq!(dump(&nodes), format!("pre\n  text {out:?}\n"));
}

#[test]
fn a_list_is_an_item_per_line_and_a_text_per_field() {
    // WorkflowBlock.tsx:209-221: number, title, detail.
    let items = list_text([
        vec!["1", "Read", "\u{a0}— the React cards"],
        vec!["2", "Model"],
    ]);
    assert_eq!(
        items,
        "1\u{1f}Read\u{1f}\u{a0}— the React cards\n2\u{1f}Model"
    );
    let nodes = text_nodes(&items, TextShape::List { ordered: true });
    assert_eq!(
        nodes,
        vec![group(
            Kind::List {
                ordered: true,
                start: 1
            },
            vec![
                group(
                    Kind::ListItem,
                    vec![text("1"), text("Read"), text("\u{a0}— the React cards")]
                ),
                group(Kind::ListItem, vec![text("2"), text("Model")]),
            ]
        )]
    );
    // ToolCall.tsx:469-479: one text per item.
    let files = list_text([["notes.md"], ["diagram.png"]]);
    assert_eq!(
        dump(&text_nodes(&files, TextShape::List { ordered: false })),
        "list\n  item\n    text \"notes.md\"\n  item\n    text \"diagram.png\"\n"
    );
}

#[test]
fn a_line_break_or_separator_inside_an_items_text_cannot_split_it() {
    let items = list_text([[format!("two\nlines{FIELD}and\r more")]]);
    assert_eq!(items, "two lines and  more");
    let nodes = text_nodes(&items, TextShape::List { ordered: false });
    assert_eq!(nodes[0].children.len(), 1);
    assert_eq!(
        nodes[0].children[0].children,
        vec![text("two lines and  more")]
    );
}

#[test]
fn a_blank_text_has_no_node() {
    for shape in [
        TextShape::Text,
        TextShape::Titled,
        TextShape::Runs,
        TextShape::Para,
        TextShape::Pre,
        TextShape::List { ordered: false },
    ] {
        assert_eq!(text_nodes("", shape), Vec::new(), "{shape:?}");
        assert_eq!(text_nodes(" \n\t", shape), Vec::new(), "{shape:?}");
    }
    // A blank field is no text; its item stays (the `<li>` is there).
    let nodes = text_nodes(
        &list_text([["a", " "], [" ", ""]]),
        TextShape::List { ordered: false },
    );
    assert_eq!(nodes[0].children[0].children, vec![text("a")]);
    assert_eq!(nodes[0].children[1].children, Vec::new());
}

#[test]
fn the_accesskit_nodes_a_pre_a_text_and_a_list_push() {
    // A `<pre>`: a section (AccessKit has no `pre`) with no name or value,
    // holding a static text whose value is the text.
    let plan = encode(&text_nodes("stdout", TextShape::Pre));
    assert_eq!(plan.len(), 2);
    assert_eq!(plan.top(), &[0]);
    let pre = &plan.nodes()[0];
    assert_eq!(pre.role(), Role::Section);
    assert_eq!((pre.label(), pre.value()), (None, None));
    assert_eq!(plan.children(0), &[1]);
    let run = &plan.nodes()[1];
    assert_eq!(run.role(), Role::Label);
    assert_eq!(run.value(), Some("stdout"));
    assert!(plan.links().is_empty());

    // A static text: one label with the text as its value.
    let plan = encode(&text_nodes("Staged", TextShape::Text));
    assert_eq!(plan.len(), 1);
    assert_eq!(plan.nodes()[0].role(), Role::Label);
    assert_eq!(plan.nodes()[0].value(), Some("Staged"));
    assert_eq!(plan.nodes()[0].label(), None);

    // A list: its items' count and places, each item's texts under it.
    let plan = encode(&text_nodes(
        &list_text([["a"], ["b"]]),
        TextShape::List { ordered: false },
    ));
    let roles: Vec<Role> = plan.nodes().iter().map(|n| n.role()).collect();
    assert_eq!(
        roles,
        [
            Role::List,
            Role::ListItem,
            Role::Label,
            Role::ListItem,
            Role::Label
        ]
    );
    assert_eq!(plan.nodes()[0].size_of_set(), Some(2));
    assert_eq!(plan.nodes()[3].position_in_set(), Some(2));
    assert_eq!(plan.children(0), &[1, 3]);
    assert_eq!(plan.children(3), &[4]);
    assert_eq!(plan.nodes()[4].value(), Some("b"));
}

#[test]
fn the_cache_keeps_a_texts_plan_until_its_text_or_shape_changes() {
    let mut cache = A11yCache::default();
    let pre = Shown::Plain(TextShape::Pre);
    let first = cache.get_str("bash:u1:0/stdout", "total 0", pre);
    assert_eq!(*first, encode(&text_nodes("total 0", TextShape::Pre)));
    // The same text (another allocation): the same plan, not built again.
    let owned = String::from("total 0");
    let again = cache.get_str("bash:u1:0/stdout", &owned, pre);
    assert!(std::sync::Arc::ptr_eq(&first, &again));
    assert_eq!((cache.stats().built, cache.stats().reused), (1, 1));
    // Another text, or the same text as another shape: built again.
    let grown = cache.get_str("bash:u1:0/stdout", "total 0\n.", pre);
    assert_eq!(*grown, encode(&text_nodes("total 0\n.", TextShape::Pre)));
    let as_text = cache.get_str(
        "bash:u1:0/stdout",
        "total 0\n.",
        Shown::Plain(TextShape::Text),
    );
    assert_eq!(as_text.nodes()[0].role(), Role::Label);
    assert_eq!(cache.stats().built, 3);
    // A markdown block and a text of the same characters don't share.
    let md = cache.get_str("t:m1:0", "total 0", Shown::Markdown { math: false });
    assert_eq!(md.nodes()[0].role(), Role::Paragraph);
    assert_eq!(cache.stats().live, 2);
}
