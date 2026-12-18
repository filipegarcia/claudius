//! Screenshots of the Community page (U16a) over the fixture, light and
//! dark, drawn offscreen by gpui's headless Metal renderer: the consent
//! prompt, the opted-out screen, "not configured", the chat (a member's
//! and an admin's view, with the pinned banner, the kill-switch banner and
//! the members list), the nickname picker with its error, a send error,
//! an empty room and the rooms error; and the direct messages (U16b): a
//! thread with a draft, the list with an unread badge, an empty thread, a
//! DM send error and the New DM modal with its error; the community
//! notifications (U16c): the bell on, the rooms' and a DM row's badges;
//! the nickname picker as it opens, its field focused (U22k5c); and the
//! `title` tooltips of "change", the shield, the DM "+", the New DM modal's
//! X and the DM thread's back arrow, each open under the pointer (U16b1);
//! the page hydrating, its spinner stilled as reduced motion does, so the
//! shot is the same each run (U16a1); the DM thread's box clicked into,
//! with its focus ring (U22k5c1; the picker's and the New DM modal's
//! fields have theirs as they open); and the `title` tooltips of a room,
//! Send, a message's Ban and a member's row (U16b1a).
//!
//! `cargo run -p claudius-community --example community_shots -- <out-dir>
//! [scene]` (from rust/app) writes `<theme>-community-<scene>.png` at 2x
//! (every scene, or the one named). macOS only.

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
    use std::time::Duration;

    use chrono::FixedOffset;
    use claudius_community::CommunityData;
    use claudius_community::dms::DmSent;
    use claudius_community::fixture::FixtureCommunityData;
    use claudius_community::page::{CommunityPage, Local, Req};
    use claudius_community::types::{Consent, Prefs};
    use claudius_community::view::{Badges, CommunityScreen};
    use claudius_gpui_theme::{ThemeName, icons::IconAssets};
    use gpui::{
        AnyWindowHandle, AppContext as _, Bounds, Context, Entity, HeadlessAppContext,
        KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, MouseButton, MouseDownEvent,
        MouseMoveEvent, MouseUpEvent, PlatformInput, Window, WindowBounds, WindowOptions, px, size,
    };
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};
    use serde_json::json;

    /// 2026-12-06 16:00 UTC.
    const NOW: f64 = 1_796_572_800_000.;

    fn now() -> f64 {
        NOW
    }

    type Step = Box<dyn Fn(&mut CommunityScreen, &mut Window, &mut Context<CommunityScreen>)>;

    struct Scene {
        name: &'static str,
        data: fn() -> FixtureCommunityData,
        local: fn() -> Local,
        steps: Vec<Step>,
    }

    fn step(
        f: impl Fn(&mut CommunityScreen, &mut Window, &mut Context<CommunityScreen>) + 'static,
    ) -> Step {
        Box::new(f)
    }

    fn page(f: impl Fn(&mut CommunityPage) -> Vec<Req> + Clone + 'static) -> Step {
        Box::new(move |s, _, cx| s.act(f.clone(), cx))
    }

    fn demo() -> FixtureCommunityData {
        FixtureCommunityData::demo_at(NOW)
    }

    fn admin() -> FixtureCommunityData {
        let f = demo();
        f.set_admin(true);
        f
    }

    fn opted_in() -> Local {
        Local {
            consent: Some(Consent::Yes),
            nick: Some("linus".into()),
            ..Local::default()
        }
    }

    fn with_peer(peer: &str) -> Local {
        Local {
            current_peer: Some(peer.into()),
            ..opted_in()
        }
    }

    fn scenes() -> Vec<Scene> {
        vec![
            Scene {
                name: "dm-thread",
                data: demo,
                local: || with_peer("grace"),
                steps: vec![step(|s, w, cx| s.type_dm("Bringing coffee", w, cx))],
            },
            Scene {
                name: "dm-list-unread",
                data: demo,
                local: opted_in,
                steps: vec![page(|p| {
                    if let Some(c) = p.chat.as_mut() {
                        c.dms.unread_by_peer.insert("grace".into(), 2);
                    }
                    Vec::new()
                })],
            },
            Scene {
                name: "dm-empty",
                data: demo,
                local: || with_peer("margaret"),
                steps: vec![],
            },
            Scene {
                name: "dm-send-error",
                data: || {
                    let f = demo();
                    f.set_dm_send_reply(Some(DmSent::Failed("slow down".into())));
                    f
                },
                local: || with_peer("grace"),
                steps: vec![
                    step(|s, w, cx| s.type_dm("one more thing", w, cx)),
                    step(|s, _, cx| s.press_dm_enter(cx)),
                ],
            },
            Scene {
                name: "dm-new",
                data: demo,
                local: opted_in,
                steps: vec![
                    page(|p| {
                        p.open_new_dm();
                        Vec::new()
                    }),
                    step(|s, w, cx| s.type_new_dm("Linus", "Note to self", w, cx)),
                    page(CommunityPage::submit_new_dm),
                ],
            },
            Scene {
                name: "hydrating",
                data: || {
                    let f = demo();
                    f.hold_prefs(true);
                    f
                },
                local: Local::default,
                steps: vec![],
            },
            Scene {
                name: "consent",
                data: demo,
                local: Local::default,
                steps: vec![],
            },
            Scene {
                name: "opted-out",
                data: demo,
                local: || Local {
                    consent: Some(Consent::No),
                    ..Local::default()
                },
                steps: vec![],
            },
            Scene {
                name: "not-configured",
                data: || FixtureCommunityData::empty(""),
                local: opted_in,
                steps: vec![],
            },
            Scene {
                name: "chat",
                data: demo,
                local: opted_in,
                steps: vec![step(|s, w, cx| {
                    s.type_message("Thanks all, see you", w, cx)
                })],
            },
            Scene {
                name: "admin",
                data: || {
                    let f = admin();
                    f.set_prefs(Some(Prefs {
                        consent: Some(Consent::Yes),
                        nick: Some("linus".into()),
                    }));
                    f
                },
                local: opted_in,
                steps: vec![],
            },
            Scene {
                name: "offline",
                data: demo,
                local: opted_in,
                steps: vec![],
            },
            Scene {
                name: "nickname",
                data: demo,
                local: || Local {
                    consent: Some(Consent::Yes),
                    ..Local::default()
                },
                steps: vec![
                    step(|s, w, cx| s.type_nick("ada lovelace!", w, cx)),
                    page(CommunityPage::submit_nick),
                ],
            },
            Scene {
                name: "send-error",
                data: || {
                    let f = demo();
                    f.set_send_error(Some("rate limited"));
                    f
                },
                local: opted_in,
                steps: vec![
                    step(|s, w, cx| s.type_message("hello again", w, cx)),
                    step(|s, _, cx| s.press_enter(cx)),
                ],
            },
            Scene {
                name: "empty-room",
                data: || {
                    let f = demo();
                    f.set_messages(Vec::new());
                    f
                },
                local: opted_in,
                steps: vec![],
            },
            Scene {
                name: "notifications",
                data: demo,
                local: opted_in,
                steps: vec![step(|s, _, cx| {
                    s.set_badges(
                        Badges {
                            enabled: true,
                            unread_by_room: [("help".to_owned(), 3), ("showcase".to_owned(), 128)]
                                .into_iter()
                                .collect(),
                            unread_by_peer: [("grace".to_owned(), 2)].into_iter().collect(),
                        },
                        cx,
                    )
                })],
            },
            // U22k: the keyboard focus on a message's Pin, a button that
            // otherwise shows only while the pointer is over its row.
            Scene {
                name: FOCUS_SCENE,
                data: || {
                    let f = admin();
                    f.set_prefs(Some(Prefs {
                        consent: Some(Consent::Yes),
                        nick: Some("linus".into()),
                    }));
                    f
                },
                local: opted_in,
                steps: vec![],
            },
            Scene {
                name: "rooms-error",
                data: || {
                    let f = demo();
                    f.set_rooms(Err("HTTP 502".into()));
                    f.set_offline(true);
                    f
                },
                local: opted_in,
                steps: vec![],
            },
            // U22k5c: the picker as it opens, its field focused (`autoFocus`).
            Scene {
                name: "nickname-open",
                data: demo,
                local: || Local {
                    consent: Some(Consent::Yes),
                    ..Local::default()
                },
                steps: vec![],
            },
            // U16b1: each `title` as a tooltip (see `TOOLTIPS`).
            Scene {
                name: "tooltip-change",
                data: demo,
                local: opted_in,
                steps: vec![],
            },
            Scene {
                name: "tooltip-admin",
                data: admin,
                local: opted_in,
                steps: vec![],
            },
            Scene {
                name: "tooltip-dm-new",
                data: demo,
                local: opted_in,
                steps: vec![],
            },
            Scene {
                name: "tooltip-new-dm-close",
                data: demo,
                local: opted_in,
                steps: vec![page(|p| {
                    p.open_new_dm();
                    Vec::new()
                })],
            },
            Scene {
                name: "tooltip-dm-back",
                data: demo,
                local: || with_peer("grace"),
                steps: vec![],
            },
            // U16b1a.
            Scene {
                name: "tooltip-room",
                data: demo,
                local: opted_in,
                steps: vec![],
            },
            Scene {
                name: "tooltip-send",
                data: demo,
                local: opted_in,
                steps: vec![],
            },
            Scene {
                name: "tooltip-ban",
                data: admin,
                local: opted_in,
                steps: vec![],
            },
            Scene {
                name: "tooltip-member",
                data: admin,
                local: opted_in,
                steps: vec![],
            },
            // U22k5c1: see `FOCUSED`.
            Scene {
                name: "dm-thread-focused",
                data: demo,
                local: || with_peer("grace"),
                steps: vec![step(|s, w, cx| s.type_dm("Bringing coffee", w, cx))],
            },
        ]
    }

    /// The tooltip scenes (U16b1, U16b1a): the control the pointer rests
    /// on.
    const TOOLTIPS: [(&str, &str); 9] = [
        ("tooltip-change", "community-nick-change"),
        ("tooltip-admin", "community-admin-toggle"),
        ("tooltip-dm-new", "community-dm-new"),
        ("tooltip-new-dm-close", "community-new-dm-close"),
        ("tooltip-dm-back", "community-dm-back"),
        ("tooltip-room", "community-room-help"),
        ("tooltip-send", "community-send"),
        ("tooltip-ban", "community-ban-m1"),
        ("tooltip-member", "community-member-grace"),
    ];

    /// The scenes shot with a text field clicked into (U22k5c1): the
    /// field's name (its placeholder).
    const FOCUSED: [(&str, &str); 1] = [("dm-thread-focused", "Message @grace\u{2026}")];

    /// A click into the text field named `name` (found through
    /// claudius-a11y's probe), as the pointer sends it.
    fn click_field(
        cx: &mut HeadlessAppContext,
        handle: AnyWindowHandle,
        name: &str,
    ) -> anyhow::Result<()> {
        let at = cx
            .update_window(handle, |_, window, _| {
                claudius_a11y::probe::field(window, name).map(|f| f.bounds)
            })?
            .ok_or_else(|| anyhow::anyhow!("no field {name:?} was drawn"))?
            .center();
        cx.update_window(handle, |_, window, cx| {
            window.dispatch_event(
                PlatformInput::MouseDown(MouseDownEvent {
                    button: MouseButton::Left,
                    position: at,
                    modifiers: Modifiers::none(),
                    click_count: 1,
                    first_mouse: false,
                }),
                cx,
            );
            window.dispatch_event(
                PlatformInput::MouseUp(MouseUpEvent {
                    button: MouseButton::Left,
                    position: at,
                    modifiers: Modifiers::none(),
                    click_count: 1,
                }),
                cx,
            );
        })?;
        draw(cx, handle)
    }

    /// Rests the pointer on the control with this id (found through
    /// claudius-a11y's probe) past GPUI's tooltip delay (500 ms) and its
    /// fade-in.
    fn hover(cx: &mut HeadlessAppContext, handle: AnyWindowHandle, id: &str) -> anyhow::Result<()> {
        let at = cx
            .update_window(handle, |_, window, _| {
                claudius_a11y::probe::find(window, id).and_then(|s| s.bounds)
            })?
            .ok_or_else(|| anyhow::anyhow!("{id} wasn't drawn"))?
            .center();
        cx.update_window(handle, |_, window, cx| {
            window.dispatch_event(
                PlatformInput::MouseMove(MouseMoveEvent {
                    position: at,
                    pressed_button: None,
                    modifiers: Modifiers::none(),
                }),
                cx,
            );
        })?;
        draw(cx, handle)?;
        cx.advance_clock(Duration::from_millis(600));
        draw(cx, handle)?;
        cx.advance_clock(Duration::from_millis(300));
        draw(cx, handle)
    }

    /// The scene shot with the keyboard focus on a control (U22k).
    const FOCUS_SCENE: &str = "focus-pin";
    /// The admin's Tab stops up to the first message's Pin: 3 rooms, the DM
    /// "+", 2 conversations, "Disconnect", "change", the bell, the shield,
    /// the message's nickname, its Pin.
    const FOCUS_TABS: usize = 12;

    /// A key's press and release, as the keyboard sends them (so a focus it
    /// moves is a keyboard focus, and draws its ring).
    fn press(
        cx: &mut HeadlessAppContext,
        handle: AnyWindowHandle,
        key: &'static str,
    ) -> anyhow::Result<()> {
        let keystroke = Keystroke::parse(key)?;
        cx.update_window(handle, |_, window, cx| {
            window.dispatch_event(
                PlatformInput::KeyDown(KeyDownEvent {
                    keystroke: keystroke.clone(),
                    is_held: false,
                    prefer_character_input: false,
                }),
                cx,
            );
            window.dispatch_event(PlatformInput::KeyUp(KeyUpEvent { keystroke }), cx);
        })?;
        draw(cx, handle)
    }

    fn draw(cx: &mut HeadlessAppContext, handle: AnyWindowHandle) -> anyhow::Result<()> {
        for _ in 0..4 {
            cx.run_until_parked();
            cx.update_window(handle, |_, window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            })?;
        }
        cx.run_until_parked();
        Ok(())
    }

    fn shoot(theme: ThemeName, scene: &Scene, out: &Path) -> anyhow::Result<PathBuf> {
        let mut cx = HeadlessAppContext::with_platform(
            Arc::new(AppleTextSystem::new()),
            Arc::new(IconAssets),
            || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
        );
        cx.update(|cx| {
            gpui_kit::init(cx);
            claudius_gpui_theme::init(theme, cx);
            // The spinner at its start: the same shot each run.
            cx.set_reduce_motion(scene.name == "hydrating");
        });
        let fixture = (scene.data)();
        let data: Arc<dyn CommunityData> = Arc::new(fixture.clone());
        let local = (scene.local)();
        let (handle, screen): (AnyWindowHandle, Entity<CommunityScreen>) = cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds {
                        origin: Default::default(),
                        size: size(px(1100.), px(700.)),
                    })),
                    focus: false,
                    show: false,
                    ..Default::default()
                },
                cx,
                |_window, cx| cx.new(|cx| CommunityScreen::new(data, local, cx)),
            )
        })?;
        cx.update(|cx| {
            screen.update(cx, |s, cx| {
                s.set_clock(now, FixedOffset::east_opt(0));
                s.sync(true, theme, cx)
            })
        });
        draw(&mut cx, handle)?;
        if scene.name == "admin" {
            fixture.push_frame(
                "general",
                json!({"type": "message_pinned", "roomSlug": "general", "id": "m2"}),
            );
            draw(&mut cx, handle)?;
        }
        if scene.name == "offline" {
            fixture.push_frame(
                "general",
                json!({"type": "community_state", "enabled": false, "reason": "maintenance window"}),
            );
            draw(&mut cx, handle)?;
        }
        for f in &scene.steps {
            cx.update_window(handle, |_, window, cx| {
                screen.update(cx, |s, cx| f(s, window, cx))
            })?;
            draw(&mut cx, handle)?;
        }
        if scene.name == FOCUS_SCENE {
            // From nothing focused (the message box has the focus on
            // arrival, U22k5b). gpui-kit binds Tab below a focused element:
            // the first step is what its Tab runs.
            cx.update_window(handle, |_, window, cx| {
                window.blur(cx);
                window.focus_next(cx)
            })?;
            draw(&mut cx, handle)?;
            for _ in 1..FOCUS_TABS {
                press(&mut cx, handle, "tab")?;
            }
        }
        if let Some((_, field)) = FOCUSED.iter().find(|(name, _)| *name == scene.name) {
            click_field(&mut cx, handle, field)?;
        }
        if let Some((_, id)) = TOOLTIPS.iter().find(|(name, _)| *name == scene.name) {
            hover(&mut cx, handle, id)?;
        }
        let image = cx.capture_screenshot(handle)?;
        let path = out.join(format!("{}-community-{}.png", theme.id(), scene.name));
        image.save(&path)?;
        Ok(path)
    }

    pub fn run() -> anyhow::Result<()> {
        let out = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("usage: community_shots <out-dir>"))?;
        std::fs::create_dir_all(&out)?;
        // The tooltip scenes find their control through the probe; it draws
        // nothing.
        claudius_a11y::probe::enable();
        let only = std::env::args().nth(2);
        for theme in [ThemeName::Light, ThemeName::Dark] {
            for scene in scenes()
                .into_iter()
                .filter(|s| only.as_deref().is_none_or(|o| o == s.name))
            {
                let path = shoot(theme, &scene, &out)?;
                println!("{}", path.display());
            }
        }
        Ok(())
    }
}
