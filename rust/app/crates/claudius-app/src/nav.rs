//! The two rails' contents (`components/nav/SideNav.tsx`,
//! `WorkspaceSwitcher.tsx`): the workspace pages' tiles in the user's
//! order, a tile's drag to reorder them (U21h3), the system tiles, and focus
//! mode.

use std::collections::HashSet;

use gpui_kit::assets::IconName;
use gpui_kit::{AnyWeakEntity, App, Global};

use crate::route::{Route, WorkspacePage};

/// The shell's landmarks' key contexts (U22d): which one holds the focus,
/// for `window.context_stack()` (the Tab-order tests, Escape in the hidden
/// tabs' menu). No binding uses them.
pub const WORKSPACE_RAIL_CONTEXT: &str = "WorkspaceRail";
pub const SIDE_NAV_CONTEXT: &str = "SideNav";
pub const MAIN_CONTEXT: &str = "Main";
pub const SESSION_TABS_CONTEXT: &str = "SessionTabs";
pub const HIDDEN_TABS_CONTEXT: &str = "HiddenTabs";

/// A tile of the nav-icon rail: a workspace page.
#[derive(Clone, Debug, PartialEq)]
pub struct NavItem {
    pub label: &'static str,
    pub icon: IconName,
    /// The shortcut registry id (`"nav.git"`), also the `navOrder` key.
    pub action_id: &'static str,
    pub page: WorkspacePage,
    /// Shown only while this customization is published (case-insensitive
    /// name match). Built-in tiles have none.
    pub customization: Option<&'static str>,
}

/// `SideNav.tsx`'s `items`, in its default order.
pub fn items() -> Vec<NavItem> {
    let item = |label, icon, action_id, page| NavItem {
        label,
        icon,
        action_id,
        page,
        customization: None,
    };
    let gated = |label, icon, action_id, page, name| NavItem {
        label,
        icon,
        action_id,
        page,
        customization: Some(name),
    };
    use WorkspacePage as P;
    vec![
        item(
            "Chat",
            IconName::MessageSquare,
            "nav.chat",
            P::Chat { session: None },
        ),
        item("Git", IconName::GitBranch, "nav.git", P::Git),
        item(
            "Sessions",
            IconName::FolderTree,
            "nav.sessions",
            P::Sessions,
        ),
        item(
            "Files",
            IconName::Folder,
            "nav.files",
            P::Files {
                root: None,
                path: None,
                line: None,
            },
        ),
        item("Memory", IconName::BookText, "nav.memory", P::Memory),
        item("Assets", IconName::Image, "nav.assets", P::Assets),
        item("Cost", IconName::ChartColumn, "nav.cost", P::Cost),
        item("Agents", IconName::Bot, "nav.agents", P::Agents),
        item("Skills", IconName::Sparkles, "nav.skills", P::Skills),
        item("MCP", IconName::Network, "nav.mcp", P::Mcp),
        item("Hooks", IconName::Webhook, "nav.hooks", P::Hooks),
        item("Schedule", IconName::Calendar, "nav.schedule", P::SCHEDULE),
        item(
            "Permissions",
            IconName::ShieldCheck,
            "nav.permissions",
            P::Permissions,
        ),
        gated(
            "Docker",
            IconName::Container,
            "nav.docker",
            P::Docker,
            "Docker Monitoring",
        ),
        gated(
            "Tracker",
            IconName::CircleDot,
            "nav.tracker",
            P::Tracker,
            "Tracker",
        ),
        gated(
            "Database",
            IconName::Database,
            "nav.database",
            P::Database,
            "Database Console",
        ),
        gated(
            "Notebooks",
            IconName::BookOpen,
            "nav.notebooks",
            P::Notebooks,
            "Notebooks",
        ),
        item(
            "Workspace",
            IconName::Briefcase,
            "nav.workspace",
            P::Workspace,
        ),
    ]
}

/// The tiles the rail shows: the customization gate (`enabled` holds the
/// published customizations' names; a gated tile hides while it's unknown,
/// as before `/api/customizations` answers), then the saved order. Unlike the
/// web's, a tile whose page the native app doesn't have stays away too: it
/// would open the placeholder (GF09).
pub fn visible_items(enabled: Option<&[String]>, order: Option<&[String]>) -> Vec<NavItem> {
    let gated: Vec<NavItem> = items()
        .into_iter()
        .filter(|it| it.page.in_native_app())
        .filter(|it| match it.customization {
            None => true,
            Some(name) => enabled.is_some_and(|names| {
                names
                    .iter()
                    .any(|n| n.to_lowercase() == name.to_lowercase())
            }),
        })
        .collect();
    apply_nav_order(gated, order)
}

/// `applyNavOrder`: the ids in `order` first, in its order (a repeat or an
/// id with no tile skipped), then every other tile in its default place.
pub fn apply_nav_order(items: Vec<NavItem>, order: Option<&[String]>) -> Vec<NavItem> {
    let Some(order) = order.filter(|o| !o.is_empty()) else {
        return items;
    };
    let mut taken: Vec<&str> = Vec::new();
    let mut ordered = Vec::with_capacity(items.len());
    for id in order {
        if taken.contains(&id.as_str()) {
            continue;
        }
        if let Some(it) = items.iter().find(|it| it.action_id == id) {
            ordered.push(it.clone());
            taken.push(it.action_id);
        }
    }
    for it in items {
        if !taken.contains(&it.action_id) {
            ordered.push(it);
        }
    }
    ordered
}

/// A tile's tooltip (SideNav.tsx:511-512, its `title`): the label, then two
/// spaces and the chord when it has one, then "Drag to reorder" on a line of
/// its own (every tile has an `actionId`, so every tile drags).
pub fn tile_tooltip(label: &str, chord: Option<&str>) -> String {
    match chord {
        Some(k) => format!("{label}  {k}\n{DRAG_HINT}"),
        None => format!("{label}\n{DRAG_HINT}"),
    }
}

/// The tooltip's drag hint (SideNav.tsx:512).
pub const DRAG_HINT: &str = "Drag to reorder";

/// `onDrop`'s new `navOrder` (SideNav.tsx:376-400): `source` takes
/// `target`'s place among the tiles the rail shows (`visible`, top to
/// bottom), so it lands above the target when it came from below and under
/// it when it came from above (`splice(from, 1)`, then `splice(to, 0,
/// source)`); then the saved order's ids the rail doesn't show keep their
/// places ([`merge_reorder_with_hidden`]). `None` when nothing moves: a tile
/// dropped on itself, or an id the rail doesn't show.
pub fn drop_order(
    visible: &[&str],
    saved: Option<&[String]>,
    source: &str,
    target: &str,
) -> Option<Vec<String>> {
    let ids: Vec<String> = visible.iter().map(|id| (*id).to_owned()).collect();
    // WorkspaceSwitcher's drop (`menu::reorder`) is the same splice.
    let next = claudius_workspaces_ui::menu::reorder(&ids, source, target)?;
    Some(merge_reorder_with_hidden(&next, saved, visible))
}

/// `mergeReorderWithHidden` (SideNav.tsx:685-722): with no saved order, the
/// new visible order is the order. Else the saved order is walked: an id the
/// rail showed (`currently_visible`) takes the next id of `next_visible`; any
/// other (a gated tile hidden now, an id no tile has) stays in its slot.
/// What `next_visible` has left goes at the end, then repeats are dropped
/// after their first.
pub fn merge_reorder_with_hidden(
    next_visible: &[String],
    saved: Option<&[String]>,
    currently_visible: &[&str],
) -> Vec<String> {
    let Some(saved) = saved.filter(|s| !s.is_empty()) else {
        return next_visible.to_vec();
    };
    let mut result = Vec::with_capacity(saved.len() + next_visible.len());
    let mut cursor = 0;
    for id in saved {
        if currently_visible.contains(&id.as_str()) {
            if let Some(next) = next_visible.get(cursor) {
                result.push(next.clone());
                cursor += 1;
            }
        } else {
            result.push(id.clone());
        }
    }
    result.extend(next_visible.iter().skip(cursor).cloned());
    let mut seen = HashSet::new();
    result.retain(|id| seen.insert(id.clone()));
    result
}

/// A tile in flight (SideNav.tsx:360-361): `draggingId`, the tile picked
/// up, and `overId`, the last tile the pointer dragged over. Nothing clears
/// `overId` when the pointer leaves that tile (there's no `onDragLeave`), so
/// it holds until the drop or the drag's end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NavDrag {
    pub dragging: &'static str,
    pub over: Option<&'static str>,
}

/// The drag in flight and the preview GPUI draws under the pointer. GPUI
/// holds the preview for as long as the drag lasts and lets it go on the
/// mouse-up, wherever that is: after the drop's listener on a tile, or with
/// nothing called on no tile (the `onDragEnd` case). So a live preview is a
/// drag still on, and its end needs no clearing (`setDraggingId(null)`,
/// `setOverId(null)`).
struct InFlight {
    drag: NavDrag,
    preview: AnyWeakEntity,
}

impl Global for InFlight {}

/// The side nav's drag, while one is on.
pub fn in_flight(cx: &App) -> Option<NavDrag> {
    let f = cx.try_global::<InFlight>()?;
    f.preview.upgrade().is_some().then_some(f.drag)
}

/// `onDragStart`: tile `id` picked up, `preview` drawn under the pointer.
pub(crate) fn drag_started(cx: &mut App, id: &'static str, preview: AnyWeakEntity) {
    cx.set_global(InFlight {
        drag: NavDrag {
            dragging: id,
            over: None,
        },
        preview,
    });
}

/// `onDragOver`: the pointer drags over tile `id`.
pub(crate) fn dragged_over(cx: &mut App, id: &'static str) {
    if cx.has_global::<InFlight>() {
        cx.global_mut::<InFlight>().drag.over = Some(id);
    }
}

/// How a tile draws while a tile drags (SideNav.tsx:536-544, the
/// wrapper's classes).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DragLook {
    /// `opacity-40` on every tile but the dragged one.
    pub opacity: f32,
    /// `scale-95` on the dragged one.
    pub scale: f32,
    /// `ring-2 ring-[var(--accent)] rounded-md` on the tile the pointer
    /// was last over, unless that's the dragged one.
    pub ring: bool,
}

impl DragLook {
    /// No drag on.
    pub const REST: DragLook = DragLook {
        opacity: 1.,
        scale: 1.,
        ring: false,
    };
}

/// Tile `id`'s look under `drag` (`dimmed`, `isOver`, `draggingId ===
/// actionId`).
pub fn drag_look(id: &str, drag: Option<NavDrag>) -> DragLook {
    let Some(d) = drag else {
        return DragLook::REST;
    };
    let dragged = d.dragging == id;
    DragLook {
        opacity: if dragged { 1. } else { 0.4 },
        scale: if dragged { 0.95 } else { 1. },
        ring: !dragged && d.over == Some(id),
    }
}

/// Whether a tile lights up on a route: the route's pathname under the
/// workspace equals the tile's (`stripWorkspacePrefix(pathname) ===
/// href`), so `/git/file` doesn't light Git and `/sessions/<id>` doesn't
/// light Sessions.
pub fn is_active(item: &NavItem, route: &Route) -> bool {
    match route {
        Route::Workspace { page, .. } => page.inner_pathname() == item.page.inner_pathname(),
        _ => false,
    }
}

/// A system tile under the workspace rail's divider.
#[derive(Clone, Debug, PartialEq)]
pub struct SystemTile {
    pub label: &'static str,
    pub icon: IconName,
    pub route: Route,
    /// `pathname.startsWith(prefix)` lights it.
    pub prefix: &'static str,
}

/// Community, Plugins, Settings, Account, in the rail's order.
pub fn system_tiles() -> [SystemTile; 4] {
    [
        SystemTile {
            label: "Community",
            icon: IconName::Radio,
            route: Route::Community,
            prefix: "/community",
        },
        SystemTile {
            label: "Plugins",
            icon: IconName::Plug,
            route: Route::Plugins,
            prefix: "/plugins",
        },
        SystemTile {
            label: "Settings",
            icon: IconName::Settings,
            route: Route::Settings,
            prefix: "/settings",
        },
        SystemTile {
            label: "Account",
            icon: IconName::CircleUser,
            route: Route::Usage,
            prefix: "/usage",
        },
    ]
}

/// Focus mode (`useFocusMode`): `Focus` hides the nav-icon rail, `Zen` the
/// workspace rail too. Only the chat applies it, as in the React app.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FocusLevel {
    #[default]
    Off,
    Focus,
    Zen,
}

impl FocusLevel {
    /// off → focus → zen → off.
    pub fn next(self) -> FocusLevel {
        match self {
            FocusLevel::Off => FocusLevel::Focus,
            FocusLevel::Focus => FocusLevel::Zen,
            FocusLevel::Zen => FocusLevel::Off,
        }
    }

    /// The stored value (`claudius.focusMode`).
    pub fn as_str(self) -> &'static str {
        match self {
            FocusLevel::Off => "off",
            FocusLevel::Focus => "focus",
            FocusLevel::Zen => "zen",
        }
    }

    pub fn shows_workspace_rail(self) -> bool {
        self != FocusLevel::Zen
    }

    pub fn shows_nav_rail(self) -> bool {
        self == FocusLevel::Off
    }
}
