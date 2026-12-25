//! The new-session splash on screen (T07b2d): `SplashScreen.tsx`'s view
//! mode over [`crate::splash`]. The mark, the greeting, and the chips, in
//! `MessageList`'s splash column (the pills under them are the view's).
//!
//! The splash mounts when it first shows: it asks the source for the
//! workspace's chips ([`TranscriptSource::splash_examples`]), again when
//! the workspace changes, and forgets them when it goes, as the hook's
//! state does with the component. A chip sends itself as a prompt
//! ([`RowAction::RunCommand`], `onPickExample`, `ChatSurface`'s
//! `handleSend`).
//!
//! [`TranscriptSource::splash_examples`]: crate::source::TranscriptSource::splash_examples

use std::sync::Arc;

use claudius_a11y::{A11yExt as _, Pressable as _, Role as AxRole};
use claudius_client::effect::FetchOutcome;
use claudius_gpui_theme::ThemeName;
use gpui_kit::{
    AnyElement, Context, FontWeight, Image, ImageFormat, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, Window, div, img, px,
};

use super::{Colors, RowAction, TranscriptView, a, h, tip};
use crate::source::NO_TRANSPORT;
use crate::splash::{self, SplashData};

/// The Claudius silhouette (`public/claudius.svg`, `fill="#000"`): the
/// same file the welcome page draws (claudius-workspaces-ui).
const MARK_SVG: &str = include_str!("../../../claudius-workspaces-ui/assets/claudius.svg");

/// The splash's state.
#[derive(Default)]
pub(super) struct Splash {
    /// It showed in the last frame (`SplashScreen` is mounted).
    mounted: bool,
    /// The workspace its chips were asked for.
    asked_for: Option<Option<String>>,
    /// One more for each request; an answer to an older one is dropped
    /// (the hook's `AbortController`).
    generation: u64,
    data: SplashData,
    /// The greeting, and the name and fixed clock it was worked out at
    /// (`useMemo(…, [displayName])`: it changes with the name, not with
    /// the clock; a fixed clock is the tests' and the screenshots').
    greeting: Option<(Option<String>, Option<f64>, String)>,
    /// The mark in the theme's foreground.
    mark: Option<(ThemeName, Arc<Image>)>,
}

impl TranscriptView {
    /// The splash went away: its chips and greeting go with it, and an
    /// answer still on its way is dropped.
    pub(super) fn splash_gone(&mut self) {
        if self.splash.mounted {
            self.splash = Splash {
                generation: self.splash.generation + 1,
                mark: self.splash.mark.take(),
                ..Splash::default()
            };
        }
    }

    /// Mounts the splash, or asks again for a new workspace
    /// (`useEffect(…, [activeWorkspaceId])`).
    fn splash_mount(&mut self, cx: &mut Context<Self>) {
        let workspace = self.peers.workspace_id.clone();
        if self.splash.mounted && self.splash.asked_for.as_ref() == Some(&workspace) {
            return;
        }
        self.splash.mounted = true;
        self.splash.asked_for = Some(workspace);
        self.splash.generation += 1;
        let generation = self.splash.generation;
        let Some(rx) = self.source.splash_examples() else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let outcome = rx
                .await
                .unwrap_or_else(|_| FetchOutcome::Failed(NO_TRANSPORT.into()));
            let _ = this.update(cx, |v, cx| {
                if v.splash.mounted && v.splash.generation == generation {
                    v.splash.data.read(&outcome);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The chips and the greeting's name the splash shows.
    pub fn splash_data(&self) -> &SplashData {
        &self.splash.data
    }

    /// The greeting, worked out again when the name (or a fixed clock)
    /// changed.
    fn splash_greeting(&mut self) -> String {
        let name = self.splash.data.display_name().map(str::to_owned);
        let fixed = self.now_ms;
        if let Some((n, f, g)) = &self.splash.greeting
            && *n == name
            && *f == fixed
        {
            return g.clone();
        }
        let g = splash::greeting_at(name.as_deref(), self.clock_ms());
        self.splash.greeting = Some((name, fixed, g.clone()));
        g
    }

    /// The mark in the theme's foreground (`color="var(--foreground)"`).
    fn splash_mark(&mut self, c: &Colors) -> Arc<Image> {
        if let Some((t, m)) = &self.splash.mark
            && *t == self.theme
        {
            return m.clone();
        }
        let [r, g, b, _] = c.foreground.to_rgba8();
        let svg = MARK_SVG.replace("fill=\"#000\"", &format!("fill=\"#{r:02x}{g:02x}{b:02x}\""));
        let m = Arc::new(Image::from_bytes(ImageFormat::Svg, svg.into_bytes()));
        self.splash.mark = Some((self.theme, m.clone()));
        m
    }

    /// `SplashScreen`'s mark, greeting and chips (SplashScreen.tsx:126-188),
    /// across the splash column.
    pub(super) fn splash_head(
        &mut self,
        c: &Colors,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.splash_mount(cx);
        let mark = self.splash_mark(c);
        let greeting = self.splash_greeting();
        let cols = splash::columns(f32::from(window.viewport_size().width));
        let examples = self.splash.data.examples.clone();
        // `grid … gap-3 sm:grid-cols-2`: rows of `cols` equal cells (no
        // padding of their own, so a chip's doesn't widen its column), each
        // row as tall as its tallest chip (the grid's `stretch`), a short
        // last row keeping its column width.
        let mut grid = div()
            .debug_selector(|| "splash-examples".into())
            .w_full()
            .max_w(px(splash::GRID_MAX_W))
            .flex()
            .flex_col()
            .gap(px(splash::GRID_GAP));
        for (r, row) in examples.chunks(cols).enumerate() {
            let mut line = div().flex().gap(px(splash::GRID_GAP));
            for (k, text) in row.iter().enumerate() {
                let chip = self.splash_chip(r * cols + k, text, c, cx);
                line = line.child(div().flex_1().min_w_0().flex().child(chip));
            }
            for _ in row.len()..cols {
                line = line.child(div().flex_1());
            }
            grid = grid.child(line);
        }
        div()
            .debug_selector(|| "splash".into())
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .child(
                // `role="img" aria-label="Claudius"`, `mb-4 opacity-80`.
                div()
                    .id("splash-mark")
                    .debug_selector(|| "splash-mark".into())
                    .role(AxRole::Image)
                    .aria_label(splash::MARK_LABEL)
                    .mb(px(splash::MARK_MB))
                    .opacity(splash::MARK_OPACITY)
                    .child(img(mark).w(px(splash::MARK_W)).h(px(splash::MARK_H)))
                    .a11y(),
            )
            .child(
                // The `<h1>`: `mb-6 text-3xl font-semibold tracking-tight`
                // (no letter-spacing: GPUI's text has none, and a tracked
                // line couldn't wrap).
                div()
                    .id("splash-greeting")
                    .debug_selector(|| "splash-greeting".into())
                    .role(AxRole::Heading)
                    .aria_level(1)
                    .aria_label(greeting.clone())
                    .mb(px(splash::GREETING_MB))
                    .text_size(px(splash::GREETING_SIZE))
                    .line_height(px(splash::GREETING_LEADING))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_center()
                    .text_color(h(c.foreground))
                    .child(greeting)
                    .a11y(),
            )
            .child(grid)
            .into_any_element()
    }

    /// One chip (SplashScreen.tsx:172-185): a button named by its text and
    /// described by its `title="Send as prompt"`, that sends it.
    fn splash_chip(
        &self,
        index: usize,
        text: &str,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let prompt = text.to_owned();
        let (accent, panel_2, fg) = (c.accent, c.panel_2, c.foreground);
        div()
            .id(("splash-example", index))
            .debug_selector(move || format!("splash-example-{index}"))
            .pressable(AxRole::Button, text.to_owned(), c.accent)
            // The `title`, which also describes the button.
            .aria_description(splash::CHIP_TITLE)
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .rounded(px(splash::CHIP_RADIUS))
            .border_1()
            .border_color(h(c.border))
            .bg(a(c.panel, 40.))
            .px(px(splash::CHIP_PX))
            .py(px(splash::CHIP_PY))
            .text_size(px(splash::CHIP_TEXT))
            .line_height(px(splash::CHIP_LEADING))
            .text_color(h(c.muted))
            .cursor_pointer()
            .hover(move |s| {
                s.border_color(a(accent, 60.))
                    .bg(a(panel_2, 60.))
                    .text_color(h(fg))
            })
            .tooltip(tip(splash::CHIP_TITLE.into()))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.row_action(RowAction::RunCommand(prompt.clone()), Some(window), cx)
            }))
            .child(div().flex_1().min_w_0().child(text.to_owned()))
            .a11y()
    }
}
