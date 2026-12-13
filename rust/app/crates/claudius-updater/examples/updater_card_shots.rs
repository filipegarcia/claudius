//! Screenshots of the Settings page's "Self-update" card (U19f) in each of
//! its 12 states, light and dark, drawn offscreen by gpui's headless Metal
//! renderer (no window on screen, no Screen Recording grant). Each card's
//! updater is the fake (`FixtureOps`), brought to its state the way the
//! app gets there: nothing reaches the network, the disk or a process.
//!
//! And the card's controls with the keyboard focus on them (U22c5), one
//! picture each: the "Open updater" link and a plain, an emerald and an
//! amber button, each under its inset accent ring.
//!
//! `cargo run -p claudius-updater --example updater_card_shots -- <out-dir>`
//! (from rust/app) writes `<theme>-updater-card.png` and
//! `<theme>-updater-card-focus-<control>.png` at 2x. macOS only.

#[cfg(target_os = "macos")]
fn main() -> anyhow::Result<()> {
    shots::run()
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("the screenshots draw with Metal: macOS only");
}

#[cfg(target_os = "macos")]
mod shots {
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    use claudius_gpui_theme::{ThemeName, hsla, icons::IconAssets};
    use claudius_self_update::UpdaterStatus;
    use claudius_theme::Theme as Tokens;
    use claudius_updater::fixture::{self, DEMO_LABEL, FixtureOps, available};
    use claudius_updater::{Updater, UpdaterCard};
    use gpui::{
        AnyWindowHandle, AppContext as _, Bounds, Context, Entity, HeadlessAppContext, IntoElement,
        Keystroke, ParentElement as _, Render, Styled as _, Window, WindowBounds, WindowOptions,
        div, px, size,
    };
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

    const KINDS: [&str; 12] = [
        "idle",
        "checking",
        "up-to-date",
        "offline",
        "available",
        "downloading",
        "installing",
        "downloaded",
        "error",
        "blocked-app-management",
        "feed-unavailable",
        "manual-download",
    ];

    /// U22c5: a control under the keyboard focus: the picture's name, the
    /// card's state, and how many Tabs reach the control (the link is the
    /// card's first tab stop, its buttons follow).
    const FOCUS: [(&str, &str, usize); 4] = [
        ("link", "idle", 1),
        ("plain", "idle", 2),
        ("emerald", "available", 2),
        ("amber", "blocked-app-management", 2),
    ];

    struct Gallery {
        theme: ThemeName,
        cards: Vec<(&'static str, Entity<UpdaterCard>)>,
    }

    impl Render for Gallery {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let p = Tokens::of(self.theme).palette;
            let mut col = div()
                .size_full()
                .bg(hsla(p.background))
                .text_color(hsla(p.foreground))
                .p(px(24.))
                .flex()
                .flex_col()
                .gap(px(6.));
            for (kind, card) in &self.cards {
                col = col
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(hsla(p.muted))
                            .child(*kind),
                    )
                    .child(card.clone());
            }
            col
        }
    }

    fn settle(cx: &mut HeadlessAppContext) {
        for _ in 0..3 {
            cx.run_until_parked();
        }
    }

    /// An updater over a fake, brought to `kind`.
    fn updater(cx: &mut HeadlessAppContext, kind: &str) -> Entity<Updater> {
        let ops = if kind == "idle" {
            FixtureOps::unarmed()
        } else {
            FixtureOps::armed()
        };
        let u = cx.update(|cx| cx.new(|_| Updater::new(ops.clone())));
        let run = |cx: &mut HeadlessAppContext, f: fn(&mut Updater, &mut Context<Updater>)| {
            cx.update(|cx| u.update(cx, f));
            settle(cx);
        };
        let answer = |s: UpdaterStatus| ops.push_check(fixture::answer(s));
        match kind {
            "checking" => {
                run(cx, |u, cx| u.mount(cx));
                ops.hold();
                run(cx, |u, cx| u.check(cx));
            }
            "offline" => answer(UpdaterStatus::Offline {
                message: "net::ERR_INTERNET_DISCONNECTED".into(),
            }),
            "available" | "downloading" | "installing" | "downloaded" | "manual-download" => {
                ops.push_check(available(DEMO_LABEL))
            }
            "error" => answer(UpdaterStatus::Error {
                message: "spawn /bin/bash EACCES".into(),
            }),
            "blocked-app-management" => ops.set_launch(Some(UpdaterStatus::BlockedAppManagement {
                message: "the swap didn't take".into(),
            })),
            "feed-unavailable" => answer(UpdaterStatus::FeedUnavailable {
                message: "HttpError: 404 latest-native-mac.yml".into(),
            }),
            _ => {}
        }
        if kind != "checking" {
            run(cx, |u, cx| u.mount(cx));
        }
        match kind {
            "downloading" => {
                ops.set_stage(
                    vec![
                        UpdaterStatus::Downloading { percent: 0 },
                        UpdaterStatus::Downloading { percent: 42 },
                    ],
                    true,
                );
                ops.hold();
                run(cx, |u, cx| u.download(cx));
            }
            "installing" => {
                ops.hold();
                run(cx, |u, cx| u.download(cx));
            }
            "downloaded" => run(cx, |u, cx| u.download(cx)),
            "manual-download" => {
                ops.set_stage(vec![UpdaterStatus::Downloading { percent: 0 }], false);
                run(cx, |u, cx| u.download(cx));
            }
            _ => {}
        }
        let got = cx.update(|cx| u.read(cx).status().kind());
        assert_eq!(got, kind);
        u
    }

    /// The gallery of `kinds` in a window `height` px tall, the keyboard
    /// focus `tabs` Tabs in (`0`: nowhere), saved as `name`.
    fn shoot(
        theme: ThemeName,
        out: &Path,
        kinds: &[&'static str],
        height: f32,
        tabs: usize,
        name: &str,
    ) -> anyhow::Result<PathBuf> {
        let mut cx = HeadlessAppContext::with_platform(
            Arc::new(AppleTextSystem::new()),
            Arc::new(IconAssets),
            || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
        );
        cx.update(|cx| {
            gpui_kit::init(cx);
            claudius_gpui_theme::init(theme, cx);
        });
        let mut cards = Vec::new();
        for &kind in kinds {
            let u = updater(&mut cx, kind);
            let card = cx.update(|cx| {
                cx.new(|cx| {
                    let mut c = UpdaterCard::new(theme);
                    c.set_updater(u, cx);
                    c
                })
            });
            cards.push((kind, card));
        }
        let (handle, _gallery): (AnyWindowHandle, Entity<Gallery>) = cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds {
                        origin: Default::default(),
                        size: size(px(700.), px(height)),
                    })),
                    focus: false,
                    show: false,
                    ..Default::default()
                },
                cx,
                |_window, cx| cx.new(|_| Gallery { theme, cards }),
            )
        })?;
        for _ in 0..4 {
            cx.run_until_parked();
            cx.update_window(handle, |_, window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            })?;
        }
        if tabs > 0 {
            cx.update_window(handle, |_, window, cx| {
                for _ in 0..tabs {
                    window.focus_next(cx);
                }
                // A key no one binds: the keyboard is the last input, so
                // `focus_visible` (the ring) applies.
                window.dispatch_keystroke(Keystroke::parse("f19").expect("a key"), cx);
            })?;
            for _ in 0..2 {
                cx.run_until_parked();
                cx.update_window(handle, |_, window, cx| {
                    window.refresh();
                    window.draw(cx).clear(cx);
                })?;
            }
        }
        let image = cx.capture_screenshot(handle)?;
        let path = out.join(format!("{}-{name}.png", theme.id()));
        image.save(&path)?;
        Ok(path)
    }

    pub fn run() -> anyhow::Result<()> {
        let out = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("usage: updater_card_shots <out-dir>"))?;
        std::fs::create_dir_all(&out)?;
        for theme in [ThemeName::Dark, ThemeName::Light] {
            let path = shoot(theme, &out, &KINDS, 2080., 0, "updater-card")?;
            println!("{}", path.display());
            for (control, kind, tabs) in FOCUS {
                let name = format!("updater-card-focus-{control}");
                let path = shoot(theme, &out, &[kind], 240., tabs, &name)?;
                println!("{}", path.display());
            }
        }
        Ok(())
    }
}
