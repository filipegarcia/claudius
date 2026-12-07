//! The page's `<select>`s (U37a) as `claudius-select`'s: Model & UI's
//! Theme and Output style (page.tsx:586, :602), the catalog's boolean and
//! enum fields (:1756, :1768), the model picker's Mode (:1907),
//! Attribution (:2554) and "Other"'s add-row type (:1692). Each is drawn
//! by [`SettingsScreen::page_select`], keyed by its scope and trigger id:
//! a select that stops drawing (a search filtered it out, another scope's
//! tab, Raw JSON) is dropped on the next frame, and its list closes with
//! it. The page has no `<form>`, so Enter on a closed select does nothing.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use claudius_select::{self as select, Answer, PageSelect};
use claudius_settings::Scope;
use gpui_kit::{AnyElement, App, Context, IntoElement as _, Window, div};

use super::SettingsScreen;

/// A select's key: its scope and its trigger's id.
pub(super) type SelectKey = (Scope, String);

/// The selects drawn on the last frames.
#[derive(Default)]
pub(crate) struct Selects {
    map: HashMap<SelectKey, PageSelect>,
    /// The keys drawn since the last [`SettingsScreen::prune_selects`].
    used: HashSet<SelectKey>,
}

impl SettingsScreen {
    /// At the top of a frame: drops the selects the last frame didn't draw,
    /// and closes the open list if its select went.
    pub(super) fn prune_selects(&mut self) {
        let mut s = self.selects.borrow_mut();
        let used = std::mem::take(&mut s.used);
        s.map.retain(|k, _| used.contains(k));
        if self
            .select_open
            .as_ref()
            .is_some_and(|k| !s.map.contains_key(k))
        {
            self.select_open = None;
        }
    }

    /// Draws `spec`'s select for `scope`; a pick runs `on_pick` with the
    /// option's index (its `onChange`; the list closes).
    pub(super) fn page_select(
        &self,
        scope: Scope,
        spec: select::Spec,
        cx: &mut Context<Self>,
        on_pick: impl Fn(&mut Self, usize, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        let key: SelectKey = (scope, spec.ids.trigger.to_string());
        let spec = spec.open(self.select_open.as_ref() == Some(&key));
        let mut s = self.selects.borrow_mut();
        let mut slot = s.map.remove(&key);
        select::sync(&mut slot, Some(spec), cx);
        let Some(sel) = slot else {
            return div().into_any_element();
        };
        let on_pick = Rc::new(on_pick);
        let k = key.clone();
        let el = sel.render(self.theme, cx, move |this: &mut Self, a, _, cx| {
            this.select_answer(&k, a, cx, &*on_pick)
        });
        s.used.insert(key.clone());
        s.map.insert(key, sel);
        el
    }

    fn select_answer(
        &mut self,
        key: &SelectKey,
        answer: Answer,
        cx: &mut Context<Self>,
        on_pick: &dyn Fn(&mut Self, usize, &mut Context<Self>),
    ) {
        match answer {
            Answer::Open => self.select_open = Some(key.clone()),
            Answer::Close => {
                if self.select_open.as_ref() == Some(key) {
                    self.select_open = None;
                }
            }
            Answer::Pick(i) => {
                if self.select_open.as_ref() == Some(key) {
                    self.select_open = None;
                }
                on_pick(self, i, cx);
            }
            // No `<form>` on the page.
            Answer::Submit => {}
        }
        cx.notify();
    }

    /// The select whose list is open: its scope and trigger id.
    pub fn select_open(&self) -> Option<(Scope, String)> {
        self.select_open.clone()
    }

    /// Opens or closes a drawn select's list (the screenshots), as a press
    /// on its trigger does.
    pub fn set_select_open(
        &mut self,
        scope: Scope,
        trigger: &str,
        open: bool,
        cx: &mut Context<Self>,
    ) {
        self.select_open = open.then(|| (scope, trigger.to_owned()));
        cx.notify();
    }

    /// Focus a drawn select's trigger (the tests).
    pub fn focus_select(&self, scope: Scope, trigger: &str, window: &mut Window, cx: &mut App) {
        let s = self.selects.borrow();
        if let Some(sel) = s.map.get(&(scope, trigger.to_owned())) {
            sel.focus(window, cx);
        }
    }
}

/// The page's select looks: `w-full … px-2 py-1.5 text-xs` (the default),
/// and the small ones without `w-full` (`px-2 py-1 text-[11px]` for the
/// add row's type, `px-1.5 py-1 text-[11px]` for the model picker's Mode).
pub(super) fn small_look(pad_x: f32) -> select::Look {
    select::Look {
        pad_x,
        pad_y: 4.,
        text_size: 11.,
        fit: true,
        ..select::Look::default()
    }
}
