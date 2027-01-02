//! The shell's elements, laid out as the React app's: the title bar, the
//! workspace rail (`WorkspaceSwitcher.tsx`), the nav-icon rail
//! (`SideNav.tsx`), and the main column with the session tabs
//! (`SessionTabs.tsx`) over the screen. Sizes and colors are the Tailwind
//! classes' (`h-9`, `w-14`, `text-[11px]`, `bg-[var(--panel)]`, …).

use claudius_a11y::{
    A11yExt as _, FocusScroll as _, PaneExt as _, Pressable as _, Ring, Role, scroll,
};
use claudius_context_menu::MenuKeys as _;
use claudius_gpui_theme::{ThemeName, fonts, hsla, inner_radius};
use claudius_theme::{Rgba, Theme as Tokens, color, tailwind};
use gpui_kit::component::Icon;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{AnimationExt as _, CursorStyle, MouseDownEvent, SpringAnimation, SpringConfig};
use gpui_kit::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Div, DragMoveEvent, ElementId, Entity,
    FontWeight, Hsla, InteractiveElement, IntoElement, MouseButton, ParentElement as _, Pixels,
    Point, Render, StatefulInteractiveElement as _, StyleRefinement, Styled, Window,
    WindowControlArea, assets::IconName, deferred, div, px,
};

use crate::data::{TabStatus, WorkspaceList};
use crate::nav::{
    self, HIDDEN_TABS_CONTEXT, MAIN_CONTEXT, SESSION_TABS_CONTEXT, SIDE_NAV_CONTEXT,
    WORKSPACE_RAIL_CONTEXT,
};
use crate::pane::PaneId;
use crate::shell::Shell;
use crate::shortcuts::{self, Binding};
use crate::tabs::{
    TabPlacement, TabView, VERTICAL_CHROME_PX, close_tab_label, number_chord, short_id,
    shortcut_for_tab_index, tab_description,
};
use crate::traffic_lights::TitleBarStyle;

/// The claudius version the rail shows (`CLAUDIUS_VERSION_DISPLAY`: the
/// SDK's version from `package.json`, then the release, `0` locally).
pub const VERSION_DISPLAY: &str = "v0.3.358.0";

/// The title bar's height (`--titlebar-height`, 32 px in the desktop app).
pub(crate) const TITLE_BAR_PX: f32 = 32.;

/// The palette's colors and the Tailwind steps the shell uses.
#[derive(Clone, Copy)]
pub(crate) struct Colors {
    pub background: Hsla,
    pub foreground: Hsla,
    pub panel: Hsla,
    pub panel_2: Hsla,
    pub border: Hsla,
    pub muted: Hsla,
    pub accent: Hsla,
    /// The palette's theme (for a class's `light-theme:` step).
    pub theme: ThemeName,
    raw: [Rgba; 7],
}

impl Colors {
    pub fn of(name: ThemeName) -> Colors {
        let p = Tokens::of(name).palette;
        Colors {
            background: hsla(p.background),
            foreground: hsla(p.foreground),
            panel: hsla(p.panel),
            panel_2: hsla(p.panel_2),
            border: hsla(p.border),
            muted: hsla(p.muted),
            accent: hsla(p.accent),
            theme: name,
            raw: [
                p.background,
                p.foreground,
                p.panel,
                p.panel_2,
                p.border,
                p.muted,
                p.accent,
            ],
        }
    }

    /// Tailwind's `/N` on a palette color (`bg-[var(--accent)]/15`).
    pub(crate) fn alpha(&self, c: Hsla, pct: f64) -> Hsla {
        let i = [
            self.background,
            self.foreground,
            self.panel,
            self.panel_2,
            self.border,
            self.muted,
            self.accent,
        ]
        .iter()
        .position(|x| *x == c)
        .expect("a palette color");
        hsla(color::with_opacity(self.raw[i], pct))
    }

    pub fn white() -> Hsla {
        Colors::step("white")
    }

    pub(crate) fn step(name: &str) -> Hsla {
        hsla(tailwind::color(name).unwrap_or_else(|| panic!("{name} is a Tailwind step")))
    }
}

pub(crate) fn icon(name: IconName, size: f32, color: Hsla) -> Icon {
    Icon::new(name).size(px(size)).text_color(color)
}

/// Redraws once the frame being drawn is done: a redraw asked for while
/// drawing is lost (GF657).
pub(crate) fn redraw_after(cx: &mut Context<Shell>) {
    let this = cx.entity().downgrade();
    cx.defer(move |cx| {
        this.update(cx, |_, cx| cx.notify()).ok();
    });
}

fn text_px<E: Styled>(size: f32) -> impl Fn(E) -> E {
    move |d: E| d.text_size(px(size)).line_height(px(size))
}

pub(crate) fn tooltip(text: String) -> impl Fn(&mut Window, &mut App) -> gpui_kit::AnyView {
    claudius_gpui_theme::title::title(text)
}

/// An action's effective chord, for a tooltip.
fn chord(id: &str, cx: &App) -> Option<String> {
    shortcuts::binding_of(id, shortcuts::active(cx)).map(fmt)
}

fn fmt(b: Binding) -> String {
    shortcuts::format_binding(b, cfg!(target_os = "macos"))
}

/// A workspace tile's keyboard focus ring (U22d). Its icon covers the
/// tile, so the ring is claudius-a11y's outer one: the 2 px around the
/// tile. On the active tile that is the gap inside its own accent ring
/// (`ring-2 ring-offset-2`, WorkspaceSwitcher.tsx:451), where an accent
/// focus ring only made that ring look thicker (U22d2). So there it is the
/// foreground, which shows beside the accent as Chromium's default focus
/// outline does in the React app (the button sets no ring of its own).
fn tile_ring(active: bool, c: &Colors) -> Ring {
    Ring::from(if active { c.foreground } else { c.accent }).outer()
}

/// A mouse press on a shell control focuses the shell (U22d), as every
/// press in the window did before the controls took the focus: only Tab
/// (and a keyboard open of the hidden tabs) focuses them. So the composer's
/// and the dialogs' focus rules hold as written ("Close all tabs"' confirm
/// gives the focus back to the shell, not to the button). Chromium would
/// focus a clicked button.
fn press_keeps_focus<E: InteractiveElement>(el: E, cx: &Context<Shell>) -> E {
    el.on_mouse_down(
        MouseButton::Left,
        cx.listener(|this, _, window, cx| {
            window.focus(&this.focus, cx);
            window.prevent_default();
        }),
    )
}

/// The whole window. Below `lg` the workspace rail is the drawer's
/// (U04c); the strip's drags follow the pointer anywhere in the window.
pub(crate) fn shell(this: &Shell, window: &mut Window, cx: &mut Context<Shell>) -> AnyElement {
    let c = Colors::of(this.theme);
    let focus = this.state.effective_focus();
    let listed = this.state.is_listed();
    let narrow = crate::chrome::is_narrow(window.viewport_size().width);
    // `/<ws>/git/file` mounts no SideNav (U31), and neither does a page
    // the guard renders nothing for while it asks about its workspace
    // (U21p6i3): `SideNav` is each page's.
    let rails = listed
        && this.state.active_workspace().is_some()
        && !this.state.route().is_git_file()
        && !this.state.is_checking_workspace();
    let drawer = rails && narrow && focus.shows_workspace_rail() && this.drawer_open();
    let body = div()
        .flex()
        .flex_1()
        .min_h_0()
        .when(rails, |d| {
            d.when(focus.shows_workspace_rail() && !narrow, |d| {
                d.child(workspace_rail(this, &c, false, window, cx).pane("workspace-switcher"))
            })
            // Toggle Sidebar (⌘B) hides it on every page (U18a2).
            .when(focus.shows_nav_rail() && !this.sidebar_hidden(), |d| {
                d.child(nav_rail(this, &c, narrow, window, cx).pane("left-nav"))
            })
        })
        .child(main_column(this, &c, window, cx));
    // The title bar's window buttons (off macOS) are first in the TS's Tab
    // order (its DOM's first): they take the place of the body's first
    // stop, though painted after it (U21c2w2).
    let first_stop = claudius_a11y::tab_order::TabSlot::default();
    let body = claudius_a11y::tab_order::tab_anchor(&first_stop, body);
    // z-100 (U21c2w): the title bar keeps its 32 px at the top of the
    // column; only its paint and hit-test layer moves, over every layer
    // below.
    let bar = title_bar(this, &c, &first_stop, window, cx);
    let bar = if browser_dialog_up(this, cx) {
        bar
    } else {
        deferred(bar)
            .with_priority(TITLE_BAR_PRIORITY)
            .into_any_element()
    };
    div()
        .relative()
        .size_full()
        .flex()
        .flex_col()
        .bg(c.background)
        .text_color(c.foreground)
        .font_family(fonts::SANS)
        .child(bar)
        // The update banner (U30): under the title bar, over the page
        // (`app/layout.tsx`: `<TitleBar />` then `<UpdaterBanner />`).
        .children(crate::updater::banner_element(this))
        .children(crate::remote::notice_element(this, &c, cx))
        .child(body)
        // ---- z-40 (DOM order: ChatSurface before PaneLabelsHost) ----
        // Resurrected ask modal (`AskUserQuestionPrompt.tsx:332`, `z-40`),
        // mounted in ChatSurface before `PaneLabelsHost` (`app/layout.tsx:149`,
        // U21c2x). When split view is open, each pane contains its own
        // overlays; when closed, root mounts them (`f903bc06`).
        .children(
            (!this.split_open())
                .then(|| crate::screens::prompt_ask_layer(this))
                .flatten(),
        )
        // Pane-name overlay (`PaneLabelsOverlay.tsx:127`, `z-40`), mounted
        // last in `app/layout.tsx:149`: over the body and resurrected ask,
        // under every `z-50`+ layer (U32, U21c2x).
        .children(crate::pane_labels::element(this, cx))
        // ---- z-50 (DOM order: layout before children → WorkspaceSwitcher →
        // ChatSurface → layout after children) ----
        // The update modal (`UpdateModal.tsx`, `Overlay` `z-50`), inside
        // `UpdaterBanner`, which `app/layout.tsx` mounts before
        // `WhatsNewWindow` (U30).
        .children(crate::updater::modal_element(this, cx))
        // What's new (`WhatsNewWindow.tsx:114`, `Overlay` `z-50`,
        // `app/layout.tsx:116`).
        .children(crate::release_notes::whats_new_element(this, cx))
        // Workspace drawer (`WorkspaceSwitcher.tsx:339`, `z-50`, in
        // `{children}`).
        .when(drawer, |d| d.child(workspace_drawer(this, &c, window, cx)))
        // Workspace form (`WorkspaceForm.tsx`, `Overlay` `z-50`, in
        // `WorkspaceSwitcher`) and context menu (`z-60`, `deferred(2)`).
        .children(crate::workspaces::overlays(this))
        // Bash viewer (`BashViewer.tsx:87`, `Overlay` `z-50`,
        // `ChatSurface.tsx:2996`).
        .children(crate::rail_links::element(this))
        // ChatSurface overlays (`ChatSurface.tsx:3004-3089`, `Overlay` `z-50`).
        // Contained per pane while split view is open; root-level when closed.
        .children(
            (!this.split_open())
                .then(|| crate::overlays::chat_element(this, PaneId::Main, cx))
                .flatten(),
        )
        // Chat prompt modals (`ChatSurface.tsx:3091-3180`, `z-50`: expanded
        // plan, permission, elicitation, chat toast). The minimized plan pill
        // portals itself to `z-[70]` (`deferred(70)`, `PlanOverlay.tsx:44`).
        .children(
            (!this.split_open())
                .then(|| crate::screens::prompt_modal_layer(this))
                .flatten(),
        )
        // Layout overlays: Command palette & Cheatsheet (`app/layout.tsx:136`,
        // `Overlay` `z-50`).
        .children(crate::overlays::layout_element(this, cx))
        // Close-all confirm (`window.confirm`, `ChatSurface.tsx:908`).
        .children(crate::close_all::element(this, cx))
        // ---- z-60 (`deferred(2)`) ----
        // Tab drag clone (`SessionTabs.tsx:1055`, `zIndex: 60`, `deferred(2)`).
        .when_some(this.tab_drag(), |d, drag| {
            d.child(drag_clone(this, drag, &c, cx))
        })
        // The strip's right-click menu (`SessionTabs.tsx`, `zIndex: 70`).
        .children(tab_menu(this, &c, cx))
        // Then z-[70] (the pill, above), z-100 (the title bar, first child,
        // `deferred(TITLE_BAR_PRIORITY)`) and z-[200] (the quit warning,
        // `QUIT_HUD_PRIORITY`, drawn by the shell's view).
        .on_mouse_move(cx.listener(pointer_moved))
        .capture_any_mouse_up(cx.listener(|this, _, _, cx| this.pointer_released(cx)))
        .on_mouse_up_out(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| this.pointer_released(cx)),
        )
        .into_any_element()
}

/// The title bar's paint layer (U21c2w). The desktop TS's `TitleBar` is
/// `position: fixed; top: 0; z-index: 100` (TitleBar.tsx:24, :89-93), first
/// in the layout's DOM (app/layout.tsx:112), with no stacking context above
/// it, so Chromium draws it over every layer under `z-100`: the `z-40`
/// resurrected ask and pane-name overlay; the `z-50` cards, overlays,
/// drawer and modals; the `z-60` menus, tab drag clone, lightbox and sudo
/// modal; the `z-[70]` minimized plan's pill. Natively those are the
/// root's children after the body or deferred at 1, 2, 3 and 70. Under
/// the quit warning's `z-[200]` (`QUIT_HUD_PRIORITY`), and one under 100,
/// where the stand-ins for what Chromium draws over the page sit: the
/// context menu off macOS (gpui-base's `POPUP_PRIORITY`; an `NSMenu` on
/// macOS), the `<select>` popup (`claudius_select::DEFAULT_PRIORITY`), and
/// the Git page's pointer-capture shield. GPUI's tooltips are over every
/// layer.
pub(crate) const TITLE_BAR_PRIORITY: usize = 99;

/// Whether one of the browser's own dialogs is up over the whole window:
/// "Close all tabs"' `confirm()` (ChatSurface.tsx:908, `close_all`) and the shell's other questions, the
/// workspace tile menu's `prompt()` / `confirm()` (WorkspaceContextMenu.tsx
/// :152, :240) or the rail's Stop all `confirm()`
/// (BackgroundTasksPanel.tsx:445). Those are no DOM layer: Electron shows
/// them as a native sheet over the page, its TitleBar included, so while
/// one is up the title bar is drawn in place, under every layer, and the
/// dialog's backdrop covers it as before. The tile menu's dialog is a
/// deferred draw inside the menu's: GPUI hit-tests it after every
/// first-round draw, so a title bar painted over it would take no click.
pub(crate) fn browser_dialog_up(this: &Shell, cx: &App) -> bool {
    this.confirm_dialog.is_some()
        || this
            .workspace_menu()
            .is_some_and(|m| m.read(cx).model().dialog.is_some())
        || this
            .rail_view()
            .is_some_and(|r| r.read(cx).stop_all_dialog().is_some())
}

/// A pointer move anywhere in the window, the title bar's included (it
/// occludes the root): the strip's drags follow it, as the React strip
/// listens on `window` with the pointer captured.
fn pointer_moved(
    this: &mut Shell,
    e: &gpui_kit::MouseMoveEvent,
    _: &mut Window,
    cx: &mut Context<Shell>,
) {
    if e.pressed_button == Some(MouseButton::Left) {
        this.pointer_moved((f32::from(e.position.x), f32::from(e.position.y)), cx);
    } else {
        // The button came up where we didn't see it: the end of the
        // press, as `pointercancel` is the React strip's.
        this.pointer_released(cx);
    }
}

/// The drawer below `lg` (`WorkspaceSwitcher`'s `mobileOpen`): a
/// `bg-black/40` backdrop under the title bar that closes it on a click,
/// and the rail over the left edge, `shadow-2xl`.
///
/// The backdrop is the TS's "Close workspace switcher" button
/// (WorkspaceSwitcher.tsx:349-351). Drawn after the body, the drawer would come
/// last in Tab order; its controls take `tab_index(-1)` so they come first,
/// as the drawer's DOM does (before SideNav's aside).
fn workspace_drawer(
    this: &Shell,
    c: &Colors,
    window: &mut Window,
    cx: &mut Context<Shell>,
) -> AnyElement {
    div()
        .absolute()
        .top(px(TITLE_BAR_PX))
        .left_0()
        .right_0()
        .bottom_0()
        .child(
            div()
                .id("workspace-drawer-backdrop")
                .debug_selector(|| "workspace-drawer-backdrop".into())
                .occlude()
                .absolute()
                .inset_0()
                .bg(gpui_kit::black().opacity(0.4))
                .pressable(Role::Button, "Close workspace switcher", c.accent)
                .tab_index(-1)
                .on_click(cx.listener(|this, _, _, cx| this.close_drawer(cx)))
                .map(|d| press_keeps_focus(d, cx))
                .a11y()
                // In no region: the pane-name overlay hovers nothing
                // over it (U32a).
                .pane_cover(),
        )
        .child(
            div()
                .debug_selector(|| "workspace-drawer".into())
                .occlude()
                .absolute()
                .top_0()
                .left_0()
                .bottom_0()
                .shadow_2xl()
                .child(workspace_rail(this, c, true, window, cx))
                // The drawer's `<aside>` keeps its name (U32a); drawn
                // after the pane-name overlay, it is boxed a frame late.
                .pane("workspace-switcher"),
        )
        .into_any_element()
}

/// The dragged tab's clone under the pointer (`session-tab-drag-clone`,
/// `position: fixed`, `z-60`): `rounded-sm border bg-[var(--background)]
/// px-2 text-[11px] shadow-xl`, the tab's own width and height.
fn drag_clone(
    this: &Shell,
    drag: &crate::tab_drag::TabDrag,
    c: &Colors,
    cx: &gpui_kit::App,
) -> AnyElement {
    let views = this.tab_views();
    let Some(t) = views.get(drag.from) else {
        return div().into_any_element();
    };
    let unread = crate::notifications::tab_unread(this, cx)
        .get(&t.id)
        .copied()
        .unwrap_or(0);
    let shortcut = shortcut_for_tab_index(drag.from, views.len());
    let (x, y) = drag.clone_origin();
    deferred(
        div()
            .debug_selector(|| "tab-drag-clone".into())
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(drag.width))
            .h(px(drag.height))
            .flex()
            .items_center()
            .gap(px(6.))
            .px(px(8.))
            .rounded(px(2.))
            .border_1()
            .border_color(c.border)
            .bg(c.background)
            .text_color(c.foreground)
            .map(text_px(11.))
            .shadow_xl()
            .overflow_hidden()
            .when(t.compact() && !drag.vertical, |d| {
                d.child(icon(IconName::Pin, 10., c.accent))
            })
            .when(!t.compact() || drag.vertical, |d| {
                d.child(status_dot(t.status, "tab-drag-clone-dot".into(), c))
                    .when(t.pinned, |d| d.child(icon(IconName::Pin, 12., c.accent)))
                    .when_some(shortcut, |d, n| {
                        d.child(
                            div()
                                .flex_none()
                                .font_family(fonts::MONO)
                                .map(text_px(9.))
                                .text_color(c.muted)
                                .child(n.to_string()),
                        )
                    })
                    .child(
                        div()
                            .min_w_0()
                            // The column's clone truncates against its own
                            // width.
                            .when(!drag.vertical, |d| d.max_w(px(this.label_width())))
                            .truncate()
                            .font_family(fonts::MONO)
                            .child(if t.label.is_empty() {
                                short_id(&t.id)
                            } else {
                                t.label.clone()
                            }),
                    )
            })
            // `t.unread > 0` (U15a3b, SessionTabs.tsx:1085-1094).
            .children(crate::notifications::drag_clone_badge(unread, c)),
    )
    .with_priority(2)
    .into_any_element()
}

/// `TitleBar.tsx`: 32px, `bg-[var(--panel-2)]`, "Claudius" centered, the
/// traffic lights in the left 78px. The native shell adds back / forward
/// (the browser's) and the appearance toggle. Off macOS
/// ([`TitleBarStyle`], U21c2w2) it is `pl-3 pr-0` and ends in
/// `TrafficLights`' Minimize / Maximize / Close (`crate::traffic_lights`),
/// 8 px after the toggle, as macOS's `pr-2` leaves it from the edge, and
/// its own buttons occlude its drag area ([`own_press`]).
///
/// Its buttons are the native shell's own (the browser's back and forward,
/// the appearance toggle; on macOS `TitleBar.tsx` draws none): Buttons
/// named by their tooltip, with their chord (U22d). They come after the
/// page in Tab order (`tab_index(1)`), as a browser's own controls follow
/// the page, so Tab starts on the workspace rail as in the React app. Off
/// macOS Tab starts on `TrafficLights`' Minimize, as there (the TitleBar is
/// first in the layout's DOM): they sort at `first_stop`, the body's first
/// stop.
///
/// Drawn at [`TITLE_BAR_PRIORITY`] (U21c2w), its buttons are also last in
/// the accessibility tree, after the page and its layers (GPUI adds a
/// deferred draw's nodes to the window's root after the tree's), so
/// VoiceOver reads them where Tab reaches them. The TS's DOM puts the
/// TitleBar first, which on macOS VoiceOver reads as the text "Claudius"
/// alone (no node here: the label has no id).
fn title_bar(
    this: &Shell,
    c: &Colors,
    first_stop: &claudius_a11y::tab_order::TabSlot,
    window: &mut Window,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let style = TitleBarStyle::of(cx);
    let nav_button =
        |id: &'static str, glyph: IconName, enabled: bool, name: String, key: Option<String>| {
            div()
                .id(id)
                .debug_selector(move || id.into())
                .flex()
                .items_center()
                .justify_center()
                .size(px(22.))
                .rounded(px(4.))
                .when(enabled, |d| d.hover(|d| d.bg(c.panel)))
                .child(icon(
                    glyph,
                    14.,
                    if enabled {
                        c.muted
                    } else {
                        c.alpha(c.muted, 40.)
                    },
                ))
                .tooltip(tooltip(format!(
                    "{name}  {}",
                    key.clone().unwrap_or_default()
                )))
                .pressable(Role::Button, name, c.accent)
                .tab_index(1)
                .when_some(key, |d, k| d.aria_keyshortcuts(k))
        };
    let back = nav_button(
        "history-back",
        IconName::ArrowLeft,
        this.state.can_go_back(),
        "Back".into(),
        chord("history.back", cx),
    )
    .on_click(cx.listener(|this, _, _, cx| this.go_back(cx)))
    .map(|d| press_keeps_focus(d, cx))
    .map(|d| own_press(d, cx))
    .a11y();
    let forward = nav_button(
        "history-forward",
        IconName::ArrowRight,
        this.state.can_go_forward(),
        "Forward".into(),
        chord("history.forward", cx),
    )
    .on_click(cx.listener(|this, _, _, cx| this.update_state(cx, |s| s.forward())))
    .map(|d| press_keeps_focus(d, cx))
    .map(|d| own_press(d, cx))
    .a11y();
    let theme_icon = match this.appearance() {
        crate::shell::Appearance::System => IconName::Monitor,
        crate::shell::Appearance::Fixed(n) if n.is_dark() => IconName::Moon,
        crate::shell::Appearance::Fixed(_) => IconName::Sun,
    };
    let appearance = nav_button(
        "appearance",
        theme_icon,
        true,
        format!("{} (click to switch)", this.appearance().label()),
        chord("view.appearance", cx),
    )
    .on_click(cx.listener(|this, _, window, cx| {
        let next = this.appearance().next();
        this.set_appearance(next, window, cx);
    }))
    .map(|d| press_keeps_focus(d, cx))
    .map(|d| own_press(d, cx))
    .a11y();
    // Over a window button the bar's move listener sees nothing (the
    // button occludes it): the button forwards the moves too.
    let scale = crate::traffic_lights::button_scale(window.zoom_factor(), cfg!(windows));
    let lights = crate::traffic_lights::element(style, c, scale, |b| {
        b.on_mouse_move(cx.listener(pointer_moved))
    });
    div()
        .id("titlebar")
        .debug_selector(|| "titlebar".into())
        .window_control_area(WindowControlArea::Drag)
        // Over a window layer, the pointer is the bar's, not the layer's
        // below it (`elementFromPoint` finds the bar): a press there drags
        // or zooms the window and no backdrop sees it.
        .occlude()
        .map(|bar| crate::traffic_lights::move_gestures(bar, window, cx))
        .on_click(|ev, window, _| {
            if !cfg!(target_os = "linux") && ev.click_count() == 2 {
                window.titlebar_double_click();
            }
        })
        // The root's move listener sees nothing through the occluding bar.
        .on_mouse_move(cx.listener(pointer_moved))
        .flex()
        .flex_none()
        .items_center()
        .h(px(TITLE_BAR_PX))
        .pl(px(style.padding_left(window.zoom_factor())))
        .pr(px(style.padding_right()))
        .gap(px(4.))
        .border_b_1()
        .border_color(c.border)
        .bg(c.panel_2)
        .text_color(c.muted)
        .child(back)
        .child(forward)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_center()
                .font_weight(FontWeight::MEDIUM)
                .map(text_px(11.))
                .debug_selector(|| "titlebar-title".into())
                .child(this.remote.title()),
        )
        .child(appearance)
        .children(lights.map(|l| claudius_a11y::tab_order::at_tab_anchor(first_stop, l.ml(px(4.)))))
        .into_any_element()
}

/// A control of the bar's own: it occludes the bar, or a press on it would
/// be the start of a window move, and forwards the pointer's moves to the
/// strip's drags, as the bar does.
fn own_press(el: gpui_kit::Stateful<Div>, cx: &Context<Shell>) -> gpui_kit::Stateful<Div> {
    el.occlude().on_mouse_move(cx.listener(pointer_moved))
}

// ---- the workspace rail ---------------------------------------------------

/// `WorkspaceSwitcher.tsx`'s aside: `w-14`, `bg-[var(--background)]`,
/// inline or (`drawer`) in the narrow window's drawer, where a tile also
/// closes the drawer (`closeMobileIfOpen`).
///
/// For VoiceOver and the keyboard (U22d): a Navigation landmark named
/// "Workspace switcher" (its `data-pane-name`, WorkspaceSwitcher.tsx:357;
/// the backdrop's "Close workspace switcher", :351); each workspace a
/// Button named by the workspace, its `title` (:445) as the description and
/// its `workspace.go<n>` chord; "New workspace" (:536) a Button; the
/// system tiles Links named by their `title` (`SystemTile`, :752-754). The
/// customizations tile and the version take no click here, so they stay
/// out of Tab order.
fn workspace_rail(
    this: &Shell,
    c: &Colors,
    drawer: bool,
    window: &mut Window,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let scroller = scroll::area_handle(
        if drawer {
            "drawer-rail"
        } else {
            "workspace-rail"
        },
        window,
        cx,
    );
    let state = &this.state;
    let active = state.active_workspace().map(|w| w.id.clone());
    let route_path = state.route().pathname();
    let tiles = state.workspaces().iter().enumerate().map(|(idx, w)| {
        let is_active = active.as_deref() == Some(w.id.as_str());
        let go = shortcuts::workspace_go(idx, shortcuts::active(cx));
        let chip = shortcuts::workspace_chip(idx, shortcuts::active(cx));
        let chip_selector = shortcuts::workspace_chip_selector(&w.id);
        let mut title = vec![
            format!(
                "{}{}",
                w.display_name(),
                if is_active { " (active)" } else { "" }
            ),
            w.root_path.clone(),
        ];
        if let Some(b) = go {
            title.push(format!("Shortcut: {}", fmt(b)));
        }
        title.push("Drag to reorder".into());
        // The badge's `aria-label` (:458), read with the title.
        let unread = crate::notifications::unread_count(this, &w.id, cx);
        let description = if unread > 0 {
            format!("{unread} unread notifications\n{}", title.join("\n"))
        } else {
            title.join("\n")
        };
        let id = w.id.clone();
        let selector = format!("ws-{idx}");
        div()
            .id(ElementId::Name(format!("ws-tile-{}", w.id).into()))
            .debug_selector(move || selector.clone())
            .relative()
            .flex_none()
            .size(px(40.))
            // The icon's corners (`WorkspaceIcon`: 22 %), for the focus
            // ring's shadow.
            .rounded(px((40. * 0.22_f32).round()))
            .when(is_active, |d| {
                d.child(
                    // The Slack-style bar at the aside's left edge.
                    div()
                        .absolute()
                        .left(px(-8.))
                        .top(px(4.))
                        .w(px(4.))
                        .h(px(32.))
                        .rounded_r(px(4.))
                        .bg(c.accent),
                )
                .child(
                    // `ring-2 ring-[var(--accent)] ring-offset-2`.
                    div()
                        .absolute()
                        .left(px(-4.))
                        .top(px(-4.))
                        .size(px(48.))
                        .rounded(px(13.))
                        .border_2()
                        .border_color(c.accent),
                )
            })
            .when(!is_active, |d| d.opacity(0.8).hover(|d| d.opacity(1.)))
            .child(workspace_icon(w, 40., this.icon_image(&w.id)))
            .children(crate::notifications::tile_badge(this, &w.id, c, cx))
            .when_some(chip, |d, n| {
                d.child(
                    div()
                        // WorkspaceSwitcher.tsx:473-479: `aria-hidden`, so
                        // a selector and no node.
                        .debug_selector(move || chip_selector)
                        .absolute()
                        .right(px(-2.))
                        .bottom(px(-2.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .h(px(14.))
                        .min_w(px(14.))
                        .px(px(2.))
                        .rounded(px(4.))
                        .bg(c.panel_2)
                        .border_1()
                        .border_color(c.background)
                        .font_family(fonts::MONO)
                        .font_weight(FontWeight::SEMIBOLD)
                        .map(text_px(9.))
                        .text_color(c.foreground)
                        .child(n),
                )
            })
            .tooltip(tooltip(title.join("\n")))
            .pressable(Role::Button, w.display_name(), tile_ring(is_active, c))
            .aria_description(description)
            .when_some(go.map(fmt), |d, k| d.aria_keyshortcuts(k))
            .when(drawer, |d| d.tab_index(-1))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener({
                    let id = id.clone();
                    move |this, e: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        let pos = (f32::from(e.position.x), f32::from(e.position.y));
                        this.open_workspace_menu(&id, pos, cx);
                    }
                }),
            )
            .on_show_menu({
                let view = cx.entity();
                let id = id.clone();
                move |at, _, cx| {
                    let pos = (f32::from(at.x), f32::from(at.y));
                    view.update(cx, |this, cx| this.open_workspace_menu(&id, pos, cx));
                }
            })
            // Drag a tile onto another to reorder (U24).
            .on_drag(
                crate::workspaces::DraggedWorkspace::new(w, this.icon_image(&w.id)),
                crate::workspaces::DraggedWorkspace::view,
            )
            .drag_over::<crate::workspaces::DraggedWorkspace>({
                // `isOver && "ring-2 ring-[var(--accent)] rounded-lg"`.
                let accent = c.accent;
                move |s, _, _, _| s.border_2().border_color(accent).rounded(px(8.))
            })
            .on_drop(cx.listener({
                let id = id.clone();
                move |this, d: &crate::workspaces::DraggedWorkspace, _, cx| {
                    this.drop_workspace(&d.id, &id, cx);
                }
            }))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.close_drawer(cx);
                let id = id.clone();
                this.update_state(cx, |s| s.select_workspace(&id));
            }))
            .map(|d| press_keeps_focus(d, cx))
            .a11y()
    });
    let system = nav::system_tiles().into_iter().map(|t| {
        let is_active = route_path.starts_with(t.prefix);
        // The Community tile carries the community notifications (U16c).
        let community = matches!(t.route, crate::route::Route::Community);
        // The Account tile says which account is in use (GF131).
        let account = matches!(t.route, crate::route::Route::Usage);
        let label = if community {
            crate::community_notifications::tile_label(this, cx)
        } else if account {
            crate::usage::tile_label(this)
        } else {
            t.label.into()
        };
        let route = t.route.clone();
        let selector = format!("sys-{}", t.label);
        div()
            .id(ElementId::Name(format!("sys-{}", t.label).into()))
            .debug_selector(move || selector.clone())
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(40.))
            .rounded(px(8.))
            .border_1()
            .border_color(if is_active {
                c.border
            } else {
                gpui_kit::transparent_black()
            })
            .when(is_active, |d| d.bg(c.panel_2))
            .when(!is_active, |d| d.hover(|d| d.bg(c.panel_2)))
            .child(icon(
                t.icon,
                16.,
                if is_active { c.foreground } else { c.muted },
            ))
            .when(community, |d| {
                d.relative()
                    .children(crate::community_notifications::tile_badge(this, c, cx))
            })
            .when(account, |d| {
                d.relative().children(crate::usage::tile_initial(this, c))
            })
            .tooltip(tooltip(label.clone()))
            .pressable(Role::Link, label, c.accent)
            .when(drawer, |d| d.tab_index(-1))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.close_drawer(cx);
                let route = route.clone();
                this.update_state(cx, |s| s.navigate(route));
            }))
            .map(|d| press_keeps_focus(d, cx))
            .a11y()
    });
    let cycle_hint = if state.workspaces().len() > 1 {
        let prev = chord("workspace.prev", cx).unwrap_or_default();
        let next = chord("workspace.next", cx).unwrap_or_default();
        Some(format!("{prev} {next}"))
    } else {
        None
    };
    let dim = c.alpha(c.muted, 60.);
    div()
        .id("workspace-rail")
        .debug_selector(move || {
            if drawer {
                "workspace-drawer-rail".into()
            } else {
                "workspace-rail".into()
            }
        })
        .role(Role::Navigation)
        .aria_label("Workspace switcher")
        .key_context(WORKSPACE_RAIL_CONTEXT)
        .flex()
        .flex_col()
        .items_center()
        .flex_none()
        .h_full()
        // Not TS: in a short window the last tiles are reached (GF584).
        .overflow_y_scroll()
        .w(px(56.))
        .gap(px(8.))
        .py(px(12.))
        .border_r_1()
        .border_color(c.border)
        .bg(c.background)
        .children(tiles)
        .child(
            // The customizations drawer (U17): its tile, no drawer yet.
            div()
                .id("customizations")
                .debug_selector(|| "customizations-drawer-button".into())
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(40.))
                .rounded(px(8.))
                .hover(|d| d.bg(c.panel_2))
                .child(icon(IconName::WandSparkles, 16., c.muted))
                .tooltip(tooltip("Customizations".into())),
        )
        .child(
            // "New workspace": the form (U24).
            div()
                .id("new-workspace")
                .debug_selector(|| "new-workspace".into())
                .mt(px(4.))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(40.))
                .rounded(px(8.))
                .border_1()
                .border_dashed()
                .border_color(c.border)
                .hover(|d| d.bg(c.panel_2))
                .child(icon(IconName::Plus, 16., c.muted))
                .tooltip(tooltip("New workspace".into()))
                .pressable(Role::Button, "New workspace", c.accent)
                .when(drawer, |d| d.tab_index(-1))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.close_drawer(cx);
                    this.open_new_workspace(cx);
                }))
                .map(|d| press_keeps_focus(d, cx))
                .a11y(),
        )
        .child(
            div()
                .mt(px(12.))
                .h(px(1.))
                .w(px(32.))
                .flex_none()
                .bg(c.border),
        )
        .children(system)
        .child(
            div()
                .mt_auto()
                .flex_none()
                .pt(px(8.))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(4.))
                .text_color(dim)
                .map(text_px(8.))
                .when_some(cycle_hint, |d, hint| d.child(div().px(px(4.)).child(hint)))
                .child(
                    div()
                        .id("claudius-version")
                        .debug_selector(|| "claudius-version".into())
                        .pressable(
                            Role::Button,
                            format!("claudius {VERSION_DISPLAY}"),
                            c.accent,
                        )
                        .aria_description(format!("Claudius {VERSION_DISPLAY} · What's new"))
                        .when(drawer, |d| d.tab_index(-1))
                        .flex()
                        .flex_col()
                        .items_center()
                        .px(px(4.))
                        .rounded(px(4.))
                        .cursor_pointer()
                        .hover(|d| d.text_color(c.foreground))
                        .whitespace_nowrap()
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.close_drawer(cx);
                            this.open_whats_new(window, cx);
                        }))
                        .map(|d| press_keeps_focus(d, cx))
                        .child("claudius")
                        .child(div().font_family(fonts::MONO).child(VERSION_DISPLAY))
                        .tooltip(tooltip(format!("Claudius {VERSION_DISPLAY} · What's new")))
                        .a11y(),
                ),
        )
        // It scrolls, and shows what Tab focuses (GF613).
        .scroll_focus_into_view(&scroller)
        .keyboard_scroll(c.accent)
        .into_any_element()
}

/// `WorkspaceIcon.tsx`: a letter on its color (the radius is 22% of the
/// size); a customization shows the wand; an uploaded image covers the
/// tile once read (its letter until then, or when it can't be read).
pub(crate) fn workspace_icon(
    w: &crate::data::Workspace,
    size: f32,
    image: Option<claudius_gpui_theme::picture::Picture>,
) -> Div {
    let radius = (size * 0.22).round();
    if !w.is_customization()
        && matches!(w.icon(), crate::data::WorkspaceIcon::Image { .. })
        && let Some(image) = image
    {
        use gpui_kit::StyledImage as _;
        return div().flex_none().size(px(size)).child(
            image
                .img()
                .debug_selector(|| "ws-icon-image".into())
                .size(px(size))
                .rounded(px(radius))
                .object_fit(gpui_kit::ObjectFit::Cover)
                .with_fallback({
                    let w = w.clone();
                    move || workspace_icon(&w, size, None).into_any_element()
                }),
        );
    }
    let bg = match w.icon() {
        crate::data::WorkspaceIcon::Letter { color, .. } => parse_hex(&color),
        crate::data::WorkspaceIcon::Image { .. } => None,
    }
    .unwrap_or_else(|| hsla(Tokens::of(ThemeName::Dark).palette.accent));
    let white = Colors::white();
    let base = div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(size))
        .rounded(px(radius))
        .bg(bg)
        .text_color(white);
    if w.is_customization() {
        let s = (size * 0.55).round();
        return base.child(icon(IconName::WandSparkles, s, white));
    }
    base.font_weight(FontWeight::SEMIBOLD)
        .text_size(px((size * 0.5).round()))
        .child(w.letter())
}

fn parse_hex(s: &str) -> Option<Hsla> {
    color::parse(s).map(hsla)
}

// ---- the nav rail ---------------------------------------------------------

/// `SideNav.tsx`'s aside: `w-14`, `bg-[var(--panel)]`, the hamburger in a
/// `narrow` window, the glyph, then the tiles.
///
/// For VoiceOver and the keyboard (U22d): a Navigation landmark named "Left
/// nav" (its `data-pane-name`, SideNav.tsx:428); each tile a Link named by
/// its tooltip's label (`title={tooltip}`, :546), its chord as the
/// keyboard shortcut rather than in the name.
///
/// A tile dragged onto another takes its place (U21h3, SideNav.tsx:356-404,
/// the draggable wrapper :531-575): GPUI starts the drag once the pressed
/// pointer moves 2 px, so a press that doesn't move stays a click. While it
/// drags, the tile under the pointer is the tile as pressed
/// ([`DraggedNavItem`]), the others dim, the dragged one shrinks, and the
/// tile the pointer was last over has the accent ring ([`nav::drag_look`]).
fn nav_rail(
    this: &Shell,
    c: &Colors,
    narrow: bool,
    window: &mut Window,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let scroller = scroll::area_handle("nav-rail-scroll", window, cx);
    let toggle = narrow.then(|| drawer_toggle(this, c, cx));
    let route = this.state.route().clone();
    let items = this.state.nav_items();
    let drag = nav::in_flight(cx);
    let tiles = items.into_iter().map(|it| {
        let active = nav::is_active(&it, &route);
        let key = chord(it.action_id, cx);
        let tip = nav::tile_tooltip(it.label, key.as_deref());
        let action = it.action_id;
        let selector = format!("nav-{}", it.action_id);
        let look = nav::drag_look(action, drag);
        // `scale-95`, GPUI having no transforms: the tile and what it
        // draws shrink about its centre, a margin keeping its 36 px slot.
        let k = look.scale;
        div()
            .id(ElementId::Name(format!("nav-{}", it.action_id).into()))
            .debug_selector(move || selector.clone())
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(36. * k))
            .when(k < 1., |d| d.m(px(18. * (1. - k))))
            .rounded(px(6. * k))
            .border_1()
            .border_color(if active {
                c.alpha(c.accent, 40.)
            } else {
                gpui_kit::transparent_black()
            })
            .when(active, |d| {
                d.bg(c.alpha(c.accent, 15.)).child(
                    div()
                        .absolute()
                        .left(px(-12. * k))
                        .top(px(7. * k))
                        .w(px(4. * k))
                        .h(px(20. * k))
                        .rounded_r(px(4. * k))
                        .bg(c.accent),
                )
            })
            .when(!active, |d| d.hover(|d| d.bg(c.panel_2)))
            .child(icon(
                it.icon,
                18. * k,
                if active { c.accent } else { c.muted },
            ))
            .when(look.ring, |d| d.child(drop_ring(c)))
            .when(look.opacity < 1., |d| d.opacity(look.opacity))
            .tooltip(tooltip(tip))
            .pressable(Role::Link, it.label, c.accent)
            .when_some(key, |d, k| d.aria_keyshortcuts(k))
            .on_drag(
                DraggedNavItem {
                    id: action,
                    icon: it.icon,
                    active,
                    colors: *c,
                },
                DraggedNavItem::view,
            )
            // `onDragOver` (:369-375): the pointer, dragging a tile, is
            // over this one.
            .on_drag_move(move |e: &DragMoveEvent<DraggedNavItem>, _, cx| {
                if e.bounds.contains(&e.event.position) {
                    nav::dragged_over(cx, action);
                }
            })
            .on_drop(cx.listener(move |this, d: &DraggedNavItem, _, cx| {
                this.drop_nav_item(d.id, action, cx);
            }))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.update_state(cx, |s| s.nav(action));
            }))
            .map(|d| press_keeps_focus(d, cx))
            .a11y()
    });
    div()
        .id("nav-rail")
        .debug_selector(|| "nav-rail".into())
        .role(Role::Navigation)
        .aria_label("Left nav")
        .key_context(SIDE_NAV_CONTEXT)
        .flex()
        .flex_col()
        .items_center()
        .flex_none()
        .h_full()
        .w(px(56.))
        .gap(px(4.))
        .py(px(12.))
        .border_r_1()
        .border_color(c.border)
        .bg(c.panel)
        // Not TS, as the workspace rail (GF584).
        .overflow_y_scroll()
        .children(toggle)
        .child(div().flex_none().child(animated_glyph(this, c)))
        .children(tiles)
        .scroll_focus_into_view(&scroller)
        .into_any_element()
}

/// The drop target's `ring-2 ring-[var(--accent)] rounded-md`
/// (SideNav.tsx:543): a box shadow 2 px out from the tile's edge, so 40 px
/// across with 8 px corners. The insets count from inside the tile's 1 px
/// border, so -3 px is 2 px out from its edge.
fn drop_ring(c: &Colors) -> Div {
    div()
        .debug_selector(|| "nav-drop-ring".into())
        .absolute()
        .left(px(-3.))
        .top(px(-3.))
        .size(px(40.))
        .rounded(px(8.))
        .border_2()
        .border_color(c.accent)
}

/// A side-nav tile in flight (`draggingId`): the drop's payload, and the
/// tile drawn under the pointer where it was grabbed, as the browser's drag
/// image is: the tile as the press found it (hovered, or active), see
/// through (the workspace tiles' 80 %).
#[derive(Clone)]
struct DraggedNavItem {
    id: &'static str,
    icon: IconName,
    active: bool,
    colors: Colors,
}

impl DraggedNavItem {
    /// `on_drag`'s constructor: the drag starts (`onDragStart`, :362-368).
    fn view(
        d: &DraggedNavItem,
        _: Point<Pixels>,
        _: &mut Window,
        cx: &mut App,
    ) -> Entity<DraggedNavItem> {
        let preview = cx.new(|_| d.clone());
        nav::drag_started(cx, d.id, preview.downgrade().into());
        preview
    }
}

impl Render for DraggedNavItem {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let c = &self.colors;
        div()
            .debug_selector(|| "nav-drag-preview".into())
            .opacity(0.8)
            .flex()
            .items_center()
            .justify_center()
            .size(px(36.))
            .rounded(px(6.))
            .border_1()
            .border_color(if self.active {
                c.alpha(c.accent, 40.)
            } else {
                gpui_kit::transparent_black()
            })
            .bg(if self.active {
                c.alpha(c.accent, 15.)
            } else {
                c.panel_2
            })
            .child(icon(
                self.icon,
                18.,
                if self.active { c.accent } else { c.foreground },
            ))
    }
}

impl Shell {
    /// A side-nav tile dropped on `target`'s (`onDrop`, SideNav.tsx:376-400):
    /// the rail takes the new order at once (`setLocalOrder`), `PATCH
    /// /api/workspaces/<id>` `{navOrder}` saves it on the active workspace,
    /// and the list is re-read once that answers ok (`useWorkspaces.update`
    /// refreshes only then; a refused save leaves the rail as dropped).
    fn drop_nav_item(&mut self, source: &str, target: &str, cx: &mut Context<Self>) {
        let Some(data) = self.workspaces_data() else {
            return;
        };
        let Some(ws) = self.state.active_workspace() else {
            return;
        };
        let id = ws.id.clone();
        let items = self.state.nav_items();
        let visible: Vec<&str> = items.iter().map(|it| it.action_id).collect();
        let Some(next) = nav::drop_order(&visible, ws.nav_order.as_deref(), source, target) else {
            return;
        };
        let workspaces = self
            .state
            .workspaces()
            .iter()
            .map(|w| {
                let mut w = w.clone();
                if w.id == id {
                    w.nav_order = Some(next.clone());
                }
                w
            })
            .collect();
        // The list as it was, with the new order: the active workspace
        // stays the same, and so does the entries' identity (U21p6b12).
        let effects = self.state.workspaces_edited(WorkspaceList {
            workspaces,
            active_id: Some(id.clone()),
        });
        self.run(effects, cx);
        cx.notify();
        let fut = data.update(&id, serde_json::json!({ "navOrder": next }));
        cx.spawn(async move |this, cx| {
            if fut.await {
                this.update(cx, |this, cx| this.reload_workspaces_then(None, cx))
                    .ok();
            }
        })
        .detach();
    }
}

/// The hamburger (`sidenav-workspaces-toggle`, `lg:hidden`): `h-9 w-9
/// rounded-md`, `bg-[var(--panel-2)]` while the drawer is open. A Button
/// "Show workspaces" with the drawer's `aria-expanded` (SideNav.tsx:435-439).
fn drawer_toggle(this: &Shell, c: &Colors, cx: &mut Context<Shell>) -> AnyElement {
    let open = this.drawer_open();
    div()
        .id("sidenav-workspaces-toggle")
        .debug_selector(|| "sidenav-workspaces-toggle".into())
        .relative()
        .mb(px(4.))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(36.))
        .rounded(px(6.))
        .when(open, |d| d.bg(c.panel_2))
        .hover(|d| d.bg(c.panel_2))
        .child(icon(
            IconName::Menu,
            18.,
            if open { c.foreground } else { c.muted },
        ))
        .children(crate::notifications::hamburger_badge(this, c, cx))
        .tooltip(tooltip("Show workspaces".into()))
        .pressable(Role::Button, "Show workspaces", c.accent)
        .disclosure(open)
        .on_click(cx.listener(|this, _, _, cx| this.toggle_drawer(cx)))
        .map(|d| press_keeps_focus(d, cx))
        .a11y()
        .into_any_element()
}

/// `AnimatedGlyph`: 𐌂 on the accent at rest; while the chat works, the
/// Old Italic letters a step every 350 ms, each fading in
/// (`animate-glyph-fade`: opacity, a 2 px rise and a 0.92 scale over its
/// first 40 %, eased out). GPUI scales no text, so the scale is a font
/// size, and only one of a few ([`crate::motion::glyph_size`]).
fn animated_glyph(this: &Shell, c: &Colors) -> AnyElement {
    let (index, running) = this.glyph();
    let letter = crate::motion::OLD_ITALIC[index];
    let glyph = div()
        .relative()
        .text_size(px(crate::motion::GLYPH_PX))
        .line_height(px(16.))
        .child(letter);
    let glyph = if running {
        glyph
            .debug_selector(move || format!("nav-glyph-running-{index}"))
            .with_animation(
                ElementId::Name(format!("nav-glyph-{index}").into()),
                // The keyframes hold after 40 %: animate only that part.
                gpui_kit::Animation::new(crate::motion::GLYPH_FADE)
                    .with_max_fps(crate::motion::GLYPH_FADE_FPS),
                |d, t| {
                    let (opacity, dy, _) = crate::motion::glyph_fade(t * 0.4);
                    d.opacity(opacity)
                        .top(px(dy))
                        .text_size(px(crate::motion::glyph_size(t)))
                },
            )
            .into_any_element()
    } else {
        glyph
            .debug_selector(|| "nav-glyph".into())
            .into_any_element()
    };
    div()
        .mb(px(8.))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(32.))
        .rounded(px(6.))
        .bg(c.accent)
        .text_color(Colors::white())
        .child(glyph)
        .into_any_element()
}

// ---- the main column ------------------------------------------------------

fn main_column(
    this: &Shell,
    c: &Colors,
    window: &mut Window,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let state = &this.state;
    let on_chat =
        state.on_chat() && state.chat_workspace().is_some() && !state.is_checking_workspace();
    let placement = this.tab_placement();
    // The page's Main landmark (U22d): ChatSurface's `<main
    // data-pane-name="chat-area">` holds the tabs and the chat
    // (ChatSurface.tsx:2325-2330); the other pages' `<main>` is the page
    // (its `*-main` pane name is the screen's, `crate::screens`).
    let main = div()
        .id("main")
        .role(Role::Main)
        .key_context(MAIN_CONTEXT)
        .relative()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .h_full()
        .when(on_chat && placement == TabPlacement::Top, |d| {
            d.child(tab_strip(this, c, window, cx).pane("session-tabs"))
        })
        .child(crate::screens::screen(this, c, window, cx))
        .a11y();
    if !on_chat {
        return main.into_any_element();
    }
    let main = main.pane("chat-area");
    if placement == TabPlacement::Top {
        return main.into_any_element();
    }
    // The column docks beside the chat (ChatSurface.tsx: `left` between the
    // side nav and `<main>`, `right` between `<main>` and the Activity panel).
    let column = tab_strip(this, c, window, cx).pane("session-tabs");
    let row = div().flex().flex_1().min_w_0().h_full();
    if placement == TabPlacement::Left {
        row.child(column).child(main).into_any_element()
    } else {
        row.child(main)
            .child(column)
            .children(crate::screens::rail(this, cx))
            .into_any_element()
    }
}

/// The amber dot's `title` (SessionTabs.tsx's `StatusDot`).
const NEEDS_INPUT_TITLE: &str = "Needs input";

/// `StatusDot`: running pulses the accent, needs-input pulses amber
/// (`animate-pulse`, U04c); the rest are still. `selector` names it for
/// tests, `<selector>-pulse` while it pulses.
fn status_dot(status: TabStatus, selector: String, c: &Colors) -> AnyElement {
    let tone = match status {
        TabStatus::Running => c.accent,
        TabStatus::NeedsInput | TabStatus::Starting => Colors::step("amber-400"),
        TabStatus::Error => Colors::step("red-500"),
        TabStatus::Idle => Colors::step("emerald-400"),
        TabStatus::Background => c.alpha(c.muted, 60.),
    };
    let dot = div().flex_none().size(px(6.)).rounded_full().bg(tone);
    if !status.pulses() {
        return dot
            .debug_selector(move || selector.clone())
            .into_any_element();
    }
    let selector = format!("{selector}-pulse");
    let id = ElementId::Name(selector.clone().into());
    let title_id = ElementId::Name(format!("{selector}-title").into());
    let dot = dot.debug_selector(move || selector.clone());
    let dot = claudius_gpui_theme::motion::pulse(dot, id);
    if status != TabStatus::NeedsInput {
        return dot.into_any_element();
    }
    div()
        .id(title_id)
        .flex_none()
        .tooltip(tooltip(NEEDS_INPUT_TITLE.into()))
        .child(dot)
        .into_any_element()
}

/// `SessionTabs.tsx`: `h-9`, `bg-[var(--panel)]`, the tabs (the ones that
/// don't fit behind the chevron), `+`, the overflow menu, "Close all".
///
/// For VoiceOver and the keyboard (U22d): the tabs and `+` are a TabList
/// "Session tabs" (the strip's `data-pane-name`, SessionTabs.tsx:703); `+`
/// is the Button "New session tab" (:918) with `tab.new`'s chord; the
/// chevron the Button "<n> tabs out of view" with the menu's
/// `expanded`; "Close all tabs" (:1027) a Button. The DOM has no tab roles:
/// the tabs are `<button>`s.
fn tab_strip(this: &Shell, c: &Colors, window: &mut Window, cx: &mut Context<Shell>) -> AnyElement {
    let views = this.tab_views();
    let len = views.len();
    let placement = this.tab_placement();
    let vertical = placement.vertical();
    // `liveWidth ?? labelMaxWidth ?? 180` (U04c: the handle's drag).
    let label_w = this.label_width();
    let drag = this.tab_drag().cloned();
    let hidden = this.hidden_tabs().to_vec();
    let (fade_left, fade_right) = this.tab_strip_fades();
    // Scrollable tabs (IntelliJ "scroll tabs" mode): every tab stays laid out
    // in the strip; `hidden` holds only the tabs currently scrolled out of view
    // (listed by the overflow chevron jump list).
    let rendered: Vec<(usize, TabView)> = views.iter().cloned().enumerate().collect();
    let rendered_ids: Vec<String> = rendered.iter().map(|(_, t)| t.id.clone()).collect();
    let unread = crate::notifications::tab_unread(this, cx);
    let tabs = rendered
        .into_iter()
        .map(|(i, t)| {
            let n = unread.get(&t.id).copied().unwrap_or(0);
            let focus = this.tab_focus_handle(&t.id);
            tab(
                &t,
                i,
                len,
                label_w,
                placement,
                drag.as_ref(),
                focus,
                n,
                c,
                cx,
            )
        })
        .collect::<Vec<_>>();
    let new_tab = div()
        .id("tabs-new")
        .debug_selector(|| "tabs-new".into())
        .flex()
        .flex_none()
        .items_center()
        // The column's `+` is a full row with its label
        // (`h-8 w-full gap-1.5 px-2 text-[11px]`).
        .map(|d| {
            if vertical {
                d.h(px(32.))
                    .w_full()
                    .gap(px(6.))
                    .px(px(8.))
                    .map(text_px(11.))
                    .text_color(c.muted)
            } else {
                d.justify_center().w(px(32.))
            }
        })
        .hover(|d| d.bg(c.alpha(c.panel_2, 60.)))
        .child(icon(IconName::Plus, 14., c.muted))
        .when(vertical, |d| d.child("New session"))
        .tooltip(tooltip("New session tab".into()))
        .pressable(Role::Button, "New session tab", c.accent)
        .when_some(chord("tab.new", cx), |d, k| d.aria_keyshortcuts(k))
        .on_click(cx.listener(|this, _, _, cx| this.update_state(cx, |s| s.new_tab())))
        .map(|d| press_keeps_focus(d, cx))
        .a11y();
    let entity = cx.entity().downgrade();
    let scroll_handle = this.chrome.tab_scroll.handle.clone();
    let measured_scroll = scroll_handle.clone();
    let strip = div()
        .flex()
        .map(|d| {
            if vertical {
                d.flex_col().min_h_0()
            } else {
                d.min_w_0().items_stretch().gap(px(1.))
            }
        })
        .children(tabs)
        .on_children_prepainted(move |_, _, cx| {
            // With track_scroll GPUI stores child bounds on the handle
            // instead of passing them to the prepaint listener.
            let bounds: Vec<_> = (0..rendered_ids.len())
                .map_while(|i| {
                    let mut b = measured_scroll.bounds_for_item(i)?;
                    b.origin += measured_scroll.offset();
                    Some(b)
                })
                .collect();
            let sizes = rendered_ids
                .iter()
                .zip(bounds.iter())
                .map(|(id, b)| {
                    let size = if vertical {
                        b.size.height
                    } else {
                        b.size.width
                    };
                    (id.clone(), f32::from(size))
                })
                .collect();
            // Each drawn tab's box, for the reorder drag (U04c).
            let rects = rendered_ids
                .iter()
                .zip(bounds.iter())
                .map(|(id, b)| {
                    let rect = crate::tab_drag::Rect {
                        left: f32::from(b.origin.x),
                        top: f32::from(b.origin.y),
                        width: f32::from(b.size.width),
                        height: f32::from(b.size.height),
                    };
                    (id.clone(), rect)
                })
                .collect();
            entity
                .update(cx, |this, cx| {
                    this.set_tab_rects(rects);
                    this.measured(None, sizes, cx)
                })
                .ok();
        })
        .id("session-tab-list")
        // `overflow-y-auto`: the column scrolls its tabs.
        .when(vertical, |d| d.overflow_y_scroll())
        .when(!vertical, |d| d.overflow_x_scroll())
        .track_scroll(&scroll_handle)
        .on_scroll(cx.listener(Shell::on_tab_strip_wheel))
        .role(Role::TabList)
        .aria_label("Session tabs")
        .on_key_down(cx.listener(Shell::on_tab_list_key))
        .a11y();
    let entity = cx.entity().downgrade();
    let focus = this.chrome.overflow_focus.as_ref();
    let chevron_focus = focus.map(|f| f.chevron.clone());
    let first_focus = focus.map(|f| f.first.clone());
    let overflow = (!hidden.is_empty()).then(|| {
        let n = hidden.len();
        let open = this.overflow_open();
        let hidden_label = format!("{n} tab{} out of view", if n == 1 { "" } else { "s" });
        div()
            .relative()
            .flex()
            .flex_none()
            .items_stretch()
            .when(!vertical, |d| d.border_l_1().border_color(c.border))
            .child(
                div()
                    .id("tabs-overflow")
                    .debug_selector(|| "tabs-overflow".into())
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .px(px(8.))
                    .map(text_px(11.))
                    .text_color(if open { c.foreground } else { c.muted })
                    .when(open, |d| d.bg(c.alpha(c.panel_2, 60.)))
                    .hover(|d| d.bg(c.alpha(c.panel_2, 60.)))
                    .child(icon(
                        if vertical {
                            IconName::ChevronUp
                        } else {
                            IconName::ChevronDown
                        },
                        12.,
                        c.muted,
                    ))
                    .child(div().font_family(fonts::MONO).child(n.to_string()))
                    .tooltip(tooltip(hidden_label.clone()))
                    .pressable(Role::Button, hidden_label, c.accent)
                    .disclosure(open)
                    .when_some(chevron_focus, |d, f| d.track_focus(&f))
                    .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                        this.toggle_overflow(cx);
                        // A keyboard open moves into the menu, which Tab
                        // would only reach after the page (U22d).
                        if ev.is_keyboard()
                            && this.overflow_open()
                            && let Some(f) = &first_focus
                        {
                            window.focus(f, cx);
                        }
                    }))
                    .map(|d| press_keeps_focus(d, cx))
                    .a11y(),
            )
            .when(open, |d| {
                let first = this.chrome.overflow_focus.as_ref().map(|f| f.first.clone());
                let scroll = scroll::area_handle("tabs-overflow-list", window, cx);
                d.child(overflow_menu(
                    &views,
                    &hidden,
                    (placement, &scroll),
                    first,
                    &unread,
                    c,
                    cx,
                ))
            })
    });
    let split_open = this.split_open();
    let split_label = if split_open {
        "Close split view"
    } else {
        "Split view \u{2014} two chats side by side"
    };
    let split_key = chord("view.splitChat", cx);
    let split_tip = match &split_key {
        Some(k) => format!("{split_label} ({k})"),
        None => split_label.to_owned(),
    };
    let split_toggle = (len > 0).then(|| {
        div()
            .id("tabs-split-toggle")
            .debug_selector(|| "tabs-split-toggle".into())
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .w(px(32.))
            .when(!vertical, |d| d.border_l_1().border_color(c.border))
            .when(split_open, |d| d.bg(c.alpha(c.panel_2, 80.)))
            .hover(|d| d.bg(c.alpha(c.panel_2, 60.)))
            .child(icon(
                IconName::Columns2,
                14.,
                if split_open { c.accent } else { c.muted },
            ))
            .tooltip(tooltip(split_tip))
            .pressable(Role::Button, split_label, c.accent)
            .toggle(split_open)
            .when_some(split_key, |d, k| d.aria_keyshortcuts(k))
            .on_click(cx.listener(|this, _, _, cx| this.toggle_split(cx)))
            .map(|d| press_keeps_focus(d, cx))
            .a11y()
    });
    let close_all = (len > 0).then(|| {
        div()
            .id("tabs-close-all")
            .debug_selector(|| "tabs-close-all".into())
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .w(px(32.))
            // `vertical ? "ml-auto" : "border-l"`.
            .map(|d| {
                if vertical {
                    d.ml_auto()
                } else {
                    d.border_l_1().border_color(c.border)
                }
            })
            .hover(|d| d.bg(c.alpha(c.panel_2, 60.)))
            .child(icon(IconName::SquareX, 14., c.muted))
            .tooltip(tooltip("Close all tabs".into()))
            .pressable(Role::Button, "Close all tabs", c.accent)
            .on_click(cx.listener(|this, _, _, cx| this.update_state(cx, |s| s.close_all_tabs())))
            .map(|d| press_keeps_focus(d, cx))
            .a11y()
    });
    // `onStripContextMenu` on the empty strip (a tab's own press stops
    // here first): the placement switch alone.
    let on_context = cx.listener(|this, e: &MouseDownEvent, window, cx| {
        let v = window.viewport_size();
        this.open_tab_menu(
            (f32::from(e.position.x), f32::from(e.position.y)),
            None,
            (f32::from(v.width), f32::from(v.height)),
            cx,
        );
    });
    if vertical {
        // The column (`h-full flex-col`, `border-r` docked left, `border-l`
        // docked right), as wide as the labels plus their chrome: the
        // scroller, `+`, a footer with "Close all", and one resize handle
        // on the edge facing the chat.
        let footer = (split_toggle.is_some() || close_all.is_some()).then(|| {
            div()
                .flex()
                .flex_none()
                .items_stretch()
                .h(px(32.))
                .border_t_1()
                .border_color(c.border)
                .children(split_toggle)
                .children(overflow)
                .children(close_all)
        });
        let fade = |name: &'static str| {
            div()
                .debug_selector(move || name.into())
                .absolute()
                .left_0()
                .right_0()
                .h(px(crate::tabs::EDGE_FADE_PX))
                .bg(c.alpha(c.panel, 85.))
        };
        let handle = div()
            .id("tabs-column-resize")
            .debug_selector(|| "tabs-column-resize".into())
            .absolute()
            .top_0()
            .h_full()
            .w(px(4.))
            .map(|d| {
                if placement == TabPlacement::Left {
                    d.right(px(-2.))
                } else {
                    d.left(px(-2.))
                }
            })
            .cursor(CursorStyle::ResizeLeftRight)
            .hover(|s| s.bg(c.alpha(c.accent, 40.)))
            .role(Role::Splitter)
            .aria_label("Resize tab column")
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.press_label_handle(f32::from(e.position.x));
                }),
            )
            .a11y();
        return div()
            .id("session-tabs")
            .debug_selector(move || format!("session-tabs-{}", placement.as_str()))
            .key_context(SESSION_TABS_CONTEXT)
            .relative()
            .flex()
            .flex_col()
            .flex_none()
            .h_full()
            .w(px(label_w + VERTICAL_CHROME_PX))
            .map(|d| {
                if placement == TabPlacement::Left {
                    d.border_r_1()
                } else {
                    d.border_l_1()
                }
            })
            .border_color(c.border)
            .bg(c.panel)
            .on_mouse_down(MouseButton::Right, on_context)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .on_children_prepainted(move |bounds, _, cx| {
                        if let Some(b) = bounds.first() {
                            let (top, h) = (f32::from(b.origin.y), f32::from(b.size.height));
                            entity
                                .update(cx, |this, cx| this.set_tab_strip_viewport(top, h, cx))
                                .ok();
                        }
                    })
                    .child(
                        div()
                            .relative()
                            .flex()
                            .flex_col()
                            .min_h_0()
                            .child(strip)
                            .when(fade_left, |d| d.child(fade("tab-strip-fade-top").top_0()))
                            .when(fade_right, |d| {
                                d.child(fade("tab-strip-fade-bottom").bottom_0())
                            }),
                    )
                    .child(new_tab),
            )
            .children(footer)
            .child(handle)
            .into_any_element();
    }
    // SessionTabs.tsx keeps + and Split just after the shrinkable viewport.
    let horiz_strip = div()
        .debug_selector(|| "session-tabs-scroller".into())
        .relative()
        .flex()
        .min_w_0()
        .items_stretch()
        .child(strip)
        .when(fade_left, |d| {
            d.child(
                div()
                    .debug_selector(|| "tab-strip-fade-left".into())
                    .absolute()
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .w(px(crate::tabs::EDGE_FADE_PX))
                    .bg(c.alpha(c.panel, 85.)),
            )
        })
        .when(fade_right, |d| {
            d.child(
                div()
                    .debug_selector(|| "tab-strip-fade-right".into())
                    .absolute()
                    .right_0()
                    .top_0()
                    .bottom_0()
                    .w(px(crate::tabs::EDGE_FADE_PX))
                    .bg(c.alpha(c.panel, 85.)),
            )
        });
    let tab_group = div()
        .flex()
        .flex_1()
        .min_w_0()
        .items_stretch()
        .on_children_prepainted(move |bounds, _, cx| {
            if let Some(first) = bounds.first() {
                let left = f32::from(first.origin.x);
                let w = f32::from(first.size.width);
                entity
                    .update(cx, |this, cx| {
                        this.set_tab_strip_viewport(left, w, cx);
                        this.measured(Some(w), Vec::new(), cx);
                    })
                    .ok();
            }
        })
        .child(horiz_strip)
        .child(new_tab)
        .children(split_toggle);
    div()
        .id("session-tabs")
        .debug_selector(|| "session-tabs".into())
        .key_context(SESSION_TABS_CONTEXT)
        .flex()
        .flex_none()
        .items_stretch()
        .h(px(36.))
        .border_b_1()
        .border_color(c.border)
        .bg(c.panel)
        .on_mouse_down(MouseButton::Right, on_context)
        .child(tab_group)
        .children(overflow)
        .children(close_all)
        .into_any_element()
}

/// The strip's right-click menu (`ctxMenu`, SessionTabs.tsx: `w-48`, at
/// the pointer): over a tab, "Pin tab" / "Unpin tab" and "Close tab", then
/// the "Tab placement" switch (Top / Left / Right, the current one
/// checked); over the empty strip, the switch alone. A press outside it,
/// Escape or a row closes it. The split-view and pop-out rows wait for
/// those features.
fn tab_menu(this: &Shell, c: &Colors, cx: &mut Context<Shell>) -> Option<AnyElement> {
    let menu = this.tab_menu()?.clone();
    let placement = this.tab_placement();
    let views = this.tab_views();
    let on_tab = menu
        .tab
        .as_ref()
        .and_then(|id| views.iter().find(|t| &t.id == id))
        .cloned();
    let row = |sel: &'static str, label: &'static str| {
        div()
            .id(sel)
            .debug_selector(move || sel.into())
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(12.))
            .py(px(4.))
            .hover(|d| d.bg(c.panel_2))
            .child(div().flex_1().child(label))
    };
    let mut el = div()
        .id("tab-menu")
        .debug_selector(|| "tab-menu".into())
        .occlude()
        .absolute()
        .left(px(menu.pos.0))
        .top(px(menu.pos.1))
        .w(px(crate::chrome::TAB_MENU_W))
        .py(px(4.))
        .rounded(px(6.))
        .border_1()
        .border_color(c.border)
        .bg(c.panel)
        .text_color(c.foreground)
        .map(text_px(11.))
        .shadow_xl()
        .role(Role::Menu)
        .aria_label("Session tabs menu")
        .on_mouse_down_out(cx.listener(|this, _, _, cx| this.close_tab_menu(cx)));
    if let Some(t) = on_tab {
        let pin_label = if t.pinned { "Unpin tab" } else { "Pin tab" };
        let (split_id, popout_id, pin_id, close_id) =
            (t.id.clone(), t.id.clone(), t.id.clone(), t.id.clone());
        if !t.split {
            el = el.child(
                div()
                    .id("tab-menu-split")
                    .debug_selector(|| "tab-menu-split".into())
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(12.))
                    .py(px(4.))
                    .hover(|d| d.bg(c.panel_2))
                    .child(icon(IconName::Columns2, 13., c.muted))
                    .child(div().flex_1().child("Open in split view"))
                    .pressable(Role::MenuItem, "Open in split view", c.accent)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.close_tab_menu(cx);
                        let id = split_id.clone();
                        this.open_in_split(&id, cx);
                    }))
                    .a11y(),
            );
        }
        el = el
            .child(
                div()
                    .id("tab-menu-popout")
                    .debug_selector(|| "tab-menu-popout".into())
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(12.))
                    .py(px(4.))
                    .hover(|d| d.bg(c.panel_2))
                    .child(icon(IconName::AppWindow, 13., c.muted))
                    .child(div().flex_1().child("Open in new window"))
                    .pressable(Role::MenuItem, "Open in new window", c.accent)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.close_tab_menu(cx);
                        let id = popout_id.clone();
                        this.pop_out_session(&id, window, cx);
                    }))
                    .a11y(),
            )
            .child(div().my(px(4.)).border_t_1().border_color(c.border));
        el = el
            .child(
                row("tab-menu-pin", pin_label)
                    .pressable(Role::MenuItem, pin_label, c.accent)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.close_tab_menu(cx);
                        let id = pin_id.clone();
                        this.update_state(cx, |s| s.toggle_pin(&id));
                    }))
                    .a11y(),
            )
            .child(
                row("tab-menu-close", "Close tab")
                    .pressable(Role::MenuItem, "Close tab", c.accent)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.close_tab_menu(cx);
                        let id = close_id.clone();
                        this.close_tab_routed(&id, cx);
                    }))
                    .a11y(),
            )
            .child(div().my(px(4.)).border_t_1().border_color(c.border));
    }
    el = el.child(
        div()
            .px(px(12.))
            .pt(px(2.))
            .pb(px(4.))
            .map(text_px(10.))
            .text_color(c.muted)
            .child("TAB PLACEMENT"),
    );
    for p in TabPlacement::ALL {
        let sel = match p {
            TabPlacement::Top => "tab-menu-placement-top",
            TabPlacement::Left => "tab-menu-placement-left",
            TabPlacement::Right => "tab-menu-placement-right",
        };
        let checked = p == placement;
        el = el.child(
            row(sel, p.label())
                .when(checked, |d| d.child(icon(IconName::Check, 12., c.accent)))
                .pressable(Role::MenuItemRadio, p.label(), c.accent)
                .toggle(checked)
                .on_click(cx.listener(move |this, _, _, cx| {
                    // `if (value !== placement) onPlacementChange(value)`.
                    if this.tab_placement() == p {
                        this.close_tab_menu(cx);
                    } else {
                        this.set_tab_placement(p, cx);
                    }
                }))
                .a11y(),
        );
    }
    Some(deferred(el.a11y()).with_priority(2).into_any_element())
}

/// One tab. A pinned tab that isn't active is compact (its pin and
/// number). While a tab drags (U04c) the dragged one keeps its slot but
/// draws nothing (its clone follows the pointer), and the others slide to
/// open the slot it would drop into (`transition: transform 140ms ease`,
/// a spring here).
///
/// For VoiceOver and the keyboard (U22d): a Tab, selected while active,
/// named by its label (the select button's text, SessionTabs.tsx:822), its
/// status and unread count as the description (:782, :835), and its
/// number's chord; the pin a Button "Pin tab" / "Unpin tab" pressed while
/// pinned (`aria-pressed`, :856-858); the close button "Close tab <label>"
/// with `tab.close`'s chord on the active tab (the one ⌘W closes); the
/// resize handle the Splitter "Resize tab labels" (:895-897), pointer
/// only. The pin and close buttons hidden until hover show while the
/// keyboard focuses them.
#[allow(clippy::too_many_arguments)]
fn tab(
    t: &TabView,
    idx: usize,
    len: usize,
    label_w: f32,
    placement: TabPlacement,
    drag: Option<&crate::tab_drag::TabDrag>,
    focus: Option<gpui_kit::FocusHandle>,
    unread: u32,
    c: &Colors,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let shortcut = shortcut_for_tab_index(idx, len);
    let by_number = shortcuts::binding_of("tab.selectByNumber", shortcuts::active(cx));
    let number_key = number_chord(shortcut, by_number, cfg!(target_os = "macos"));
    let hint = number_key
        .as_ref()
        .map(|k| format!("\nShortcut: {k}"))
        .unwrap_or_default();
    let name = t.a11y_name();
    let close_key = t.active.then(|| chord("tab.close", cx)).flatten();
    let accent = c.accent;
    // Shown while the keyboard focuses it, even where it hides until hover.
    let ring = move |s: StyleRefinement| Ring::from(accent).style(s).opacity(1.);
    let vertical = placement.vertical();
    // The column has a fixed width, so compacting would save nothing:
    // pinned tabs keep their label there and just show the pin.
    let compact = t.compact() && !vertical;
    let id = t.id.clone();
    let close_id = t.id.clone();
    let pin_id = t.id.clone();
    let selector = format!("tab-{idx}");
    let close_selector = format!("tab-close-{idx}");
    let pin_selector = format!("tab-pin-{idx}");
    let resize_selector = format!("tab-resize-{idx}");
    let label_selector = format!("tab-label-{idx}");
    let number = || {
        shortcut.map(|n| {
            div()
                .flex_none()
                .font_family(fonts::MONO)
                .map(text_px(9.))
                .text_color(if t.active {
                    c.muted
                } else {
                    c.alpha(c.muted, 60.)
                })
                .child(n.to_string())
        })
    };
    let small_button = |id: ElementId, sel: String, glyph: IconName, color: Hsla| {
        div()
            .id(id)
            .debug_selector(move || sel.clone())
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(16.))
            .rounded(px(4.))
            .hover(|d| d.bg(c.panel_2))
            .child(icon(glyph, 12., color))
    };
    let body = div()
        .flex()
        .min_w_0()
        .when(vertical, |d| d.flex_1())
        .items_center()
        .gap(px(6.))
        .when(compact, |d| {
            d.child(icon(IconName::Pin, 10., c.accent))
                .children(number())
        })
        .when(!compact, |d| {
            d.child(status_dot(t.status, format!("tab-dot-{idx}"), c))
                .when(t.split, |d| {
                    d.child(
                        div()
                            .debug_selector(move || format!("tab-split-indicator-{idx}"))
                            .flex_none()
                            .child(icon(IconName::Columns2, 12., c.accent)),
                    )
                })
                .children(number())
                .child(
                    div()
                        .debug_selector(move || label_selector.clone())
                        .min_w_0()
                        // The column's label truncates against the column.
                        .when(!vertical, |d| d.max_w(px(label_w)))
                        .truncate()
                        .font_family(fonts::MONO)
                        .when(t.active || t.split, |d| d.font_weight(FontWeight::MEDIUM))
                        .child(t.label.clone()),
                )
        })
        // `t.unread > 0` (U15a): the tab's unread badge.
        .children(crate::notifications::tab_badge(unread, idx, c));
    let pin = (!compact).then(|| {
        small_button(
            ElementId::Name(format!("tab-pin-{}", t.id).into()),
            pin_selector,
            IconName::Pin,
            if t.pinned { c.accent } else { c.muted },
        )
        .tooltip(tooltip(
            if t.pinned { "Unpin tab" } else { "Pin tab" }.into(),
        ))
        .when(!t.pinned, |d| {
            d.opacity(0.).group_hover("tab", |s| s.opacity(1.))
        })
        .pressable(
            Role::Button,
            if t.pinned { "Unpin tab" } else { "Pin tab" },
            accent,
        )
        .toggle(t.pinned)
        .focus_visible(ring)
        // `data-no-drag`: a press here never drags the tab.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            let id = pin_id.clone();
            this.update_state(cx, |s| s.toggle_pin(&id));
        }))
        .a11y()
    });
    let close = (!compact).then(|| {
        small_button(
            ElementId::Name(format!("tab-close-{}", t.id).into()),
            close_selector,
            IconName::X,
            c.muted,
        )
        .tooltip(tooltip("Close tab".into()))
        .when(!t.active, |d| {
            d.opacity(0.).group_hover("tab", |s| s.opacity(1.))
        })
        .pressable(Role::Button, close_tab_label(&name), accent)
        .focus_visible(ring)
        .when_some(close_key, |d, k| d.aria_keyshortcuts(k))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            let id = close_id.clone();
            this.close_tab_routed(&id, cx);
        }))
        .a11y()
    });
    // The labels' resize handle on the right edge (`role="separator"`,
    // `w-1 cursor-ew-resize`, seen on hover), not on a compact tab: every
    // label follows it, and the width saves on release (U04c).
    // The column has one handle of its own instead.
    let handle = (!compact && !vertical).then(|| {
        div()
            .id(ElementId::Name(format!("tab-resize-{}", t.id).into()))
            .debug_selector(move || resize_selector.clone())
            .absolute()
            .right_0()
            .top_0()
            .h_full()
            .w(px(4.))
            .cursor(CursorStyle::ResizeLeftRight)
            .opacity(0.)
            .group_hover("tab", |s| s.opacity(0.6))
            .hover(|s| s.bg(c.alpha(c.accent, 40.)).opacity(1.))
            .role(Role::Splitter)
            .aria_label("Resize tab labels")
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.press_label_handle(f32::from(e.position.x));
                }),
            )
            .a11y()
    });
    let dragged = drag.is_some_and(|d| d.id == t.id);
    let press_id = t.id.clone();
    let menu_id = t.id.clone();
    let el = div()
        .id(ElementId::Name(format!("tab-{}", t.id).into()))
        .debug_selector(move || selector.clone())
        .group("tab")
        .relative()
        .cursor(if drag.is_some() {
            CursorStyle::ClosedHand
        } else {
            CursorStyle::OpenHand
        })
        .when(dragged, |d| d.opacity(0.))
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.))
        .px(px(if compact { 6. } else { 8. }))
        // `h-8 w-full border-b` in the column, `border-r` in the strip.
        .map(|d| {
            if vertical {
                d.h(px(32.)).w_full().border_b_1()
            } else {
                d.border_r_1()
            }
        })
        .border_color(c.border)
        .map(text_px(11.))
        .when(t.active, |d| {
            // `activeEdge`: the accent line on the strip's outer edge (the
            // top of the bar, the far side of the column).
            let edge = div().absolute().bg(c.accent);
            let edge = match placement {
                TabPlacement::Top => edge.top_0().left_0().right_0().h(px(2.)),
                TabPlacement::Left => edge.top_0().bottom_0().left_0().w(px(2.)),
                TabPlacement::Right => edge.top_0().bottom_0().right_0().w(px(2.)),
            };
            d.bg(c.panel_2).text_color(c.foreground).child(edge)
        })
        .when(!t.active && t.split, |d| {
            // Split pane's tab: raised like the active one, with a half-strength
            // accent edge (SessionTabs.tsx).
            let edge = div().absolute().bg(c.alpha(c.accent, 45.));
            let edge = match placement {
                TabPlacement::Top => edge.top_0().left_0().right_0().h(px(2.)),
                TabPlacement::Left => edge.top_0().bottom_0().left_0().w(px(2.)),
                TabPlacement::Right => edge.top_0().bottom_0().right_0().w(px(2.)),
            };
            d.bg(c.panel_2).text_color(c.foreground).child(edge)
        })
        .when(!t.active && !t.split, |d| {
            d.bg(c.alpha(c.panel, 40.))
                .text_color(c.muted)
                .hover(|d| d.bg(c.alpha(c.panel_2, 60.)))
        })
        .child(body)
        .children(pin)
        .children(close)
        .children(handle)
        .tooltip(tooltip(format!(
            "{name}\n{}{}{hint}\nDouble-click: open in new window",
            t.status.as_str(),
            if t.split {
                format!("\n{}", crate::tabs::SPLIT_TAB_NOTE)
            } else {
                String::new()
            }
        )))
        .pressable(Role::Tab, t.strip_a11y_name(), accent)
        .when_some(focus, |d, f| d.track_focus(&f))
        .focus_visible(ring)
        .aria_selected(t.active)
        .aria_description(tab_description(t.status, unread))
        .when_some(number_key, |d, k| d.aria_keyshortcuts(k))
        .on_mouse_down(MouseButton::Middle, {
            let id = t.id.clone();
            cx.listener(move |this, _, _, cx| {
                let id = id.clone();
                this.close_tab_routed(&id, cx);
            })
        })
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, e: &MouseDownEvent, _, _| {
                let pos = (f32::from(e.position.x), f32::from(e.position.y));
                this.press_tab(&press_id, idx, pos);
            }),
        )
        // `onStripContextMenu` over a tab: its actions and the placement.
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                let v = window.viewport_size();
                this.open_tab_menu(
                    (f32::from(e.position.x), f32::from(e.position.y)),
                    Some(menu_id.clone()),
                    (f32::from(v.width), f32::from(v.height)),
                    cx,
                );
            }),
        )
        .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
            // A drag's release isn't a select.
            if this.tab_click_suppressed() {
                return;
            }
            let id = id.clone();
            if ev.click_count() >= 2 {
                this.pop_out_session(&id, window, cx);
            } else {
                this.select_tab_routed(&id, cx);
            }
        }))
        .map(|d| press_keeps_focus(d, cx))
        .a11y();
    match drag {
        Some(d) => el
            .with_spring(
                ElementId::Name(format!("tab-shift-{}", t.id).into()),
                SpringAnimation::new(SHIFT_SPRING)
                    .to(px(d.shift(idx)))
                    .from(px(0.)),
                move |el, x| if vertical { el.top(x) } else { el.left(x) },
            )
            .into_any_element(),
        None => el.into_any_element(),
    }
}

/// The slide's spring: critically damped, settled in about the
/// transition's 140 ms.
const SHIFT_SPRING: SpringConfig = SpringConfig::new(1130., 67.2, 1.);

/// The hidden tabs' popover (`w-72`, under the chevron, right-aligned).
///
/// For VoiceOver and the keyboard (U22d): a Group named by its header
/// ("Tabs out of view (n)"); each row a Button named by
/// its tab's label with its number's chord (:953-981); its pin "Pin tab" /
/// "Unpin tab" (:992-993) and its close "Close tab <label>" (:1010). The
/// first row tracks `first`, which a keyboard open of the chevron focuses.
///
/// A row whose tab has unread notifications draws the tab's badge between
/// its label and its number (:967-974, U15a3), and says the badge's
/// `aria-label` as its description (as a tab does, after its status).
fn overflow_menu(
    views: &[TabView],
    hidden: &[String],
    (placement, scroll): (TabPlacement, &gpui_kit::ScrollHandle),
    first: Option<gpui_kit::FocusHandle>,
    unread: &std::collections::BTreeMap<String, u32>,
    c: &Colors,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let len = views.len();
    let by_number = shortcuts::binding_of("tab.selectByNumber", shortcuts::active(cx));
    let hidden_rows: Vec<_> = views
        .iter()
        .enumerate()
        .filter(|(_, t)| hidden.contains(&t.id))
        .collect();
    let hidden_count = hidden_rows.len();
    let menu_inner = inner_radius(px(6.), px(1.));
    let rows = hidden_rows.into_iter().enumerate().map(|(k, (i, t))| {
        let last = k + 1 == hidden_count;
        let id = t.id.clone();
        let close_id = t.id.clone();
        let pin_id = t.id.clone();
        let selector = format!("overflow-{i}");
        let shortcut = shortcut_for_tab_index(i, len);
        let name = t.a11y_name();
        let key = number_chord(shortcut, by_number, cfg!(target_os = "macos"));
        let first = first.clone().filter(|_| k == 0);
        let n = unread.get(&t.id).copied().unwrap_or(0);
        div()
            .id(ElementId::Name(format!("overflow-{}", t.id).into()))
            .debug_selector(move || selector.clone())
            .flex()
            .items_center()
            .gap(px(8.))
            .w_full()
            .px(px(12.))
            .py(px(6.))
            .map(text_px(11.))
            .when(last, |d| d.rounded_b(menu_inner))
            .hover(|d| d.bg(c.panel_2))
            .child(status_dot(t.status, format!("overflow-dot-{i}"), c))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_family(fonts::MONO)
                    .child(t.label.clone()),
            )
            // `t.unread > 0` (:967): the badge, before the number.
            .children(crate::notifications::overflow_badge(n, i, c))
            // `shortcut != null && bindingByNumber` (SessionTabs.tsx:975).
            .when_some(key.clone(), |d, label| {
                d.child(
                    div()
                        .debug_selector(move || format!("overflow-number-{i}"))
                        .flex_none()
                        .font_family(fonts::MONO)
                        .map(text_px(9.))
                        .text_color(c.alpha(c.muted, 70.))
                        .child(label),
                )
            })
            .child(
                div()
                    .id(ElementId::Name(format!("overflow-pin-{}", t.id).into()))
                    .debug_selector({
                        let sel = format!("overflow-pin-{i}");
                        move || sel.clone()
                    })
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(16.))
                    .rounded(px(4.))
                    .hover(|d| d.bg(c.panel))
                    .child(icon(
                        IconName::Pin,
                        12.,
                        if t.pinned { c.accent } else { c.muted },
                    ))
                    .tooltip(tooltip(
                        if t.pinned { "Unpin tab" } else { "Pin tab" }.into(),
                    ))
                    .pressable(
                        Role::Button,
                        if t.pinned { "Unpin tab" } else { "Pin tab" },
                        c.accent,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        let id = pin_id.clone();
                        // The menu stays open (the button stops the
                        // row's click, which would close it).
                        this.update_state(cx, |s| s.toggle_pin(&id));
                        this.overflow_open = true;
                    }))
                    .map(|d| press_keeps_focus(d, cx))
                    .a11y(),
            )
            .child(
                div()
                    .id(ElementId::Name(format!("overflow-close-{}", t.id).into()))
                    .debug_selector({
                        let sel = format!("overflow-close-{i}");
                        move || sel.clone()
                    })
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(16.))
                    .rounded(px(4.))
                    .hover(|d| d.bg(c.panel))
                    .child(icon(IconName::X, 12., c.muted))
                    .tooltip(tooltip("Close tab".into()))
                    .pressable(Role::Button, close_tab_label(&name), c.accent)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        let id = close_id.clone();
                        this.close_tab_routed(&id, cx);
                        this.overflow_open = true;
                    }))
                    .map(|d| press_keeps_focus(d, cx))
                    .a11y(),
            )
            .pressable(Role::Button, name.clone(), c.accent)
            .when_some(
                crate::notifications::overflow_row_description(n),
                |d, text| d.aria_description(text),
            )
            .when_some(key, |d, k| d.aria_keyshortcuts(k))
            .when_some(first, |d, f| d.track_focus(&f))
            .on_click(cx.listener(move |this, _, _, cx| {
                let id = id.clone();
                this.select_tab_routed(&id, cx);
            }))
            .map(|d| press_keeps_focus(d, cx))
            .a11y()
    });
    deferred(
        div()
            .id("tabs-overflow-menu")
            .debug_selector(|| "tabs-overflow-menu".into())
            .role(Role::Group)
            .aria_label(format!("Tabs out of view ({})", hidden.len()))
            .key_context(HIDDEN_TABS_CONTEXT)
            .occlude()
            .absolute()
            // The column's opens upward from its footer.
            .map(|d| match placement {
                TabPlacement::Top => d.right_0().top_full().mt(px(1.)),
                TabPlacement::Left => d.left_0().bottom_full().mb(px(1.)),
                TabPlacement::Right => d.right_0().bottom_full().mb(px(1.)),
            })
            .w(px(288.))
            .rounded(px(6.))
            .border_1()
            .border_color(c.border)
            .bg(c.panel)
            .shadow_2xl()
            .overflow_hidden()
            .child(
                div()
                    .px(px(12.))
                    .py(px(6.))
                    .border_b_1()
                    .border_color(c.border)
                    .map(text_px(10.))
                    .text_color(c.muted)
                    .child(format!("Tabs out of view ({})", hidden.len()).to_uppercase()),
            )
            .child(
                // `max-h-72 overflow-y-auto`.
                div()
                    .id("tabs-overflow-list")
                    .debug_selector(|| "tabs-overflow-list".into())
                    .max_h(px(288.))
                    .overflow_y_scroll()
                    // The row Tab reaches is scrolled into view.
                    .scroll_focus_into_view(scroll)
                    .children(rows),
            )
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.overflow_open = false;
                cx.notify();
            }))
            .a11y(),
    )
    .with_priority(1)
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use claudius_a11y::Place;

    /// U22d2: the active tile's focus ring is outside the tile, as every
    /// tile's, and not in the accent its own ring has.
    #[test]
    fn a_workspace_tiles_focus_ring_is_outside_it_and_not_the_accent_when_active() {
        for theme in [ThemeName::Dark, ThemeName::Light] {
            let c = Colors::of(theme);
            assert_ne!(c.foreground, c.accent);
            let (active, other) = (tile_ring(true, &c), tile_ring(false, &c));
            assert_eq!((active.place, other.place), (Place::Outer, Place::Outer));
            assert_eq!(active.color, c.foreground);
            assert_eq!(other.color, c.accent);
        }
    }
}
