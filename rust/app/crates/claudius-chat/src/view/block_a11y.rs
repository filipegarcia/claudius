//! A text block's accessibility nodes on screen (U22f): an element around
//! the block's `TextView` that adds no layout node and draws nothing, and,
//! while an assistive technology is connected, pushes the block's [`Plan`]
//! as GPUI synthetic children.
//!
//! What gpui-pre 0.3.12 gives (`window/a11y.rs`, `element.rs:123-136`), and
//! how this uses it:
//!
//! - `Element::a11y_synthetic_children` runs after the element's prepaint,
//!   only in a frame with accessibility active and only for an element with
//!   an id and a role. The element here has the `GenericContainer` role:
//!   AccessKit's adapters leave such a node out and give its children to
//!   the nearest ancestor they keep (`accesskit_consumer::common_filter`),
//!   which is the message's Article (U22e). So the blocks' nodes sit among
//!   the row's cards and controls in drawing order, and the row's own role
//!   and name are untouched.
//! - `A11ySubtreeBuilder::push_child` takes a raw `accesskit::Node` (any
//!   role, value or state) but only as a leaf of the element's node. A
//!   nested node (a list's items, a paragraph's links) is pushed the same
//!   way with its parent's child list naming it, and the block's own list
//!   is then written back through `parent_node()` ([`Plan::block_children`]).
//! - The builder has no actions. `Window::on_a11y_action` takes any node
//!   id, and GPUI clears its listeners every frame, so each link's `Click`
//!   is registered in this element's paint ([`link_click`]).
//!
//! None of this runs in a headless test: GPUI's test window never turns
//! accessibility on. The tests cover the plan ([`crate::markdown_a11y`]),
//! the cache, [`link_click`], and that the element changes no layout.

use std::sync::Arc;

use gpui_kit::accesskit::{self, Action, NodeId};
use gpui_kit::{
    A11ySubtreeBuilder, AnyElement, App, Bounds, ClickEvent, Element, ElementId, GlobalElementId,
    InspectorElementId, IntoElement, LayoutId, Pixels, Role, SharedString, Window,
};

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

/// `child`, with `plan`'s nodes under it for a screen reader.
pub(super) struct BlockA11y {
    id: ElementId,
    child: AnyElement,
    plan: Option<Arc<Plan>>,
    /// This frame's link nodes, from the push to the paint.
    clicks: Vec<(NodeId, SharedString)>,
}

/// `child` under the id `a11y-<key>`; `plan` is `None` while no assistive
/// technology is connected, and the element is then only its child.
pub(super) fn block_a11y(key: &str, child: AnyElement, plan: Option<Arc<Plan>>) -> BlockA11y {
    BlockA11y {
        id: ElementId::Name(SharedString::from(format!("a11y-{key}"))),
        child,
        plan: plan.filter(|p| !p.is_empty()),
        clicks: Vec::new(),
    }
}

impl IntoElement for BlockA11y {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for BlockA11y {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
        for (id, url) in self.clicks.drain(..) {
            let menu_url = url.clone();
            window.on_a11y_action(id, Action::Click, move |_, window, cx| {
                link_click(&url, window, cx)
            });
            window.on_a11y_action(id, Action::ShowContextMenu, move |_, window, cx| {
                link_menu(&menu_url, window, cx)
            });
        }
    }

    fn a11y_role(&self) -> Option<Role> {
        self.plan.as_ref().map(|_| Role::GenericContainer)
    }

    fn write_a11y_info(&self, _: &mut accesskit::Node) {}

    fn a11y_synthetic_children(&mut self, _: &mut (), builder: &mut A11ySubtreeBuilder) {
        let Some(plan) = &self.plan else { return };
        let ids: Vec<NodeId> = (0..plan.len())
            .map(|i| builder.synthetic_node_id(i))
            .collect();
        let block = builder.parent_node();
        let (bounds, drawn) = (block.bounds(), block.children().to_vec());
        for (id, node) in plan.realize(&ids, &drawn, bounds) {
            builder.push_child(id, node);
        }
        builder
            .parent_node()
            .set_children(plan.block_children(&drawn, &ids));
        self.clicks = plan.clicks(&ids);
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::div;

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
