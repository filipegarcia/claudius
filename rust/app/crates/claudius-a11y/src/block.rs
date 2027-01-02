//! Synthetic accessibility trees for opaque text blocks (U22f / U22f5).
//!
//! Rich text widgets such as gpui-kit's `TextView` draw a whole block inside a
//! single element without emitting GPUI accessibility nodes. [`A11yNode`],
//! [`encode`], [`Plan`] and [`BlockA11y`] let any crate expose that block's
//! structure (headings, paragraphs, links, lists, code, tables, images, math)
//! to assistive technologies through GPUI's `Element::a11y_synthetic_children`
//! without adding a layout node or drawing anything.
//!
//! When a view can instead render real GPUI elements for its text and links
//! (as `claudius-community`'s `message_body` does with
//! [`crate::Pressable::pressable`] + [`crate::A11yExtra::a11y_url`]), prefer
//! real elements: synthetic children are only built while an assistive
//! technology is connected and do not create keyboard Tab stops or focus rings.
//!
//! What gpui-pre 0.3.12 gives (`window/a11y.rs`, `element.rs:123-136`), and
//! how [`BlockA11y`] uses it:
//!
//! - `Element::a11y_synthetic_children` runs after the element's prepaint,
//!   only in a frame with accessibility active and only for an element with an
//!   id and a role. [`BlockA11y`] uses `Role::GenericContainer`: AccessKit's
//!   adapters leave such a node out and give its children to the nearest
//!   ancestor they keep (`accesskit_consumer::common_filter`).
//! - `A11ySubtreeBuilder::push_child` takes a raw `accesskit::Node` (any role,
//!   value or state) as a leaf of the element's node. Nested nodes (a list's
//!   items, a paragraph's links) are pushed the same way with their parent's
//!   child list naming them, and the block's own list is written back through
//!   `parent_node()` ([`Plan::block_children`]).
//! - The builder has no actions. `Window::on_a11y_action` takes any node id,
//!   and GPUI clears its listeners every frame, so each link's `Click` and
//!   `ShowContextMenu` handlers are registered in [`BlockA11y::paint`].
//!
//! When the child is a gpui-kit `TextView` (U22a / U22f3), [`BlockA11y`]
//! reads its layout through the vendored gpui-base's `collect_text_geometry`
//! around the child's prepaint, and [`Plan::realize_laid_out`] uses it: each
//! top-level node and its subtree take their own block's bounds (not the
//! whole view's), and each node whose text the view draws gets AccessKit
//! `TextRun` children, one per laid-out row, so a screen reader moves through
//! it by word and character (and the node's bounds are its text's).

use std::cell::RefCell;
use std::hash::{Hash as _, Hasher};
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::accesskit::{self, Action, NodeId, Rect, Role, Toggled};
use gpui_kit::base::text::{BlockGeometry, TextGeometry, collect_text_geometry};
use gpui_kit::{
    A11ySubtreeBuilder, AnyElement, App, Bounds, Element, ElementId, GlobalElementId,
    InspectorElementId, IntoElement, LayoutId, Pixels, SharedString, Window,
};

/// What a synthetic accessibility node represents.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    /// `<h1>`…`<h6>`: the text names it.
    Heading { level: u8 },
    /// `<p>`: the text is its whole content; the children are its runs.
    Paragraph,
    /// A run of plain text.
    Text,
    /// `<a>`: the text names it; a click opens `url`.
    Link { url: String },
    /// `<ul>` / `<ol start>`.
    List { ordered: bool, start: u32 },
    /// `<li>`.
    ListItem,
    /// The item's bullet or number (the CSS `::marker`).
    Marker,
    /// A task item's disabled checkbox.
    CheckBox { checked: bool },
    /// A fenced or indented code block: the text is the code.
    Code { lang: Option<String> },
    /// `<blockquote>`.
    Quote,
    /// `<table>`.
    Table { rows: usize, columns: usize },
    /// `<tr>`.
    Row,
    /// `<th>`: the text names it.
    ColumnHeader,
    /// `<td>`: the text names it.
    Cell,
    /// A typeset formula: the text is its TeX.
    Math { display: bool },
    /// `<img>`: the text is its alt.
    Image,
    /// `<hr>`.
    Rule,
    /// A `<pre>` outside markdown (U22f4: `claudius-chat`'s `text_a11y`):
    /// a group holding its text.
    Pre,
}

/// One node of a block's accessibility tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct A11yNode {
    pub kind: Kind,
    pub text: String,
    pub children: Vec<A11yNode>,
    /// Its `title` attribute, which a browser reads as its description
    /// (U22f4c: `claudius-chat`'s text drawn without markdown).
    pub description: Option<String>,
}

impl A11yNode {
    pub fn new(kind: Kind, text: impl Into<String>) -> A11yNode {
        A11yNode {
            kind,
            text: text.into(),
            children: Vec::new(),
            description: None,
        }
    }

    pub fn with(mut self, children: Vec<A11yNode>) -> A11yNode {
        self.children = children;
        self
    }
}

/// One child slot in a [`Plan`]: either a pushed synthetic node, or a formula
/// drawn by a child element (`drawn[slot]` in document order).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Child {
    Node(usize),
    Formula(usize),
}

/// A block's AccessKit nodes, ready to push: in document order (a parent
/// before its children), without ids, bounds or child lists, which
/// [`Plan::realize`] adds once GPUI has given the ids.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    nodes: Vec<accesskit::Node>,
    /// Each node's children, in reading order (synthetic nodes and formula
    /// slots).
    children: Vec<Vec<Child>>,
    /// The block's own children, in reading order.
    top: Vec<Child>,
    /// How many formulas (`Kind::Math`) the tree has, in document order.
    formulas: usize,
    /// The link nodes and where a click on each goes.
    links: Vec<(usize, SharedString)>,
}

/// A code block's name: "Code, rust", or "Code" without a language.
pub fn code_name(lang: Option<&str>) -> String {
    match lang {
        Some(l) => format!("Code, {l}"),
        None => "Code".to_owned(),
    }
}

/// The AccessKit nodes of a block's tree.
///
/// - A heading, a link, an image, a column header and a cell are named by
///   their text (a label); a heading has its level.
/// - A paragraph, a text run, a list marker and a code block carry their
///   text as the value (AccessKit's static text is a `Label` with a value);
///   a code block is named [`code_name`].
/// - A `<pre>` outside markdown ([`Kind::Pre`], U22f4) is a section: a
///   group with no name, holding its text.
/// - A node with a `title` (U22f4c) has it as its description.
/// - A link takes `Click` and `ShowContextMenu`; a task's checkbox is disabled
///   and checked or not; a list and its items have the set's size and each
///   item's place in it; a table has its row and column counts, a row and a
///   cell their indices.
/// - A formula has no synthetic node here: the view's math plugin draws each
///   one as a `Role::Math` element named by its TeX (U05l). Its slot is
///   recorded in document order so [`Plan::realize`] and
///   [`Plan::block_children`] splice the drawn formula nodes into reading
///   order; its TeX also stays in its paragraph's value.
pub fn encode(nodes: &[A11yNode]) -> Plan {
    let mut plan = Plan::default();
    plan.top = encode_into(nodes, None, &mut plan);
    plan
}

/// `nodes` (siblings) and their subtrees appended to `plan`; their child slots.
/// `in_row`: the table row their parent is, or is in (its cells read it).
fn encode_into(nodes: &[A11yNode], in_row: Option<usize>, plan: &mut Plan) -> Vec<Child> {
    let items = list_items(nodes);
    encode_siblings(nodes, in_row, (0, items), plan)
}

/// How many of `nodes` are list items.
fn list_items(nodes: &[A11yNode]) -> usize {
    nodes.iter().filter(|n| n.kind == Kind::ListItem).count()
}

/// [`encode_into`] for siblings that come after `items.0` list items of
/// their parent's, which has `items.1` in all (U22f2d, [`Plan::splice`]).
fn encode_siblings(
    nodes: &[A11yNode],
    in_row: Option<usize>,
    items: (usize, usize),
    plan: &mut Plan,
) -> Vec<Child> {
    let (mut item, items) = items;
    let (mut row, mut column) = (0, 0);
    let mut ids = Vec::new();
    for n in nodes {
        // 1-based place among the list's items; the table row; the column.
        let (mut at, mut at_row, mut at_column) = (None, None, None);
        let role = match &n.kind {
            Kind::Heading { .. } => Role::Heading,
            Kind::Paragraph => Role::Paragraph,
            Kind::Text => Role::Label,
            Kind::Link { .. } => Role::Link,
            Kind::List { .. } => Role::List,
            Kind::ListItem => {
                item += 1;
                at = Some(item);
                Role::ListItem
            }
            Kind::Marker => Role::ListMarker,
            Kind::CheckBox { .. } => Role::CheckBox,
            Kind::Code { .. } => Role::Code,
            Kind::Quote => Role::Blockquote,
            Kind::Table { .. } => Role::Table,
            Kind::Row => {
                at_row = Some(row);
                row += 1;
                Role::Row
            }
            Kind::ColumnHeader | Kind::Cell => {
                at_row = in_row;
                at_column = Some(column);
                column += 1;
                if n.kind == Kind::ColumnHeader {
                    Role::ColumnHeader
                } else {
                    Role::Cell
                }
            }
            // Drawn by the math plugin as its own node; record its reading-order slot.
            Kind::Math { .. } => {
                let slot = plan.formulas;
                plan.formulas += 1;
                ids.push(Child::Formula(slot));
                continue;
            }
            Kind::Image => Role::Image,
            Kind::Rule => Role::Splitter,
            // AccessKit has no `pre` (Chromium's `kPre`, an AXGroup with
            // no subrole on macOS): a section is drawn the same.
            Kind::Pre => Role::Section,
        };
        let mut node = accesskit::Node::new(role);
        match &n.kind {
            Kind::Heading { level } => {
                node.set_label(n.text.clone());
                node.set_level(usize::from(*level));
            }
            Kind::Paragraph | Kind::Text | Kind::Marker => node.set_value(n.text.clone()),
            Kind::Link { url } => {
                node.set_label(n.text.clone());
                node.set_url(url.clone());
                node.add_action(Action::Click);
                node.add_action(Action::ShowContextMenu);
                plan.links
                    .push((plan.nodes.len(), SharedString::from(url.clone())));
            }
            Kind::Image | Kind::ColumnHeader | Kind::Cell => node.set_label(n.text.clone()),
            Kind::CheckBox { checked } => {
                node.set_toggled(if *checked {
                    Toggled::True
                } else {
                    Toggled::False
                });
                node.set_disabled();
            }
            Kind::Code { lang } => {
                node.set_label(code_name(lang.as_deref()));
                node.set_value(n.text.clone());
            }
            Kind::List { .. } => node.set_size_of_set(n.children.len()),
            Kind::Table { rows, columns } => {
                node.set_row_count(*rows);
                node.set_column_count(*columns);
            }
            Kind::ListItem
            | Kind::Quote
            | Kind::Row
            | Kind::Math { .. }
            | Kind::Rule
            | Kind::Pre => {}
        }
        if let Some(d) = &n.description {
            node.set_description(d.clone());
        }
        if let Some(at) = at {
            node.set_position_in_set(at);
            node.set_size_of_set(items);
        }
        if let Some(r) = at_row {
            node.set_row_index(r);
        }
        if let Some(c) = at_column {
            node.set_column_index(c);
        }
        let index = plan.nodes.len();
        plan.nodes.push(node);
        plan.children.push(Vec::new());
        ids.push(Child::Node(index));
        let below = encode_into(&n.children, at_row, plan);
        plan.children[index] = below;
    }
    ids
}

impl Plan {
    /// How many nodes the block pushes.
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// How many formulas (`Kind::Math`) the block's tree contains, in document
    /// order.
    pub fn formulas(&self) -> usize {
        self.formulas
    }

    /// The nodes in push order, without ids or child lists (the tests).
    pub fn nodes(&self) -> &[accesskit::Node] {
        &self.nodes
    }

    /// Node `i`'s synthetic children, as indices into [`Self::nodes`].
    pub fn children(&self, i: usize) -> Vec<usize> {
        self.children[i]
            .iter()
            .filter_map(|&c| match c {
                Child::Node(idx) => Some(idx),
                Child::Formula(_) => None,
            })
            .collect()
    }

    /// The block's own synthetic children, as indices into [`Self::nodes`].
    pub fn top(&self) -> Vec<usize> {
        self.top
            .iter()
            .filter_map(|&c| match c {
                Child::Node(idx) => Some(idx),
                Child::Formula(_) => None,
            })
            .collect()
    }

    /// The link nodes (indices into [`Self::nodes`]) and their URLs.
    pub fn links(&self) -> &[(usize, SharedString)] {
        &self.links
    }

    /// Whether `drawn` matches the plan's formula slots 1-to-1 and can be
    /// spliced into reading order.
    fn splices_formulas(&self, drawn: &[NodeId]) -> bool {
        !drawn.is_empty() && drawn.len() == self.formulas
    }

    fn resolve(&self, children: &[Child], ids: &[NodeId], drawn: &[NodeId]) -> Vec<NodeId> {
        let splice = self.splices_formulas(drawn);
        children
            .iter()
            .filter_map(|&c| match c {
                Child::Node(idx) => Some(ids[idx]),
                Child::Formula(slot) => splice.then(|| drawn[slot]),
            })
            .collect()
    }

    /// The nodes to push, node `i` under `ids[i]`: each with its children's
    /// ids (splicing `drawn` formulas into reading order when their count
    /// matches [`Self::formulas`]) and `bounds` (the block's: GPUI lays the
    /// text out inside gpui-kit, which doesn't say where each block of it is).
    pub fn realize(
        &self,
        ids: &[NodeId],
        drawn: &[NodeId],
        bounds: Option<Rect>,
    ) -> Vec<(NodeId, accesskit::Node)> {
        self.nodes
            .iter()
            .enumerate()
            .map(|(i, n)| {
                let mut n = n.clone();
                if let Some(b) = bounds {
                    n.set_bounds(b);
                }
                let child_ids = self.resolve(&self.children[i], ids, drawn);
                if !child_ids.is_empty() {
                    n.set_children(child_ids);
                }
                (ids[i], n)
            })
            .collect()
    }

    /// The block node's children once the nodes are pushed: when `drawn`
    /// matches [`Self::formulas`], top-level formulas are spliced in reading
    /// order and inline/nested formulas live under their parent nodes;
    /// otherwise `drawn` stays ahead of the block's top-level nodes so no
    /// drawn node is lost or duplicated. GPUI's `push_child` appends every
    /// pushed node to the block, nested ones too, so the view writes this
    /// list back.
    pub fn block_children(&self, drawn: &[NodeId], ids: &[NodeId]) -> Vec<NodeId> {
        if self.splices_formulas(drawn) {
            self.resolve(&self.top, ids, drawn)
        } else {
            drawn
                .iter()
                .copied()
                .chain(self.resolve(&self.top, ids, &[]))
                .collect()
        }
    }

    /// [`Self::realize`] over a `TextView`'s layout (U22a / U22f3): the
    /// block's top-level nodes are matched with the view's top-level blocks
    /// that draw something, in order, and when there are as many of each:
    ///
    /// - each node whose text the view draws (a text run, a link, a heading,
    ///   a cell) is found in its block's laid-out text, after the nodes
    ///   before it, and gets the `TextRun` children of that text, one per
    ///   row ([`BlockGeometry::text_runs`]; `run_id(node, run)` names them),
    ///   which come after the node's own children;
    /// - a node's bounds are those of the runs under it, or its block's.
    ///
    /// The runs follow the nodes in the result. Without a match (another
    /// count of blocks) it is [`Self::realize`]'s.
    pub fn realize_laid_out(
        &self,
        ids: &[NodeId],
        drawn: &[NodeId],
        bounds: Option<Rect>,
        layout: &TextGeometry,
        run_id: &mut dyn FnMut(usize, usize) -> NodeId,
    ) -> Vec<(NodeId, accesskit::Node)> {
        let mut out = self.realize(ids, drawn, bounds);
        let blocks: Vec<&BlockGeometry> = layout.blocks().iter().filter(|b| b.renders()).collect();
        if blocks.len() != self.top.len() {
            return out;
        }
        let scale = layout.scale_factor();
        let mut runs = Vec::new();
        // Each node's runs' bounds, from the text nodes up. One list for
        // every block: no node is in two of them (GF930).
        let mut own: Vec<Option<Rect>> = vec![None; self.nodes.len()];
        for (slot, block) in self.top.iter().zip(blocks) {
            let Child::Node(top) = *slot else { continue };
            let block_bounds = block.bounds().map(|b| rect(b, scale)).or(bounds);
            let subtree = self.subtree(top);
            let text = block.text();
            let mut cursor = 0;
            for &i in &subtree {
                let Some(node_text) = self.drawn_text(i) else {
                    continue;
                };
                let Some(at) = text[cursor..].find(node_text).map(|at| cursor + at) else {
                    continue;
                };
                let range = at..at + node_text.len();
                let Some(node_runs) = block.text_runs(range.clone(), scale, |r| run_id(i, r))
                else {
                    continue;
                };
                cursor = range.end;
                own[i] = node_runs
                    .iter()
                    .filter_map(|(_, n)| n.bounds())
                    .reduce(|a, b| a.union(b));
                let node = &mut out[i].1;
                let mut children = node.children().to_vec();
                children.extend(node_runs.iter().map(|(id, _)| *id));
                node.set_children(children);
                runs.extend(node_runs);
            }
            // Children come after their parent in `subtree`: walk it backwards
            // so each node sees its children's bounds.
            for &i in subtree.iter().rev() {
                let below = self.children(i).into_iter().filter_map(|c| own[c]);
                own[i] = own[i].into_iter().chain(below).reduce(|a, b| a.union(b));
                if let Some(b) = own[i].or(block_bounds) {
                    out[i].1.set_bounds(b);
                }
            }
        }
        out.extend(runs);
        out
    }

    /// Node `top` and the nodes under it in reading order, a parent before
    /// its children.
    fn subtree(&self, top: usize) -> Vec<usize> {
        fn collect(plan: &Plan, i: usize, out: &mut Vec<usize>) {
            out.push(i);
            for c in plan.children(i) {
                collect(plan, c, out);
            }
        }
        let mut out = Vec::new();
        collect(self, top, &mut out);
        out
    }

    /// The text node `i` stands for when the view draws it as text: a text
    /// run's value, a link's, a heading's or a cell's name. `None` for the
    /// others, and for a node with children (they hold its text).
    fn drawn_text(&self, i: usize) -> Option<&str> {
        if !self.children[i].is_empty() {
            return None;
        }
        let n = &self.nodes[i];
        let text = match n.role() {
            Role::Label | Role::Paragraph => n.value(),
            Role::Link | Role::Heading | Role::Cell | Role::ColumnHeader => n.label(),
            _ => None,
        }?;
        (!text.is_empty()).then_some(text)
    }

    /// Each link's node id and URL.
    pub fn clicks(&self, ids: &[NodeId]) -> Vec<(NodeId, SharedString)> {
        self.links
            .iter()
            .map(|(i, url)| (ids[*i], url.clone()))
            .collect()
    }

    /// Keeps the block's first `top` children and their subtrees: the plan
    /// [`encode`] makes of the first `top` nodes it was given (U22f2: a
    /// streaming block drops its open tail, then [`Self::extend`]s it with
    /// the tail's new nodes). The work is the dropped part's.
    pub fn truncate(&mut self, top: usize) {
        if top >= self.top.len() {
            return;
        }
        // A parent comes before its children, and a subtree before its
        // next sibling: the dropped nodes are those from the first dropped
        // top-level node on, and their formulas the last slots.
        let first = self.top[top..]
            .iter()
            .find_map(|&c| match c {
                Child::Node(i) => Some(i),
                Child::Formula(_) => None,
            })
            .unwrap_or(self.nodes.len());
        let dropped = self.top[top..]
            .iter()
            .chain(self.children[first..].iter().flatten())
            .filter(|c| matches!(c, Child::Formula(_)))
            .count();
        self.formulas -= dropped;
        while self.links.last().is_some_and(|&(i, _)| i >= first) {
            self.links.pop();
        }
        self.nodes.truncate(first);
        self.children.truncate(first);
        self.top.truncate(top);
    }

    /// Appends `nodes` and their subtrees as the block's next children: a
    /// plan [`encode`] made of `a`, extended by `b`, is the plan it makes
    /// of `a` then `b` (U22f2), as long as neither has a top-level list
    /// item, row or cell (their places count their siblings). The work is
    /// `nodes`'.
    pub fn extend(&mut self, nodes: &[A11yNode]) {
        let top = encode_into(nodes, None, self);
        self.top.extend(top);
    }

    /// Replaces the end of the block's tree below a path of containers,
    /// keeping their nodes and the children before the path (U22f2d: a
    /// streaming list or quote, whose closed items or children aren't
    /// encoded again on each delta). The path starts at the block's child
    /// `top`; each of `levels` is a container on it, the next one being
    /// its child number `keep`. The plan becomes the one [`encode`] makes
    /// of the tree in which the block keeps its first `top` children, then
    /// the path's first container, then `rest`, and each container keeps
    /// its first `keep` children, then the next container (but the last),
    /// then its level's `after`. The work is the dropped nodes' and the new
    /// ones', and a list's kept items' when its item count changes (each
    /// item has it).
    ///
    /// The caller keeps the rest in step: the kept children are the new
    /// tree's, and the containers are quotes, lists and list items (a
    /// container's node counts only its list items, no rows or cells).
    /// `false`, the plan untouched, when it has no such path.
    pub fn splice(&mut self, top: usize, levels: &[Level], rest: &[A11yNode]) -> bool {
        let Some(path) = self.path(top, levels) else {
            return false;
        };
        let depth = levels.len();
        // Where each container's (and the block's) replaced children start:
        // the deepest one's first, in document order.
        let from = |i: usize| levels[i].keep + usize::from(i + 1 < depth);
        let tails: Vec<(Option<usize>, usize)> = (0..depth)
            .rev()
            .map(|i| (Some(path[i]), from(i)))
            .chain([(None, top + 1)])
            .collect();
        let dropped: Vec<Child> = tails
            .iter()
            .flat_map(|&(parent, from)| {
                let l = match parent {
                    Some(n) => &self.children[n],
                    None => &self.top,
                };
                l[from..].iter().copied()
            })
            .collect();
        // A parent comes before its children and a subtree before what
        // follows it: the dropped nodes are those from the first one on.
        let first = dropped
            .iter()
            .find_map(|&c| match c {
                Child::Node(i) => Some(i),
                Child::Formula(_) => None,
            })
            .unwrap_or(self.nodes.len());
        self.formulas -= dropped
            .iter()
            .chain(self.children[first..].iter().flatten())
            .filter(|c| matches!(c, Child::Formula(_)))
            .count();
        while self.links.last().is_some_and(|&(i, _)| i >= first) {
            self.links.pop();
        }
        self.nodes.truncate(first);
        self.children.truncate(first);
        for (i, &x) in path.iter().enumerate() {
            self.children[x].truncate(from(i));
        }
        self.top.truncate(top + 1);
        for i in (0..depth).rev() {
            self.append(path[i], &levels[i].after);
        }
        let top = encode_into(rest, None, self);
        self.top.extend(top);
        true
    }

    /// The nodes of a [`Self::splice`]'s containers: the block's child
    /// `top`, then each one's child `keep`, each with at least as many
    /// children as the splice keeps.
    fn path(&self, top: usize, levels: &[Level]) -> Option<Vec<usize>> {
        let mut node = match self.top.get(top)? {
            Child::Node(n) => *n,
            Child::Formula(_) => return None,
        };
        let mut path = Vec::with_capacity(levels.len());
        for (i, level) in levels.iter().enumerate() {
            path.push(node);
            let children = &self.children[node];
            if i + 1 == levels.len() {
                (children.len() >= level.keep).then_some(())?;
            } else {
                node = match children.get(level.keep)? {
                    Child::Node(n) => *n,
                    Child::Formula(_) => return None,
                };
            }
        }
        (!path.is_empty()).then_some(path)
    }

    /// Appends `nodes` to the children of container `parent` (a
    /// [`Self::splice`]'s), and brings its counts up to date: a list's
    /// size, and its items' places when it has a new number of them.
    fn append(&mut self, parent: usize, nodes: &[A11yNode]) {
        // Its last list item's place is how many come before the new ones;
        // its size, how many it had.
        let last = self.children[parent].iter().rev().find_map(|&c| match c {
            Child::Node(i) if self.nodes[i].role() == Role::ListItem => Some(i),
            _ => None,
        });
        let (before, had) = last.map_or((0, 0), |i| {
            let n = &self.nodes[i];
            (
                n.position_in_set().unwrap_or(0),
                n.size_of_set().unwrap_or(0),
            )
        });
        let items = before + list_items(nodes);
        let new = encode_siblings(nodes, None, (before, items), self);
        self.children[parent].extend(new);
        if items != had && before > 0 {
            let children = std::mem::take(&mut self.children[parent]);
            for &c in &children {
                if let Child::Node(i) = c
                    && self.nodes[i].role() == Role::ListItem
                {
                    self.nodes[i].set_size_of_set(items);
                }
            }
            self.children[parent] = children;
        }
        if self.nodes[parent].role() == Role::List {
            let size = self.children[parent].len();
            self.nodes[parent].set_size_of_set(size);
        }
    }
}

/// A code block's drawn parts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CodeParts {
    header: NodeId,
    footer: Option<NodeId>,
}

impl CodeParts {
    fn has(&self, id: NodeId) -> bool {
        self.header == id || self.footer == Some(id)
    }
}

impl Plan {
    /// Each code block's `parts` that are among the block's `drawn`
    /// children, in document order; none unless every code block has its
    /// header (they then stay ahead of the text, as any drawn node).
    fn code_parts(&self, parts: &[(CodePart, NodeId)], drawn: &[NodeId]) -> Vec<CodeParts> {
        let mut blocks: Vec<CodeParts> = Vec::new();
        for &(part, id) in parts.iter().filter(|(_, id)| drawn.contains(id)) {
            match (part, blocks.last_mut()) {
                (CodePart::Header, _) => blocks.push(CodeParts {
                    header: id,
                    footer: None,
                }),
                (CodePart::Footer, Some(block)) => block.footer = Some(id),
                (CodePart::Footer, None) => return Vec::new(),
            }
        }
        let codes = self.nodes.iter().filter(|n| n.role() == Role::Code);
        match blocks.len() == codes.count() {
            true => blocks,
            false => Vec::new(),
        }
    }

    /// Puts each code block's parts around its node, in its parent's
    /// children: one of the realized `nodes`, or the block's own, `top`.
    fn place_code_parts(
        &self,
        parts: &[CodeParts],
        ids: &[NodeId],
        nodes: &mut [(NodeId, accesskit::Node)],
        top: &mut Vec<NodeId>,
    ) {
        let codes = (0..self.nodes.len()).filter(|&i| self.nodes[i].role() == Role::Code);
        for (code, part) in codes.zip(parts) {
            let id = ids[code];
            let around = |children: &mut Vec<NodeId>| {
                let at = children.iter().position(|c| *c == id)?;
                children.splice(
                    at..=at,
                    [Some(part.header), Some(id), part.footer]
                        .into_iter()
                        .flatten(),
                );
                Some(())
            };
            if around(top).is_some() {
                continue;
            }
            // A parent comes before its children.
            for (_, node) in nodes[..code].iter_mut().rev() {
                let mut children = node.children().to_vec();
                if around(&mut children).is_some() {
                    node.set_children(children);
                    break;
                }
            }
        }
    }
}

/// One container of a [`Plan::splice`]'s path: how many of its children
/// stay, and the nodes that follow them (and the next container, but on
/// the last level).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Level {
    pub keep: usize,
    pub after: Vec<A11yNode>,
}

/// `bounds` in AccessKit's physical pixels.
fn rect(bounds: Bounds<Pixels>, scale: f32) -> Rect {
    Rect {
        x0: f64::from(f32::from(bounds.origin.x) * scale),
        y0: f64::from(f32::from(bounds.origin.y) * scale),
        x1: f64::from(f32::from(bounds.origin.x + bounds.size.width) * scale),
        y1: f64::from(f32::from(bounds.origin.y + bounds.size.height) * scale),
    }
}

/// Callback invoked when an assistive technology activates a synthetic link.
pub type LinkHandler = Rc<dyn Fn(&SharedString, &mut Window, &mut App)>;

/// `child`, with `plan`'s synthetic accessibility nodes under it for a screen
/// reader.
pub struct BlockA11y {
    id: ElementId,
    child: AnyElement,
    plan: Option<Arc<Plan>>,
    /// This frame's link nodes, from the push to the paint.
    clicks: Vec<(NodeId, SharedString)>,
    on_click: Option<LinkHandler>,
    on_menu: Option<LinkHandler>,
    /// The child `TextView`'s layout this frame (U22a / U22f3), from the
    /// prepaint to the push.
    layout: Option<TextGeometry>,
    /// The parts drawn around its code blocks this frame ([`code_part`]).
    parts: Vec<(CodePart, NodeId)>,
}

/// Where a part a view draws around a markdown code block is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CodePart {
    /// Before the code: its header. Every framed block has one.
    Header,
    /// After the code, and after its header in the tree.
    Footer,
}

thread_local! {
    /// The code parts drawn since the innermost [`BlockA11y`] began its
    /// prepaint.
    static PARTS: RefCell<Vec<(CodePart, NodeId)>> = const { RefCell::new(Vec::new()) };
}

/// `child`, a real element beside a markdown code block, read next to that
/// block's code and not before the whole text ([`BlockA11y`]). `id` is the
/// block's own among the text's.
pub fn code_part(
    id: impl Into<ElementId>,
    part: CodePart,
    child: impl IntoElement,
) -> impl IntoElement {
    CodePartA11y {
        id: id.into(),
        part,
        child: child.into_any_element(),
    }
}

struct CodePartA11y {
    id: ElementId,
    part: CodePart,
    child: AnyElement,
}

/// The accessibility node id GPUI gives `id`'s element: the path's hash,
/// the one value its `Hash` writes.
fn node_id(id: &GlobalElementId) -> NodeId {
    struct Take(u64);
    impl Hasher for Take {
        fn finish(&self) -> u64 {
            self.0
        }
        fn write(&mut self, _: &[u8]) {}
        fn write_u64(&mut self, n: u64) {
            self.0 = n;
        }
    }
    let mut hasher = Take(0);
    id.hash(&mut hasher);
    NodeId(hasher.finish())
}

impl IntoElement for CodePartA11y {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for CodePartA11y {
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
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(id) = id
            && window.is_a11y_active()
        {
            PARTS.with_borrow_mut(|p| p.push((self.part, node_id(id))));
        }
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
    }

    fn a11y_role(&self) -> Option<Role> {
        Some(Role::GenericContainer)
    }

    fn write_a11y_info(&self, _: &mut accesskit::Node) {}
}

/// `child` under the id `a11y-<key>`; `plan` is `None` while no assistive
/// technology is connected, and the element is then only its child.
pub fn block_a11y(key: &str, child: AnyElement, plan: Option<Arc<Plan>>) -> BlockA11y {
    BlockA11y::new(key, child, plan)
}

impl BlockA11y {
    /// Wraps `child` with `plan`'s synthetic nodes under the id `a11y-<key>`.
    pub fn new(key: &str, child: AnyElement, plan: Option<Arc<Plan>>) -> Self {
        BlockA11y {
            id: ElementId::Name(SharedString::from(format!("a11y-{key}"))),
            child,
            plan: plan.filter(|p| !p.is_empty()),
            clicks: Vec::new(),
            on_click: None,
            on_menu: None,
            layout: None,
            parts: Vec::new(),
        }
    }

    /// Registers the handler for `Action::Click` on synthetic link nodes.
    pub fn on_link_click(
        mut self,
        handler: impl Fn(&SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }

    /// Registers the handler for `Action::ShowContextMenu` on synthetic link
    /// nodes.
    pub fn on_link_menu(
        mut self,
        handler: impl Fn(&SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_menu = Some(Rc::new(handler));
        self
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
        // U22a / U22f3: GPUI asks for the synthetic children only in a frame
        // with an assistive technology connected; read the view's layout then.
        if self.plan.is_some() && window.is_a11y_active() {
            let outer = PARTS.take();
            // The plan has the texts (GF924).
            let (_, mut layouts) = collect_text_geometry(|| {
                window.with_a11y_texts(false, |window| self.child.prepaint(window, cx))
            });
            self.parts = PARTS.replace(outer);
            self.layout = (layouts.len() == 1).then(|| layouts.remove(0));
        } else {
            self.child.prepaint(window, cx);
        }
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
            if let Some(on_click) = &self.on_click {
                let on_click = Rc::clone(on_click);
                let click_url = url.clone();
                window.on_a11y_action(id, Action::Click, move |_, window, cx| {
                    on_click(&click_url, window, cx)
                });
            }
            if let Some(on_menu) = &self.on_menu {
                let on_menu = Rc::clone(on_menu);
                window.on_a11y_action(id, Action::ShowContextMenu, move |_, window, cx| {
                    on_menu(&url, window, cx)
                });
            }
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
        let (bounds, mut drawn) = (block.bounds(), block.children().to_vec());
        let parts = plan.code_parts(&self.parts, &drawn);
        drawn.retain(|id| !parts.iter().any(|p| p.has(*id)));
        let mut nodes = match self.layout.take() {
            Some(layout) => plan.realize_laid_out(&ids, &drawn, bounds, &layout, &mut |i, r| {
                builder.synthetic_node_id(("text-run", i, r))
            }),
            None => plan.realize(&ids, &drawn, bounds),
        };
        let mut top = plan.block_children(&drawn, &ids);
        plan.place_code_parts(&parts, &ids, &mut nodes, &mut top);
        for (id, node) in nodes {
            builder.push_child(id, node);
        }
        builder.parent_node().set_children(top);
        self.clicks = plan.clicks(&ids);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The parts a view draws around a code block are read around its code,
    /// at the top and inside a list item, whatever else the text draws; a
    /// block without its header leaves them all ahead of the text.
    #[test]
    fn code_parts_are_read_beside_their_code() {
        let code = |t: &str| A11yNode::new(Kind::Code { lang: None }, t);
        let item = A11yNode::new(Kind::ListItem, "").with(vec![code("b")]);
        let plan = encode(&[
            A11yNode::new(Kind::Heading { level: 2 }, "Title"),
            code("a"),
            A11yNode::new(
                Kind::List {
                    ordered: false,
                    start: 1,
                },
                "",
            )
            .with(vec![item]),
        ]);
        // Heading 100, code 101, list 102, item 103, code 104.
        let ids: Vec<NodeId> = (100..105).map(NodeId).collect();
        let (link, head_a, foot_a, head_b) = (NodeId(1), NodeId(2), NodeId(3), NodeId(4));
        let drawn = [link, head_a, foot_a, head_b];
        let parts = plan.code_parts(
            &[
                (CodePart::Header, head_a),
                (CodePart::Footer, foot_a),
                (CodePart::Header, head_b),
            ],
            &drawn,
        );
        let mut nodes = plan.realize(&ids, &[link], None);
        let mut top = plan.block_children(&[link], &ids);
        plan.place_code_parts(&parts, &ids, &mut nodes, &mut top);
        assert_eq!(top, [link, ids[0], head_a, ids[1], foot_a, ids[2]]);
        assert_eq!(nodes[3].1.children(), [head_b, ids[4]]);

        let one = plan.code_parts(&[(CodePart::Header, head_a)], &drawn);
        assert_eq!(one, []);
    }
}
