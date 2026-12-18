//! A text block's accessibility nodes on screen (U22f): wraps
//! [`claudius_a11y::BlockA11y`] with the transcript's link click and context
//! menu handlers (`claudius-context-menu`).
//!
//! None of this runs in a headless test: GPUI's test window never turns
//! accessibility on. The tests cover the plan ([`crate::markdown_a11y`]),
//! the cache, [`link_click`], and that the element changes no layout.

use std::sync::Arc;

use claudius_a11y::BlockA11y;
use gpui_kit::{AnyElement, App, ClickEvent, SharedString, Window};

use crate::markdown_a11y::Plan;

/// What a `Click` on a link node does: the transcript's `on_link_click`
/// with a keyboard click, exactly as gpui-kit calls it for a link opened
/// from the keyboard (and so the same opener as a left click, with the
/// same schemes: U18c4).
pub fn link_click(url: &SharedString, window: &mut Window, cx: &mut App) {
    claudius_context_menu::on_link_click(url, &ClickEvent::default(), window, cx);
}

/// What VoiceOver's `ShowContextMenu` (VO-Shift-M) on a link node does
/// (U22h2): opens the link's right-click menu at the keyboard anchor.
pub fn link_menu(url: &SharedString, window: &mut Window, cx: &mut App) {
    claudius_context_menu::show(
        &claudius_context_menu::Target::link(url.to_string()),
        claudius_context_menu::keys::anchor(window),
        window,
        cx,
    );
}

/// `child` under the id `a11y-<key>`; `plan` is `None` while no assistive
/// technology is connected, and the element is then only its child.
pub(super) fn block_a11y(key: &str, child: AnyElement, plan: Option<Arc<Plan>>) -> BlockA11y {
    claudius_a11y::block_a11y(key, child, plan)
        .on_link_click(link_click)
        .on_link_menu(link_menu)
}

#[cfg(test)]
mod tests {
    use gpui_kit::accesskit;
    use gpui_kit::{Element as _, ElementId, IntoElement as _, Role, div};

    use super::*;
    use crate::markdown_a11y::{blocks, encode};

    fn el(key: &str, markdown: Option<&str>) -> BlockA11y {
        let plan = markdown.map(|m| Arc::new(encode(&blocks(m, true))));
        block_a11y(key, div().into_any_element(), plan)
    }

    /// GPUI pushes a node (and then asks for the synthetic children) only
    /// for an element with an id and a role.
    #[test]
    fn a_block_has_a_node_only_with_nodes_to_push() {
        // Each block its own id: the synthetic ids hash it.
        assert_eq!(
            el("t:m1:0", None).id(),
            Some(ElementId::Name("a11y-t:m1:0".into()))
        );
        assert_ne!(el("t:m1:0", None).id(), el("t:m1:2", None).id());
        // No assistive technology (no plan), or nothing to say: no node.
        assert_eq!(el("k", None).a11y_role(), None);
        assert_eq!(el("k", Some("")).a11y_role(), None);
        // A container AccessKit's adapters leave out, giving its children
        // to the message's Article.
        assert_eq!(
            el("k", Some("text")).a11y_role(),
            Some(Role::GenericContainer)
        );
        // It writes nothing of its own.
        let mut node = accesskit::Node::new(Role::GenericContainer);
        el("k", Some("text")).write_a11y_info(&mut node);
        assert_eq!(node, accesskit::Node::new(Role::GenericContainer));
    }
}
