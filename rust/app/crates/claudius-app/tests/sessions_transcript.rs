//! U11c: the one-session page (`components/sessions/TranscriptViewer.tsx`)
//! draws its texts with the chat's markdown: a prompt and a reply get the
//! chat's pre-passes (the viewer and the chat render one `Markdown`), parse
//! into the state a chat `TranscriptView` parses for the same text, fold
//! past 4 KB as the chat's, and the compaction divider shows the chat's
//! summary with its tool chips. Thinking and tool calls stay the viewer's
//! closed `<details>` (it renders no `ToolCall` card); the rows are a
//! virtualized list. Then the page's raw view, reload and rewind still work.
//! The GPUI tests run in the shell's headless window over the fixture
//! (CoreText: macOS).

use std::sync::Arc;

use claudius_app::sessions::transcript::{
    COMPACT_SUMMARY_PREFIX, Prose, Shown, fold, prompt_prose, reply_prose, summary_parts,
};
use claudius_chat::fixture::{DEMO_START_MS, replay};
use claudius_chat::rows::{
    AssistantBlock, FOLD_BYTES, Fold, Row as ChatRow, UserSegment, ViewOptions, rows as chat_rows,
};
use claudius_chat::script;

/// The chat's prepared texts for one exchange: the prompt's markdown
/// segment and the reply's text block (`text`, `too_deep`, and the fold).
/// A prepared text as the chat's rows hold it: the text, `too_deep`, the
/// fold.
type ChatText = (Arc<str>, bool, Fold);

fn chat_texts(prompt: &str, reply: &str) -> (ChatText, ChatText) {
    let state = replay("s", &script::turn("s", DEMO_START_MS, prompt, reply));
    let t = chat_rows(&state, &ViewOptions::default());
    let user = t
        .rows
        .iter()
        .find_map(|r| match r {
            ChatRow::User(u) => u.body.iter().find_map(|s| match s {
                UserSegment::Markdown {
                    text,
                    fold,
                    too_deep,
                } => Some((text.clone(), *too_deep, fold.clone())),
                _ => None,
            }),
            _ => None,
        })
        .expect("the prompt's markdown");
    let assistant = t
        .rows
        .iter()
        .find_map(|r| match r {
            ChatRow::Assistant(m) => m.blocks.iter().find_map(|b| match b {
                AssistantBlock::Text {
                    text,
                    fold,
                    too_deep,
                    ..
                } => Some((text.clone(), *too_deep, fold.clone())),
                _ => None,
            }),
            _ => None,
        })
        .expect("the reply's text");
    (user, assistant)
}

/// Nested `> ` past the depth cap (64).
fn too_deep() -> String {
    format!("{}x", "> ".repeat(70))
}

const SAMPLES: &[&str] = &[
    "plain words",
    "Can you refactor this?\n\n```ts\nfunction add(a, b) {\n  return a + b;\n}\n```\n\n- add **types**\n- rename to `sum`\nand keep 2*3*4 as typed",
    "src/**/*.ts and **bold** and *now*.",
    "costs $5 and $10, and \\(x^2\\) and $$y$$",
    "a lone \\ backslash, a C:\\path, and an end \\\\",
    r#"use "\" here, (\) [\] {\} and C:\Users\me\.claude"#,
    "line one\nline two\n\n> a quote\n> two",
    "1. one\n2. two\n   - nested *em*",
    "| a | b |\n|---|---|\n| 1 | 2 |",
    "```math\nx^2\n```",
];

/// `TranscriptViewer.tsx:173` (`<Markdown breaks literalAsterisks>`) and
/// `:203` (`<Markdown math>`) are `UserMessage.tsx:317` and
/// `AssistantMessage.tsx:146`'s: each text reaches the renderer exactly as
/// claudius-chat's rows hand the chat's to it.
#[test]
fn prompt_and_reply_texts_are_the_chats() {
    let deep = too_deep();
    let long = "A line of the log that goes on for a while, to make it long.\n".repeat(90);
    let deep_long = format!("{deep}\n```\n{long}");
    let samples = SAMPLES
        .iter()
        .copied()
        .chain([deep.as_str(), long.as_str(), deep_long.as_str()]);
    for text in samples {
        let ((u_text, u_deep, u_fold), (a_text, a_deep, a_fold)) = chat_texts(text, text);
        let p = prompt_prose(text);
        assert_eq!(
            (&*p.text, p.too_deep),
            (&*u_text, u_deep),
            "prompt {text:?}"
        );
        let r = reply_prose(text);
        assert_eq!((&*r.text, r.too_deep), (&*a_text, a_deep), "reply {text:?}");
        // The fold too (the chat's are unclicked: folded or whole).
        let same = |shown: Shown, chat: &Fold| match (shown, chat) {
            (Shown::Whole, Fold::Whole) => true,
            (
                Shown::Folded { text, hidden_bytes },
                Fold::Folded {
                    shown,
                    hidden_bytes: h,
                },
            ) => text == *shown && hidden_bytes == *h,
            _ => false,
        };
        assert!(same(fold(&p, false), &u_fold), "prompt fold {text:?}");
        assert!(same(fold(&r, false), &a_fold), "reply fold {text:?}");
    }
}

/// `TranscriptViewer.tsx:173`: a prompt keeps literal asterisks
/// (`keepLiteralAsterisks`), soft breaks become hard (`remark-breaks`) and
/// `$` is text (no `math`).
#[test]
fn a_prompt_keeps_literal_asterisks_hard_breaks_and_dollars() {
    assert_eq!(
        prompt_prose("keep 2*3*4\nas typed, $5"),
        Prose {
            text: "keep 2\\*3\\*4\\\nas typed, \\$5".into(),
            too_deep: false,
        }
    );
    assert_eq!(&*prompt_prose("**bold**").text, "**bold**");
}

/// `TranscriptViewer.tsx:203`: a reply's text is `<Markdown math>`:
/// `\(…\)` becomes math, a price stays text, and asterisks are markdown's
/// (no literal pass: `2*3*4` italicizes the 3, as the TS).
#[test]
fn a_reply_gets_the_math_pass_and_no_literal_asterisks() {
    let p = reply_prose("2*3*4 costs $5 and $10: \\(x^2\\)");
    assert!(!p.too_deep);
    // A price stays text (gpui-base flattens a formula no plugin claims).
    assert!(p.text.starts_with("2*3*4 costs $5 and $10"), "{:?}", p.text);
    assert!(p.text.contains("$$x^2$$"), "{:?}", p.text);
}

/// `Markdown.tsx:512-519`: past the nesting cap the raw text shows plain
/// (with the note), for a prompt and a reply alike.
#[test]
fn a_text_nested_too_deep_shows_raw() {
    let deep = too_deep();
    for p in [prompt_prose(&deep), reply_prose(&deep)] {
        assert!(p.too_deep);
        assert_eq!(&*p.text, deep.as_str());
    }
    assert!(!prompt_prose(&format!("{}x", "> ".repeat(10))).too_deep);
}

/// The chat's native fold (U00a): past `FOLD_BYTES` a text shows its head
/// (an open fence closed again) and "Show more (N KB)" until clicked; a
/// plain (too deep) text cuts raw.
#[test]
fn a_text_past_the_fold_size_folds_until_opened() {
    let short = reply_prose("short");
    assert_eq!(fold(&short, false), Shown::Whole);
    assert_eq!(fold(&short, true), Shown::Whole);
    let fence = format!("```\n{}```\n", "let x = 1;\n".repeat(600));
    let long = reply_prose(&fence);
    assert!(long.text.len() > FOLD_BYTES);
    let Shown::Folded { text, hidden_bytes } = fold(&long, false) else {
        panic!("folded")
    };
    assert!(text.len() <= FOLD_BYTES + 4, "{}", text.len());
    assert!(text.ends_with("\n```"), "the fence is closed again");
    assert_eq!(hidden_bytes, long.text.len() - (text.len() - 4));
    assert_eq!(fold(&long, true), Shown::Expanded);
    // A plain text's head is the raw cut: the fence it leaves open stays
    // open.
    let deep = format!("{}\n```\n{}", too_deep(), "raw line\n".repeat(800));
    let plain = prompt_prose(&deep);
    assert!(plain.too_deep);
    let Shown::Folded { text, hidden_bytes } = fold(&plain, false) else {
        panic!("folded")
    };
    assert_eq!(text.len() + hidden_bytes, plain.text.len());
    assert!(plain.text.starts_with(&*text) && !text.ends_with("```"));
}

/// `Markdown.tsx:521` (`preserveLoneBackslashes`, `lone-backslash.ts`
/// 161-164) runs on a prompt and a reply alike: a lone backslash between
/// quotes or brackets, and a Windows separator before a dot folder, show
/// as typed.
#[test]
fn a_lone_backslash_shows_as_typed() {
    for prose in [prompt_prose, reply_prose] {
        let quoted = prose(r#"use "\" here"#);
        assert!(quoted.text.contains(r#""\\""#), "{:?}", quoted.text);
        let path = prose(r"see C:\Users\me\.claude");
        assert!(path.text.contains(r"me\\.claude"), "{:?}", path.text);
    }
}

/// `SystemPill.tsx:383` (`splitCompactSummaryTools`) and `:432-449`: the
/// open summary shows the engine's tools as chips, de-duplicated, and the
/// rest as its text.
#[test]
fn the_open_summary_splits_out_its_tools() {
    let parts = summary_parts(&format!(
        "<tools-used-before-summary>Edit, Bash, Edit</tools-used-before-summary>\n{COMPACT_SUMMARY_PREFIX}."
    ));
    assert_eq!(parts.tools, ["Edit", "Bash"]);
    assert_eq!(parts.body, format!("{COMPACT_SUMMARY_PREFIX}."));
    let plain = summary_parts("no tags");
    assert!(plain.tools.is_empty());
    assert_eq!(plain.body, "no tags");
}

/// The page's markdown style is the chat's (`claudius_chat::markdown::md_style`):
/// the code block on Shiki's github-dark-default background and text at
/// `0.86em` on every palette, the inline code on `--panel-2`, dark-mode
/// highlighting only on a dark theme.
#[test]
fn the_markdown_style_is_the_chats() {
    use claudius_chat::markdown::md_style;
    use claudius_gpui_theme::{ThemeName, code, density, hsla};
    use claudius_theme::{Theme, color};
    let fill = |hex: &str| Some(gpui::Fill::from(hsla(color::parse(hex).unwrap())));
    for theme in [ThemeName::Dark, ThemeName::Light] {
        let s = md_style(theme, 14.);
        assert_eq!(s.is_dark, theme.is_dark());
        assert_eq!(
            s.inline_code.background_color,
            Some(hsla(Theme::of(theme).palette.panel_2))
        );
        assert_eq!(s.code_block.background, fill(code::CODE_BLOCK_BACKGROUND));
        assert_eq!(
            s.code_block.text.color,
            Some(hsla(color::parse(code::FOREGROUND).unwrap()))
        );
        assert_eq!(
            s.code_block.text.font_size,
            Some(gpui::px(14. * density::CODE_EM as f32).into())
        );
        assert_eq!(
            s.code_block.border_color,
            Some(hsla(Theme::of(theme).palette.border))
        );
    }
}

#[cfg(target_os = "macos")]
mod screen {
    use std::sync::Arc;

    use claudius_a11y::{Role, probe};
    use claudius_app::data::ShellData;
    use claudius_app::fixture::FixtureShellData;
    use claudius_app::route::{Route, WorkspacePage};
    use claudius_app::sessions::data::{SessionsChange, SessionsData, SessionsRequest};
    use claudius_app::sessions::fixture::FixtureSessionsData;
    use claudius_app::sessions::view::SessionsScreen;
    use claudius_app::shell::{Appearance, Shell};
    use claudius_chat::TranscriptView;
    use claudius_chat::fixture::{DEMO_START_MS, FixtureTranscripts};
    use claudius_chat::markdown::CAPACITY;
    use claudius_chat::rows::{AssistantBlock, Row as ChatRow};
    use claudius_chat::script;
    use claudius_gpui_theme::ThemeName;
    use gpui::{
        AppContext as _, Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext,
        WindowOptions, px, size,
    };
    use gpui_apple::AppleTextSystem;
    use gpui_kit::component::text::TextViewState;
    use serde_json::{Value, json};

    const W1: &str = "wks_3f2a9c81d0e4";
    const W2: &str = "wks_7b41e05c92aa";
    const ROOT: &str = "/Users/demo/src/claudius";
    const RICH: &str = "3e9a7c41-0b2d-4e8f-8c6a-1d2e3f405162";
    /// The fixture's id for its first fork.
    const FORKED: &str = "f0f0f0f0-0000-4000-8000-000000000001";
    const MARKDOWN: &str = include_str!("fixtures/session_markdown.json");

    struct Ui {
        shell: Entity<Shell>,
        screen: Entity<SessionsScreen>,
        data: Arc<FixtureSessionsData>,
        cx: VisualTestContext,
    }

    fn app(theme: ThemeName) -> TestAppContext {
        let cx = TestAppContext::build_with_text_system(
            TestDispatcher::new(0),
            None,
            Arc::new(AppleTextSystem::new()),
        );
        cx.update(|cx| claudius_app::init(theme, cx));
        cx
    }

    /// The bundled fixture with the rich session's transcript replaced.
    fn data_with(transcript: Value) -> Arc<FixtureSessionsData> {
        let mut f = FixtureSessionsData::builtin().snapshot();
        f.transcripts.insert(RICH.into(), transcript);
        Arc::new(FixtureSessionsData::new(f))
    }

    fn markdown_data() -> Arc<FixtureSessionsData> {
        data_with(serde_json::from_str(MARKDOWN).unwrap())
    }

    /// The shell on the rich session's page, over `data`.
    fn open(app: &mut TestAppContext, theme: ThemeName, data: Arc<FixtureSessionsData>) -> Ui {
        open_tall(app, theme, data, 900.)
    }

    /// [`open`] in a window `height` px tall.
    fn open_tall(
        app: &mut TestAppContext,
        theme: ThemeName,
        data: Arc<FixtureSessionsData>,
        height: f32,
    ) -> Ui {
        let sessions: Arc<dyn SessionsData> = data.clone();
        let shell_data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
        let (handle, shell) = app
            .update(|cx| {
                gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                    cx.new(|cx| {
                        Shell::new(shell_data, Appearance::Fixed(theme), window, cx)
                            .with_sessions(sessions, window, cx)
                    })
                })
            })
            .unwrap();
        let mut cx = VisualTestContext::from_window(handle, app);
        cx.simulate_resize(size(px(1440.), px(height)));
        let screen = cx.read(|cx| shell.read(cx).sessions_screen().cloned().unwrap());
        let now = data.now();
        cx.update(|_, cx| screen.update(cx, |s, cx| s.set_clock(now, cx)));
        let mut ui = Ui {
            shell,
            screen,
            data,
            cx,
        };
        ui.settle();
        ui.open_url(&format!(
            "/{W1}/sessions/{RICH}?dir=%2FUsers%2Fdemo%2Fsrc%2Fclaudius"
        ));
        assert!(ui.drawn("session-transcript"));
        ui.data.clear_requests();
        ui
    }

    impl Ui {
        fn settle(&mut self) {
            for _ in 0..3 {
                self.cx.run_until_parked();
                self.cx.update(|window, cx| {
                    window.refresh();
                    window.draw(cx).clear(cx);
                });
            }
            self.cx.run_until_parked();
        }

        fn open_url(&mut self, url: &str) {
            let shell = self.shell.clone();
            self.cx
                .update(|_, cx| shell.update(cx, |s, cx| s.open_url(url, cx)));
            self.settle();
        }

        fn drawn(&mut self, selector: &str) -> bool {
            let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
            self.cx.debug_bounds(s).is_some()
        }

        /// A wheel scroll of `dy` px at `at`.
        fn wheel(&mut self, at: gpui::Point<gpui::Pixels>, dy: f32) {
            self.cx.simulate_event(gpui::ScrollEvent {
                position: at,
                delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(dy))),
                modifiers: Modifiers::default(),
                touch_phase: gpui::TouchPhase::Moved,
                source: gpui::ScrollSource::Pointer,
            });
            self.settle();
        }

        /// A left-button drag, drawn between the moves.
        fn drag(&mut self, from: gpui::Point<gpui::Pixels>, to: gpui::Point<gpui::Pixels>) {
            use gpui::MouseButton;
            let draw = |cx: &mut VisualTestContext| {
                cx.update(|window, cx| {
                    let _ = window.draw(cx);
                })
            };
            self.cx
                .simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
            draw(&mut self.cx);
            for k in 1..=4 {
                let at = from + (to - from) * (k as f32 / 4.);
                self.cx
                    .simulate_mouse_move(at, Some(MouseButton::Left), Modifiers::none());
                draw(&mut self.cx);
            }
            self.cx
                .simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
            self.settle();
            draw(&mut self.cx);
        }

        fn bounds(&mut self, selector: &str) -> gpui::Bounds<gpui::Pixels> {
            let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
            self.cx
                .debug_bounds(s)
                .unwrap_or_else(|| panic!("{selector} isn't on screen"))
        }

        fn height(&mut self, selector: &str) -> gpui::Pixels {
            let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
            self.cx
                .debug_bounds(s)
                .unwrap_or_else(|| panic!("{selector} isn't on screen"))
                .size
                .height
        }

        fn click(&mut self, selector: &str) {
            let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
            let b = self
                .cx
                .debug_bounds(s)
                .unwrap_or_else(|| panic!("{selector} isn't on screen"));
            self.cx.simulate_click(b.center(), Modifiers::none());
            self.settle();
        }

        fn screen<T>(&mut self, f: impl FnOnce(&SessionsScreen) -> T) -> T {
            let screen = self.screen.clone();
            self.cx.read(|cx| f(screen.read(cx)))
        }

        fn state(&mut self, key: &str) -> Option<Entity<TextViewState>> {
            self.screen(|s| s.markdown_state(key))
        }

        /// What block `key`'s parsed state renders, and the text it parsed.
        fn rendered(&mut self, key: &str) -> (String, String) {
            let state = self
                .state(key)
                .unwrap_or_else(|| panic!("{key} has a state"));
            self.cx.read(|cx| {
                let r = state.read(cx).rendered_text();
                (r.as_str().to_owned(), r.source().to_owned())
            })
        }
    }

    /// What a chat `TranscriptView` parses for `reply` (after `prompt`):
    /// the reply state's rendered text and source.
    fn chat_rendered(app: &mut TestAppContext, prompt: &str, reply: &str) -> (String, String) {
        let src = Arc::new(FixtureTranscripts::new());
        src.insert("s", &script::turn("s", DEMO_START_MS, prompt, reply));
        let source: Arc<dyn claudius_chat::TranscriptSource> = src;
        let (view, cx) =
            app.add_window_view(|_, cx| TranscriptView::new(source, "s", ThemeName::Dark, cx));
        cx.simulate_resize(size(px(1200.), px(2000.)));
        for _ in 0..3 {
            cx.run_until_parked();
            cx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
        }
        cx.update(|_, cx| {
            let v = view.read(cx);
            let (uuid, index) = v
                .transcript()
                .rows
                .iter()
                .find_map(|r| match r {
                    ChatRow::Assistant(m) => m.blocks.iter().find_map(|b| match b {
                        AssistantBlock::Text { index, .. } => Some((m.uuid.clone(), *index)),
                        _ => None,
                    }),
                    _ => None,
                })
                .expect("the reply's text");
            let state = v.markdown_state(&uuid, index).expect("a chat state");
            let r = state.read(cx).rendered_text();
            (r.as_str().to_owned(), r.source().to_owned())
        })
    }

    /// What a fresh state parses for `text` (as the chat's prompt bubble,
    /// which `TranscriptView` doesn't expose: its text is the rows').
    fn fresh_rendered(cx: &mut VisualTestContext, text: &str) -> (String, String) {
        let state = cx.update(|_, cx| cx.new(|cx| TextViewState::markdown(text, cx)));
        cx.run_until_parked();
        cx.read(|cx| {
            let r = state.read(cx).rendered_text();
            (r.as_str().to_owned(), r.source().to_owned())
        })
    }

    fn prompt_text(v: &Value, i: usize) -> String {
        let c = &v["messages"][i]["message"]["content"];
        c.as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| c[0]["text"].as_str().unwrap().to_owned())
    }

    /// `TranscriptViewer.tsx:173` / `:203`: the prompt's and the reply's
    /// markdown parse into what the chat's own `TranscriptView` parses for
    /// the same texts (the same component in the TS): the code fences are
    /// code blocks, the heading and the list are formatted.
    #[test]
    fn the_page_draws_markdown_and_code_as_the_chat_does() {
        let mut app = app(ThemeName::Dark);
        let mut ui = open_tall(&mut app, ThemeName::Dark, markdown_data(), 2400.);
        for sel in [
            "transcript-user-0",
            "transcript-assistant-1",
            "transcript-text-1-1",
            "transcript-compaction-2",
            "transcript-user-3",
            "transcript-text-4-0",
            "transcript-rewind-0",
        ] {
            assert!(ui.drawn(sel), "{sel}");
        }
        let (prompt, prompt_src) = ui.rendered("u:0");
        assert!(prompt.contains("function add(a, b) {"), "{prompt}");
        assert!(prompt.contains("2*3*4"), "{prompt}");
        assert!(
            !prompt.contains("```") && !prompt.contains("**types**"),
            "{prompt}"
        );
        let (reply, reply_src) = ui.rendered("t:1:1");
        assert!(reply.contains("function sum(a: number, b: number): number {"));
        assert!(
            reply.contains("What changed") && !reply.contains("## "),
            "{reply}"
        );
        assert!(ui.state("u:3").is_some() && ui.state("t:4:0").is_some());
        // The chat parses the same texts the same way.
        let fixture: Value = serde_json::from_str(MARKDOWN).unwrap();
        let reply_text = fixture["messages"][1]["message"]["content"][1]["text"]
            .as_str()
            .unwrap()
            .to_owned();
        let prompt_raw = prompt_text(&fixture, 0);
        let chat_reply = chat_rendered(&mut app, &prompt_raw, &reply_text);
        assert_eq!((reply, reply_src), chat_reply);
        let ((chat_prompt_text, ..), _) = super::chat_texts(&prompt_raw, &reply_text);
        let chat_prompt = fresh_rendered(&mut ui.cx, &chat_prompt_text);
        assert_eq!((prompt, prompt_src), chat_prompt);
        // The texts are selectable, as the chat's: a drag along the last
        // reply's first line copies it.
        let b = ui.bounds("transcript-text-4-0");
        let y = b.origin.y + px(12.);
        ui.drag(
            gpui::point(b.origin.x + px(1.), y),
            gpui::point(b.origin.x + px(400.), y),
        );
        let got = ui.cx.update(gpui_kit::base::TextSelection::selected_text);
        assert!(got.starts_with("All 12 tests pass"), "{got:?}");
        // `space-y-6 px-4 py-6`: 24 px above the first row, between rows.
        let list = ui.bounds("session-transcript");
        let (u0, a1) = (
            ui.bounds("transcript-user-0"),
            ui.bounds("transcript-assistant-1"),
        );
        assert_eq!(u0.origin.y - list.origin.y, px(24.));
        assert_eq!(a1.origin.y - (u0.origin.y + u0.size.height), px(24.));
        // `text-sm`: a one-line prompt's bubble is its line at 14 px, `px-4`
        // and the border wide.
        let bubble = ui.bounds("transcript-bubble-3");
        let line = ui.cx.update(|window, _| {
            let font = window.text_style().font();
            let run = gpui::TextRun {
                len: "Now run the tests.".len(),
                font,
                color: gpui::black(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            window
                .text_system()
                .layout_line("Now run the tests.", px(14.), &[run], None)
                .width
        });
        let extra = bubble.size.width - line;
        assert!(extra > px(33.) && extra < px(35.), "{extra:?}");
        // `mx-auto w-full max-w-4xl`: the column is 896 px wide, centred
        // in the page.
        assert_eq!(a1.size.width, px(896.), "{a1:?} in {list:?}");
        let (left, right) = (
            a1.origin.x - list.origin.x,
            list.origin.x + list.size.width - (a1.origin.x + a1.size.width),
        );
        assert!((left - right).abs() < px(1.), "{left:?} {right:?}");
    }

    /// `Markdown.tsx:512-519`: a text nested past the cap shows plain with
    /// the note; a prompt with no text is an empty bubble (with its rewind,
    /// `TranscriptViewer.tsx:158`).
    #[test]
    fn a_text_too_deep_shows_plain_and_an_empty_prompt_no_markdown() {
        let mut app = app(ThemeName::Dark);
        let deep = format!("{}deep", "> ".repeat(70));
        let data = data_with(json!({"messages": [
            {"type": "user", "uuid": "u-0", "message": {"role": "user", "content": [{"type": "image"}]}},
            {"type": "assistant", "uuid": "a-0", "message": {"role": "assistant",
             "content": [{"type": "text", "text": deep}]}},
        ]}));
        let mut ui = open(&mut app, ThemeName::Dark, data);
        assert!(ui.drawn("markdown-plain-fallback"));
        assert!(ui.state("t:1:0").is_none() && ui.state("u:0").is_none());
        assert!(ui.drawn("transcript-rewind-0"));
        // The empty bubble: the rewind line in `py-2` and the border.
        let bubble = ui.height("transcript-bubble-0");
        assert_eq!(bubble, px(8. + 8. + 14. + 8. + 2.));
    }

    /// The page's data: a prompt, then a reply `text`.
    fn reply_data(text: &str) -> Arc<FixtureSessionsData> {
        data_with(json!({"messages": [
            {"type": "user", "uuid": "u-0", "message": {"role": "user", "content": "Steps?"}},
            {"type": "assistant", "uuid": "a-0", "message": {"role": "assistant",
             "content": [{"type": "text", "text": text}]}},
        ]}))
    }

    /// I45: a reply markdown-rs panics on (with PR #267, I45a: a link
    /// definition before an empty item and a setext underline that doesn't
    /// take) doesn't take the page down: gpui-base shows it as it is and the
    /// note `MarkdownErrorBoundary` puts under it follows.
    #[test]
    fn a_reply_the_parser_panics_on_shows_as_it_is_with_the_note() {
        let mut app = app(ThemeName::Dark);
        let mut ui = open(&mut app, ThemeName::Dark, reply_data("[a]: b\n- \na\n="));
        assert!(ui.drawn("markdown-plain-fallback"));
        let state = ui.state("t:1:0").expect("the reply's state");
        assert!(ui.cx.read(|cx| state.read(cx).parse_failed()));
        let (rendered, _) = ui.rendered("t:1:0");
        assert!(rendered.starts_with("[a]: b\n- \na\n="), "{rendered:?}");
        // The prompt before it formats.
        let prompt = ui.state("u:0").expect("the prompt's state");
        assert!(!ui.cx.read(|cx| prompt.read(cx).parse_failed()));
    }

    /// I45a: a step opening a fence, then a bullet line (markdown-rs 1.0.0
    /// panicked on it; PR #267 parses it) formats, with no note.
    #[test]
    fn a_reply_1_0_0_panicked_on_formats() {
        let mut app = app(ThemeName::Dark);
        let text = "1. Apply this:\n\n   ```diff\n- a\n+ b\n   ```";
        let mut ui = open(&mut app, ThemeName::Dark, reply_data(text));
        assert!(!ui.drawn("markdown-plain-fallback"));
        let state = ui.state("t:1:0").expect("the reply's state");
        assert!(!ui.cx.read(|cx| state.read(cx).parse_failed()));
        let (rendered, _) = ui.rendered("t:1:0");
        assert!(!rendered.contains("```"), "{rendered:?}");
    }

    /// `TranscriptViewer.tsx:206-227`: thinking and a tool call are closed
    /// `<details>` (no `ToolCall` card): the summary shows, the body (the
    /// thinking, the input's JSON) once clicked.
    #[test]
    fn thinking_and_tool_calls_open_on_click() {
        let mut app = app(ThemeName::Dark);
        let mut ui = open(&mut app, ThemeName::Dark, markdown_data());
        assert!(ui.drawn("transcript-details-1-0") && ui.drawn("transcript-details-1-2"));
        assert!(!ui.drawn("transcript-tool-input-1-2"));
        let closed = ui.height("transcript-assistant-1");
        ui.click("transcript-details-1-2");
        assert!(ui.drawn("transcript-tool-input-1-2"));
        let open = ui.height("transcript-assistant-1");
        assert!(open > closed + px(60.), "{open:?} vs {closed:?}");
        ui.click("transcript-details-1-0");
        assert!(ui.height("transcript-assistant-1") > open + px(20.));
        ui.click("transcript-details-1-2");
        ui.click("transcript-details-1-0");
        assert!(!ui.drawn("transcript-tool-input-1-2"));
        assert_eq!(ui.height("transcript-assistant-1"), closed);
    }

    /// `TranscriptViewer.tsx:221` (`max-h-60 overflow-auto`): a long tool
    /// input stops at 240 px and scrolls in its box.
    #[test]
    fn a_long_tool_input_scrolls_in_its_box() {
        probe::enable();
        let mut app = app(ThemeName::Dark);
        let input: serde_json::Map<String, Value> = (0..60)
            .map(|i| (format!("key_{i:02}"), json!(format!("value {i}"))))
            .collect();
        let data = data_with(json!({"messages": [
            {"type": "assistant", "uuid": "a-0", "message": {"role": "assistant",
             "content": [{"type": "tool_use", "id": "t1", "name": "Write", "input": input}]}},
        ]}));
        let mut ui = open(&mut app, ThemeName::Dark, data);
        ui.click("transcript-details-0-0");
        let b = ui.bounds("transcript-tool-input-0-0");
        assert_eq!(b.size.height, px(240.));
        let input = ui
            .cx
            .update(|window, _| probe::find(window, "tool-input-a-0-0"))
            .unwrap();
        assert_eq!(input.role(), Some(Role::Group));
        assert!(input.focusable());
    }

    /// `SystemPill.tsx:386-452`: the divider's summary opens with the
    /// engine's tools as chips above the summary text.
    #[test]
    fn the_compaction_summary_shows_its_tools() {
        let mut app = app(ThemeName::Light);
        let mut ui = open(&mut app, ThemeName::Light, markdown_data());
        assert!(!ui.drawn("compact-summary-body"));
        ui.click("transcript-summary-2");
        assert!(ui.drawn("compact-summary-body") && ui.drawn("compact-summary-tools"));
        ui.click("transcript-summary-2");
        assert!(!ui.drawn("compact-summary-body"));
        // A summary without the tag shows no chips.
        let mut app = super::screen::app(ThemeName::Light);
        let data = Arc::new(FixtureSessionsData::builtin());
        let mut ui = open(&mut app, ThemeName::Light, data);
        ui.click("transcript-summary-3");
        assert!(ui.drawn("compact-summary-body") && !ui.drawn("compact-summary-tools"));
    }

    fn turns(n: usize, reply: impl Fn(usize) -> String) -> Value {
        let mut messages = Vec::new();
        for i in 0..n {
            messages.push(json!({"type": "user", "uuid": format!("u-{i}"),
                "message": {"role": "user", "content": format!("Question {i}?")}}));
            messages.push(json!({"type": "assistant", "uuid": format!("a-{i}"),
                "message": {"role": "assistant", "content": [{"type": "text", "text": reply(i)}]}}));
        }
        json!({ "messages": messages })
    }

    /// GF272: `whitespace-pre`: a long line stays one line and the body
    /// scrolls sideways to its end.
    #[test]
    fn a_long_raw_line_scrolls_sideways() {
        let mut app = app(ThemeName::Dark);
        let mut ui = open(
            &mut app,
            ThemeName::Dark,
            data_with(turns(1, |_| "word ".repeat(600))),
        );
        ui.click("session-raw");
        let was = ui.bounds("session-raw-text");
        // Two lines of 16 px, and the padding.
        assert_eq!(was.size.height, px(2. * 16. + 48.));
        assert!(was.right() > px(1440.), "{was:?}");
        ui.cx.simulate_event(gpui::ScrollEvent {
            position: was.origin + gpui::point(px(100.), px(30.)),
            delta: gpui::ScrollDelta::Pixels(gpui::point(px(-100_000.), px(0.))),
            ..Default::default()
        });
        ui.settle();
        let end = ui.bounds("session-raw-text").right();
        assert!((end - px(1440.)).abs() < px(1.), "{end:?}");
    }

    #[test]
    fn only_overflowing_raw_transcripts_take_tab_and_scroll_by_arrow() {
        probe::enable();
        let mut app = app(ThemeName::Dark);
        let mut ui = open(
            &mut app,
            ThemeName::Dark,
            data_with(turns(12, |_| "OK".into())),
        );
        let body = |ui: &mut Ui| {
            ui.cx
                .update(|window, _| probe::find(window, "session-body"))
                .unwrap()
        };
        ui.click("session-raw");
        assert!(!body(&mut ui).focusable());
        ui.cx.simulate_resize(size(px(1440.), px(350.)));
        ui.settle();
        assert!(body(&mut ui).focusable());
        let before = ui.bounds("session-raw-text").top();
        // Walk backwards through the shell's Tab order until ArrowDown
        // moves the transcript itself, independent of the shell controls.
        ui.cx.update(|window, cx| window.blur(cx));
        for _ in 0..20 {
            ui.cx.update(|window, cx| window.focus_prev(cx));
            ui.settle();
            ui.cx.simulate_keystrokes("down");
            // Past the keyboard scroll's motion (U22k2d1m13).
            ui.cx
                .executor()
                .advance_clock(claudius_a11y::scroller::GLIDE);
            ui.settle();
            if ui.bounds("session-raw-text").top() != before {
                break;
            }
        }
        assert_eq!(ui.bounds("session-raw-text").top(), before - px(40.));
        ui.click("session-raw");
        assert!(!body(&mut ui).focusable());
    }

    /// The chat's fold (U00a, native): a reply past 4 KB shows its head and
    /// "Show more (N KB)"; it opens whole, and "Show less" folds it again.
    #[test]
    fn a_long_reply_folds_behind_show_more() {
        let mut app = app(ThemeName::Dark);
        let long = "A line of the log that goes on for a while, to make it long.\n".repeat(90);
        let data = data_with(turns(1, move |_| long.clone()));
        let mut ui = open_tall(&mut app, ThemeName::Dark, data, 4000.);
        assert!(ui.drawn("transcript-fold-more"));
        assert!(ui.state("fold:t:1:0").is_some() && ui.state("t:1:0").is_none());
        let folded = ui.height("transcript-assistant-1");
        // "Show more (N KB)" is wider than "Show less".
        let more = ui.bounds("transcript-fold-more").size.width;
        ui.click("transcript-fold-more");
        assert!(ui.drawn("transcript-fold-less") && !ui.drawn("transcript-fold-more"));
        assert!(ui.state("t:1:0").is_some());
        let less = ui.bounds("transcript-fold-less").size.width;
        assert!(more > less + px(20.), "{more:?} {less:?}");
        assert!(ui.height("transcript-assistant-1") > folded + px(200.));
        ui.click("transcript-fold-less");
        assert!(ui.drawn("transcript-fold-more"));
        assert_eq!(ui.height("transcript-assistant-1"), folded);
    }

    /// The rows are a virtualized list (as the chat's): only the rows near
    /// the viewport draw and parse, and scrolling brings the rest in.
    #[test]
    fn only_rows_near_the_viewport_draw() {
        let mut app = app(ThemeName::Dark);
        let data = data_with(turns(150, |i| format!("Answer **{i}**, with `code`.")));
        let mut ui = open(&mut app, ThemeName::Dark, data);
        assert!(ui.drawn("transcript-user-0"));
        assert!(!ui.drawn("transcript-assistant-299"));
        let live = ui.screen(|s| s.markdown_stats().live);
        assert!(live > 4 && live < 100, "{live} states");
        let screen = ui.screen.clone();
        ui.cx.update(|_, cx| {
            screen.update(cx, |s, _| {
                s.transcript_list().scroll_to(gpui::ListOffset {
                    item_ix: 298,
                    offset_in_item: px(0.),
                })
            })
        });
        ui.settle();
        assert!(ui.drawn("transcript-assistant-299") && !ui.drawn("transcript-user-0"));
        assert!(ui.state("t:299:0").is_some());
        // Read through: the states of rows scrolled away go past the
        // cache's size (the chat's `CAPACITY`).
        for top in (0..300).step_by(20) {
            ui.cx.update(|_, cx| {
                screen.update(cx, |s, _| {
                    s.transcript_list().scroll_to(gpui::ListOffset {
                        item_ix: top,
                        offset_in_item: px(0.),
                    })
                })
            });
            ui.settle();
        }
        let stats = ui.screen(|s| s.markdown_stats());
        assert!(stats.created >= 300, "{stats:?}");
        assert!(stats.evicted > 0, "{stats:?}");
        assert!(stats.live <= CAPACITY + 40, "{stats:?}");
        // The prepared texts are bounded too (GP08), of the 300 drawn.
        let prose = ui.screen(|s| s.prose_kept());
        assert!((1..=CAPACITY + 40).contains(&prose), "{prose} texts");
    }

    /// A reload (the session grew elsewhere) keeps the reader's place and
    /// draws the new turn; "Raw" still swaps the rows for the JSON lines;
    /// "Rewind here" on a row far down still forks up to its turn.
    #[test]
    fn a_reload_keeps_the_place_and_raw_and_rewind_still_work() {
        let mut app = app(ThemeName::Dark);
        let data = data_with(turns(60, |i| format!("Answer {i}.")));
        let mut ui = open(&mut app, ThemeName::Dark, data);
        let screen = ui.screen.clone();
        ui.cx.update(|_, cx| {
            screen.update(cx, |s, _| {
                s.transcript_list().scroll_to(gpui::ListOffset {
                    item_ix: 80,
                    offset_in_item: px(0.),
                })
            })
        });
        ui.settle();
        assert!(ui.drawn("transcript-user-80"));
        ui.data
            .change(SessionsChange::Session { id: RICH.into() }, |f| {
                let t = f.transcripts.get_mut(RICH).unwrap();
                let m = t["messages"].as_array_mut().unwrap();
                m.push(json!({"type": "user",
                    "uuid": "u-new", "message": {"role": "user", "content": "One more?"}}));
                m[80] = json!({"type": "user", "uuid": "u-40",
                    "message": {"role": "user", "content": EDITED}});
            });
        ui.settle();
        assert_eq!(
            ui.screen(|s| s.detail().unwrap().rows().len()),
            121,
            "reloaded"
        );
        let top = ui.screen(|s| s.transcript_list().logical_scroll_top().item_ix);
        assert_eq!(top, 80, "the reader's place");
        assert!(ui.drawn("transcript-user-80"));
        assert_eq!(ui.rendered("u:80").0.trim_end(), EDITED);
        // A prompt that wraps fills its bubble's `max-w-[80%]` of the
        // 896 px column.
        let wide = ui.bounds("transcript-bubble-80").size.width;
        assert!((wide - px(896. * 0.8)).abs() < px(1.), "{wide:?}");
        // Raw (its lines scroll in the page body) and back.
        ui.click("session-raw");
        assert!(ui.drawn("session-raw-text") && !ui.drawn("transcript-user-80"));
        let raw = ui.bounds("session-raw-text");
        ui.wheel(raw.origin + gpui::point(px(100.), px(100.)), -300.);
        assert_eq!(
            ui.bounds("session-raw-text").origin.y,
            raw.origin.y - px(300.)
        );
        ui.click("session-raw");
        assert!(ui.drawn("transcript-user-80") || ui.drawn("transcript-user-0"));
        ui.cx.update(|_, cx| {
            screen.update(cx, |s, _| {
                s.transcript_list().scroll_to(gpui::ListOffset {
                    item_ix: 119,
                    offset_in_item: px(0.),
                })
            })
        });
        ui.settle();
        ui.data.clear_requests();
        ui.click("transcript-rewind-120");
        assert_eq!(
            ui.data.requests()[0],
            SessionsRequest::Fork {
                session_id: RICH.into(),
                up_to_message_id: Some("u-new".into()),
                dir: Some(ROOT.into())
            }
        );
        // The fork opens as a chat tab (`router.push(`/?session=…`)`).
        let shell = ui.shell.clone();
        let active = ui.cx.read(|cx| {
            let s = shell.read(cx).state();
            s.strip(W1).and_then(|t| t.active().map(str::to_owned))
        });
        assert_eq!(active.as_deref(), Some(FORKED));
        assert!(matches!(
            ui.cx.read(|cx| shell.read(cx).state().route().clone()),
            Route::Workspace {
                page: WorkspacePage::Chat { .. },
                ..
            }
        ));
    }

    const EDITED: &str = "Question 40, edited, and now long enough to wrap the bubble at its \
        widest, which takes a sentence or two of words that go on past the width.";

    fn scroll_top(ui: &mut Ui, item_ix: usize) {
        let screen = ui.screen.clone();
        ui.cx.update(|_, cx| {
            screen.update(cx, |s, _| {
                s.transcript_list().scroll_to(gpui::ListOffset {
                    item_ix,
                    offset_in_item: px(0.),
                })
            })
        });
        ui.settle();
    }

    /// A reload with fewer rows starts at the top again, with only its rows
    /// in the list; another session's page starts at its top with none of
    /// the last page's states.
    #[test]
    fn fewer_rows_or_another_session_start_over() {
        let mut app = app(ThemeName::Dark);
        let mut f = FixtureSessionsData::builtin().snapshot();
        f.transcripts
            .insert(RICH.into(), turns(30, |i| format!("Answer {i}.")));
        let other = "b7d24f19-6c3e-4a5b-9d8e-7f6a5b4c3d2e";
        f.transcripts
            .insert(other.into(), turns(60, |i| format!("Other {i}.")));
        let data = Arc::new(FixtureSessionsData::new(f));
        let mut ui = open(&mut app, ThemeName::Dark, data);
        scroll_top(&mut ui, 40);
        assert!(ui.drawn("transcript-user-40"));
        ui.data
            .change(SessionsChange::Session { id: RICH.into() }, |f| {
                let t = f.transcripts.get_mut(RICH).unwrap();
                t["messages"].as_array_mut().unwrap().truncate(10);
            });
        ui.settle();
        assert_eq!(ui.screen(|s| s.detail().unwrap().rows().len()), 10);
        assert_eq!(ui.screen(|s| s.transcript_list().item_count()), 10);
        assert_eq!(
            ui.screen(|s| s.transcript_list().logical_scroll_top().item_ix),
            0
        );
        assert!(ui.drawn("transcript-user-0") && ui.drawn("transcript-assistant-9"));
        // Back to 60 rows, scrolled; then the other session (120 rows).
        ui.data
            .change(SessionsChange::Session { id: RICH.into() }, |f| {
                f.transcripts
                    .insert(RICH.into(), turns(30, |i| format!("Answer {i}.")));
            });
        ui.settle();
        scroll_top(&mut ui, 40);
        assert!(ui.state("t:41:0").is_some());
        let shell = ui.shell.clone();
        let url = format!("/{W1}/sessions/{other}?dir=%2FUsers%2Fdemo%2Fsrc%2Fclaudius");
        ui.cx
            .update(|_, cx| shell.update(cx, |s, cx| s.open_url(&url, cx)));
        ui.cx.run_until_parked();
        assert_eq!(ui.screen(|s| s.detail().unwrap().rows().len()), 120);
        ui.settle();
        assert_eq!(
            ui.screen(|s| s.transcript_list().logical_scroll_top().item_ix),
            0
        );
        assert!(ui.drawn("transcript-user-0"));
        assert_eq!(ui.rendered("t:1:0").0.trim_end(), "Other 0.");
        assert!(
            ui.state("t:41:0").is_none(),
            "the last page's states are gone"
        );
    }

    /// Leaving the page and coming back to the same session opens its
    /// transcript at the top, as the browser mounts `/sessions/[id]` afresh
    /// (its viewer has no scroll restore); the list page in between, too
    /// (U21p6g). A scroll is kept only while the page stays.
    #[test]
    fn leaving_and_coming_back_opens_at_the_top() {
        let mut app = app(ThemeName::Dark);
        let mut f = FixtureSessionsData::builtin().snapshot();
        f.transcripts
            .insert(RICH.into(), turns(30, |i| format!("Answer {i}.")));
        let data = Arc::new(FixtureSessionsData::new(f));
        let mut ui = open(&mut app, ThemeName::Dark, data);
        let url = format!("/{W1}/sessions/{RICH}?dir=%2FUsers%2Fdemo%2Fsrc%2Fclaudius");
        let top = |ui: &mut Ui| ui.screen(|s| s.transcript_list().logical_scroll_top().item_ix);
        scroll_top(&mut ui, 40);
        assert_eq!(top(&mut ui), 40);
        // A re-render on the page keeps it.
        ui.settle();
        assert_eq!(top(&mut ui), 40);
        // Off to the chat and back.
        ui.open_url(&format!("/{W1}"));
        assert!(!ui.drawn("session-transcript"));
        ui.open_url(&url);
        assert!(ui.drawn("session-transcript"));
        assert_eq!(top(&mut ui), 0);
        assert!(ui.drawn("transcript-user-0"));
        assert!(!ui.drawn("transcript-user-40"));
        // Through the list page (`/sessions`) and back.
        scroll_top(&mut ui, 40);
        assert_eq!(top(&mut ui), 40);
        ui.open_url(&format!("/{W1}/sessions"));
        assert!(!ui.drawn("session-transcript"));
        ui.open_url(&url);
        assert_eq!(top(&mut ui), 0);
        assert!(ui.drawn("transcript-user-0"));
    }

    /// U21p6k: the same session under another workspace is a new page (the
    /// TS's switch loads a new document): its transcript opens at its top.
    /// The same workspace's URL again keeps the offset.
    #[test]
    fn the_same_session_under_another_workspace_opens_at_the_top() {
        let mut app = app(ThemeName::Dark);
        let mut f = FixtureSessionsData::builtin().snapshot();
        f.transcripts
            .insert(RICH.into(), turns(30, |i| format!("Answer {i}.")));
        let data = Arc::new(FixtureSessionsData::new(f));
        let mut ui = open(&mut app, ThemeName::Dark, data);
        let dir = "?dir=%2FUsers%2Fdemo%2Fsrc%2Fclaudius";
        let top = |ui: &mut Ui| ui.screen(|s| s.transcript_list().logical_scroll_top().item_ix);
        scroll_top(&mut ui, 40);
        ui.open_url(&format!("/{W1}/sessions/{RICH}{dir}"));
        assert_eq!(top(&mut ui), 40);
        ui.open_url(&format!("/{W2}/sessions/{RICH}{dir}"));
        assert!(ui.drawn("session-transcript"));
        assert_eq!(top(&mut ui), 0);
        assert!(ui.drawn("transcript-user-0"));
        assert!(!ui.drawn("transcript-user-40"));
        // Back under the first workspace: a new page again.
        scroll_top(&mut ui, 40);
        ui.open_url(&format!("/{W1}/sessions/{RICH}{dir}"));
        assert_eq!(top(&mut ui), 0);
        assert!(ui.drawn("transcript-user-0"));
    }

    /// GP08: the page's parsed texts go with it, and come back with it.
    #[test]
    fn leaving_the_page_lets_its_texts_go() {
        let mut app = app(ThemeName::Dark);
        let mut ui = open(&mut app, ThemeName::Dark, markdown_data());
        assert!(ui.screen(|s| s.markdown_stats().live) > 0);
        let here = ui.cx.read(|cx| ui.shell.read(cx).state().route().path());
        ui.open_url("/settings");
        assert_eq!(ui.screen(|s| s.markdown_stats().live), 0);
        ui.open_url(&here);
        assert!(ui.drawn("transcript-text-1-1"));
    }

    /// A new theme lays the rows out again (the markdown's style changes
    /// with it) and the texts keep their states.
    #[test]
    fn a_theme_change_keeps_the_rows() {
        let mut app = app(ThemeName::Dark);
        let mut ui = open(&mut app, ThemeName::Dark, markdown_data());
        let created = ui.screen(|s| s.markdown_stats().created);
        let shell = ui.shell.clone();
        ui.cx.update(|window, cx| {
            shell.update(cx, |s, cx| {
                s.set_appearance(Appearance::Fixed(ThemeName::Light), window, cx)
            })
        });
        ui.settle();
        assert!(ui.drawn("transcript-text-1-1"));
        assert_eq!(ui.screen(|s| s.markdown_stats().created), created);
        assert_eq!(ui.cx.read(|cx| shell.read(cx).theme()), ThemeName::Light);
    }

    /// U11d (`TranscriptViewer.tsx:203` `<Markdown math>`): the one-session
    /// page renders reply math formulas via `MarkdownBlocks` instead of raw
    /// TeX source, while prompts and prices stay text.
    #[test]
    fn a_replys_math_formulas_render_instead_of_tex_source() {
        let mut app = app(ThemeName::Dark);
        let data = data_with(json!({"messages": [
            {"type": "user", "uuid": "u-0",
             "message": {"role": "user", "content": "Typeset $$x^2$$ please"}},
            {"type": "assistant", "uuid": "a-0",
             "message": {"role": "assistant", "content": [{
                 "type": "text",
                 "text": "Inline $a^2+b^2=c^2$ and a block:\n\n$$\n\\int_0^1 x\\,dx = \\tfrac12\n$$\n\nIt costs $5 and $10."
             }]}},
        ]}));
        let mut ui = open(&mut app, ThemeName::Dark, data);
        assert!(ui.drawn("math-inline:a^2+b^2=c^2"));
        assert!(ui.drawn("math-image:a^2+b^2=c^2"));
        assert!(ui.drawn("math-block:\\int_0^1 x\\,dx = \\tfrac12"));
        assert!(ui.drawn("math-image:\\int_0^1 x\\,dx = \\tfrac12"));
        // The prompt's `$$x^2$$` and the reply's prices are not typeset as math.
        assert!(!ui.drawn("math-image:x^2"));
        assert!(!ui.drawn("math-image:5 and "));
    }

    /// U11d: `claudius_chat::markdown::MarkdownBlocks` public host API
    /// (`element`, `state`, `stats`, `evict`, `clear`).
    #[test]
    fn markdown_blocks_api_renders_evicts_and_clears() {
        use claudius_chat::markdown::MarkdownBlocks;
        use gpui::{Context, IntoElement, ParentElement as _, Render, Window, div};

        struct Host {
            md: MarkdownBlocks,
            blocks: Vec<(String, Arc<str>, bool)>,
        }

        impl Render for Host {
            fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                let mut root = div();
                for (key, text, math) in &self.blocks {
                    root = root.child(self.md.element(key, text, *math, ThemeName::Dark, 14., cx));
                }
                root
            }
        }

        let mut app = app(ThemeName::Dark);
        let (view, cx) = app.add_window_view(|_, _| Host {
            md: MarkdownBlocks::with_capacity(2),
            blocks: vec![
                ("a".into(), Arc::from("Hello **world**"), false),
                ("b".into(), Arc::from("Formula $$e^{i\\pi}+1=0$$"), true),
            ],
        });
        cx.simulate_resize(size(px(800.), px(600.)));
        for _ in 0..3 {
            cx.run_until_parked();
            cx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
        }
        assert!(cx.debug_bounds("math-image:e^{i\\pi}+1=0").is_some());
        cx.read(|cx| {
            let h = view.read(cx);
            assert!(h.md.state("a").is_some());
            assert!(h.md.state("b").is_some());
            assert!(h.md.state("missing").is_none());
            assert_eq!(h.md.stats().live, 2);
            assert_eq!(h.md.stats().created, 2);
            assert_eq!(h.md.stats().evicted, 0);
        });
        // Add a third block and touch "a" so "b" is least recently used.
        cx.update(|_, cx| {
            view.update(cx, |h, cx| {
                h.blocks = vec![
                    ("c".into(), Arc::from("Third"), false),
                    ("a".into(), Arc::from("Hello **world**"), false),
                ];
                cx.notify();
            });
        });
        for _ in 0..2 {
            cx.run_until_parked();
            cx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
        }
        cx.update(|_, cx| {
            view.update(cx, |h, cx| h.md.evict(cx));
        });
        cx.read(|cx| {
            let h = view.read(cx);
            assert!(h.md.state("a").is_some());
            assert!(h.md.state("c").is_some());
            assert!(h.md.state("b").is_none());
            assert_eq!(h.md.stats().live, 2);
            assert_eq!(h.md.stats().evicted, 1);
        });
        cx.update(|_, cx| {
            view.update(cx, |h, _| h.md.clear());
        });
        cx.read(|cx| {
            let h = view.read(cx);
            assert_eq!(h.md.stats().live, 0);
            assert!(h.md.state("a").is_none());
        });
    }
}

/// The shared passes (Markdown.tsx): file names keep their underscores, one
/// tilde strikes nothing, and text too costly to parse shows plain.
#[test]
fn a_saved_text_gets_every_shared_markdown_pass() {
    for prose in [prompt_prose, reply_prose] {
        let p = prose("3~5 days, 7~10 days in __init__.py, ~~gone~~");
        assert!(
            p.text.starts_with("3\\~5 days, 7\\~10 days"),
            "{:?}",
            p.text
        );
        assert!(!p.text.contains(" __init__"), "{:?}", p.text);
        assert!(p.text.ends_with("~~gone~~"), "{:?}", p.text);
        let costly = "*a_".repeat(2000);
        let p = prose(&costly);
        assert!(p.too_deep);
        assert_eq!(&*p.text, costly);
    }
}

/// `stripPastedContentTags` (TranscriptViewer.tsx:161).
#[test]
fn a_prompts_pasted_text_shows_without_its_tags() {
    let m = serde_json::json!({"type": "user", "uuid": "u1", "message": {"content":
        "look: <pasted_content id=\"ab12\">\nthe log\n</pasted_content id=\"ab12\">"}});
    let rows = claudius_app::sessions::transcript::rows(&[m]);
    let [claudius_app::sessions::transcript::Row::User { text, .. }] = rows.as_slice() else {
        panic!("{rows:?}")
    };
    assert!(
        text.contains("the log") && !text.contains("pasted_content"),
        "{text:?}"
    );
}
