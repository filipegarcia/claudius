//! The pane-name overlay (U32): `components/overlays/PaneLabelsHost.tsx`
//! (mounted last in the root layout, `app/layout.tsx:149`) and
//! `components/overlays/PaneLabelsOverlay.tsx`.
//!
//! **Opening it.** ⌘. or Ctrl+. (no Shift, no Alt) toggles it, except
//! while a text field has the focus (PaneLabelsHost.tsx:21-33); the
//! `claudius:open-pane-labels` event opens it (:35-37), natively
//! [`OpenPaneLabels`], an action any view can dispatch, or
//! [`Shell::open_pane_labels`]. The host listens on the window for every
//! keydown that reaches it, after the page's own handlers: natively a
//! keystroke observer ([`observe_keys`]), which GPUI calls after the
//! keymap's action ran or the key listeners let the key through, so it
//! sees ⌘. even when the keymap's `view.focusMode` binding took it.
//!
//! **The ⌘. clash.** `view.focusMode` defaults to ⌘. too
//! (`lib/client/shortcuts.ts:268-273`): ChatSurface cycles the focus level
//! on it from a window listener that doesn't check for a text field
//! (ChatSurface.tsx:1016-1025), and neither listener stops the other. So on
//! the chat, ⌘. outside a text field cycles focus mode *and* toggles the
//! labels; in the composer it only cycles focus mode; off the chat
//! (ChatSurface not mounted) it only toggles the labels. Natively the
//! focus-mode chord is the keymap's `cmd-.` → `CycleFocus` in the shell's
//! context (`crate::shortcuts`, handled in `crate::shell::on_actions`;
//! `ShellState::cycle_focus` does nothing off the chat), and the labels'
//! observer runs after it: the same three cases.
//!
//! **The overlay** is non-modal and lets the pointer through
//! (`pointer-events-none fixed inset-0 z-40`): a `bg-black/30` dim layer, a
//! box at the bounds of every named region (`claudius_a11y::pane`, the
//! `data-pane-name`s) with its name in a pill at its top-left corner, and
//! the close pill, the only thing that takes the pointer. Hover resolves
//! the innermost region under the pointer ([`hover_at`],
//! [`claudius_a11y::pane::innermost`]): the other labels dim, the hovered
//! box goes solid, and its label is drawn pinned near the top of the
//! viewport ([`pinned_at`]). Esc or the close pill closes it.
//!
//! **The labels' fade** (U32b): a region's own label goes between 1, 0.2
//! (another region hovered) and 0 (its pinned copy shows instead) over
//! Tailwind's `transition-opacity` (150 ms, `cubic-bezier(0.4, 0, 0.2,
//! 1)`, [`LABEL_FADE`]). Each label keeps its transition under the TS's
//! React key, `name:index` in the regions' order ([`label_key`]), so it
//! runs from the opacity painted at the instant the hover changed, as a
//! CSS transition does; a label that mounts (the overlay opening, a region
//! appearing) shows at its opacity at once. Under reduced motion
//! (`globals.css`'s `transition-duration: 0.01ms`, natively
//! `App::reduce_motion`) it switches at once.
//!
//! The regions are re-read every frame the shell draws (the TS re-measures
//! on resize, scroll, DOM mutation and a 250 ms poll). The overlay is drawn
//! after the shell's body and before its overlays and dialogs (`z-40`
//! under their `z-50`), so the regions the frame draws after it (the
//! workspace drawer below `lg`, `deferred`, and the quit warning, drawn
//! last) come from the frame before, and paint over their own boxes, as
//! the TS's `z-50` drawer and `z-[200]` toast do (U32a,
//! [`claudius_a11y::pane`]'s late panes). The right rail is the shell's one cached view:
//! while the overlay is open the rail is drawn uncached
//! (`crate::screens::with_rail`), so its cards report their bounds in every
//! frame.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use claudius_a11y::pane::{self, OpenPaneLabels, PaneRect};
use claudius_a11y::{A11yExt as _, Pressable as _, Ring, Role};
use claudius_gpui_theme::motion::cubic_bezier;
use claudius_gpui_theme::{ThemeName, fonts};
use gpui_kit::assets::IconName;
use gpui_kit::base::{MotionStatus, Transition, TransitionState};
use gpui_kit::{
    AnyElement, App, Bounds, BoxShadow, ClickEvent, Context, DispatchPhase, FontWeight, Hsla,
    InteractiveElement as _, IntoElement as _, KeyContext, Keystroke, KeystrokeEvent,
    MouseMoveEvent, ParentElement as _, Pixels, Point, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, WeakEntity, Window, canvas, div,
    hsla, px,
};

use crate::route::{Route, WorkspacePage};
use crate::shell::Shell;
use crate::ui::{Colors, icon};

/// The close pill's text (PaneLabelsOverlay.tsx:174).
pub const CLOSE_LABEL: &str = "Close component labels";

/// The pinned label's approximate height, which keeps it inside the
/// viewport's bottom (`LABEL_H`, PaneLabelsOverlay.tsx:34).
pub const LABEL_H: f32 = 22.;

/// The overlay's root (selector).
pub const OVERLAY: &str = "pane-labels";
/// The close pill (selector and element id).
pub const CLOSE: &str = "pane-labels-close";
/// The hovered region's pinned label (selector).
pub const PINNED: &str = "pane-label-pinned";

/// A region's box (selector).
pub fn box_selector(name: &str) -> String {
    format!("pane-box-{name}")
}

/// A region's own label, at its corner (selector).
pub fn label_selector(name: &str) -> String {
    format!("pane-label-{name}")
}

/// The labels' `transition-opacity`: Tailwind's default duration and
/// timing function (`--default-transition-duration: 150ms`,
/// `--default-transition-timing-function: cubic-bezier(0.4, 0, 0.2, 1)`).
pub const LABEL_FADE: Duration = Duration::from_millis(150);

/// [`LABEL_FADE`]'s timing, as a gpui-base value transition: finished at
/// once under reduced motion.
fn label_fade() -> Transition {
    Transition::new(LABEL_FADE).ease(|t| cubic_bezier(0.4, 0., 0.2, 1., t))
}

/// A label's React key (PaneLabelsOverlay.tsx:135, `${r.name}:${i}`):
/// its name and its index among the boxed regions in the order they were
/// drawn (the covers aren't regions).
pub fn label_key(name: &str, index: usize) -> String {
    format!("{name}:{index}")
}

/// A page's root region, the `data-pane-name` on its `<main>` (`app/**/
/// page.tsx`): `None` for the chat (its region is `chat-area`, the whole
/// main column with the tabs) and for the pages that have none.
pub fn page_pane(route: &Route) -> Option<&'static str> {
    Some(match route {
        Route::Workspace { page, .. } => match page {
            WorkspacePage::Agents => "agents-main",
            WorkspacePage::Assets => "assets-main",
            WorkspacePage::Cost => "cost-main",
            WorkspacePage::Database => "database-main",
            WorkspacePage::Docker => "docker-main",
            WorkspacePage::Files { .. } => "files-main",
            WorkspacePage::Git => "git-main",
            WorkspacePage::Hooks => "hooks-main",
            WorkspacePage::Mcp => "mcp-main",
            WorkspacePage::Notebooks => "notebooks-main",
            WorkspacePage::Permissions => "permissions-main",
            WorkspacePage::Pipeline => "pipeline-main",
            WorkspacePage::Schedule => "schedule-main",
            WorkspacePage::Sessions => "sessions-main",
            WorkspacePage::Skills => "skills-main",
            WorkspacePage::Tracker => "tracker-main",
            WorkspacePage::Workspace => "workspace-main",
            // The chat, `git/file`, `keybindings`, `memory`,
            // `sessions/[id]` and the dev previews.
            _ => return None,
        },
        Route::Settings => "settings-main",
        Route::Plugins => "plugins-main",
        Route::Usage => "usage-main",
        Route::Updater => "updater-main",
        Route::Customize => "customize-main",
        Route::CustomizeDetail { .. } => "customize-detail-main",
        // `/welcome`, `/community`, `/doctor`, `/release-notes`,
        // `/customize/settings`, `/customize/<id>/chat` (a chat), 404.
        _ => return None,
    })
}

/// The region under the pointer as the last mouse move found it: its name
/// and its rect's top-left, in window px (`Hover`,
/// PaneLabelsOverlay.tsx:31).
#[derive(Clone, Debug, PartialEq)]
pub struct Hover {
    pub name: SharedString,
    pub top: f32,
    pub left: f32,
}

/// The overlay's state on the shell: `PaneLabelsHost`'s `open` and the
/// overlay's `hover`, plus the regions the last frame boxed.
#[derive(Default)]
pub struct PaneLabels {
    open: bool,
    hover: Option<Hover>,
    drawn: Rc<RefCell<Vec<PaneRect>>>,
    /// Each mounted label's opacity transition, by [`label_key`].
    fades: Rc<RefCell<HashMap<String, TransitionState<f32>>>>,
    /// The opacity each label painted with in the last frame, by
    /// [`label_key`], in the regions' order.
    shown: Rc<RefCell<Vec<(String, f32)>>>,
}

/// JS `Math.round`: halves round up.
fn js_round(x: f32) -> f32 {
    (x + 0.5).floor()
}

/// PaneLabelsHost's chord (:29): ⌘ or Ctrl, neither Shift nor Alt, and
/// the key `.`.
pub fn is_toggle_chord(k: &Keystroke) -> bool {
    let m = &k.modifiers;
    (m.platform || m.control) && !m.shift && !m.alt && k.key == "."
}

/// `isTyping(e.target)` (:21-26): the focus is in an `INPUT`, a `TEXTAREA`
/// or a contenteditable. The native text fields are gpui-base's `Input`
/// and `Textarea` (the composer's included), whose editor puts `"Input"`
/// on the key-context stack.
pub fn is_typing(stack: &[KeyContext]) -> bool {
    stack.iter().any(|c| c.contains("Input"))
}

/// The regions the pointer goes through (`pointer-events: none`), so
/// `elementFromPoint` never lands in them: the quit warning
/// (QuitWarningToast.tsx:64).
pub const PASS_THROUGH: [&str; 1] = ["quit-warning-toast"];

/// `onMove` (:71-91) for a pointer at `point`: the innermost region under
/// it, with its rect's top-left; none outside every region, none over the
/// close pill (`elementFromPoint` sees through the overlay but not through
/// its one `pointer-events-auto` element, which is in no region), and none
/// over a cover (the drawer's backdrop: a button in no region). The
/// [`PASS_THROUGH`] regions are seen through.
pub fn hover_at(
    panes: &[PaneRect],
    point: Point<Pixels>,
    pill: Option<Bounds<Pixels>>,
) -> Option<Hover> {
    if pill.is_some_and(|b| b.contains(&point)) {
        return None;
    }
    let hit: Vec<&PaneRect> = panes
        .iter()
        .filter(|r| !PASS_THROUGH.contains(&r.name.as_ref()))
        .collect();
    hit.iter().rposition(|r| r.hit(point)).and_then(|i| {
        let r = hit[i];
        (!r.is_cover()).then(|| Hover {
            name: r.name.clone(),
            top: f32::from(r.bounds.origin.y),
            left: f32::from(r.bounds.origin.x),
        })
    })
}

/// The mouse move's de-dupe (:79-85): the same name, and the same rounded
/// top and left (a missing hover counts as `-1`).
pub fn same_hover(a: Option<&Hover>, b: Option<&Hover>) -> bool {
    let top = |h: Option<&Hover>| js_round(h.map_or(-1., |h| h.top));
    let left = |h: Option<&Hover>| js_round(h.map_or(-1., |h| h.left));
    a.map(|h| &h.name) == b.map(|h| &h.name) && top(a) == top(b) && left(a) == left(b)
}

/// `isHovered(r)` (:116-120): the hover's name, at the region's rounded
/// top and left.
pub fn is_hovered(hover: Option<&Hover>, r: &PaneRect) -> bool {
    hover.is_some_and(|h| {
        h.name == r.name
            && js_round(h.top) == js_round(f32::from(r.bounds.origin.y))
            && js_round(h.left) == js_round(f32::from(r.bounds.origin.x))
    })
}

/// A region's own label's opacity (:132-134): `opacity-20` while another
/// region is hovered, `opacity-0` on the hovered one (its pinned copy
/// shows instead), else `opacity-100`.
pub fn label_opacity(hover: Option<&Hover>, r: &PaneRect) -> f32 {
    if is_hovered(hover, r) {
        0.
    } else if hover.is_some() {
        0.2
    } else {
        1.
    }
}

/// The pinned label's top and left in the viewport (:150-158): 4 px
/// inside the region's top-left corner, at least 4 px from the viewport's
/// top and left, and at most `LABEL_H` above its bottom
/// (`Math.min(Math.max(top + 4, 4), innerHeight - LABEL_H)`).
pub fn pinned_at(hover: &Hover, viewport_height: f32) -> (f32, f32) {
    let top = (hover.top + 4.).max(4.).min(viewport_height - LABEL_H);
    let left = (hover.left + 4.).max(4.);
    (top, left)
}

/// The boxes' paint order: the regions as the frame drew them (each box's
/// `z-index: 1`, so DOM order), the hovered one last (`zIndex: 3`,
/// PaneLabelsOverlay.tsx:141).
pub fn paint_order<'a>(panes: &'a [PaneRect], hover: Option<&Hover>) -> Vec<&'a PaneRect> {
    let (hovered, rest): (Vec<&PaneRect>, Vec<&PaneRect>) = panes
        .iter()
        .filter(|r| !r.is_cover())
        .partition(|r| is_hovered(hover, r));
    rest.into_iter().chain(hovered).collect()
}

impl Shell {
    /// Whether the overlay is open.
    pub fn pane_labels_open(&self) -> bool {
        self.pane_labels.open
    }

    /// The region under the pointer as the last mouse move found it.
    pub fn pane_labels_hover(&self) -> Option<&Hover> {
        self.pane_labels.hover.as_ref()
    }

    /// The regions the overlay boxed in its last frame, in paint order, and
    /// the covers among them (unboxed: [`PaneRect::is_cover`]).
    pub fn pane_labels_drawn(&self) -> Vec<PaneRect> {
        self.pane_labels.drawn.borrow().clone()
    }

    /// The opacity each region's own label painted with in the overlay's
    /// last frame, by [`label_key`], in the regions' order (the fade's
    /// sampled value, [`label_opacity`] once it settled).
    pub fn pane_label_opacities(&self) -> Vec<(String, f32)> {
        self.pane_labels.shown.borrow().clone()
    }

    /// The `claudius:open-pane-labels` event (`setOpen(true)`): what the
    /// Customize banner, page and help overlay call (not ported yet).
    pub fn open_pane_labels(&mut self, cx: &mut Context<Self>) {
        if !self.pane_labels.open {
            // Regions drawn after the overlay come a frame late: none from
            // an earlier opening, which may since have gone.
            claudius_a11y::pane::forget_late(cx);
            self.pane_labels.open = true;
            cx.notify();
        }
    }

    /// ⌘. (`setOpen((v) => !v)`).
    pub fn toggle_pane_labels(&mut self, cx: &mut Context<Self>) {
        if self.pane_labels.open {
            self.close_pane_labels(cx);
        } else {
            self.open_pane_labels(cx);
        }
    }

    /// Esc or the close pill (`onClose`): the overlay unmounts, and its
    /// hover with it.
    pub fn close_pane_labels(&mut self, cx: &mut Context<Self>) {
        if self.pane_labels.open {
            self.pane_labels = PaneLabels::default();
            cx.notify();
        }
    }

    /// A mouse move's hover: set (and redrawn) only when it changed.
    fn set_pane_hover(&mut self, next: Option<Hover>, cx: &mut Context<Self>) {
        if self.pane_labels.open && !same_hover(self.pane_labels.hover.as_ref(), next.as_ref()) {
            self.pane_labels.hover = next;
            cx.notify();
        }
    }

    /// A keystroke that reached the window: Esc while open (the overlay's
    /// listener, :63-68, which doesn't check for a text field), then the
    /// host's chord outside a text field.
    fn pane_labels_key(&mut self, ev: &KeystrokeEvent, cx: &mut Context<Self>) {
        if self.pane_labels.open && ev.keystroke.key == "escape" {
            self.close_pane_labels(cx);
            return;
        }
        if !is_typing(&ev.context_stack) && is_toggle_chord(&ev.keystroke) {
            self.toggle_pane_labels(cx);
        }
    }
}

/// The host's window listener: every keystroke that reaches `window`'s
/// shell, after the keymap and the key listeners (see the [module
/// docs](self)).
pub(crate) fn observe_keys(window: &Window, cx: &mut Context<Shell>) -> Subscription {
    let mine = window.window_handle().window_id();
    cx.observe_keystrokes(move |shell: &mut Shell, ev, window, cx| {
        if window.window_handle().window_id() == mine {
            shell.pane_labels_key(ev, cx);
        }
    })
}

/// The shell root's handler for [`OpenPaneLabels`].
pub(crate) fn on_open(
    this: &mut Shell,
    _: &OpenPaneLabels,
    _: &mut Window,
    cx: &mut Context<Shell>,
) {
    this.open_pane_labels(cx);
}

/// The overlay while it's open: drawn over the shell, from the regions
/// the frame drew before it.
pub(crate) fn element(this: &Shell, cx: &mut Context<Shell>) -> Option<AnyElement> {
    if !this.pane_labels.open {
        return None;
    }
    let look = Look::of(this.theme);
    let hover = this.pane_labels.hover.clone();
    let drawn = this.pane_labels.drawn.clone();
    let fades = this.pane_labels.fades.clone();
    let shown = this.pane_labels.shown.clone();
    let shell = cx.entity().downgrade();
    let close = cx.listener(|this: &mut Shell, _: &ClickEvent, _, cx| this.close_pane_labels(cx));
    Some(
        pane::collect(move |panes, bounds, window, cx| {
            *drawn.borrow_mut() = panes.clone();
            let opacity = fade_labels(&panes, hover.as_ref(), &fades, window, cx);
            *shown.borrow_mut() = opacity
                .iter()
                .filter_map(|(key, o)| Some((key.clone()?, *o)))
                .collect();
            overlay(panes, &opacity, bounds, hover, look, shell, close, window)
        })
        .into_any_element(),
    )
}

/// Each region's label opacity this frame, aligned with `panes`, with its
/// [`label_key`] (a cover has none): sampled from its transition toward
/// [`label_opacity`]. The transitions of labels no longer drawn are
/// dropped, as React unmounts them.
fn fade_labels(
    panes: &[PaneRect],
    hover: Option<&Hover>,
    fades: &RefCell<HashMap<String, TransitionState<f32>>>,
    window: &mut Window,
    cx: &mut App,
) -> Vec<(Option<String>, f32)> {
    let mut fades = fades.borrow_mut();
    let mut index = 0;
    let out: Vec<(Option<String>, f32)> = panes
        .iter()
        .map(|r| {
            if r.is_cover() {
                return (None, 0.);
            }
            let key = label_key(&r.name, index);
            index += 1;
            let target = label_opacity(hover, r);
            let fade = fades.entry(key.clone()).or_default();
            let sampled = fade.sample(target, label_fade(), window, cx);
            // At rest, the class's own opacity (the lerp's last step can
            // land a float off it).
            let value = match sampled.status {
                MotionStatus::Delayed | MotionStatus::Running => sampled.value,
                MotionStatus::Idle | MotionStatus::Finished => target,
            };
            (Some(key), value)
        })
        .collect();
    fades.retain(|k, _| {
        out.iter()
            .any(|(key, _)| key.as_deref() == Some(k.as_str()))
    });
    out
}

/// The overlay's colours: `--accent`, white text, the dim.
#[derive(Clone, Copy)]
struct Look {
    accent: Hsla,
    /// `border-[var(--accent)]/80`.
    accent_80: Hsla,
    /// `ring-[var(--accent)]/40`.
    accent_40: Hsla,
    /// `ring-[var(--accent)]/20`.
    accent_20: Hsla,
}

impl Look {
    fn of(theme: ThemeName) -> Look {
        let c = Colors::of(theme);
        Look {
            accent: c.accent,
            accent_80: c.alpha(c.accent, 80.),
            accent_40: c.alpha(c.accent, 40.),
            accent_20: c.alpha(c.accent, 20.),
        }
    }
}

/// PaneLabelsOverlay's tree (:122-176), in its paint order: the dim layer
/// and the close pill (`z-index: auto`), the boxes (`z-index: 1`), the
/// hovered box (`3`), the pinned label (`z-[45]`). The boxes paint over the
/// pill where they cross it, as in the TS; the pointer still reaches it.
#[allow(clippy::too_many_arguments)]
fn overlay(
    panes: Vec<PaneRect>,
    opacity: &[(Option<String>, f32)],
    bounds: Bounds<Pixels>,
    hover: Option<Hover>,
    look: Look,
    shell: WeakEntity<Shell>,
    close: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    window: &Window,
) -> AnyElement {
    let origin = bounds.origin;
    let pinned = hover.as_ref().map(|h| {
        let (top, left) = pinned_at(h, f32::from(window.viewport_size().height));
        pinned_label(h, top, left, origin, look)
    });
    let boxes: Vec<AnyElement> = paint_order(&panes, hover.as_ref())
        .into_iter()
        .map(|r| {
            let i = panes.iter().position(|p| std::ptr::eq(p, r));
            let o = i.and_then(|i| opacity.get(i)).map_or(1., |o| o.1);
            region(r, hover.as_ref(), o, origin, look)
        })
        .collect();
    div()
        .debug_selector(|| OVERLAY.into())
        .absolute()
        .top_0()
        .left_0()
        .w(bounds.size.width)
        .h(bounds.size.height)
        .font_family(fonts::SANS)
        // Dim layer: soft, so the UI stays visible underneath.
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .bg(hsla(0., 0., 0., 0.3)),
        )
        .child(close_pill(look, close, panes, shell))
        .children(boxes)
        .children(pinned)
        .into_any_element()
}

/// One region's box (:126-139): `border-2 border-[var(--accent)]/80
/// ring-1 ring-[var(--accent)]/20`, hovered `border-[var(--accent)]
/// ring-2 ring-[var(--accent)]/40`, at its rect. A `ring-N` is a box-shadow
/// N px outside the border box; GPUI fills an outer shadow under the whole
/// element, so the ring is a border on a box N px larger.
fn region(
    r: &PaneRect,
    hover: Option<&Hover>,
    label_opacity: f32,
    origin: Point<Pixels>,
    look: Look,
) -> AnyElement {
    let hovered = is_hovered(hover, r);
    let (ring, ring_color, border) = if hovered {
        (px(2.), look.accent_40, look.accent)
    } else {
        (px(1.), look.accent_20, look.accent_80)
    };
    let b = r.bounds;
    let name = r.name.clone();
    let sel = box_selector(&name);
    let label_sel = label_selector(&name);
    div()
        .absolute()
        .left(b.origin.x - origin.x - ring)
        .top(b.origin.y - origin.y - ring)
        .w(b.size.width + ring * 2.)
        .h(b.size.height + ring * 2.)
        .border(ring)
        .border_color(ring_color)
        .child(
            div()
                .debug_selector(move || sel.clone())
                .relative()
                .size_full()
                .border_2()
                .border_color(border)
                // The region's own label: `absolute left-1 top-1 rounded
                // bg-[var(--accent)] px-1.5 py-0.5 font-mono text-[10px]
                // font-semibold text-white shadow-md` (:132-138), 4 px in
                // from the border.
                .child(
                    div()
                        .debug_selector(move || label_sel.clone())
                        .absolute()
                        .left(px(4.))
                        .top(px(4.))
                        .rounded(px(4.))
                        .bg(look.accent)
                        .px(px(6.))
                        .py(px(2.))
                        .font_family(fonts::MONO)
                        .text_size(px(10.))
                        .line_height(px(15.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(Colors::white())
                        .whitespace_nowrap()
                        .shadow_md()
                        // `transition-opacity` toward [`label_opacity`]
                        // (U32b, [`fade_labels`]).
                        .opacity(label_opacity)
                        .child(name),
                ),
        )
        .into_any_element()
}

/// The hovered region's label, pinned (:143-161): `absolute z-[45] rounded
/// bg-[var(--accent)] px-2 py-1 font-mono text-[11px] font-semibold
/// text-white shadow-lg ring-1 ring-black/30`.
fn pinned_label(h: &Hover, top: f32, left: f32, origin: Point<Pixels>, look: Look) -> AnyElement {
    let black_30 = hsla(0., 0., 0., 0.3);
    let lg = hsla(0., 0., 0., 0.1);
    div()
        .debug_selector(|| PINNED.into())
        .absolute()
        .top(px(top) - origin.y)
        .left(px(left) - origin.x)
        .rounded(px(4.))
        .bg(look.accent)
        .px(px(8.))
        .py(px(4.))
        .font_family(fonts::MONO)
        .text_size(px(11.))
        .line_height(px(16.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(Colors::white())
        .whitespace_nowrap()
        // `shadow-lg`, then the 1 px ring (an unblurred spread under the
        // label: the label's background covers all but the ring).
        .shadow(vec![
            BoxShadow::new(px(0.), px(10.), lg)
                .blur_radius(px(15.))
                .spread_radius(px(-3.)),
            BoxShadow::new(px(0.), px(4.), lg)
                .blur_radius(px(6.))
                .spread_radius(px(-4.)),
            BoxShadow::new(px(0.), px(0.), black_30).spread_radius(px(1.)),
        ])
        .child(h.name.clone())
        .into_any_element()
}

/// The close pill (:166-174): `pointer-events-auto fixed bottom-4
/// left-1/2 -translate-x-1/2 flex items-center gap-2 rounded-full
/// bg-[var(--accent)] px-4 py-2 text-sm font-medium text-white shadow-lg
/// hover:opacity-90`, "Close component labels" and a 14 px X. It also
/// carries the overlay's mouse-move listener (`onMove`, registered on the
/// window in its capture phase, :92), which needs the pill's bounds.
fn close_pill(
    look: Look,
    close: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    panes: Vec<PaneRect>,
    shell: WeakEntity<Shell>,
) -> AnyElement {
    let listener = canvas(
        move |b, _, _| b,
        move |_, pill, window, _| {
            window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                if phase != DispatchPhase::Capture {
                    return;
                }
                let next = hover_at(&panes, e.position, Some(pill));
                shell.update(cx, |s, cx| s.set_pane_hover(next, cx)).ok();
            });
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full();
    div()
        .absolute()
        .left_0()
        .right_0()
        .bottom(px(16.))
        .flex()
        .justify_center()
        .child(
            div()
                .id(CLOSE)
                .debug_selector(|| CLOSE.into())
                // `pointer-events-auto`: the pill takes clicks over whatever
                // sits underneath (e.g. `z-40` resurrected ask backdrop).
                .occlude()
                .relative()
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded_full()
                .bg(look.accent)
                .px(px(16.))
                .py(px(8.))
                .text_size(px(14.))
                .line_height(px(20.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(Colors::white())
                .shadow_lg()
                .hover(|s| s.opacity(0.9))
                .child(CLOSE_LABEL)
                .child(icon(IconName::X, 14., Colors::white()))
                .child(listener)
                .pressable(Role::Button, CLOSE_LABEL, Ring::from(look.accent).outer())
                .on_click(close)
                .a11y(),
        )
        .into_any_element()
}
