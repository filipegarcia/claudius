//! The window's whole accessibility tree, as GPUI built it (U22n).
//!
//! GPUI builds an accessibility tree only while an assistive technology is
//! connected. The vendored gpui-pre's test window can now simulate one
//! (`VisualTestContext::simulate_a11y_activation`), and
//! `Window::debug_a11y_tree_update` returns the last frame's tree. [`Tree`]
//! reads it: what [`crate::probe`] can't see of one element (the parents and
//! children, the reading order, which node is reported as focused, the
//! synthetic children such as text runs, the bounds GPUI wrote), and
//! [`Tree::text`], a text rendering of the whole window with no node ids, for
//! goldens.

use std::collections::HashMap;
use std::fmt::Write as _;

use gpui_kit::Window;
use gpui_kit::accesskit::{self, NodeId, Role, Toggled};

/// One frame's accessibility tree.
#[derive(Clone, Debug)]
pub struct Tree {
    root: NodeId,
    focus: NodeId,
    nodes: HashMap<NodeId, accesskit::Node>,
    parents: HashMap<NodeId, NodeId>,
}

impl Tree {
    /// `window`'s last frame's tree; `None` until a frame was drawn with an
    /// assistive technology connected.
    pub fn of(window: &Window) -> Option<Tree> {
        window.debug_a11y_tree_update().map(Tree::from_update)
    }

    /// The tree of a tree update.
    pub fn from_update(update: &accesskit::TreeUpdate) -> Tree {
        let nodes: HashMap<NodeId, accesskit::Node> = update.nodes.iter().cloned().collect();
        let mut parents = HashMap::new();
        for (id, node) in &update.nodes {
            for child in node.children() {
                parents.insert(*child, *id);
            }
        }
        Tree {
            root: update.tree.as_ref().map_or(NodeId(0), |t| t.root),
            focus: update.focus,
            nodes,
            parents,
        }
    }

    pub fn root(&self) -> NodeId {
        self.root
    }

    /// The node reported as focused: the focused element's, or the active
    /// descendant it lets stand in for it.
    pub fn focus(&self) -> NodeId {
        self.focus
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    pub fn node(&self, id: NodeId) -> Option<&accesskit::Node> {
        self.nodes.get(&id)
    }

    pub fn parent(&self, id: NodeId) -> Option<NodeId> {
        self.parents.get(&id).copied()
    }

    /// `id`'s children, in reading order.
    pub fn children(&self, id: NodeId) -> &[NodeId] {
        self.nodes.get(&id).map_or(&[], |n| n.children())
    }

    /// Every node under `id` (not `id`), in reading order.
    pub fn descendants(&self, id: NodeId) -> Vec<NodeId> {
        let mut out = Vec::new();
        self.walk(id, &mut out);
        out
    }

    fn walk(&self, id: NodeId, out: &mut Vec<NodeId>) {
        for &child in self.children(id) {
            out.push(child);
            self.walk(child, out);
        }
    }

    /// Every node of the tree in reading order (the root first) that
    /// `pred` accepts.
    pub fn find_all(&self, pred: impl Fn(&accesskit::Node) -> bool) -> Vec<NodeId> {
        std::iter::once(self.root)
            .chain(self.descendants(self.root))
            .filter(|id| self.nodes.get(id).is_some_and(&pred))
            .collect()
    }

    /// The node with `role` named (label) or valued `text`.
    ///
    /// # Panics
    ///
    /// If more than one node matches.
    pub fn find(&self, role: Role, text: &str) -> Option<NodeId> {
        let found = self
            .find_all(|n| n.role() == role && (n.label() == Some(text) || n.value() == Some(text)));
        assert!(
            found.len() < 2,
            "{} {role:?} nodes are named {text:?}",
            found.len()
        );
        found.first().copied()
    }

    /// The `TextRun` nodes under `id`, in reading order.
    pub fn text_runs(&self, id: NodeId) -> Vec<NodeId> {
        self.descendants(id)
            .into_iter()
            .filter(|d| self.nodes[d].role() == Role::TextRun)
            .collect()
    }

    /// The whole tree as text, one node a line, indented under its parent:
    /// the role, then the name, value, description and states, `*` on the
    /// node reported as focused, and `controls=` naming the nodes a node
    /// controls. No ids, bounds or text runs, so it stays the same from run
    /// to run and between machines (a goldens' format). Values longer than
    /// 80 characters are cut.
    pub fn text(&self) -> String {
        let mut out = String::new();
        self.write(self.root, 0, &mut out);
        out
    }

    fn write(&self, id: NodeId, depth: usize, out: &mut String) {
        let Some(node) = self.nodes.get(&id) else {
            return;
        };
        if node.role() == Role::TextRun {
            return;
        }
        let _ = write!(out, "{}{:?}", "  ".repeat(depth), node.role());
        if id == self.focus {
            out.push_str(" *");
        }
        out.push_str(&describe(node));
        let controls: Vec<String> = node
            .controls()
            .iter()
            .filter_map(|c| self.nodes.get(c))
            .map(|c| format!("{:?}{}", c.role(), name(c)))
            .collect();
        if !controls.is_empty() {
            let _ = write!(out, " controls=[{}]", controls.join(", "));
        }
        out.push('\n');
        for &child in node.children() {
            self.write(child, depth + 1, out);
        }
    }
}

/// `s`, cut at 80 characters (the caller quotes it with `{:?}`, which
/// escapes line breaks).
fn cut(s: &str) -> String {
    if s.chars().count() > 80 {
        let mut t: String = s.chars().take(80).collect();
        t.push_str("...");
        t
    } else {
        s.to_owned()
    }
}

fn name(node: &accesskit::Node) -> String {
    match node.label() {
        Some(l) => format!(" {:?}", cut(l)),
        None => String::new(),
    }
}

/// A node's name, value, description and states, each ` key=value`.
fn describe(node: &accesskit::Node) -> String {
    let mut s = name(node);
    if let Some(v) = node.value() {
        let _ = write!(s, " value={:?}", cut(v));
    }
    if let Some(v) = node.description() {
        let _ = write!(s, " description={:?}", cut(v));
    }
    if let Some(v) = node.placeholder() {
        let _ = write!(s, " placeholder={:?}", cut(v));
    }
    if let Some(v) = node.level() {
        let _ = write!(s, " level={v}");
    }
    if let Some(v) = node.is_selected() {
        let _ = write!(s, " selected={v}");
    }
    if let Some(v) = node.is_expanded() {
        let _ = write!(s, " expanded={v}");
    }
    if let Some(v) = node.toggled() {
        let v = match v {
            Toggled::True => "true",
            Toggled::False => "false",
            Toggled::Mixed => "mixed",
        };
        let _ = write!(s, " toggled={v}");
    }
    if let (Some(p), Some(n)) = (node.position_in_set(), node.size_of_set()) {
        let _ = write!(s, " {p}/{n}");
    } else if let Some(n) = node.size_of_set() {
        let _ = write!(s, " size={n}");
    }
    if node.is_disabled() {
        s.push_str(" disabled");
    }
    if node.is_modal() {
        s.push_str(" modal");
    }
    if let Some(live) = node.live() {
        let _ = write!(s, " live={live:?}");
    }
    if let Some(v) = node.keyboard_shortcut() {
        let _ = write!(s, " keys={v:?}");
    }
    if let Some(v) = node.url() {
        let _ = write!(s, " url={:?}", cut(v));
    }
    if let Some(v) = node.author_id() {
        let _ = write!(s, " id={v:?}");
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn update() -> accesskit::TreeUpdate {
        let mut root = accesskit::Node::new(Role::Window);
        root.set_label("Claudius");
        root.set_children(vec![NodeId(1), NodeId(3)]);
        let mut field = accesskit::Node::new(Role::TextInput);
        field.set_label("Search");
        field.set_controls(vec![NodeId(3)]);
        field.set_children(vec![NodeId(2)]);
        let mut run = accesskit::Node::new(Role::TextRun);
        run.set_value("abc");
        let mut list = accesskit::Node::new(Role::ListBox);
        list.set_label("Results");
        list.set_children(vec![NodeId(4)]);
        let mut option = accesskit::Node::new(Role::ListBoxOption);
        option.set_label(
            "A very long option label that goes on and on past the eighty characters a line keeps",
        );
        option.set_selected(true);
        option.set_position_in_set(1);
        option.set_size_of_set(1);
        accesskit::TreeUpdate {
            nodes: vec![
                (NodeId(0), root),
                (NodeId(1), field),
                (NodeId(2), run),
                (NodeId(3), list),
                (NodeId(4), option),
            ],
            tree: Some(accesskit::Tree::new(NodeId(0))),
            tree_id: accesskit::TreeId::ROOT,
            focus: NodeId(4),
        }
    }

    #[test]
    fn the_text_has_no_ids_and_no_runs() {
        let tree = Tree::from_update(&update());
        assert_eq!(
            tree.text(),
            "Window \"Claudius\"\n  \
             TextInput \"Search\" controls=[ListBox \"Results\"]\n  \
             ListBox \"Results\"\n    \
             ListBoxOption * \"A very long option label that goes on and on past the eighty characters a line k...\" selected=true 1/1\n"
        );
    }

    #[test]
    fn the_tree_reads_parents_children_and_runs() {
        let tree = Tree::from_update(&update());
        assert_eq!(tree.len(), 5);
        assert_eq!(tree.parent(NodeId(4)), Some(NodeId(3)));
        assert_eq!(tree.children(NodeId(0)), [NodeId(1), NodeId(3)]);
        assert_eq!(tree.text_runs(NodeId(1)), [NodeId(2)]);
        assert_eq!(tree.find(Role::ListBox, "Results"), Some(NodeId(3)));
        assert_eq!(tree.focus(), NodeId(4));
    }
}
