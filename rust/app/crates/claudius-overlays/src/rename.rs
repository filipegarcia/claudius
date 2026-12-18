//! The rename form's rules (`RenameOverlay.tsx`, a bare `/rename`): its
//! title field, when Save is enabled and what a submit hands the host
//! (ChatSurface's `onRenameSubmit`, which runs `renameTitle` and closes the
//! overlay once it settles). [`crate::view::rename::RenameOverlayView`]
//! draws it.

use crate::js;

/// `<Overlay title="Rename session" subtitle="/rename" width={460}>`.
pub const TITLE: &str = "Rename session";
pub const SUBTITLE: &str = "/rename";
pub const WIDTH: f32 = 460.;
/// The field's placeholder (RenameOverlay.tsx:27).
pub const PLACEHOLDER: &str = "New title";
pub const CANCEL: &str = "Cancel";
pub const SAVE: &str = "Save";

/// The form's state: the title as typed (`initial = ""`; ChatSurface passes
/// none, RenameOverlay.tsx:12, ChatSurface.tsx:3074).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RenameModel {
    title: String,
}

impl RenameModel {
    pub fn new(initial: &str) -> Self {
        RenameModel {
            title: initial.to_owned(),
        }
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    /// `onChange`: the field's text.
    pub fn set_title(&mut self, title: &str) {
        self.title = title.to_owned();
    }

    /// Save's `disabled={!title.trim()}` (RenameOverlay.tsx:40).
    pub fn can_save(&self) -> bool {
        !js::trim(&self.title).is_empty()
    }

    /// The form's submit (Save, or Enter in the field):
    /// `if (title.trim()) onSubmit(title.trim())` (RenameOverlay.tsx:19).
    pub fn submit(&self) -> Option<String> {
        let t = js::trim(&self.title);
        (!t.is_empty()).then(|| t.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_is_disabled_until_the_title_has_more_than_whitespace() {
        // RenameOverlay.tsx:40, `disabled={!title.trim()}`.
        let mut m = RenameModel::new("");
        assert_eq!(m.title(), "");
        assert!(!m.can_save());
        m.set_title(" \t\u{a0}\u{2028}\u{feff}");
        assert!(!m.can_save(), "JS trim's whitespace");
        m.set_title(" x ");
        assert!(m.can_save());
        assert_eq!(RenameModel::default(), RenameModel::new(""));
    }

    #[test]
    fn submit_hands_on_the_trimmed_title_or_nothing() {
        // RenameOverlay.tsx:19.
        let mut m = RenameModel::new("  Release notes \n");
        assert_eq!(m.submit().as_deref(), Some("Release notes"));
        assert_eq!(m.title(), "  Release notes \n", "the field keeps its text");
        m.set_title("   ");
        assert_eq!(m.submit(), None);
        // U+0085 is not JS whitespace.
        m.set_title("\u{85}");
        assert_eq!(m.submit().as_deref(), Some("\u{85}"));
    }
}
