//! Screenshots of the Settings page's "Self-update" card (U19f) in each of
//! its 12 states, light and dark, drawn offscreen by gpui's headless Metal
//! renderer (no window on screen, no Screen Recording grant). Each card's
//! updater is the fake (`FixtureOps`), brought to its state the way the
//! app gets there: nothing reaches the network, the disk or a process.
//!
//! `cargo run -p claudius-updater --example updater_card_shots -- <out-dir>`
//! (from rust/app) writes `<theme>-updater-card.png` at 2x. macOS only.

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
        ParentElement as _, Render, Styled as _, Window, WindowBounds, WindowOptions, div, px,
        size,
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

    fn shoot(theme: ThemeName, out: &Path) -> anyhow::Result<PathBuf> {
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
        for kind in KINDS {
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
                        size: size(px(700.), px(2080.)),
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
        let image = cx.capture_screenshot(handle)?;
        let path = out.join(format!("{}-updater-card.png", theme.id()));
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
            let path = shoot(theme, &out)?;
            println!("{}", path.display());
        }
        Ok(())
    }
}
