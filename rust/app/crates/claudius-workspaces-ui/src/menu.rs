//! `WorkspaceContextMenu` (components/workspaces/WorkspaceContextMenu.tsx)
//! and the handlers `WorkspaceSwitcher` gives it (WorkspaceSwitcher.tsx:646),
//! as a model: the items, what each sends, the rename prompt and the delete
//! confirm; and the rail's drag reorder (WorkspaceSwitcher.tsx:292). The
//! view is [`crate::view::menu::WorkspaceMenu`].

use serde_json::{Value, json};

use crate::types::{Icon, PRESET_COLORS, WorkspaceInfo, letter_fallback};

/// The estimated size the first clamp uses (`EST_WIDTH`, `EST_HEIGHT`);
/// the drawn panel's measured size replaces it ([`MenuModel::measured`]).
pub const EST_WIDTH: f32 = 240.;
pub const EST_HEIGHT: f32 = 260.;

/// `clamp` (WorkspaceContextMenu.tsx:296): the menu inside the viewport
/// with an 8px gutter, on whole pixels.
pub fn clamp(x: f32, y: f32, width: f32, height: f32, vw: f32, vh: f32) -> (f32, f32) {
    let left = 8f32.max(x.min(vw - width - 8.));
    let top = 8f32.max(y.min(vh - height - 8.));
    (js_round(left), js_round(top))
}

/// `Math.round` (halves up).
fn js_round(x: f32) -> f32 {
    (x + 0.5).floor()
}

/// An open dialog of the menu (`window.prompt` / `window.confirm`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Dialog {
    /// "Rename workspace", the field starting at the name.
    Rename,
    /// The delete confirm.
    ConfirmDelete,
}

/// What the menu asks its host for.
#[derive(Clone, Debug, PartialEq)]
pub enum Out {
    /// `PATCH /api/workspaces/<id>` with this body (`update`); the menu
    /// closes when it settles, and the list refreshes on success.
    Patch { id: String, body: Value },
    /// `DELETE /api/workspaces/<id>` (`remove`); then the list refreshes
    /// (and the app goes to `/` when it was the active one).
    Delete { id: String, was_active: bool },
    /// `markAllRead(id)` (U15's notifications), then close.
    ClearNotifications(String),
    /// "Open settings…": `/<id>/workspace` (selecting it first when it
    /// isn't active).
    OpenSettings(String),
    /// `onClose`.
    Close,
}

/// The menu (see the module docs).
#[derive(Clone, Debug, PartialEq)]
pub struct MenuModel {
    pub workspace: WorkspaceInfo,
    /// The click point, window coordinates.
    pub x: f32,
    pub y: f32,
    pub is_active: bool,
    /// The tile's unread count (the "Clear notifications" item at > 0).
    pub unread: u32,
    pub dialog: Option<Dialog>,
    /// A request is in flight (the menu closes when it settles).
    pub busy: bool,
    /// Where the panel sits (`pos`): `None` before the first frame, then
    /// the estimate's clamp ([`Self::place`]), then the measured one.
    pub pos: Option<(f32, f32)>,
    /// The drawn panel was measured (the TS's `useLayoutEffect` ran).
    pub measured: bool,
}

impl MenuModel {
    pub fn new(workspace: WorkspaceInfo, x: f32, y: f32, is_active: bool, unread: u32) -> Self {
        MenuModel {
            workspace,
            x,
            y,
            is_active,
            unread,
            dialog: None,
            busy: false,
            pos: None,
            measured: false,
        }
    }

    /// Where the panel sits in a `vw` x `vh` window. The first call clamps
    /// by the estimated size (`useState(() => clamp(x, y, EST_WIDTH,
    /// EST_HEIGHT))`, WorkspaceContextMenu.tsx:84); later ones keep the
    /// spot, as `pos` only changes on the measurement (a resize doesn't
    /// move the open menu).
    pub fn place(&mut self, vw: f32, vh: f32) -> (f32, f32) {
        *self
            .pos
            .get_or_insert_with(|| clamp(self.x, self.y, EST_WIDTH, EST_HEIGHT, vw, vh))
    }

    /// The drawn panel's size (`el.getBoundingClientRect()` in the
    /// `useLayoutEffect`, WorkspaceContextMenu.tsx:86-92): clamps again by
    /// it, once (its deps are the click point, which an open menu keeps).
    /// True the first time: the host draws the measured spot next.
    pub fn measured(&mut self, width: f32, height: f32, vw: f32, vh: f32) -> bool {
        if self.measured {
            return false;
        }
        self.measured = true;
        self.pos = Some(clamp(self.x, self.y, width, height, vw, vh));
        true
    }

    /// `aria-label`.
    pub fn label(&self) -> String {
        format!("{} options", self.workspace.name)
    }

    pub fn is_letter(&self) -> bool {
        self.workspace.icon.is_letter()
    }

    /// The swatch with the ring: the letter icon's color.
    pub fn current_color(&self) -> Option<&str> {
        self.workspace.icon.color()
    }

    /// "Open settings…"'s sublabel.
    pub fn settings_sublabel(&self) -> &'static str {
        if self.is_letter() {
            "Edit name, root, image icon\u{2026}"
        } else {
            "Edit name, root, icon\u{2026}"
        }
    }

    /// The clear item's label, `None` at zero (hidden, not disabled).
    pub fn clear_label(&self) -> Option<String> {
        if self.unread == 0 {
            return None;
        }
        let n = if self.unread > 99 {
            "99+".to_owned()
        } else {
            self.unread.to_string()
        };
        let s = if self.unread == 1 { "" } else { "s" };
        Some(format!("Clear {n} notification{s}"))
    }

    /// "Delete workspace"'s sublabel.
    pub fn delete_sublabel(&self) -> &'static str {
        if self.is_active {
            "Active \u{2014} Claudius will switch to another workspace"
        } else {
            "Sessions and files on disk are untouched"
        }
    }

    /// The delete `confirm()` text.
    pub fn delete_confirm_text(&self) -> String {
        format!(
            "Delete workspace \"{}\"? Sessions and files on disk are unaffected.",
            claudius_core::js_string::lossy(&self.workspace.name)
        )
    }

    // ---- the items -----------------------------------------------------------

    /// "Rename…": the prompt.
    pub fn rename(&mut self) {
        self.dialog = Some(Dialog::Rename);
    }

    /// The prompt answered (`None`: Cancel). A cancel leaves the menu open
    /// (`if (next == null) return`); an empty or unchanged name closes it;
    /// else the name goes out.
    pub fn rename_answered(&mut self, answer: Option<&str>) -> Vec<Out> {
        self.dialog = None;
        let Some(next) = answer else {
            return Vec::new();
        };
        let trimmed = claudius_agent::js::trim(next);
        if trimmed.is_empty() || trimmed == self.workspace.name {
            return vec![Out::Close];
        }
        self.busy = true;
        vec![Out::Patch {
            id: self.workspace.id.clone(),
            body: json!({ "name": trimmed }),
        }]
    }

    /// A color swatch: a letter icon in that color, the letter from
    /// `letterFallback` (WorkspaceSwitcher.tsx:656).
    pub fn change_color(&mut self, color: &str) -> Vec<Out> {
        self.busy = true;
        let icon = Icon::Letter {
            letter: letter_fallback(&self.workspace),
            color: color.to_owned(),
        };
        vec![Out::Patch {
            id: self.workspace.id.clone(),
            body: json!({ "icon": icon.to_json() }),
        }]
    }

    /// "Use letter icon" (image icons only): the letter in the icon's color,
    /// else the palette's first (WorkspaceSwitcher.tsx:664).
    pub fn switch_to_letter(&mut self) -> Vec<Out> {
        self.busy = true;
        let color = self
            .workspace
            .icon
            .color()
            .unwrap_or(PRESET_COLORS[0])
            .to_owned();
        let icon = Icon::Letter {
            letter: letter_fallback(&self.workspace),
            color,
        };
        vec![Out::Patch {
            id: self.workspace.id.clone(),
            body: json!({ "icon": icon.to_json() }),
        }]
    }

    /// "Open settings…": navigate, then close.
    pub fn open_settings(&self) -> Vec<Out> {
        vec![Out::OpenSettings(self.workspace.id.clone()), Out::Close]
    }

    /// "Clear N notifications".
    pub fn clear_notifications(&mut self) -> Vec<Out> {
        self.busy = true;
        vec![Out::ClearNotifications(self.workspace.id.clone())]
    }

    /// "Delete workspace": the confirm.
    pub fn delete(&mut self) {
        self.dialog = Some(Dialog::ConfirmDelete);
    }

    /// The confirm answered: No closes the menu, Yes deletes.
    pub fn delete_answered(&mut self, yes: bool) -> Vec<Out> {
        self.dialog = None;
        if !yes {
            return vec![Out::Close];
        }
        self.busy = true;
        vec![Out::Delete {
            id: self.workspace.id.clone(),
            was_active: self.is_active,
        }]
    }

    /// A request settled: the menu closes (`.finally(onClose)`).
    pub fn settled(&mut self) -> Vec<Out> {
        self.busy = false;
        vec![Out::Close]
    }
}

/// The rail's drop (WorkspaceSwitcher.tsx:292): `source` moved to
/// `target`'s slot; `None` when nothing moves.
pub fn reorder(ids: &[String], source: &str, target: &str) -> Option<Vec<String>> {
    if source.is_empty() || source == target {
        return None;
    }
    let from = ids.iter().position(|i| i == source)?;
    let to = ids.iter().position(|i| i == target)?;
    let mut next = ids.to_vec();
    let moved = next.remove(from);
    next.insert(to, moved);
    Some(next)
}
