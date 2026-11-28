//! The Settings page (U13, slice 2): the user, project and local settings
//! that `app/settings/page.tsx` reads, shown read-only over claudius-settings'
//! `SettingsData`. Editing and the other sections come in later slices.

use std::sync::Arc;

use claudius_gpui_theme::ThemeName;
use claudius_settings::{Scope, SettingsData};
use gpui_kit::{
    App, AppContext as _, Context, Div, Entity, FontWeight, IntoElement, ParentElement as _,
    Render, SharedString, Styled as _, Window, div, px,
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
}

impl SettingsScreen {
    /// Starts reading the three scopes for the workspace at `cwd`.
    pub fn new(data: Arc<dyn SettingsData>, cwd: String, cx: &mut Context<Self>) -> Self {
        let mut screen = SettingsScreen {
            data,
            cwd,
            theme: ThemeName::Dark,
            loaded: Vec::new(),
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
    }

    /// Keeps the scopes in `Scope::ALL` order, one answer per scope.
    fn apply(&mut self, scope: Scope, reply: Result<Value, String>) {
        self.loaded.retain(|(s, _)| *s != scope);
        self.loaded.push((scope, reply));
        self.loaded
            .sort_by_key(|(s, _)| Scope::ALL.iter().position(|x| x == s));
    }
}

/// `key: value` rows for the top-level keys of a settings object; the
/// value is shown as compact JSON (a string without its quotes).
fn entries(value: &Value) -> Vec<(String, String)> {
    match value.as_object() {
        Some(map) => map
            .iter()
            .map(|(k, v)| {
                let shown = match v {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                };
                (k.clone(), shown)
            })
            .collect(),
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

fn setting_row(key: String, value: String, c: &Colors) -> Div {
    div()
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
                .child(SharedString::from(value)),
        )
}

impl Render for SettingsScreen {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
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
                            .children(rows.into_iter().map(|(k, v)| setting_row(k, v, &c)))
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
