//! The cards on screen (GPUI), mounted in the chat route the way
//! ChatSurface mounts them: [`ChatPrompts`] is one chat's set, the plan-mode
//! banner above the transcript, the live ask at its end, and the modal layer
//! over the window (U21c2q).

mod ask;
mod elicitation;
pub mod feedback;
mod overlays;
mod permission;
mod plan;
pub mod preview;
pub mod preview_scroll;
pub mod preview_select;
pub mod preview_table;
pub mod style;
mod typing;

use std::sync::Arc;

use claudius_gpui_theme::ThemeName;
use claudius_theme::chat::ChatSize;
use gpui_kit::{App, AppContext as _, Entity, KeyDownEvent, Window};
use serde_json::Value;

pub use ask::{AskEvent, AskView};
pub use elicitation::{ElicitationEvent, ElicitationView};
pub use overlays::{
    DockedPermission, FieldProbe, InlineAsk, PromptAskLayer, PromptOverlays, TOAST_MS,
};
pub use permission::{PermissionEvent, PermissionView};
pub use plan::{PlanBanner, PlanEvent, PlanView};

use crate::target::PromptTarget;

/// One chat's prompt views.
#[derive(Clone)]
pub struct ChatPrompts {
    /// `PlanModeBanner`: above the transcript.
    pub banner: Entity<PlanBanner>,
    /// The live ask: the transcript's last item, after its rows (T07b2b).
    pub inline: Entity<InlineAsk>,
    /// Docked non-blocking auto-mode permission card: above the composer
    /// (CC 2.1.347).
    pub docked_permission: Entity<DockedPermission>,
    /// The `z-50` prompt layer: expanded plan overlay, permission and
    /// elicitation cards, and chat toast (the minimized plan pill portals
    /// itself to `z-[70]`). When the host mounts [`Self::ask_overlay`]
    /// separately (`set_split_ask(true)`), this layer omits the `z-40`
    /// resurrected ask (U21c2q, U21c2x).
    pub overlays: Entity<PromptOverlays>,
    /// The `z-40` resurrected ask modal (`AskUserQuestionPrompt.tsx:332`),
    /// for hosts that order window layers by TS `z-index` (U21c2x).
    pub ask_overlay: Entity<PromptAskLayer>,
}

impl ChatPrompts {
    pub fn new(target: Arc<dyn PromptTarget>, theme: ThemeName, cx: &mut App) -> Self {
        let inline = cx.new(|cx| InlineAsk::new(target.clone(), theme, cx));
        let docked_permission = cx.new(|cx| DockedPermission::new(target.clone(), theme, cx));
        let weak = inline.downgrade();
        let overlays = cx.new(|cx| {
            let mut o = PromptOverlays::new(target.clone(), theme, cx);
            o.set_inline(weak);
            o
        });
        let ask_overlay = cx.new(|cx| PromptAskLayer::new(overlays.clone(), cx));
        ChatPrompts {
            banner: cx.new(|cx| PlanBanner::new(target, theme, cx)),
            inline,
            docked_permission,
            overlays,
            ask_overlay,
        }
    }

    pub fn set_theme(&self, theme: ThemeName, cx: &mut App) {
        self.banner.update(cx, |v, cx| v.set_theme(theme, cx));
        self.inline.update(cx, |v, cx| v.set_theme(theme, cx));
        self.docked_permission
            .update(cx, |v, cx| v.set_theme(theme, cx));
        self.overlays.update(cx, |v, cx| v.set_theme(theme, cx));
    }

    pub fn set_chat_size(&self, size: ChatSize, cx: &mut App) {
        self.inline.update(cx, |v, cx| v.set_chat_size(size, cx));
        self.docked_permission
            .update(cx, |v, cx| v.set_chat_size(size, cx));
        self.overlays.update(cx, |v, cx| v.set_chat_size(size, cx));
    }

    /// Whether the user can see this session: its pane shows it and its
    /// window isn't hidden. Coming back to it announces its waiting prompt
    /// to screen readers (CC 2.1.337, GF49).
    pub fn set_visible(&self, visible: bool, cx: &mut App) {
        if self.overlays.read(cx).visible() != visible {
            self.overlays.update(cx, |v, cx| v.set_visible(visible, cx));
        }
    }

    /// A key the window saw; `true` when a card took it (stop it there).
    pub fn key_down(&self, event: &KeyDownEvent, window: &mut Window, cx: &mut App) -> bool {
        self.overlays
            .update(cx, |v, cx| v.key_down(event, window, cx))
    }

    /// The rail's `PermissionPending`: the focus goes to the permission
    /// prompt, or to the docked card itself (`docked`), never to an answer,
    /// so an Enter can't approve anything.
    pub fn focus_permission(&self, docked: bool, window: &mut Window, cx: &mut App) {
        let handle = if docked {
            let v = self.docked_permission.read(cx).view().cloned();
            v.map(|v| v.read(cx).docked_handle().clone())
        } else {
            self.overlays.read(cx).permission_handle()
        };
        if let Some(handle) = handle {
            window.focus(&handle, cx);
        }
    }

    /// A transcript ask row's "Reopen" (U06's row calls it); `true` when it
    /// is the live ask, which the caller scrolls into view.
    pub fn reopen_ask(&self, tool_use_id: &str, input: &Value, cx: &mut App) -> bool {
        self.overlays
            .update(cx, |v, cx| v.reopen_ask(tool_use_id, input, cx))
    }
}
