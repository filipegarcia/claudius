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
