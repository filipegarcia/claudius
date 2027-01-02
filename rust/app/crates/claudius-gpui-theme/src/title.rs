//! The web's `title` attribute: the tooltip a hover opens.

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::{
    AnyView, App, AppContext as _, Context, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Window, div,
};

/// `text` as an element's `.tooltip(...)`. Drawn in a box a test finds as
/// `tooltip: <text>`.
pub fn title(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = text.into();
    move |window, cx| {
        let tip = Tooltip::new(text.clone()).build(window, cx);
        let text = text.clone();
        cx.new(|_| Title { text, tip }).into()
    }
}

struct Title {
    text: SharedString,
    tip: AnyView,
}

impl Render for Title {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let selector = format!("tooltip: {}", self.text);
        div()
            .debug_selector(move || selector)
            .child(self.tip.clone())
    }
}
