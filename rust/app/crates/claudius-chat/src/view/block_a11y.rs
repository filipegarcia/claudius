//! A text block's accessibility nodes on screen (U22f): wraps
//! [`claudius_a11y::BlockA11y`] with the transcript's link click and context
//! menu handlers (`claudius-context-menu`).
//!
//! None of this runs in a headless test: GPUI's test window never turns
//! accessibility on. The tests cover the plan ([`crate::markdown_a11y`]),
//! the cache, [`link_click`], and that the element changes no layout; and
//! (U22f4) which plans a frame would push, under which element, in which
//! order: with a [`PushLog`], each element records its plan in its
//! prepaint, which GPUI runs just before it asks for the synthetic
//! children, in the same tree order.
//!
//! The text drawn without markdown (U22f4, [`crate::text_a11y`]) is pushed
//! by the same element, one around each text.
//!
//! The push log is a thin wrapper here ([`Logged`]), not a part of
//! claudius-a11y's element (U22f5): only the tests read it, claudius-chat
//! has no `test-support` feature to put it behind (its tests build the
//! library as the app does), and a wrapper that is the block's own element
//! method for method leaves claudius-a11y's element as it is. It wraps a
//! block only while the view logs ([`TranscriptView::set_a11y_always`]),
//! so the app draws claudius-a11y's element itself.
//!
//! [`TranscriptView::set_a11y_always`]: super::TranscriptView::set_a11y_always

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use claudius_a11y::BlockA11y;
use gpui_kit::accesskit::{self, Role};
use gpui_kit::{
    A11ySubtreeBuilder, AnyElement, App, Bounds, ClickEvent, Element, ElementId, GlobalElementId,
    InspectorElementId, IntoElement, LayoutId, Pixels, SharedString, Window,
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

/// `child` under the id `a11y-<key>`; `plan` is `None` while no assistive
/// technology is connected, and the element is then only its child.
pub(super) fn block_a11y(key: &str, child: AnyElement, plan: Option<Arc<Plan>>) -> BlockA11y {
    claudius_a11y::block_a11y(key, child, plan)
        .on_link_click(link_click)
        .on_link_menu(link_menu)
}

/// A plan a frame pushed (U22f4): what the tests can see of the push.
#[derive(Clone, Debug)]
pub struct Pushed {
    /// The pushing element's id path, outermost first: the row's
    /// `row-<key>`, the cards' ids, its own `a11y-<key>` last.
    pub path: Vec<String>,
    pub plan: Arc<Plan>,
}

impl Pushed {
    /// The cache key the element pushed under (its id less `a11y-`).
    pub fn key(&self) -> &str {
        let last = self.path.last().map_or("", String::as_str);
        last.strip_prefix("a11y-").unwrap_or(last)
    }
}

/// Where a frame's pushes are recorded, in push order.
pub(super) type PushLog = Rc<RefCell<Vec<Pushed>>>;

/// `block` (made from `plan`), recording in `log` each frame it pushes
/// `plan`; without a log or a plan, `block` itself.
pub(super) fn logged(
    block: BlockA11y,
    plan: Option<Arc<Plan>>,
    log: Option<PushLog>,
) -> AnyElement {
    match (plan, log) {
        (Some(plan), Some(log)) => Logged { block, plan, log }.into_any_element(),
        _ => block.into_any_element(),
    }
}

/// claudius-a11y's [`BlockA11y`] with the push log (U22f5 moved the element
/// there; the log stays here, see the module doc). It is the same element:
/// each `Element` method is the block's own, so it has the block's id,
/// layout, role, nodes and link actions; its prepaint records the push
/// first, then runs the block's.
pub(super) struct Logged {
    block: BlockA11y,
    plan: Arc<Plan>,
    log: PushLog,
}

impl IntoElement for Logged {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for Logged {
    type RequestLayoutState = <BlockA11y as Element>::RequestLayoutState;
    type PrepaintState = <BlockA11y as Element>::PrepaintState;

    fn id(&self) -> Option<ElementId> {
        self.block.id()
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        self.block.source_location()
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        self.block.request_layout(id, inspector_id, window, cx)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        // GPUI asks an element for its synthetic children only when it has
        // an id and a role, and the block has a role only with nodes to
        // push (an empty plan has none).
        if let (Some(id), Some(_)) = (id, self.block.a11y_role()) {
            self.log.borrow_mut().push(Pushed {
                path: id.iter().map(ToString::to_string).collect(),
                plan: self.plan.clone(),
            });
        }
        self.block
            .prepaint(id, inspector_id, bounds, state, window, cx)
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.block.paint(
            id,
            inspector_id,
            bounds,
            request_layout,
            prepaint,
            window,
            cx,
        );
    }

    fn a11y_role(&self) -> Option<Role> {
        self.block.a11y_role()
    }

    fn write_a11y_info(&self, node: &mut accesskit::Node) {
        self.block.write_a11y_info(node);
    }

    fn a11y_synthetic_children(
        &mut self,
        prepaint: &mut Self::PrepaintState,
        builder: &mut A11ySubtreeBuilder,
    ) {
        self.block.a11y_synthetic_children(prepaint, builder);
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

    fn logged_el(key: &str, markdown: &str) -> Logged {
        let plan = Arc::new(encode(&blocks(markdown, true)));
        Logged {
            block: block_a11y(key, div().into_any_element(), Some(plan.clone())),
            plan,
            log: PushLog::default(),
        }
    }

    /// The push log's wrapper is the block to GPUI: the same id (the
    /// synthetic ids hash it, and the log reads it), the same role, and
    /// nothing written of its own.
    #[test]
    fn a_logged_block_is_the_block() {
        for (key, markdown) in [("t:m1:0", "text"), ("k", ""), ("u:m2:1", "# Title\n\nbody")] {
            let (logged, block) = (logged_el(key, markdown), el(key, Some(markdown)));
            assert_eq!(logged.id(), block.id(), "{key}");
            assert_eq!(logged.a11y_role(), block.a11y_role(), "{key}");
            let mut node = accesskit::Node::new(Role::GenericContainer);
            logged.write_a11y_info(&mut node);
            assert_eq!(node, accesskit::Node::new(Role::GenericContainer));
        }
        assert_eq!(logged_el("k", "").a11y_role(), None);
        assert_eq!(
            logged_el("k", "text").a11y_role(),
            Some(Role::GenericContainer)
        );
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
