//! The Settings page (U13): the user, project and local settings that
//! `app/settings/page.tsx` reads and writes, over claudius-settings'
//! `SettingsData`. Boolean settings toggle in place (slice 2); text and
//! object editors come in later slices.

use std::sync::Arc;

use claudius_gpui_theme::ThemeName;
use claudius_settings::{Scope, SettingsData};
use gpui_kit::{
    App, AppContext as _, Context, Div, Entity, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Stateful, StatefulInteractiveElement as _,
    Styled as _, Window, div, px,
};
use serde_json::Value;

use crate::ui::Colors;

/// One scope's answer: its settings, or the message the page shows.
type Loaded = (Scope, Result<Value, String>);

pub struct SettingsScreen {
    data: Arc<dyn SettingsData>,
    cwd: String,
    theme: ThemeName,
    loaded: Vec<Loaded>,
    /// The last save's failure, shown above the cards until the next save.
    notice: Option<String>,
}

impl SettingsScreen {
    /// Starts reading the three scopes for the workspace at `cwd`.
    pub fn new(data: Arc<dyn SettingsData>, cwd: String, cx: &mut Context<Self>) -> Self {
        let mut screen = SettingsScreen {
            data,
            cwd,
            theme: ThemeName::Dark,
            loaded: Vec::new(),
            notice: None,
        };
        screen.reload(cx);
        screen
    }

    /// The page follows the shell's theme (pushed on every shell sync).
    pub fn set_theme(&mut self, theme: ThemeName, cx: &mut Context<Self>) {
        if self.theme != theme {
            self.theme = theme;
            cx.notify();
        }
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        for scope in Scope::ALL {
            self.read_scope(scope, cx);
        }
    }

    fn read_scope(&mut self, scope: Scope, cx: &mut Context<Self>) {
        let fut = self.data.settings(scope, &self.cwd);
        cx.spawn(async move |this, cx| {
            let reply = fut.await;
            this.update(cx, |this, cx| {
                this.apply(scope, reply);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Flips the boolean `key` of `scope` and saves the file. The row flips
    /// at once; a failed save puts the file back as the route has it.
    fn toggle(&mut self, scope: Scope, key: String, cx: &mut Context<Self>) {
        let Some(current) = self.settings_of(scope) else {
            return;
        };
        let Some(next) = flip_bool(&current, &key) else {
            return;
        };
        self.notice = None;
        self.apply(scope, Ok(next.clone()));
        let fut = self.data.save(scope, &self.cwd, next);
        cx.spawn(async move |this, cx| {
            let reply = fut.await;
            this.update(cx, |this, cx| {
                if let Err(message) = reply {
                    this.notice = Some(format!("Could not save {}: {message}", scope_title(scope)));
                    this.read_scope(scope, cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn settings_of(&self, scope: Scope) -> Option<Value> {
        self.loaded
            .iter()
            .find(|(s, _)| *s == scope)
            .and_then(|(_, r)| r.as_ref().ok().cloned())
    }

    /// Keeps the scopes in `Scope::ALL` order, one answer per scope.
    fn apply(&mut self, scope: Scope, reply: Result<Value, String>) {
        self.loaded.retain(|(s, _)| *s != scope);
        self.loaded.push((scope, reply));
        self.loaded
            .sort_by_key(|(s, _)| Scope::ALL.iter().position(|x| x == s));
    }
}

/// The object with its boolean `key` flipped; `None` when `key` isn't a
/// boolean of an object.
pub fn flip_bool(settings: &Value, key: &str) -> Option<Value> {
    let mut next = settings.as_object()?.clone();
    let flipped = !next.get(key)?.as_bool()?;
    next.insert(key.to_owned(), Value::Bool(flipped));
    Some(Value::Object(next))
}

/// `key: value` rows for the top-level keys of a settings object; the
/// value is shown as compact JSON (a string without its quotes).
fn entries(value: &Value) -> Vec<(String, Value)> {
    match value.as_object() {
        Some(map) => map.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
        None => Vec::new(),
    }
}

fn scope_title(scope: Scope) -> &'static str {
    match scope {
        Scope::User => "User settings",
        Scope::Project => "Project settings",
        Scope::Local => "Local settings",
    }
}

fn setting_row(
    scope: Scope,
    index: usize,
    key: String,
    value: Value,
    c: &Colors,
    cx: &mut Context<SettingsScreen>,
) -> Stateful<Div> {
    let is_toggle = value.is_boolean();
    let shown = match &value {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    };
    let key_for_click = key.clone();
    let mut row = div()
        .id(("setting", index * 16 + scope as usize))
        .flex()
        .gap(px(12.))
        .text_size(px(12.))
        .child(
            div()
                .w(px(180.))
                .flex_none()
                .text_color(c.muted)
                .child(SharedString::from(key)),
        )
        .child(
            div()
                .min_w_0()
                .text_color(c.foreground)
                .child(SharedString::from(shown)),
        );
    if is_toggle {
        row = row
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.toggle(scope, key_for_click.clone(), cx);
            }));
    }
    row
}

impl Render for SettingsScreen {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = Colors::of(self.theme);
        let mut page = div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(16.))
            .p(px(24.))
            .text_color(c.foreground)
            .child(
                div()
                    .text_size(px(18.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Settings"),
            );
        if let Some(notice) = self.notice.clone() {
            page = page.child(
                div()
                    .text_size(px(12.))
                    .text_color(c.muted)
                    .child(SharedString::from(notice)),
            );
        }
        for scope in Scope::ALL {
            let body = match self.loaded.iter().find(|(s, _)| *s == scope) {
                None => div()
                    .text_color(c.muted)
                    .text_size(px(12.))
                    .child("Loading…")
                    .into_any_element(),
                Some((_, Err(message))) => div()
                    .text_color(c.muted)
                    .text_size(px(12.))
                    .child(SharedString::from(message.clone()))
                    .into_any_element(),
                Some((_, Ok(value))) => {
                    let rows = entries(value);
                    if rows.is_empty() {
                        div()
                            .text_color(c.muted)
                            .text_size(px(12.))
                            .child("No settings in this file.")
                            .into_any_element()
                    } else {
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .children(
                                rows.into_iter()
                                    .enumerate()
                                    .map(|(i, (k, v))| setting_row(scope, i, k, v, &c, cx)),
                            )
                            .into_any_element()
                    }
                }
            };
            page = page.child(
                div()
                    .w(px(640.))
                    .max_w_full()
                    .p(px(16.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(c.border)
                    .bg(c.panel)
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(scope_title(scope)),
                    )
                    .child(body),
            );
        }
        page
    }
}

/// The screen's constructor for the shell, which keeps it as an entity.
pub fn new_screen(
    data: Arc<dyn SettingsData>,
    cwd: String,
    cx: &mut App,
) -> Entity<SettingsScreen> {
    cx.new(|cx| SettingsScreen::new(data, cwd, cx))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn flip_bool_flips_only_that_boolean() {
        let before = json!({ "includeCoAuthoredBy": true, "model": "opus" });
        let after = flip_bool(&before, "includeCoAuthoredBy").unwrap();
        assert_eq!(
            after,
            json!({ "includeCoAuthoredBy": false, "model": "opus" })
        );
    }

    #[test]
    fn flip_bool_refuses_non_booleans_and_missing_keys() {
        let s = json!({ "model": "opus" });
        assert_eq!(flip_bool(&s, "model"), None);
        assert_eq!(flip_bool(&s, "missing"), None);
        assert_eq!(flip_bool(&json!([true]), "0"), None);
    }
}
