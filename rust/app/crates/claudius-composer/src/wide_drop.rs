//! PromptInput's whole-chat drop zone (`wideDropTarget`,
//! PromptInput.tsx:1759; U07c4): its `dragOver` state, which shows the
//! "Drop files to attach" overlay over the chat container while a file
//! drag is over it.
//!
//! The TS counts `dragenter` / `dragleave` pairs on
//! `[data-pane-name="chat-area"]` (a `dragenter` fires at each child
//! boundary), so the overlay shows from the first enter until the pointer
//! leaves the container or the files drop. GPUI has no enter / leave for a
//! drag; it has the container's hit test, which already answers whether
//! the pointer is over it and not under something that occludes it (a
//! modal card's backdrop: in the TS those sit outside the chat area). Each
//! move of a file drag (`ExternalPaths`) asks it:
//!
//! - [`WideDrop::moved`]: a capture-phase listener for the drag's moves
//!   (`on_drag_move::<ExternalPaths>`, called wherever the pointer is)
//!   starts the move's answer at "not over";
//! - [`WideDrop::over_container`]: the container's own move listener,
//!   which runs only while its hitbox is hovered (bubble phase), turns it
//!   to "over";
//! - [`WideDrop::settle`]: deferred to the end of the move, `dragOver`
//!   takes the answer.
//!
//! A drop on the container, or the drag leaving the window, ends it
//! ([`WideDrop::end`], `onDropEvt`'s `depth = 0; setDragOver(false)`).
//! Only file drags count (`isFilesDrag`): a GPUI text selection is no drag,
//! and other drag types never reach [`WideDrop::moved`].

/// The drop zone's `dragOver`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WideDrop {
    over: bool,
    /// The answer for the move in flight: `Some(false)` from
    /// [`Self::moved`], `Some(true)` once the container saw the pointer.
    probe: Option<bool>,
}

impl WideDrop {
    /// A file drag moved (anywhere in the window).
    pub fn moved(&mut self) {
        self.probe = Some(false);
    }

    /// The container is under the pointer for the move in flight. Without
    /// a move of a file drag in flight (another drag, a plain mouse move)
    /// it changes nothing.
    pub fn over_container(&mut self) {
        if self.probe.is_some() {
            self.probe = Some(true);
        }
    }

    /// The move is over: `dragOver` takes its answer. Whether it changed.
    pub fn settle(&mut self) -> bool {
        match self.probe.take() {
            Some(over) if over != self.over => {
                self.over = over;
                true
            }
            _ => false,
        }
    }

    /// The files dropped, or the drag left the window:
    /// `setDragOver(false)`. Whether it was showing.
    pub fn end(&mut self) -> bool {
        self.probe = None;
        std::mem::take(&mut self.over)
    }

    /// `dragOver`: the overlay shows.
    pub fn over(&self) -> bool {
        self.over
    }
}

#[cfg(test)]
mod tests {
    use super::WideDrop;

    #[test]
    fn a_file_drag_over_the_container_shows_the_overlay_until_it_leaves() {
        // `onEnter` (depth 0 → 1) shows it; moves inside keep it; leaving
        // the container (`onLeave` back to depth 0) hides it.
        let mut d = WideDrop::default();
        assert!(!d.over());
        d.moved();
        d.over_container();
        assert!(d.settle(), "the first move over it shows the overlay");
        assert!(d.over());
        d.moved();
        d.over_container();
        assert!(!d.settle(), "another move inside changes nothing");
        assert!(d.over());
        d.moved();
        assert!(d.settle(), "a move outside hides it");
        assert!(!d.over());
        d.moved();
        assert!(!d.settle());
        assert!(!d.over());
    }

    #[test]
    fn only_a_file_drag_counts() {
        // `isFilesDrag`: the container's move listener alone (a plain
        // mouse move, another drag type) never shows it.
        let mut d = WideDrop::default();
        d.over_container();
        assert!(!d.settle());
        assert!(!d.over());
    }

    #[test]
    fn a_drop_or_the_drag_leaving_the_window_hides_it() {
        // `onDropEvt`: `depth = 0; setDragOver(false)`.
        let mut d = WideDrop::default();
        d.moved();
        d.over_container();
        d.settle();
        assert!(d.end(), "it was showing");
        assert!(!d.over());
        assert!(!d.end());
        // A move cut short by the drop doesn't bring it back.
        d.moved();
        d.over_container();
        d.end();
        assert!(!d.settle());
        assert!(!d.over());
    }
}
