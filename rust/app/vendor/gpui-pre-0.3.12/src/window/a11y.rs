//! Accessibility support, provided by [AccessKit][accesskit].
//!
//! There are user-facing guide-level docs [here](crate::_accessibility).
//!
//! ## Architecture
//!
//! ```text
//!                              ┌────────────────────────────────┐   ┌─────────────────────┐
//!                           ┌─▶│ AccessKit Adapter (MacOS)      │◀─▶│ MacOS System APIs   │
//!                           │  └────────────────────────────────┘   └─────────────────────┘
//!                           │
//! ┌──────┐   ┌───────────┐  │  ┌────────────────────────────────┐   ┌─────────────────────┐
//! │ GPUI │◀─▶│ AccessKit │◀─┼─▶│ AccessKit Adapter (Windows)    │◀─▶│ Windows System APIs │
//! └──────┘   └───────────┘  │  └────────────────────────────────┘   └─────────────────────┘
//!                           │
//!                           │  ┌────────────────────────────────┐   ┌─────────────────────┐
//!                           └─▶│ AccessKit Adapter (Linux)      │◀─▶│ dbus                │
//!                              └────────────────────────────────┘   └─────────────────────┘
//! ```
//!
//! In order for GPUI apps to be usable for people using assistive technology,
//! we must do a few things:
//! - Inform the system when the UI changes meaningfully. This includes:
//!   - Reporting new/removed/changed UI elements
//!   - *Not* reporting irrelevant UI changes, e.g. an invisible `div()` being
//!     added.
//!   - Reporting the appearance and capabilities of each UI element. For example:
//!     - What does this piece of text say?
//!     - How far along is this progress bar?
//!     - Can this node be focused?
//!     - Can this node have a value directly assigned? (e.g. a slider)
//! - Allowing the system to interact with the UI by dispatching actions to
//!   nodes. Note that AccessKit has its own [`Action`] type, which is not the
//!   [`crate::Action`] trait.
//! - Activate and deactivate accessibility features when requested by the
//!   system.
//!
//! Activating and deactivating at the right time is trivial, so I won't go into
//! detail here. The other two are almost orthogonal in implementation.
//!
//! The state for both lives in the [`A11y`] struct in this module.
//!
//! ### Reporting UI changes
//!
//! Every frame, we build a [`TreeUpdate`] and send it to the platform-specific
//! adapter. A [`TreeUpdate`] is a representation of a subset of the UI tree.
//! When the adapter receives the update, it diffs it against the previous
//! update, and calls platform-specific APIs to inform screen readers about the
//! changes. Nodes may have been created, destroyed, or updated.
//!
//! Each node has an ID, and this ID *should* be stable across frames. If a
//! node's ID changes, then, from AccessKit's point of view, it is a different
//! node.
//!
//! We derive the node ID from the [`GlobalElementId`] in
//! [`GlobalElementId::accesskit_node_id`]. Nodes without [`GlobalElementId`]s
//! cannot produce an AccessKit [`NodeId`], and so are not included in the
//! accessibility tree. We try to warn when using accessibility APIs on
//! [`div()`] without setting an ID.
//!
//! This all happens in [`Drawable::prepaint`]. The [`A11y`] struct maintains a
//! stack of nodes during prepainting, which we can use to calculate the
//! [`NodeId`]s, and record parent-child relationships. Once all [`Element`]s in
//! a frame have been prepainted, we send the resulting [`TreeUpdate`] object to
//! the adapter and the screen reader can announce the changes.
//!
//! #### Synthetic children
//!
//! Additionally, some nodes can register "synthetic children" using
//! [`Element::a11y_synthetic_children`]. Normally, one accesskit node is pushed
//! for every [`Element`] with a role and id. However, sometimes a single
//! element may want to produce many accesskit nodes. These extra nodes are
//! referred to as "synthetic children" of the element providing a non-default
//! [`Element::a11y_synthetic_children`] implementation.
//!
//! The user is provided a builder-style API using [`A11ySubtreeBuilder`], which
//! allows them to create push nodes that are children of the current node, as
//! well as modify the current node itself.
//!
//! GPUI calls this callback *after* prepainting (and just before popping the
//! corresponding element), since this step may need prepaint information to be
//! available. In the future, we may want to add prepaint information more
//! generally to [`Element::write_a11y_info`], but for now that's not necessary.
//!
//! ### Responding to actions
//!
//! On adapter creation, we provide a callback to the adapter, which can be used
//! to dispatch actions. This callback forwards to [`A11y::action_listeners`], a
//! mapping from [`NodeId`]s to action handlers (basically just `Box<dyn
//! Fn()>`).
//!
//! This is populated in:
//! - [`Window::on_a11y_action`], which is called by:
//! - [`Interactivity::paint`], which is called by:
//! - [`StatefulInteractiveElement::on_a11y_action`], which is a public-facing API
//!
//! These are cleared at the start of a frame, and re-populated during painting.
//!
//! [`NodeId`]: accesskit::NodeId

use crate::*;

pub(crate) mod debug;

use crate::{App, Bounds, FocusId, Pixels, SharedString, Window};
use accesskit::{Action, NodeId, TreeUpdate};
use collections::{FxHashMap, FxHashSet};
use smallvec::SmallVec;
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

/// The fixed AccessKit node ID used for the root of every window's a11y tree.
pub(crate) const ROOT_NODE_ID: NodeId = NodeId(0);

/// A listener for an accessibility action on a specific node.
pub(crate) type A11yActionListener =
    Box<dyn FnMut(Option<&accesskit::ActionData>, &mut Window, &mut App) + 'static>;

/// Per-window accessibility state.
///
/// Manages the AccessKit tree that is built each frame and the mappings
/// needed to dispatch incoming action requests back to the right elements.
pub(crate) struct A11y {
    /// Whether accessibility has been [forcibly disabled] for this window.
    ///
    /// [forcibly disabled]: crate::Application::new_inaccessible
    force_disabled: bool,
    /// Whether a11y features have been requested by the system.
    ///
    /// Updated by AccessKit using callbacks provided to the adapter. Can change
    /// halfway through a frame.
    active_flag: Arc<AtomicBool>,
    /// Whether a11y features are active for *this specific frame*.
    ///
    /// At the start of each frame, we load [`Self::active_flag`] (using
    /// [`Self::sync_active_flag`]) and use this to determine whether we
    /// should construct a [`TreeUpdate`] for this frame. It's important that
    /// this value is stable within a frame, because the builder API exposed by
    /// this type maintains a stack of nodes and each must be pushed and popped
    /// exactly once.
    ///
    /// At the end of the frame, we re-call [`Self::sync_active_flag`] to
    /// determine whether we should actually send the finished [`TreeUpdate`].
    active_this_frame: bool,
    pub(crate) nodes: A11yNodeBuilder,
    pub(crate) focus_ids: FxHashMap<NodeId, FocusId>,
    pub(crate) node_bounds: FxHashMap<NodeId, Bounds<Pixels>>,
    pub(crate) action_listeners: FxHashMap<NodeId, Vec<(Action, A11yActionListener)>>,
    /// The window's title, used to label the root node so assistive
    /// technology can tell windows apart.
    window_title: Option<SharedString>,
    /// The focus id we most recently reported as having no accessibility node,
    /// used to log at most once per focus change rather than every frame.
    last_focus_without_node: Option<FocusId>,
    /// Retains the last tree update (and, in debug builds, per-node provenance)
    /// so it can be dumped via [`crate::Window::debug_a11y_tree_json`].
    debug: debug::A11yDebug,
    /// Claudius GF929: whether `debug` is filled.
    keep_debug_tree: bool,
    /// Maps a view's [`EntityId`] to its `Render` type name
    #[cfg(debug_assertions)]
    pub(crate) view_type_names: FxHashMap<EntityId, &'static str>,
}

impl A11y {
    pub(crate) fn new(
        active_flag: Arc<AtomicBool>,
        force_disabled: bool,
        window_title: Option<SharedString>,
    ) -> Self {
        Self {
            force_disabled,
            active_flag,
            active_this_frame: false,
            nodes: A11yNodeBuilder::new(),
            focus_ids: FxHashMap::default(),
            node_bounds: FxHashMap::default(),
            action_listeners: FxHashMap::default(),
            window_title,
            last_focus_without_node: None,
            debug: debug::A11yDebug::default(),
            keep_debug_tree: cfg!(any(test, feature = "test-support")),
            #[cfg(debug_assertions)]
            view_type_names: FxHashMap::default(),
        }
    }

    /// Logs (once per focus change) that the focused element is not exposed to
    /// assistive technology because it has no accessibility node. When this
    /// happens, screen readers fall back to announcing the whole window instead
    /// of the focused element. The fix is to give the element both an
    /// `.id(...)` and a `.role(...)`.
    pub(crate) fn note_focus_without_node(&mut self, focus_id: FocusId, reason: &str) {
        if self.last_focus_without_node != Some(focus_id) {
            self.last_focus_without_node = Some(focus_id);
            log::info!(
                "a11y: focused element ({focus_id:?}) has no accessibility node \
                 ({reason}); assistive technology will announce the whole window \
                 instead. Give it both an `.id(...)` and a `.role(...)` to expose it."
            );
        }
    }

    pub(crate) fn set_window_title(&mut self, title: impl Into<SharedString>) {
        self.window_title = Some(title.into());
    }

    /// Ensures that [`Self::is_active`] returns up to date information.
    ///
    /// See the docs for [`Self::active_flag`] and [`Self::active_this_frame`]
    /// for more commentary.
    pub(crate) fn sync_active_flag(&mut self) {
        self.active_this_frame = self.is_enabled() && self.active_flag.load(Ordering::SeqCst);
    }

    pub(crate) fn is_enabled(&self) -> bool {
        !self.force_disabled
    }

    pub(crate) fn is_active(&self) -> bool {
        self.active_this_frame
    }

    pub(crate) fn set_focusable(&mut self, node_id: NodeId, focus_id: FocusId) {
        self.focus_ids.insert(node_id, focus_id);
    }

    /// Report `node_id` as the currently-focused node, if it is present in the
    /// tree.
    ///
    /// Must only be called once per frame.
    pub(crate) fn set_focus(&mut self, node_id: NodeId) {
        // A focused node must have been registered as focusable this frame.
        if !self.focus_ids.contains_key(&node_id) {
            if cfg!(debug_assertions) {
                panic!("set_focus called for a node that was not registered with set_focusable");
            } else {
                log::warn!(
                    "a11y: set_focus called for a node that was not registered with \
                     set_focusable ({node_id:?})"
                );
            }
        }
        if self.nodes.has_node(node_id) {
            // The focused element is properly exposed; reset the dedup so a
            // later focus on a node-less element logs again.
            self.last_focus_without_node = None;
            self.nodes.set_focus(node_id);
        } else {
            // The element registered a focus handle and an id, but never got a
            // node because it has no role.
            if let Some(focus_id) = self.focus_ids.get(&node_id).copied() {
                self.note_focus_without_node(focus_id, "it has an id but no role");
            }
        }
    }

    pub(crate) fn set_active_descendant(&mut self, node_id: NodeId) {
        // The active descendant must be a descendant of the focused container,
        // not the focused node itself.
        if self.nodes.node_is_focused(node_id) {
            if cfg!(debug_assertions) {
                panic!("set_active_descendant called on the focused node");
            } else {
                log::warn!("a11y: set_active_descendant called on the focused node ({node_id:?})");
            }
            return;
        }
        // Claudius U22h3: or when the focused node controls an ancestor of
        // the claimant (`aria_controls`), as a combobox's field keeps the
        // focus for typing while its sibling list shows the active option.
        if self.nodes.has_node(node_id)
            && (self.nodes.focus_is_ancestor_of_current()
                || self.nodes.focus_controls_ancestor_of_current())
        {
            self.nodes.set_active_descendant(node_id);
        }
    }

    /// Claudius U22h3: `node_id` controls the nodes whose author id
    /// ([`accesskit::Node::author_id`]) is one of `author_ids`.
    pub(crate) fn set_controls(&mut self, node_id: NodeId, author_ids: Vec<SharedString>) {
        self.nodes.set_controls(node_id, author_ids);
    }

    /// Claudius GF934: where [`Self::roll_back`] returns to; `None` while
    /// inactive.
    pub(crate) fn checkpoint(&self) -> Option<A11yCheckpoint> {
        self.is_active().then(|| A11yCheckpoint {
            nodes: self.nodes.all_nodes.len(),
            depth: self.nodes.nodes_stack.len(),
            children: self
                .nodes
                .nodes_stack
                .last()
                .map_or(0, |node| node.children().len()),
            focus: self.nodes.focus,
            active_descendant: self.nodes.active_descendant,
            controls: self.nodes.controls.len(),
            #[cfg(any(test, feature = "test-support"))]
            unread: self.nodes.unread.len(),
        })
    }

    /// Claudius GF934: forgets the nodes made since `checkpoint`, as
    /// [`Window::transact`] does with the hitboxes: they are made again.
    pub(crate) fn roll_back(&mut self, checkpoint: A11yCheckpoint) {
        debug_assert_eq!(self.nodes.nodes_stack.len(), checkpoint.depth);
        let nodes = &mut self.nodes;
        nodes.attempt += 1;
        for (id, _) in nodes.all_nodes.drain(checkpoint.nodes..) {
            nodes.seen_ids.remove(&id);
            nodes.scrolled.remove(&id);
            self.node_bounds.remove(&id);
            self.focus_ids.remove(&id);
            #[cfg(debug_assertions)]
            nodes.node_info.remove(&id);
        }
        let seen = &nodes.seen_ids;
        nodes.author_ids.retain(|_, id| seen.contains(id));
        nodes.controls.truncate(checkpoint.controls);
        #[cfg(any(test, feature = "test-support"))]
        nodes.unread.truncate(checkpoint.unread);
        nodes.focus = checkpoint.focus;
        nodes.active_descendant = checkpoint.active_descendant;
        if let Some(node) = nodes.nodes_stack.last_mut() {
            let children = node.children();
            if children.len() > checkpoint.children {
                let children = children[..checkpoint.children].to_vec();
                node.set_children(children);
            }
        }
    }

    /// Clear per-frame state and push the root node to start a new frame.
    pub(crate) fn begin_frame(&mut self) {
        self.focus_ids.clear();
        self.node_bounds.clear();
        self.action_listeners.clear();
        self.nodes.begin_frame(self.window_title.as_ref());
    }

    /// Finalize the tree and produce a [`TreeUpdate`] for the platform adapter.
    pub(crate) fn end_frame(&mut self, frame: debug::FrameDebugInfo) -> TreeUpdate {
        let update = self.nodes.finalize();
        // Claudius GF929: a second copy of every text, for a dump or a test only.
        if self.keep_debug_tree {
            self.debug.capture(
                &update,
                self.nodes.focus,
                self.nodes.active_descendant,
                self.window_title.as_ref(),
                frame,
            );
            #[cfg(debug_assertions)]
            self.debug.capture_node_info(&self.nodes.node_info);
        }
        update
    }

    pub(crate) fn debug_tree_json(&self) -> Option<String> {
        self.debug.to_json()
    }
}

// Claudius U22n: the last frame's tree as AccessKit nodes, for tests that
// read what `debug_a11y_tree_json` leaves out (bounds, text runs, relations).
impl Window {
    /// The last frame's accessibility tree update, as GPUI built it and
    /// sent it to the platform adapter; `None` until a frame was drawn with
    /// accessibility active.
    pub fn debug_a11y_tree_update(&self) -> Option<&TreeUpdate> {
        self.a11y.debug.last_tree_update()
    }

    /// Claudius GF929: whether each frame's tree is kept for
    /// [`Self::debug_a11y_tree_json`] and [`Self::debug_a11y_tree_update`].
    /// Only tests start with it on.
    pub fn keep_debug_a11y_tree(&mut self, keep: bool) {
        self.a11y.keep_debug_tree = keep;
    }

    /// Claudius GF924: the last frame's texts that a screen reader can't
    /// read, in the order drawn (tests).
    #[cfg(any(test, feature = "test-support"))]
    pub fn a11y_unread_texts(&self) -> &[UnreadText] {
        &self.a11y.nodes.unread
    }
}

/// Claudius GF934: a place in a frame's nodes ([`A11y::checkpoint`]).
pub(crate) struct A11yCheckpoint {
    nodes: usize,
    depth: usize,
    /// How many children the current node had.
    children: usize,
    focus: Option<NodeId>,
    active_descendant: Option<NodeId>,
    controls: usize,
    #[cfg(any(test, feature = "test-support"))]
    unread: usize,
}

/// Builder API for synthetic children. See the docs for
/// [`Element::a11y_synthetic_children`].
pub struct A11ySubtreeBuilder<'a> {
    parent_id: NodeId,
    nodes: &'a mut A11yNodeBuilder,
    /// Provenance of the real element whose `a11y_synthetic_children` is
    /// running.
    #[cfg(debug_assertions)]
    creator: debug::NodeCreator,
}

impl<'a> A11ySubtreeBuilder<'a> {
    pub(crate) fn new(parent_id: NodeId, nodes: &'a mut A11yNodeBuilder) -> Self {
        Self {
            parent_id,
            nodes,
            #[cfg(debug_assertions)]
            creator: debug::NodeCreator::default(),
        }
    }

    #[cfg(debug_assertions)]
    pub(crate) fn with_creator(mut self, creator: debug::NodeCreator) -> Self {
        self.creator = creator;
        self
    }

    /// Derive a [`NodeId`] for a synthetic child.
    ///
    /// The generated ID is based on the hash of `key`, as well as the parent's
    /// ID. This means that `key`s must be unique within the same
    /// [`Element::a11y_synthetic_children`] call, but may be duplicated across
    /// different calls.
    pub fn synthetic_node_id(&self, key: impl Hash) -> NodeId {
        let mut hasher = std::hash::DefaultHasher::default();
        self.parent_id.0.hash(&mut hasher);
        key.hash(&mut hasher);
        NodeId(hasher.finish())
    }

    /// Append a synthetic leaf node as a child of this element's node.
    ///
    /// Returns `false` if a node with this id is already present in the tree,
    /// in which case the node is discarded.
    pub fn push_child(&mut self, id: NodeId, node: accesskit::Node) -> bool {
        let pushed = self.nodes.push_leaf(id, node);
        #[cfg(debug_assertions)]
        if pushed {
            self.nodes.record_node_info(
                id,
                debug::NodeDebugInfo {
                    synthetic: true,
                    view: self.creator.view,
                    element_id: self.creator.element_id.clone(),
                    source_location: self.creator.source_location,
                },
            );
        }
        pushed
    }

    /// A mutable reference to the parent node.
    pub fn parent_node(&mut self) -> &mut accesskit::Node {
        self.nodes
            .current_node_mut()
            .expect("A11ySubtreeBuilder exists only while its element's node is on the stack")
    }
}

/// Claudius GF925: scrolls a target of a scroll area into its view, by the
/// least, and returns the part of it that shows then.
pub(crate) type A11yReveal = Rc<dyn Fn(Bounds<Pixels>, &mut Window, &mut App) -> Bounds<Pixels>>;

/// Claudius GF925: a scroll area, and the one around it.
pub(crate) struct A11yScroller {
    pub(crate) reveal: A11yReveal,
    pub(crate) parent: Option<Rc<A11yScroller>>,
}

pub(crate) struct A11yNodeBuilder {
    /// Claudius GF924: whether the texts drawn now have nodes, and the ones
    /// drawn unread.
    pub(crate) texts: TextNodes,
    #[cfg(any(test, feature = "test-support"))]
    unread: Vec<UnreadText>,
    /// Claudius GF935: whether what is prepainted now is invisible.
    pub(crate) hidden: bool,
    /// Claudius GF935: how often nodes were forgotten ([`A11y::roll_back`]).
    attempt: usize,
    /// Claudius GF925: the innermost scroll area being prepainted, and this
    /// frame's nodes in one with their bounds (in device pixels).
    pub(crate) scroller: Option<Rc<A11yScroller>>,
    pub(crate) scrolled: FxHashMap<NodeId, (accesskit::Rect, Rc<A11yScroller>)>,
    ids_stack: SmallVec<[NodeId; 16]>,
    nodes_stack: SmallVec<[accesskit::Node; 16]>,
    /// This is the exact type required by accesskit, so we can't just make it a
    /// `HashMap<NodeId, Node>` to remove the need for `seen_ids`
    all_nodes: Vec<(NodeId, accesskit::Node)>,
    seen_ids: FxHashSet<NodeId>,
    /// The node that GPUI considers focused. Note that this may be different to
    /// what is reported to accesskit - see [`Self::active_descendant`]
    focus: Option<NodeId>,
    /// If a node calls `.aria_active_descendant()`, AND an ancestor is focused,
    /// override it as the focused node. This supports the "active descendant"
    /// pattern, which allows a focused container to act as if a descendant is
    /// focused.
    active_descendant: Option<NodeId>,
    /// Claudius U22h3: this frame's nodes by author id (the first one with
    /// each id), and the nodes that named others they control by author id.
    author_ids: FxHashMap<String, NodeId>,
    controls: Vec<(NodeId, Vec<SharedString>)>,
    #[cfg(debug_assertions)]
    node_info: FxHashMap<NodeId, debug::NodeDebugInfo>,
}

/// Claudius GF935: a place among the children of the node being drawn, as
/// [`Window::a11y_place`] gives it.
#[derive(Clone, Copy, Debug)]
pub struct A11yPlace {
    parent: NodeId,
    pub(crate) index: usize,
    attempt: usize,
}

/// Claudius GF924: whether plain texts have nodes where they are drawn.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum TextNodes {
    /// Nothing around them said.
    #[default]
    Unset,
    On,
    /// Off, also in a scope inside: a hidden subtree, a second copy.
    Never,
}

/// Claudius GF924: a text drawn without a node of its own that says it (tests).
#[cfg(any(test, feature = "test-support"))]
#[derive(Clone, Debug, PartialEq)]
pub struct UnreadText {
    /// The text.
    pub text: SharedString,
    /// The control around it that doesn't say it either; `None` when it isn't
    /// in one.
    pub lost_in: Option<accesskit::Role>,
}

/// A control whose name stands for the texts in it.
fn speaks_for_its_texts(role: accesskit::Role) -> bool {
    use accesskit::Role::*;
    matches!(
        role,
        Button
            | DefaultButton
            | Link
            | CheckBox
            | RadioButton
            | Switch
            | Tab
            | MenuItem
            | MenuItemCheckBox
            | MenuItemRadio
            | MenuListOption
            | ListBoxOption
            | Label
            | Heading
            | Image
            | Math
            | TextInput
            | MultilineTextInput
            | SearchInput
            | PasswordInput
            | NumberInput
            | UrlInput
            | EmailInput
            | ComboBox
            | EditableComboBox
            | Slider
            | ProgressIndicator
            | Splitter
    )
}

/// `text` as it is compared: lower case, white space folded.
#[cfg(any(test, feature = "test-support"))]
fn folded(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    words.join(" ").to_lowercase()
}

impl A11yNodeBuilder {
    /// Claudius GF924: a text element of the ids in `path` was placed at
    /// `bounds`. It gets a static text's node where [`Self::texts`] is on,
    /// unless the control it is in speaks for it.
    pub(crate) fn place_text(&mut self, text: &str, bounds: accesskit::Rect, path: u64) {
        let is_space = |c: char| c.is_ascii_whitespace() || c == '\u{a0}';
        let text = text.trim_matches(is_space);
        if text.is_empty() || self.texts == TextNodes::Never {
            return;
        }
        let control = self
            .nodes_stack
            .iter()
            .rev()
            .find(|node| speaks_for_its_texts(node.role()));
        #[cfg(any(test, feature = "test-support"))]
        {
            let lost_in = control.map(|node| {
                let said = [node.label(), node.value(), node.description()];
                let text = folded(text);
                let says = said
                    .iter()
                    .flatten()
                    .any(|said| folded(said).contains(&text));
                (node.role(), says)
            });
            let unread = match lost_in {
                Some((_, says)) => !says,
                None => self.texts != TextNodes::On,
            };
            if unread {
                self.unread.push(UnreadText {
                    text: text.to_owned().into(),
                    lost_in: lost_in.map(|(role, _)| role),
                });
            }
        }
        if control.is_some() || self.texts != TextNodes::On {
            return;
        }
        let mut n = 0u32;
        let id = loop {
            let mut hasher = std::hash::DefaultHasher::default();
            (path, "a11y-text", text, n).hash(&mut hasher);
            let id = NodeId(hasher.finish());
            if !self.seen_ids.contains(&id) {
                break id;
            }
            n += 1;
        };
        let mut node = accesskit::Node::new(accesskit::Role::Label);
        node.set_value(text);
        node.set_bounds(bounds);
        // A text in a live region is read when a screen reader comes to it;
        // the region's value is what is announced.
        node.set_live(accesskit::Live::Off);
        self.push_leaf(id, node);
    }

    fn new() -> Self {
        Self {
            texts: TextNodes::Unset,
            #[cfg(any(test, feature = "test-support"))]
            unread: Vec::new(),
            hidden: false,
            attempt: 0,
            scroller: None,
            scrolled: FxHashMap::default(),
            ids_stack: SmallVec::new(),
            nodes_stack: SmallVec::new(),
            all_nodes: Vec::new(),
            seen_ids: FxHashSet::default(),
            focus: None,
            active_descendant: None,
            author_ids: FxHashMap::default(),
            controls: Vec::new(),
            #[cfg(debug_assertions)]
            node_info: FxHashMap::default(),
        }
    }

    /// Records provenance for a node already pushed this frame. Debug builds only.
    #[cfg(debug_assertions)]
    pub(crate) fn record_node_info(&mut self, id: NodeId, info: debug::NodeDebugInfo) {
        self.node_info.insert(id, info);
    }

    #[must_use]
    fn can_push(&mut self, id: NodeId) -> bool {
        debug_assert!(!self.ids_stack.is_empty(), "node pushed before push_root");

        if !self.seen_ids.insert(id) {
            debug_assert!(
                false,
                "Duplicate a11y node id: {id:?}. In a release build, this node would be silently discarded from the a11y tree."
            );
            return false;
        }

        true
    }

    /// Push a new node onto the stack. It becomes a child of the current
    /// top-of-stack node.
    ///
    /// Returns `true` if the node was successfully pushed.
    pub(crate) fn push(&mut self, id: NodeId, mut node: accesskit::Node) -> bool {
        if !self.can_push(id) {
            return false;
        }

        self.note_scroller(id, &mut node);
        if self.hidden {
            node.set_hidden();
        }
        if let Some(parent) = self.nodes_stack.last_mut() {
            parent.push_child(id);
        }
        self.note_author_id(id, &node);
        self.ids_stack.push(id);
        self.nodes_stack.push(node);
        true
    }

    /// Claudius GF925: a client can ask for `node` to be scrolled into view,
    /// when it is in a scroll area.
    fn note_scroller(&mut self, id: NodeId, node: &mut accesskit::Node) {
        let Some(scroller) = &self.scroller else {
            return;
        };
        if node.role() == accesskit::Role::TextRun {
            return;
        }
        // A node without its own bounds (a synthetic one) shows its parent's.
        let bounds = node
            .bounds()
            .or_else(|| self.nodes_stack.last().and_then(|parent| parent.bounds()));
        if let Some(bounds) = bounds {
            node.add_action(Action::ScrollIntoView);
            self.scrolled.insert(id, (bounds, scroller.clone()));
        }
    }

    /// Claudius U22h3: remembers `node`'s author id, if it has one.
    fn note_author_id(&mut self, id: NodeId, node: &accesskit::Node) {
        if let Some(author_id) = node.author_id() {
            self.author_ids.entry(author_id.to_owned()).or_insert(id);
        }
    }

    /// Claudius U22h3: `id` controls the nodes with these author ids,
    /// resolved into its `controls` relation when the frame ends (they may
    /// come after it).
    pub(crate) fn set_controls(&mut self, id: NodeId, author_ids: Vec<SharedString>) {
        self.controls.push((id, author_ids));
    }

    /// Claudius U22h3: whether the focused node controls (by author id) a
    /// node on the stack below the current one, an ancestor of it.
    pub(crate) fn focus_controls_ancestor_of_current(&self) -> bool {
        let Some(focus) = self.focus else {
            return false;
        };
        let controlled: SmallVec<[&SharedString; 2]> = self
            .controls
            .iter()
            .filter(|(id, _)| *id == focus)
            .flat_map(|(_, author_ids)| author_ids)
            .collect();
        if controlled.is_empty() {
            return false;
        }
        let ancestor_count = self.nodes_stack.len().saturating_sub(1);
        self.nodes_stack[..ancestor_count].iter().any(|node| {
            node.author_id()
                .is_some_and(|author_id| controlled.iter().any(|c| c.as_ref() == author_id))
        })
    }

    /// Add a leaf node as a child of the current top-of-stack node, without
    /// pushing it onto the stack. Semantically equivalent to a [`Self::push`]
    /// followed by a [`Self::pop`].
    ///
    /// Returns `true` if the node was successfully pushed.
    pub(crate) fn push_leaf(&mut self, id: NodeId, mut node: accesskit::Node) -> bool {
        if !self.can_push(id) {
            return false;
        }

        self.note_scroller(id, &mut node);
        if self.hidden {
            node.set_hidden();
        }
        if let Some(parent) = self.nodes_stack.last_mut() {
            parent.push_child(id);
        }
        self.note_author_id(id, &node);
        self.all_nodes.push((id, node));
        true
    }

    /// Claudius GF935: after the current node's children so far.
    pub(crate) fn place(&self) -> Option<A11yPlace> {
        Some(A11yPlace {
            parent: *self.ids_stack.last()?,
            index: self.nodes_stack.last()?.children().len(),
            attempt: self.attempt,
        })
    }

    /// Claudius GF935: whether `place` is among the nodes this frame keeps.
    pub(crate) fn holds_place(&self, place: A11yPlace) -> bool {
        place.attempt == self.attempt
    }

    /// Claudius GF935: the current node's children from the `from`th on move
    /// to `place`, when it is among the same node's.
    pub(crate) fn move_children(&mut self, from: usize, place: A11yPlace) {
        if !self.holds_place(place) || self.ids_stack.last() != Some(&place.parent) {
            return;
        }
        let Some(node) = self.nodes_stack.last_mut() else {
            return;
        };
        let mut children = node.children().to_vec();
        if place.index < from && from < children.len() {
            children[place.index..].rotate_left(from - place.index);
            node.set_children(children);
        }
    }

    pub(crate) fn current_node_mut(&mut self) -> Option<&mut accesskit::Node> {
        self.nodes_stack.last_mut()
    }

    /// Pop the current node off the stack and finalize it into the all_nodes
    /// list.
    pub(crate) fn pop(&mut self) {
        debug_assert!(self.ids_stack.len() > 1, "pop would remove the root node");

        if let (Some(id), Some(node)) = (self.ids_stack.pop(), self.nodes_stack.pop()) {
            self.all_nodes.push((id, node));
        }
    }

    /// Push the root node to start a new frame.
    fn begin_frame(&mut self, window_title: Option<&SharedString>) {
        self.all_nodes.clear();
        self.ids_stack.clear();
        self.nodes_stack.clear();
        self.seen_ids.clear();
        #[cfg(debug_assertions)]
        self.node_info.clear();
        let mut root_node = accesskit::Node::new(accesskit::Role::Window);
        if let Some(title) = window_title {
            root_node.set_label(title.to_string());
        }

        self.ids_stack.push(ROOT_NODE_ID);
        self.nodes_stack.push(root_node);
        self.focus = None;
        self.active_descendant = None;
        self.author_ids.clear();
        self.controls.clear();
        self.scroller = None;
        self.scrolled.clear();
        self.texts = TextNodes::Unset;
        #[cfg(any(test, feature = "test-support"))]
        self.unread.clear();
    }

    /// Returns whether a node with the given ID has been pushed in this frame.
    pub(crate) fn has_node(&self, id: NodeId) -> bool {
        id == ROOT_NODE_ID || self.seen_ids.contains(&id)
    }

    /// Returns whether `id` is the node currently reported as focused.
    pub(crate) fn node_is_focused(&self, id: NodeId) -> bool {
        self.focus == Some(id)
    }

    pub(crate) fn focus_is_ancestor_of_current(&self) -> bool {
        let Some(focus) = self.focus else {
            return false;
        };

        // The current node is on top of the stack; everything below it is an
        // ancestor.
        let ancestor_count = self.ids_stack.len().saturating_sub(1);
        self.ids_stack[..ancestor_count].contains(&focus)
    }

    pub(crate) fn set_active_descendant(&mut self, id: NodeId) {
        if self
            .active_descendant
            .is_some_and(|existing| existing != id)
        {
            if cfg!(debug_assertions) {
                panic!("active descendant claimed by multiple nodes in one frame");
            } else {
                log::warn!(
                    "a11y: multiple nodes claimed the active descendant this frame; \
                     using last-wins ({id:?})"
                );
            }
        }
        self.active_descendant = Some(id);
    }

    pub(crate) fn set_focus(&mut self, id: NodeId) {
        if self.focus.is_some() {
            if cfg!(debug_assertions) {
                panic!("set_focus called more than once in a single frame");
            } else {
                log::warn!(
                    "a11y: set_focus called more than once in a single frame; \
                     using last-wins ({id:?})"
                );
            }
        }
        self.focus = Some(id);
    }

    fn finalize(&mut self) -> TreeUpdate {
        // Stack should contain only the root node
        debug_assert_eq!(self.ids_stack.len(), 1);
        debug_assert_eq!(self.ids_stack[0], ROOT_NODE_ID);

        if self.ids_stack.len() != 1 {
            log::error!(
                "a11y: Stack imbalance at end of frame: expected 1 (root), got {}. \
                 Some elements may have pushed without popping.",
                self.ids_stack.len()
            );
        }

        // Pop remaining nodes (should just be the root).
        while !self.ids_stack.is_empty() {
            if let (Some(id), Some(node)) = (self.ids_stack.pop(), self.nodes_stack.pop()) {
                self.all_nodes.push((id, node));
            }
        }

        let focus = match self.active_descendant {
            Some(id) if self.has_node(id) => id,
            Some(id) => {
                if cfg!(debug_assertions) {
                    panic!("active_descendant set to {id:?}, which is not in the tree");
                } else {
                    log::warn!("active_descendant set to {id:?}, which is not in the tree");
                    self.focus.unwrap_or(ROOT_NODE_ID)
                }
            }

            _ => self.focus.unwrap_or(ROOT_NODE_ID),
        };

        self.resolve_controls();
        let nodes = std::mem::take(&mut self.all_nodes);
        let update = TreeUpdate {
            nodes,
            tree: Some(accesskit::Tree::new(ROOT_NODE_ID)),
            tree_id: accesskit::TreeId::ROOT,
            focus,
        };

        Self::repair_tree_update(update)
    }

    /// Claudius U22h3: writes each [`Self::set_controls`] node's `controls`
    /// relation, the ids of this frame's nodes with the author ids it named.
    fn resolve_controls(&mut self) {
        for (id, author_ids) in std::mem::take(&mut self.controls) {
            let targets: Vec<NodeId> = author_ids
                .iter()
                .filter_map(|author_id| self.author_ids.get(author_id.as_ref()).copied())
                .filter(|target| *target != id)
                .collect();
            if targets.is_empty() {
                continue;
            }
            if let Some((_, node)) = self
                .all_nodes
                .iter_mut()
                .find(|(node_id, _)| *node_id == id)
            {
                node.set_controls(targets);
            }
        }
    }

    /// Accesskit panics on invalid [`TreeUpdate`]s. This function defensively
    /// checks invariants that accesskit panics on, and tries to fix them.
    fn repair_tree_update(mut update: TreeUpdate) -> TreeUpdate {
        let node_ids: FxHashSet<NodeId> = update.nodes.iter().map(|(id, _)| *id).collect();

        // Focus must point to a node in the tree.
        if !node_ids.contains(&update.focus) {
            log::error!(
                "a11y: Focused node {:?} is not in the tree ({} nodes). \
                 Falling back to root. This is a bug in the a11y tree builder.",
                update.focus,
                update.nodes.len()
            );
            update.focus = ROOT_NODE_ID;
        }

        // Every child reference must point to a node in the update.
        for (id, node) in &mut update.nodes {
            let has_invalid_child = node
                .children()
                .iter()
                .any(|child_id| !node_ids.contains(child_id));
            if has_invalid_child {
                let children = node.children();
                let invalid_count = children
                    .iter()
                    .filter(|child_id| !node_ids.contains(child_id))
                    .count();
                log::error!(
                    "a11y: Node {:?} references {} children not present in the tree. \
                     Stripping invalid child references.",
                    id,
                    invalid_count
                );
                let valid: Vec<NodeId> = children
                    .iter()
                    .copied()
                    .filter(|child_id| node_ids.contains(child_id))
                    .collect();
                node.set_children(valid);
            }
        }

        update
    }
}

#[cfg(test)]
mod tests {
    // Import specific items rather than glob-importing `super`, which would pull
    // in gpui's own `test` attribute macro and shadow the standard one.
    use super::{A11y, A11yNodeBuilder, ROOT_NODE_ID};
    use crate::FocusId;
    use accesskit::{NodeId, Role};
    use std::sync::{Arc, atomic::AtomicBool};

    fn test_node() -> accesskit::Node {
        accesskit::Node::new(Role::GenericContainer)
    }

    fn new_builder() -> A11yNodeBuilder {
        let mut builder = A11yNodeBuilder::new();
        builder.begin_frame(None);
        builder
    }

    fn new_a11y() -> A11y {
        let mut a11y = A11y::new(Arc::new(AtomicBool::new(true)), false, None);
        a11y.begin_frame();
        a11y
    }

    #[test]
    fn accessibility_enabled_is_independent_of_activation() {
        for force_disabled in [false, true] {
            for active in [false, true] {
                let mut a11y = A11y::new(Arc::new(AtomicBool::new(active)), force_disabled, None);
                a11y.sync_active_flag();

                assert_eq!(a11y.is_enabled(), !force_disabled);
                assert_eq!(a11y.is_active(), !force_disabled && active);
            }
        }
    }

    #[test]
    fn active_descendant_honored_when_container_focused() {
        let mut builder = new_builder();
        let container = NodeId(1);
        let item = NodeId(2);

        assert!(builder.push(container, test_node()));
        builder.set_focus(container);
        assert!(builder.push(item, test_node()));

        // The item is on top of the stack; the focused container is its
        // ancestor, so the claim is honored.
        assert!(builder.focus_is_ancestor_of_current());
        builder.set_active_descendant(item);

        builder.pop(); // item
        builder.pop(); // container
        let update = builder.finalize();
        assert_eq!(update.focus, item);
    }

    #[test]
    fn active_descendant_honored_for_deep_descendant() {
        let mut builder = new_builder();
        let container = NodeId(1);
        let group = NodeId(2);
        let item = NodeId(3);

        assert!(builder.push(container, test_node()));
        builder.set_focus(container);
        assert!(builder.push(group, test_node()));
        assert!(builder.push(item, test_node()));

        // The item is a grandchild of the focused container; depth doesn't
        // matter, the focused ancestor is still on the stack.
        assert!(builder.focus_is_ancestor_of_current());
        builder.set_active_descendant(item);

        builder.pop(); // item
        builder.pop(); // group
        builder.pop(); // container
        let update = builder.finalize();
        assert_eq!(update.focus, item);
    }

    #[test]
    fn active_descendant_ignored_when_focus_in_other_subtree() {
        let mut builder = new_builder();
        let focused_container = NodeId(1);
        let focused_leaf = NodeId(2);
        let other_container = NodeId(3);
        let other_item = NodeId(4);

        // First subtree holds real focus.
        assert!(builder.push(focused_container, test_node()));
        assert!(builder.push(focused_leaf, test_node()));
        builder.set_focus(focused_leaf);
        builder.pop(); // focused_leaf
        builder.pop(); // focused_container

        // Second subtree: its item would claim the active descendant, but the
        // focus is not on any of its ancestors, so the gate rejects it.
        assert!(builder.push(other_container, test_node()));
        assert!(builder.push(other_item, test_node()));
        assert!(!builder.focus_is_ancestor_of_current());
        builder.pop(); // other_item
        builder.pop(); // other_container

        let update = builder.finalize();
        assert_eq!(update.focus, focused_leaf);
    }

    #[test]
    fn active_descendant_ignored_when_nothing_focused() {
        let mut builder = new_builder();
        let container = NodeId(1);
        let item = NodeId(2);

        assert!(builder.push(container, test_node()));
        assert!(builder.push(item, test_node()));

        // Nothing is focused (focus defaults to the root window node), so the
        // gate rejects the claim.
        assert!(!builder.focus_is_ancestor_of_current());
        builder.pop();
        builder.pop();

        let update = builder.finalize();
        assert_eq!(update.focus, ROOT_NODE_ID);
    }

    #[test]
    fn regular_focus_used_when_no_active_descendant() {
        let mut builder = new_builder();
        let focused = NodeId(1);

        assert!(builder.push(focused, test_node()));
        builder.set_focus(focused);
        builder.pop();

        let update = builder.finalize();
        assert_eq!(update.focus, focused);
    }

    #[test]
    fn focus_is_ancestor_excludes_self_and_non_ancestors() {
        let mut builder = new_builder();
        let container = NodeId(1);
        let item = NodeId(2);

        assert!(builder.push(container, test_node()));
        builder.set_focus(container);

        // With the focused container itself on top, it is not its own (strict)
        // ancestor, so the gate is false.
        assert!(!builder.focus_is_ancestor_of_current());

        assert!(builder.push(item, test_node()));
        // Now the focused container is a strict ancestor of the item on top.
        assert!(builder.focus_is_ancestor_of_current());

        builder.pop();
        builder.pop();
    }

    // The double-claim guard panics only in debug builds; in release it falls
    // back to last-wins with a warning.
    #[test]
    #[cfg_attr(
        debug_assertions,
        should_panic(expected = "active descendant claimed by multiple nodes")
    )]
    fn multiple_active_descendant_claims_panic_in_debug() {
        let mut builder = new_builder();
        builder.set_active_descendant(NodeId(1));
        builder.set_active_descendant(NodeId(2));
    }

    // Setting focus twice in one frame means two elements both claimed window
    // focus; that panics in debug and falls back to last-wins in release.
    #[test]
    #[cfg_attr(
        debug_assertions,
        should_panic(expected = "set_focus called more than once")
    )]
    fn setting_focus_twice_panics_in_debug() {
        let mut builder = new_builder();
        builder.set_focus(NodeId(1));
        builder.set_focus(NodeId(2));
    }

    // Focusing a node that was never registered as focusable is a bug: panic in
    // debug, warn in release.
    #[test]
    #[cfg_attr(
        debug_assertions,
        should_panic(expected = "was not registered with set_focusable")
    )]
    fn set_focus_without_set_focusable() {
        let mut a11y = new_a11y();
        let node = NodeId(1);
        assert!(a11y.nodes.push(node, test_node()));
        // set_focusable was never called for `node`.
        a11y.set_focus(node);
    }

    // The focused node cannot also be its own active descendant: panic in
    // debug, warn in release.
    #[test]
    #[cfg_attr(debug_assertions, should_panic(expected = "on the focused node"))]
    fn set_active_descendant_on_focused_node() {
        let mut a11y = new_a11y();
        let node = NodeId(1);
        assert!(a11y.nodes.push(node, test_node()));
        a11y.set_focusable(node, FocusId::default());
        a11y.set_focus(node);
        a11y.set_active_descendant(node);
    }

    // Two sibling children of a focused container both claim the active
    // descendant (both pass the focus gate). The second claim is a bug: panic
    // in debug, last-wins + warn in release.
    #[test]
    #[cfg_attr(
        debug_assertions,
        should_panic(expected = "active descendant claimed by multiple nodes")
    )]
    fn two_siblings_claiming_active_descendant() {
        let mut a11y = new_a11y();
        let container = NodeId(1);
        let first = NodeId(2);
        let second = NodeId(3);

        assert!(a11y.nodes.push(container, test_node()));
        a11y.set_focusable(container, FocusId::default());
        a11y.set_focus(container);

        assert!(a11y.nodes.push(first, test_node()));
        a11y.set_active_descendant(first);
        a11y.nodes.pop(); // first

        assert!(a11y.nodes.push(second, test_node()));
        a11y.set_active_descendant(second);
        a11y.nodes.pop(); // second

        a11y.nodes.pop(); // container
    }

    fn with_author_id(author_id: &str) -> accesskit::Node {
        let mut node = test_node();
        node.set_author_id(author_id.to_owned());
        node
    }

    // Claudius U22h3: a focused field that controls its sibling list (by the
    // list's author id) lets an option of that list claim the active
    // descendant, and its `controls` relation names the list.
    #[test]
    fn active_descendant_honored_in_a_list_the_focus_controls() {
        let mut a11y = new_a11y();
        let (field, list, option) = (NodeId(1), NodeId(2), NodeId(3));

        assert!(a11y.nodes.push(field, test_node()));
        a11y.set_controls(field, vec!["results".into()]);
        a11y.set_focusable(field, FocusId::default());
        a11y.set_focus(field);
        a11y.nodes.pop(); // field

        assert!(a11y.nodes.push(list, with_author_id("results")));
        assert!(a11y.nodes.push(option, test_node()));
        assert!(!a11y.nodes.focus_is_ancestor_of_current());
        assert!(a11y.nodes.focus_controls_ancestor_of_current());
        a11y.set_active_descendant(option);
        a11y.nodes.pop(); // option
        a11y.nodes.pop(); // list

        let update = a11y.end_frame(Default::default());
        assert_eq!(update.focus, option);
        let field_node = &update.nodes.iter().find(|(id, _)| *id == field).unwrap().1;
        assert_eq!(field_node.controls(), [list]);
    }

    // Claudius U22h3: a field that controls some other list (or none) leaves
    // the claim ignored, as before.
    #[test]
    fn active_descendant_ignored_in_a_list_the_focus_does_not_control() {
        for controls in [None, Some("other")] {
            let mut a11y = new_a11y();
            let (field, list, option) = (NodeId(1), NodeId(2), NodeId(3));

            assert!(a11y.nodes.push(field, test_node()));
            if let Some(controls) = controls {
                a11y.set_controls(field, vec![controls.into()]);
            }
            a11y.set_focusable(field, FocusId::default());
            a11y.set_focus(field);
            a11y.nodes.pop(); // field

            assert!(a11y.nodes.push(list, with_author_id("results")));
            assert!(a11y.nodes.push(option, test_node()));
            assert!(!a11y.nodes.focus_controls_ancestor_of_current());
            a11y.set_active_descendant(option);
            a11y.nodes.pop(); // option
            a11y.nodes.pop(); // list

            let update = a11y.end_frame(Default::default());
            assert_eq!(update.focus, field, "{controls:?}");
            let field_node = &update.nodes.iter().find(|(id, _)| *id == field).unwrap().1;
            assert!(field_node.controls().is_empty(), "{controls:?}");
        }
    }

    // Claudius U22h3: the controlled list itself is not an ancestor of
    // itself: only its descendants may claim.
    #[test]
    fn the_controlled_list_itself_cannot_claim() {
        let mut a11y = new_a11y();
        let (field, list) = (NodeId(1), NodeId(2));

        assert!(a11y.nodes.push(field, test_node()));
        a11y.set_controls(field, vec!["results".into()]);
        a11y.set_focusable(field, FocusId::default());
        a11y.set_focus(field);
        a11y.nodes.pop(); // field

        assert!(a11y.nodes.push(list, with_author_id("results")));
        assert!(!a11y.nodes.focus_controls_ancestor_of_current());
        a11y.nodes.pop(); // list
    }

    // Node A is focused; node C (a child of the unfocused node B) claims the
    // active descendant. The final tree must still report A as focused.
    #[test]
    fn active_descendant_in_unfocused_subtree_keeps_real_focus() {
        let mut a11y = new_a11y();
        let a = NodeId(1);
        let b = NodeId(2);
        let c = NodeId(3);

        assert!(a11y.nodes.push(a, test_node()));
        a11y.set_focusable(a, FocusId::default());
        a11y.set_focus(a);
        a11y.nodes.pop(); // a

        assert!(a11y.nodes.push(b, test_node()));
        assert!(a11y.nodes.push(c, test_node()));
        a11y.set_active_descendant(c);
        a11y.nodes.pop(); // c
        a11y.nodes.pop(); // b

        let update = a11y.end_frame(Default::default());
        assert_eq!(update.focus, a);
    }
}
