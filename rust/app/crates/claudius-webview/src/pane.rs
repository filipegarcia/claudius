//! The HTML preview pane on screen (U06c, U21p11f3): the element that owns a native
//! web view, when it exists, where it sits, and when it hides.
//!
//! **Lifecycle: `LazyPreview`.** The TS mounts a preview's `<iframe>` only while its
//! wrapper intersects the viewport (`LazyPreview.tsx`'s `IntersectionObserver`, whose
//! intersection is clipped by the message list's scroll box) and unmounts it once it
//! scrolls away, so live pages don't pile up over a long session. The native pane does
//! the same with the clip GPUI gives it ([`presence`]):
//!
//! - a pane none of which is inside its content mask is [`Presence::Away`]: its web view
//!   is dropped (a row the list no longer draws drops it too: the web view lives in the
//!   element's state, which GPUI drops the first frame the element isn't drawn, as it
//!   drops a collapsed card's or a left page's);
//! - a pane that comes into view gets a web view, made right after the frame (never
//!   inside a draw) by the installed [`PaneFactory`]; without one (the tests, the
//!   fixture) the placeholder under the pane is all there is.
//!
//! **The overlap rule.** Without the `gpui-fast` composition backend a native web view
//! paints above every GPUI pixel and can't be clipped (ADR consequence 7, gpui-webview's
//! own docs). So the page shows only while the pane is wholly inside its clip
//! ([`Presence::Shown`]) and nothing GPUI draws later overlaps it; otherwise it hides and
//! the placeholder the caller draws under the pane shows (a white box naming the file).
//! "Overlaps" is GPUI's own hit test: the pane inserts a hitbox over its visible part, and
//! after each frame probes it on a grid ([`probe_points`], [`occluded`]); any point where
//! a later hitbox (a menu, popover, dialog, the lightbox, the sticky prompt) takes the
//! mouse means a cover. The check runs after the frame it reads, hides the page at once
//! and asks for a frame only when its answer changed.

use std::any::TypeId;
use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::sync::Arc;

use futures::channel::oneshot;
use gpui_kit::component::input;
use gpui_kit::{
    App, AppContext as _, AsyncApp, Bounds, DispatchPhase, Element, ElementId, FocusHandle, Global,
    GlobalElementId, Hitbox, HitboxBehavior, InspectorElementId, IntoElement, KeyContext, LayoutId,
    MouseDownEvent, Pixels, Point, Refineable as _, SharedString, Style, StyleRefinement, Styled,
    Window, point, px,
};

use crate::sandbox::{self, Served};

/// Fetches a preview route path (`/api/workspaces/{id}/files/preview/{path}`) over the
/// chat's transport: what the route answered, or `None` when it couldn't be asked.
pub type PreviewServer = Arc<dyn Fn(&str) -> oneshot::Receiver<Option<Served>> + Send + Sync>;

/// Where a link the page tried to follow goes: the app's link routing (in the app,
/// `link_target::open`, which opens only what `safe_external_url` allows).
pub type LinkHandler = Rc<dyn Fn(&str, &mut App)>;

/// Told that the page asked for remote content the pane didn't load.
pub type RemoteHandler = Rc<dyn Fn(&mut App)>;

/// Told that the user pressed the mouse in the page.
pub type PressHandler = Rc<dyn Fn()>;

/// The key context of a pane that shows its page. With the focus in it the page has the
/// keyboard, as an `<iframe>` has: the app's own keys leave it alone (GF847).
pub const KEY_CONTEXT: &str = "WebPage";

/// What a pane shows: a file of a workspace, through the preview route.
#[derive(Clone)]
pub struct PaneSpec {
    pub workspace_id: String,
    /// The file, relative to the workspace root.
    pub rel_path: String,
    /// The frame's title (`Preview of {name}`), for logs and assistive tech.
    pub title: SharedString,
    /// How the pane's scheme fetches the route; none serves a 502.
    pub server: Option<PreviewServer>,
    /// Where a denied `http(s)` / `mailto` navigation goes; none drops it.
    pub on_link: Option<LinkHandler>,
    /// Whether the page's `https:` content loads: only once the user asked for it.
    pub remote: bool,
    /// Told when a page without its remote content asks for some.
    pub on_remote: Option<RemoteHandler>,
    /// Set by the pane itself.
    pub on_press: Option<PressHandler>,
}

impl PaneSpec {
    pub fn new(
        workspace_id: impl Into<String>,
        rel_path: impl Into<String>,
        title: impl Into<SharedString>,
    ) -> Self {
        Self {
            workspace_id: workspace_id.into(),
            rel_path: rel_path.into(),
            title: title.into(),
            server: None,
            on_link: None,
            remote: false,
            on_remote: None,
            on_press: None,
        }
    }

    pub fn server(mut self, server: Option<PreviewServer>) -> Self {
        self.server = server;
        self
    }

    pub fn on_link(mut self, on_link: Option<LinkHandler>) -> Self {
        self.on_link = on_link;
        self
    }

    pub fn remote(mut self, remote: bool, on_remote: Option<RemoteHandler>) -> Self {
        self.remote = remote;
        self.on_remote = on_remote;
        self
    }

    /// What the pane shows and over what: two specs for the same file over the same
    /// server keep one web view; another file, another server (a new chat's
    /// transport), or the remote content now loaded, makes a new one.
    fn page(&self) -> Page {
        Page {
            workspace_id: self.workspace_id.clone(),
            rel_path: self.rel_path.clone(),
            server: self
                .server
                .as_ref()
                .map(|s| Arc::as_ptr(s) as *const () as usize),
            remote: self.remote,
        }
    }
}

/// A pane's page identity ([`PaneSpec::page`]).
#[derive(Clone, Debug, PartialEq, Eq)]
struct Page {
    workspace_id: String,
    rel_path: String,
    server: Option<usize>,
    remote: bool,
}

/// What the pane's scheme answers a request of its page with: the file through the
/// preview route of the pane's workspace, a 404 for anything [`sandbox::route_for`]
/// refuses. A file that asks for remote content the pane doesn't load tells the spec's
/// `on_remote`.
pub async fn serve(spec: PaneSpec, uri: String, cx: AsyncApp) -> wry::http::Response<Vec<u8>> {
    let Some(route) = sandbox::route_for(&uri, &spec.workspace_id, &spec.rel_path) else {
        let refused = Served {
            status: 404,
            content_type: Some("text/plain; charset=utf-8".into()),
            body: b"not found".to_vec(),
        };
        return sandbox::response(Some(refused), spec.remote);
    };
    let answer = spec.server.as_ref().map(|server| server(&route));
    let served = match answer {
        Some(answer) => answer.await.ok().flatten(),
        None => None,
    };
    let Some(served) = served else {
        return sandbox::response(None, spec.remote);
    };
    if spec.remote || spec.on_remote.is_none() {
        return sandbox::response(Some(served), spec.remote);
    }
    // A page can be large: read it off the main thread.
    let (served, asks) = cx
        .background_executor()
        .spawn(async move {
            let asks = sandbox::asks_for_remote(served.content_type.as_deref(), &served.body);
            (served, asks)
        })
        .await;
    if asks && let Some(on_remote) = spec.on_remote.as_ref() {
        cx.update(|cx| on_remote(cx));
    }
    sandbox::response(Some(served), spec.remote)
}

/// A native web view the pane owns. Dropping it destroys the web view.
pub trait NativePane: 'static {
    /// Puts the page at `bounds` (the OS window's coordinates: the app's zoom is in
    /// them), its content at `zoom`, and shows it, or hides it.
    fn place(&mut self, bounds: Bounds<Pixels>, zoom: f32, shown: bool);
    /// Hands the keyboard back to the window (a mouse press outside the page).
    fn blur(&self);
    /// Whether the page has the window's keyboard.
    fn has_keyboard(&self) -> bool {
        false
    }
    /// Edits in the page, if it has the keyboard.
    fn edit(&self, _: Edit) {}
}

/// The edits the app has actions of its own for, which would take them from the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edit {
    Copy,
    SelectAll,
}

/// Makes the native web views. The app installs the wry one ([`crate::native`]);
/// the tests a fake; without one no web view is made.
pub trait PaneFactory: 'static {
    /// Why no preview can show here at all, for the user ([`PaneNotice`]).
    fn unavailable(&self) -> Option<&'static str> {
        None
    }

    fn create(
        &self,
        spec: &PaneSpec,
        window: &mut Window,
        cx: &mut App,
    ) -> anyhow::Result<Box<dyn NativePane>>;
}

#[derive(Default)]
struct Factory(Option<Rc<dyn PaneFactory>>);

impl Global for Factory {}

/// Installs (or, with `None`, removes) the factory every pane makes its web view with.
pub fn set_factory(factory: Option<Rc<dyn PaneFactory>>, cx: &mut App) {
    cx.set_global(Factory(factory));
}

fn factory(cx: &App) -> Option<Rc<dyn PaneFactory>> {
    cx.try_global::<Factory>().and_then(|f| f.0.clone())
}

/// What stands over a pane's place where previews can't show (GF608); nothing
/// where they can.
#[derive(gpui_kit::IntoElement)]
pub struct PaneNotice;

impl gpui_kit::RenderOnce for PaneNotice {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        use gpui_kit::{
            InteractiveElement as _, ParentElement as _, div, prelude::FluentBuilder as _, px,
            white,
        };
        let why = factory(cx).and_then(|f| f.unavailable());
        div().when_some(why, |d, why| {
            d.debug_selector(|| "html-preview-unavailable".into())
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(white())
                .px(px(16.))
                .text_size(px(12.))
                .line_height(px(16.))
                .text_color(gpui_kit::rgb(0x52525b))
                .child(why)
        })
    }
}

/// Where a pane is against its clip (`LazyPreview`'s intersection, and the overlap
/// rule's first half).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Presence {
    /// Nothing of it is visible: no web view.
    Away,
    /// Part of it is clipped: the web view lives, hidden (it can't be clipped).
    Partial,
    /// Wholly visible: the web view shows, unless something covers it.
    Shown,
}

/// Where a pane with `bounds` is inside a content mask of `clip`.
pub fn presence(bounds: Bounds<Pixels>, clip: Bounds<Pixels>) -> Presence {
    let visible = bounds.intersect(&clip);
    if area(bounds) <= 0. || area(visible) <= 0. {
        Presence::Away
    } else if visible == bounds {
        Presence::Shown
    } else {
        Presence::Partial
    }
}

/// How much larger than its GPUI bounds a page and its content are placed (GF581).
///
/// The app's zoom scales GPUI's own drawing; the OS places a native view in window
/// points, which it leaves alone. On Linux the web view counts in device pixels by
/// the window's scale when it was made (`made`, the zoom already in it): what is
/// missing there is how far the scale moved since.
fn page_zoom(zoom: f32, scale: f32, made: f32) -> f32 {
    if cfg!(target_os = "linux") {
        scale / made
    } else {
        zoom
    }
}

fn area(b: Bounds<Pixels>) -> f32 {
    f32::from(b.size.width).max(0.) * f32::from(b.size.height).max(0.)
}

/// The overlap probe's spacing: anything that takes the mouse over a square this big
/// anywhere on the page is seen (menus, popovers, dialogs, the lightbox are larger).
pub const PROBE_STEP: f32 = 24.;

/// The points the overlap check tries: a grid over `visible`, 1 px in from its edges,
/// with both edges and the corners in.
pub fn probe_points(visible: Bounds<Pixels>) -> Vec<Point<Pixels>> {
    let (x0, y0) = (f32::from(visible.origin.x), f32::from(visible.origin.y));
    let (w, h) = (
        f32::from(visible.size.width),
        f32::from(visible.size.height),
    );
    if w <= 2. || h <= 2. {
        return Vec::new();
    }
    let axis = |start: f32, len: f32| {
        let (first, last) = (start + 1., start + len - 1.);
        let n = ((last - first) / PROBE_STEP).ceil().max(1.) as usize;
        (0..=n)
            .map(move |i| first + (last - first) * i as f32 / n as f32)
            .collect::<Vec<_>>()
    };
    let (xs, ys) = (axis(x0, w), axis(y0, h));
    ys.iter()
        .flat_map(|y| xs.iter().map(move |x| point(px(*x), px(*y))))
        .collect()
}

/// Whether something covers a pane whose visible part is `visible`: `reaches(p)` is
/// whether the pane's own hitbox still takes the mouse at `p` (GPUI's
/// `Hitbox::is_hovered_at` over the frame just drawn).
pub fn occluded(visible: Bounds<Pixels>, reaches: impl Fn(Point<Pixels>) -> bool) -> bool {
    probe_points(visible).into_iter().any(|p| !reaches(p))
}

/// A pane's frame state (opaque): its web view, where it is, whether it is covered.
pub struct PaneState(Rc<RefCell<Slot>>);

/// The pane's state across frames (GPUI element state: dropped with the element).
#[derive(Default)]
struct Slot {
    pane: Option<Box<dyn NativePane>>,
    /// GPUI's focus while the page has the keyboard.
    focus: Option<FocusHandle>,
    /// What the pane shows, and whether its web view is being made or failed (no retry).
    page: Option<Page>,
    pending: bool,
    failed: bool,
    /// The window's scale when the web view was made.
    made_scale: f32,
    /// Where the web view was last put: `(bounds, zoom, shown)`.
    placed: Option<(Bounds<Pixels>, f32, bool)>,
    /// This frame's: the page's zoom, its bounds, the visible part, the hitbox, and whether it shows.
    zoom: f32,
    bounds: Bounds<Pixels>,
    visible: Bounds<Pixels>,
    hitbox: Option<Hitbox>,
    presence: Option<Presence>,
    /// Whether the last check found it covered.
    occluded: bool,
}

impl Slot {
    fn shown(&self) -> bool {
        self.presence == Some(Presence::Shown) && !self.occluded
    }

    /// Puts the web view where this frame wants it (only on a change).
    fn place(&mut self) {
        let bounds = self.bounds.map(|v| v * self.zoom);
        let want = (bounds, self.zoom, self.shown());
        if let Some(pane) = self.pane.as_mut()
            && self.placed != Some(want)
        {
            pane.place(want.0, want.1, want.2);
            self.placed = Some(want);
        }
    }

    fn drop_pane(&mut self) {
        self.pane = None;
        self.placed = None;
        self.pending = false;
        self.occluded = false;
    }
}

/// The pane: a styled box (size it as the TS's frame, `w-full h-[300px]`) that owns its
/// page's web view while it is in view. Draw the placeholder under it.
pub struct HtmlPane {
    id: ElementId,
    spec: PaneSpec,
    style: StyleRefinement,
}

impl HtmlPane {
    /// A pane keyed by `id` (unique among its siblings: the web view lives in its state).
    pub fn new(id: impl Into<ElementId>, spec: PaneSpec) -> Self {
        Self {
            id: id.into(),
            spec,
            style: StyleRefinement::default(),
        }
    }
}

impl Styled for HtmlPane {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl IntoElement for HtmlPane {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for HtmlPane {
    type RequestLayoutState = ();
    type PrepaintState = Option<PaneState>;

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
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.refine(&self.style);
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let id = id?;
        let clip = window.content_mask().bounds;
        let now = presence(bounds, clip);
        let page = self.spec.page();
        let slot = window.with_element_state(id, |state: Option<Rc<RefCell<Slot>>>, _| {
            let slot = state.unwrap_or_default();
            (slot.clone(), slot)
        });
        {
            let mut s = slot.borrow_mut();
            // Another page under the same key: start over.
            if s.page.as_ref() != Some(&page) {
                s.drop_pane();
                s.failed = false;
                s.page = Some(page);
            }
            let scale = window.scale_factor();
            let made = if s.pane.is_some() {
                s.made_scale
            } else {
                scale
            };
            s.zoom = page_zoom(window.zoom_factor(), scale, made);
            s.bounds = bounds;
            s.visible = bounds.intersect(&clip);
            s.presence = Some(now);
            if now == Presence::Away {
                s.drop_pane();
                s.hitbox = None;
            } else {
                // The native view takes the mouse over the page; the placeholder lets
                // the wheel through to the list it scrolls in.
                s.hitbox =
                    Some(window.insert_hitbox(s.visible, HitboxBehavior::BlockMouseExceptScroll));
                if s.pane.is_none() && !s.pending && !s.failed && factory(cx).is_some() {
                    s.pending = true;
                    create_after_frame(Rc::downgrade(&slot), self.spec.clone(), window, cx);
                }
            }
            s.place();
            let focus = s.focus.get_or_insert_with(|| cx.focus_handle()).clone();
            // A hidden page keeps no focus: its keys are the window's again.
            if s.pane.is_some() && s.shown() {
                window.set_focus_handle(&focus, cx);
            }
        }
        Some(PaneState(slot))
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        slot: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(PaneState(slot)) = slot.as_ref() else {
            return;
        };
        let (has_pane, shown, visible) = {
            let s = slot.borrow();
            (s.pane.is_some() && s.hitbox.is_some(), s.shown(), s.visible)
        };
        if !has_pane {
            return;
        }
        if shown {
            if let Ok(context) = KeyContext::parse(KEY_CONTEXT) {
                window.set_key_context(context);
            }
            // Ahead of the app's own copy, which takes the text selected in the app.
            for (action, edit) in [
                (TypeId::of::<input::Copy>(), Edit::Copy),
                (TypeId::of::<input::SelectAll>(), Edit::SelectAll),
            ] {
                let weak = Rc::downgrade(slot);
                window.on_action(action, move |_, phase, _, cx| {
                    if phase == DispatchPhase::Bubble
                        && let Some(slot) = weak.upgrade()
                        && let Some(pane) = slot.borrow().pane.as_ref()
                    {
                        pane.edit(edit);
                        cx.stop_propagation();
                    }
                });
            }
        }
        // A press elsewhere takes the keyboard back from the page (gpui-webview's
        // element does the same).
        let weak = Rc::downgrade(slot);
        window.on_mouse_event(move |e: &MouseDownEvent, _, window, cx| {
            if visible.contains(&e.position) {
                return;
            }
            let Some(slot) = weak.upgrade() else { return };
            let focused = match slot.try_borrow() {
                Ok(s) => {
                    let Some(pane) = s.pane.as_ref() else { return };
                    pane.blur();
                    s.focus.as_ref().is_some_and(|f| f.is_focused(window))
                }
                Err(_) => return,
            };
            if focused {
                window.blur(cx);
            }
        });
        check_after_frame(Rc::downgrade(slot), window, cx);
    }
}

/// Makes the pane's web view once this frame is drawn, then asks for a frame to place
/// it. A slot dropped meanwhile (scrolled away) makes nothing.
fn create_after_frame(
    slot: Weak<RefCell<Slot>>,
    mut spec: PaneSpec,
    window: &Window,
    cx: &mut App,
) {
    window.defer(cx, move |window, cx| {
        let Some(slot) = slot.upgrade() else { return };
        {
            let s = slot.borrow();
            if !s.pending || s.page.as_ref() != Some(&spec.page()) {
                return;
            }
        }
        let Some(factory) = factory(cx) else {
            slot.borrow_mut().pending = false;
            return;
        };
        let focus = slot
            .borrow_mut()
            .focus
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        spec.on_press = Some(press_takes_focus(focus, window, cx));
        let made = factory.create(&spec, window, cx);
        let mut s = slot.borrow_mut();
        s.pending = false;
        match made {
            Ok(pane) => {
                // A cover already there (a menu left open while the row was away):
                // the page starts hidden, never shown for a frame.
                if let Some(hitbox) = s.hitbox.clone() {
                    s.occluded = occluded(s.visible, |p| hitbox.is_hovered_at(p, window));
                }
                s.pane = Some(pane);
                s.made_scale = window.scale_factor();
                s.placed = None;
                window.refresh();
            }
            Err(e) => {
                s.failed = true;
                eprintln!("[webview] no web view for {}: {e:#}", spec.title);
            }
        }
    });
}

/// GPUI's focus follows a press in the page: at once, so that the next key finds it
/// there, or right after when the app is in use.
fn press_takes_focus(focus: FocusHandle, window: &Window, cx: &App) -> PressHandler {
    let (handle, app) = (window.window_handle(), cx.to_async());
    Rc::new(move || {
        let take = move |app: &mut AsyncApp, focus: &FocusHandle| {
            app.update_window(handle, |_, window, cx| window.focus(focus, cx))
        };
        if take(&mut app.clone(), &focus).is_err() {
            let focus = focus.clone();
            app.spawn(async move |cx| {
                let _ = take(cx, &focus);
            })
            .detach();
        }
    })
}

/// After the frame: is the page covered? Hide it at once when it became covered, ask
/// for a frame when the answer changed (to show it again, or redraw the placeholder).
fn check_after_frame(slot: Weak<RefCell<Slot>>, window: &Window, cx: &mut App) {
    window.defer(cx, move |window, _| {
        let Some(slot) = slot.upgrade() else { return };
        let mut s = slot.borrow_mut();
        let Some(hitbox) = s.hitbox.clone() else {
            return;
        };
        let Some(pane) = s.pane.as_ref() else { return };
        // The focus went elsewhere in the app: so does the keyboard.
        if pane.has_keyboard() && !s.focus.as_ref().is_some_and(|f| f.is_focused(window)) {
            pane.blur();
        }
        let covered = occluded(s.visible, |p| hitbox.is_hovered_at(p, window));
        if covered != s.occluded {
            s.occluded = covered;
            s.place();
            window.refresh();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::size;

    fn b(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(x), px(y)), size(px(w), px(h)))
    }

    /// `LazyPreview`'s intersection, and the overlap rule's clip half.
    #[test]
    fn presence_follows_the_clip() {
        let clip = b(0., 100., 800., 600.);
        assert_eq!(presence(b(10., 200., 700., 300.), clip), Presence::Shown);
        // Flush with the clip's edges is still wholly inside.
        assert_eq!(presence(b(0., 100., 800., 600.), clip), Presence::Shown);
        // Scrolled under the top or the bottom edge.
        assert_eq!(presence(b(10., 50., 700., 300.), clip), Presence::Partial);
        assert_eq!(presence(b(10., 650., 700., 300.), clip), Presence::Partial);
        // Gone past an edge (touching it is no intersection).
        assert_eq!(presence(b(10., 700., 700., 300.), clip), Presence::Away);
        assert_eq!(presence(b(10., -200., 700., 300.), clip), Presence::Away);
        // A zero-size pane is never shown.
        assert_eq!(presence(b(10., 200., 0., 300.), clip), Presence::Away);
    }

    #[test]
    fn probes_cover_the_page() {
        let pts = probe_points(b(10., 20., 100., 50.));
        let xs: Vec<f32> = pts
            .iter()
            .filter(|p| p.y == pts[0].y)
            .map(|p| f32::from(p.x))
            .collect();
        assert_eq!(xs.first(), Some(&11.));
        assert_eq!(xs.last(), Some(&109.));
        assert!(xs.windows(2).all(|w| w[1] - w[0] <= PROBE_STEP));
        let ys: Vec<f32> = pts
            .iter()
            .filter(|p| p.x == pts[0].x)
            .map(|p| f32::from(p.y))
            .collect();
        assert_eq!(ys.first(), Some(&21.));
        assert_eq!(ys.last(), Some(&69.));
        assert!(probe_points(b(0., 0., 2., 50.)).is_empty());
        // A cover over any 24 px square is seen.
        let page = b(0., 0., 800., 300.);
        for (x, y) in [(0., 0.), (400., 150.), (776., 276.), (123., 77.)] {
            let cover = b(x, y, PROBE_STEP, PROBE_STEP);
            assert!(occluded(page, |p| !cover.contains(&p)), "{x},{y}");
        }
        assert!(!occluded(page, |_| true));
    }
}
