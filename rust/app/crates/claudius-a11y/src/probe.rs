//! What a headless test can see of an element's AccessKit node.
//!
//! GPUI builds an accessibility tree only while an assistive technology is
//! connected, which a headless window isn't unless a test connects one
//! (U22n: the vendored gpui-pre's `VisualTestContext::simulate_a11y_activation`,
//! then [`crate::Tree`] reads the whole tree). The probe builds the node an
//! element would contribute without one,
//! through the public `Element::a11y_role()` + `Element::write_a11y_info()`,
//! as GPUI's own draw does when a screen reader is on (gpui-pre `element.rs`
//! ~426-441) and as gpui-base's `test_support.rs` (~480-500) does:
//!
//! - [`node_of`]: the node of an element in hand, before it is drawn (unit
//!   tests of a helper's output).
//! - [`find`] / [`find_all`] / [`all`]: the nodes drawn in a window's last
//!   frame by elements wrapped in [`crate::A11yExtra`] (while [`enable`] is
//!   on for the thread) or in [`probed`] (always). Each is recorded after the
//!   element's prepaint, keyed by its window and its element-id path, and
//!   is gone once a frame no longer draws it.
//!
//! It sees the whole `accesskit::Node` those two calls write: role, name,
//! description, value, toggled / expanded / selected, the Focus and Click
//! actions (focusable / clickable), keyboard shortcuts, and
//! [`crate::A11yExtra`]'s live, modal, disabled, busy, invalid and required;
//! plus the element's layout bounds and id path.
//!
//! It can't see:
//! - the tree: parents, children, order, or which node GPUI reports as
//!   focused (`set_focus` / `aria_active_descendant` run only while
//!   accessibility is active);
//! - synthetic children (`a11y_synthetic_children`, e.g. an Input's text
//!   runs), and the scaled bounds GPUI writes into the node (the probe keeps
//!   the element's layout bounds instead);
//! - an element drawn without a wrapper: a plain `Stateful<Div>` drawn
//!   inside a view is only reachable through [`node_of`] before it is drawn,
//!   or once its builder ends in `.a11y()` (an empty [`crate::A11yExtra`]);
//! - what the platform adapter does with a node (whether VoiceOver spoke a
//!   live region): only the live setting and value that make it speak.
//!
//! [`crate::Tree`] sees all of that, once a test connects an assistive
//! technology to the window (U22n).
//!
//! # Text fields (U22h5)
//!
//! A gpui-component `Input` / `Textarea` is not an element a page can wrap:
//! it hands its `aria_label` to its state, and the state's own view draws
//! the editor element that carries the role, the name and the placeholder
//! (gpui-component `input/input.rs` ~755-766, gpui-base
//! `input/base/state.rs` ~5266-5275). gpui-base registers that editor with
//! its own test observation (`.test_support()`, `state.rs` ~5443), which
//! only exists with its `test-support` feature. With this crate's
//! `test-support` feature (which turns gpui-kit's on), [`fields`] and
//! [`field`] read it: the role, name, placeholder and value of every text
//! field drawn in the window's last frame. [`sliders`] and [`slider`] read
//! elements with `Role::Slider` (such as gpui-component's `Slider`, which
//! also registers with gpui-base's test observation) in the same way
//! (U22k4b).

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use gpui_kit::{
    Bounds, Element, GlobalElementId, IntoElement, Pixels, Role, Window,
    accesskit::{self, Action, Invalid, Live, Toggled},
};

use crate::extra::A11yExtra;

/// Which window a node was drawn in: the address of the window's own text
/// system, as gpui-base's test observation keys its windows
/// (`test_support.rs`, `window_key`).
///
/// Not the `WindowId`: that counts from the same start in every `App`, so
/// two apps on one thread (a test that builds a second `TestAppContext`
/// while the first is alive) both call their first window by the same id,
/// and the second window's queries found the first one's nodes too: a
/// control "recorded twice at the same path", and [`find`] refusing it as
/// ambiguous (U22k3). Each window owns its text system for as long as it
/// lives, and a node is dropped with the window that drew it, so an
/// address is never shared by two windows that both have nodes.
type WindowKey = usize;

fn window_key(window: &Window) -> WindowKey {
    Rc::as_ptr(window.text_system()) as usize
}

thread_local! {
    static ENABLED: Cell<bool> = const { Cell::new(false) };
    static REGISTRY: RefCell<Vec<(WindowKey, Weak<Slot>)>> = const { RefCell::new(Vec::new()) };
}

/// Every [`crate::A11yExtra`] drawn on this thread from now on records its
/// node for [`find`]. GPUI tests run their windows on the test's own thread,
/// so this covers one test.
pub fn enable() {
    ENABLED.with(|e| e.set(true));
}

/// Whether [`enable`] was called on this thread.
pub fn enabled() -> bool {
    ENABLED.with(Cell::get)
}

/// `element`, recorded by the probe whenever it is drawn, whether or not
/// [`enable`] is on.
pub fn probed<E: IntoElement>(element: E) -> A11yExtra<E::Element> {
    A11yExtra::recording(element.into_element())
}

/// The node `element` would contribute, before it is drawn. It has no path
/// or bounds.
pub fn node_of(element: impl IntoElement) -> Snapshot {
    Snapshot::of(&element.into_element(), Vec::new(), None)
}

/// The drawn element whose own id is `id` (the last segment of its path,
/// as `ElementId`'s `Display`), in `window`'s last frame.
///
/// # Panics
///
/// If more than one drawn element has that id: use [`find_all`] or
/// [`find_path`].
pub fn find(window: &Window, id: &str) -> Option<Snapshot> {
    let mut found = find_all(window, id);
    assert!(
        found.len() < 2,
        "{} probed elements have the id {id:?}: {:?}",
        found.len(),
        found.iter().map(|s| s.path.join("/")).collect::<Vec<_>>()
    );
    found.pop()
}

/// Every drawn element whose own id is `id`.
pub fn find_all(window: &Window, id: &str) -> Vec<Snapshot> {
    all(window)
        .into_iter()
        .filter(|s| s.path.last().is_some_and(|last| last == id))
        .collect()
}

/// The drawn element whose path ends with `suffix` (its own id last).
pub fn find_path(window: &Window, suffix: &[&str]) -> Option<Snapshot> {
    all(window).into_iter().find(|s| {
        s.path.len() >= suffix.len()
            && s.path[s.path.len() - suffix.len()..]
                .iter()
                .zip(suffix)
                .all(|(a, b)| a == b)
    })
}

/// Every probed element drawn in `window`'s last frame, in the order they
/// were first drawn.
pub fn all(window: &Window) -> Vec<Snapshot> {
    let win = window_key(window);
    REGISTRY.with(|r| {
        let mut r = r.borrow_mut();
        r.retain(|(_, slot)| slot.strong_count() > 0);
        r.iter()
            .filter(|(w, _)| *w == win)
            .filter_map(|(_, slot)| slot.upgrade())
            .map(|slot| slot.0.borrow().clone())
            .collect()
    })
}

/// The registry's entry for one element: kept in the element's state, so
/// it lives exactly as long as frames draw the element.
struct Slot(RefCell<Snapshot>);

/// Records `element`'s node, from its prepaint.
pub(crate) fn record<E: Element>(
    id: &GlobalElementId,
    element: &E,
    bounds: Bounds<Pixels>,
    window: &mut Window,
) {
    let path = id.iter().map(ToString::to_string).collect();
    let snapshot = Snapshot::of(element, path, Some(bounds));
    let win = window_key(window);
    window.with_element_state(id, |slot: Option<Rc<Slot>>, _| {
        let slot = slot.unwrap_or_else(|| {
            let slot = Rc::new(Slot(RefCell::new(snapshot.clone())));
            REGISTRY.with(|r| r.borrow_mut().push((win, Rc::downgrade(&slot))));
            slot
        });
        *slot.0.borrow_mut() = snapshot;
        ((), slot)
    });
}

/// One element's AccessKit node, as the probe recorded it.
#[derive(Clone, Debug)]
pub struct Snapshot {
    /// The element's id path (`ElementId`'s `Display`, outermost first);
    /// empty from [`node_of`].
    pub path: Vec<String>,
    /// Where it was laid out; `None` from [`node_of`].
    pub bounds: Option<Bounds<Pixels>>,
    /// `a11y_role()`: `None` puts no node in the tree.
    role: Option<Role>,
    node: accesskit::Node,
}

impl Snapshot {
    fn of<E: Element>(element: &E, path: Vec<String>, bounds: Option<Bounds<Pixels>>) -> Self {
        let role = element.a11y_role();
        let mut node = accesskit::Node::new(role.unwrap_or(Role::Unknown));
        element.write_a11y_info(&mut node);
        Snapshot {
            path,
            bounds,
            role,
            node,
        }
    }

    /// The whole node `write_a11y_info` wrote.
    pub fn node(&self) -> &accesskit::Node {
        &self.node
    }

    /// The role, `None` when the element has none.
    pub fn role(&self) -> Option<Role> {
        self.role
    }

    /// Whether GPUI puts it in the tree: it has an id and a role other than
    /// `GenericContainer` (gpui-pre `element.rs` ~428, `div.rs` ~1955).
    pub fn in_tree(&self) -> bool {
        !self.path.is_empty() && self.role.is_some_and(|r| r != Role::GenericContainer)
    }

    /// The accessible name (`aria_label`).
    pub fn name(&self) -> Option<&str> {
        self.node.label()
    }

    /// `aria_description`.
    pub fn description(&self) -> Option<&str> {
        self.node.description()
    }

    /// The value (`aria_value`; the announcer's message).
    pub fn value(&self) -> Option<&str> {
        self.node.value()
    }

    /// The URL a `Role::Link` opens (`set_url`).
    pub fn url(&self) -> Option<&str> {
        self.node.url()
    }

    /// A switch or checkbox's state.
    pub fn toggled(&self) -> Option<Toggled> {
        self.node.toggled()
    }

    /// A disclosure's state.
    pub fn expanded(&self) -> Option<bool> {
        self.node.is_expanded()
    }

    /// `aria_selected`.
    pub fn selected(&self) -> Option<bool> {
        self.node.is_selected()
    }

    /// Focusable (AccessKit's Focus action: `focusable()` or `track_focus`).
    pub fn focusable(&self) -> bool {
        self.node.supports_action(Action::Focus)
    }

    /// Clickable (AccessKit's Click action: an `on_click` listener).
    pub fn clickable(&self) -> bool {
        self.node.supports_action(Action::Click)
    }

    /// `aria_keyshortcuts`.
    pub fn keyboard_shortcut(&self) -> Option<&str> {
        self.node.keyboard_shortcut()
    }

    /// The live setting, `None` when it isn't a live region.
    pub fn live(&self) -> Option<Live> {
        self.node.live()
    }

    pub fn modal(&self) -> bool {
        self.node.is_modal()
    }

    pub fn disabled(&self) -> bool {
        self.node.is_disabled()
    }

    pub fn busy(&self) -> bool {
        self.node.is_busy()
    }

    pub fn invalid(&self) -> Option<Invalid> {
        self.node.invalid()
    }

    pub fn required(&self) -> bool {
        self.node.is_required()
    }
}

/// The id gpui-base gives every input's editor element (`input/base/
/// state.rs`, `EDITOR_ELEMENT_ID`; private there). `tests/fields.rs` fails
/// on a gpui-kit that renames it: no field is found.
#[cfg(feature = "test-support")]
const EDITOR_ID: &str = "input-state";

/// A text field (a gpui-component `Input` or `Textarea`) as its editor was
/// drawn: see the [module docs](self#text-fields-u22h5).
#[cfg(feature = "test-support")]
#[derive(Clone, Debug)]
pub struct Field {
    /// The editor's id path (outermost first; its own id, last, is
    /// gpui-base's).
    pub path: Vec<String>,
    /// Where the editor was laid out.
    pub bounds: Bounds<Pixels>,
    role: Option<Role>,
    name: Option<String>,
    placeholder: Option<String>,
    value: Option<String>,
}

#[cfg(feature = "test-support")]
impl Field {
    /// `TextInput`, `MultilineTextInput`, `SearchInput`, …; `None` for a
    /// field made presentational.
    pub fn role(&self) -> Option<Role> {
        self.role
    }

    /// The accessible name: the field's `aria_label`, else its
    /// placeholder (gpui-component's fallback).
    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    /// The placeholder.
    pub fn placeholder(&self) -> Option<&str> {
        self.placeholder.as_deref()
    }

    /// The text in the field; `None` when it exposes none (a password).
    pub fn value(&self) -> Option<&str> {
        self.value.as_deref()
    }
}

/// Every text field drawn in `window`'s last frame, top to bottom, then
/// left to right.
#[cfg(feature = "test-support")]
pub fn fields(window: &Window) -> Vec<Field> {
    use gpui_kit::test::TestQueryExt as _;

    window
        .elements()
        .into_iter()
        .filter(|e| {
            e.path()
                .last()
                .is_some_and(|id| id.to_string() == EDITOR_ID)
        })
        .map(|e| Field {
            path: e.path().iter().map(ToString::to_string).collect(),
            bounds: e.bounds(),
            role: e.role(),
            name: e.label().map(str::to_owned),
            placeholder: e.placeholder().map(str::to_owned),
            value: e.value().map(str::to_owned),
        })
        .collect()
}

/// The drawn text field whose accessible name is `name`.
///
/// # Panics
///
/// If more than one drawn field has that name: use [`fields`].
#[cfg(feature = "test-support")]
pub fn field(window: &Window, name: &str) -> Option<Field> {
    let mut found: Vec<Field> = fields(window)
        .into_iter()
        .filter(|f| f.name() == Some(name))
        .collect();
    assert!(
        found.len() < 2,
        "{} drawn text fields are named {name:?}: {:?}",
        found.len(),
        found.iter().map(|f| f.path.join("/")).collect::<Vec<_>>()
    );
    found.pop()
}

/// A slider (a gpui-component `Slider`, or any observed element with
/// `Role::Slider`) as it was drawn.
#[cfg(feature = "test-support")]
#[derive(Clone, Debug)]
pub struct Slider {
    /// The slider's id path (outermost first).
    pub path: Vec<String>,
    /// Where the slider was laid out.
    pub bounds: Bounds<Pixels>,
    name: Option<String>,
    value: Option<String>,
}

#[cfg(feature = "test-support")]
impl Slider {
    /// The accessible name (`aria_label`).
    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    /// The accessible text value (`aria_value`), if any.
    pub fn value(&self) -> Option<&str> {
        self.value.as_deref()
    }
}

/// Every slider (`Role::Slider`) drawn in `window`'s last frame, top to
/// bottom, then left to right.
#[cfg(feature = "test-support")]
pub fn sliders(window: &Window) -> Vec<Slider> {
    use gpui_kit::test::TestQueryExt as _;

    window
        .find_all_by_role(Role::Slider)
        .into_iter()
        .map(|e| Slider {
            path: e.path().iter().map(ToString::to_string).collect(),
            bounds: e.bounds(),
            name: e.label().map(str::to_owned),
            value: e.value().map(str::to_owned),
        })
        .collect()
}

/// The drawn slider whose accessible name is `name`.
///
/// # Panics
///
/// If more than one drawn slider has that name: use [`sliders`].
#[cfg(feature = "test-support")]
pub fn slider(window: &Window, name: &str) -> Option<Slider> {
    let mut found: Vec<Slider> = sliders(window)
        .into_iter()
        .filter(|s| s.name() == Some(name))
        .collect();
    assert!(
        found.len() < 2,
        "{} drawn sliders are named {name:?}: {:?}",
        found.len(),
        found.iter().map(|s| s.path.join("/")).collect::<Vec<_>>()
    );
    found.pop()
}
