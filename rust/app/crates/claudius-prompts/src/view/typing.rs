//! The typing a window saw (`lib/client/prompt-arm.ts`'s module state, one
//! per page there): every chat of the window reads and writes the same, so a
//! card knows of it whichever tab it was typed in.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::time::Instant;

use gpui_kit::{App, Global, WindowId};

use crate::arm::PromptArmTracker;

/// The cards one chat shows now, and the window they are in once drawn.
#[derive(Clone, Copy, Default)]
struct Open {
    window: Option<WindowId>,
    cards: usize,
}

#[derive(Default)]
struct Typing {
    epoch: Option<Instant>,
    windows: HashMap<WindowId, PromptArmTracker>,
    open: Vec<Weak<Cell<Open>>>,
}

impl Global for Typing {}

/// One chat's part in it.
pub(super) struct WindowTyping {
    epoch: Instant,
    open: Rc<Cell<Open>>,
}

impl WindowTyping {
    pub fn new(cx: &mut App) -> Self {
        let now = cx.background_executor().now();
        let open = Rc::new(Cell::new(Open::default()));
        let all = cx.default_global::<Typing>();
        all.open.retain(|o| o.strong_count() > 0);
        all.open.push(Rc::downgrade(&open));
        WindowTyping {
            epoch: *all.epoch.get_or_insert(now),
            open,
        }
    }

    /// Ms on the executor's clock, the same for every chat.
    pub fn now_ms(&self, cx: &App) -> f64 {
        (cx.background_executor().now() - self.epoch).as_secs_f64() * 1000.
    }

    pub fn window(&self) -> Option<WindowId> {
        self.open.get().window
    }

    pub fn set_window(&self, window: WindowId) {
        let open = self.open.get();
        self.open.set(Open {
            window: Some(window),
            ..open
        });
    }

    /// The cards this chat shows (`armPrompt` and its disarm): none while
    /// another tab is in front of it.
    pub fn set_cards(&self, cards: usize) {
        let open = self.open.get();
        self.open.set(Open { cards, ..open });
    }

    /// `f` with the window's tracker and its open cards (`openPrompts`).
    pub fn with<R>(
        &self,
        window: WindowId,
        cx: &mut App,
        f: impl FnOnce(&mut PromptArmTracker, usize) -> R,
    ) -> R {
        let all = cx.default_global::<Typing>();
        let cards = all
            .open
            .iter()
            .filter_map(Weak::upgrade)
            .map(|o| o.get())
            .filter(|o| o.window.is_none_or(|w| w == window))
            .map(|o| o.cards)
            .sum();
        f(all.windows.entry(window).or_default(), cards)
    }
}
