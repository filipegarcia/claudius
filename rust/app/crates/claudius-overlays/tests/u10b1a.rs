//! U10b1a: the context, skills and diff overlays' `title` tooltips
//! (ContextOverlay.tsx, SkillsOverlay.tsx, DiffOverlay.tsx) and the context
//! overlay's exceeded banner as one paragraph of styled text.
//!
//! The rules (the tooltips' text, `toLocaleString`, the banner's runs), then
//! on screen (macOS, the CoreText text system): hovering each kind of element
//! opens its tooltip with the TS's text, and the banner is one text element
//! whose runs carry the TS's emphasis.

use claudius_overlays::context::{BannerRun, ContextData, UNUSED_TITLE, locale_number};
use claudius_overlays::fixture::demo_context;
use claudius_overlays::view::context::{DIM_FADE, banner_spans};
use gpui::{FontWeight, HighlightStyle, SharedString};
use serde_json::json;

const HEADLINE: &str = "Context window exceeded \u{2014} 112% full";
const SENTENCE: &str = "Context window exceeded \u{2014} 112% full \u{2014} over the model's context limit. Run /compact to summarize, or /clear to start fresh, to continue.";

fn exceeded() -> serde_json::Value {
    let mut v = demo_context();
    v["percentage"] = json!(112.4);
    v["totalTokens"] = json!(224_800);
    if let Some(cats) = v["categories"].as_array_mut() {
        for c in cats {
            if c["id"] == "free_space" {
                c["tokens"] = json!(0);
            }
        }
    }
    v
}

/// `x.toLocaleString()` under node 22 (en-US), recorded with
/// `scratch/js/locale.mjs`.
#[test]
fn locale_number_is_node_s_en_us_to_locale_string() {
    let cases: [(f64, &str); 27] = [
        (0., "0"),
        (999., "999"),
        (1000., "1,000"),
        (41_900., "41,900"),
        (131_530., "131,530"),
        (1_234_567., "1,234,567"),
        (1234.5, "1,234.5"),
        (0.0625, "0.063"),
        (1.0005, "1.001"),
        (0.0004, "0"),
        (999.9996, "1,000"),
        (-1234., "-1,234"),
        (-0., "-0"),
        (f64::NAN, "NaN"),
        (f64::INFINITY, "\u{221e}"),
        (f64::NEG_INFINITY, "-\u{221e}"),
        (1e21, "1,000,000,000,000,000,000,000"),
        (2.5, "2.5"),
        (1.23456, "1.235"),
        (1.2344, "1.234"),
        (2f64.powi(60), "1,152,921,504,606,847,000"),
        (0.1 + 0.2, "0.3"),
        (1e-7, "0"),
        (-0.0001, "-0"),
        (12_345.678_5, "12,345.679"),
        (5e-324, "0"),
        (99.9995, "100"),
    ];
    for (x, want) in cases {
        assert_eq!(locale_number(x), want, "{x}");
    }
    assert_eq!(
        locale_number(f64::MAX),
        format!("179,769,313,486,231,570{}", ",000".repeat(97))
    );
}

#[test]
fn the_bar_s_segments_and_free_space_have_the_ts_titles() {
    let bar = ContextData::from_json(&demo_context()).bar();
    let titles: Vec<&str> = bar.segments.iter().map(|s| s.title.as_str()).collect();
    assert_eq!(
        titles,
        [
            "Messages \u{b7} 41,900 tok (61% of used)",
            "System tools \u{b7} 14,800 tok (22% of used)",
            "MCP tools \u{b7} 6,250 tok (9% of used)",
            "System prompt \u{b7} 3,120 tok (5% of used)",
            "Skills \u{b7} 2,400 tok (4% of used)",
        ]
    );
    assert_eq!(bar.free_title, "Free space \u{b7} 131,530 tok");
    // `Math.max(totalTokens, 1)`: a zero total divides by one.
    let v = json!({
        "categories": [{ "name": "Odd", "tokens": 1500.5 }],
        "totalTokens": 0,
        "maxTokens": 2000,
    });
    let bar = ContextData::from_json(&v).bar();
    assert_eq!(
        bar.segments[0].title,
        "Odd \u{b7} 1,500.5 tok (150050% of used)"
    );
    assert_eq!(bar.free_title, "Free space \u{b7} 2,000 tok");
    // Over the window: no free space left.
    let bar = ContextData::from_json(&exceeded()).bar();
    assert_eq!(bar.free_title, "Free space \u{b7} 0 tok");
    assert_eq!(
        bar.segments[0].title,
        "Messages \u{b7} 41,900 tok (19% of used)"
    );
}

#[test]
fn the_unused_badge_title() {
    assert_eq!(
        UNUSED_TITLE,
        "Not invoked in the last 7 days \u{2014} a prune candidate"
    );
}

#[test]
fn the_banner_is_the_ts_spans_in_order() {
    let runs = ContextData::from_json(&exceeded()).exceeded_runs().unwrap();
    let run = |text: &str, medium, dim, mono| BannerRun {
        text: text.into(),
        medium,
        dim,
        mono,
    };
    assert_eq!(
        runs,
        [
            run(HEADLINE, true, false, false),
            run(" ", false, false, false),
            run(
                "\u{2014} over the model's context limit. Run ",
                false,
                true,
                false
            ),
            run("/compact", false, true, true),
            run(" to summarize, or ", false, true, false),
            run("/clear", false, true, true),
            run(" to start fresh, to continue.", false, true, false),
        ]
    );
    let text: String = runs.iter().map(|r| r.text.as_str()).collect();
    assert_eq!(text, SENTENCE);
    // Not over the window: no banner.
    assert_eq!(
        ContextData::from_json(&demo_context()).exceeded_runs(),
        None
    );
    let mut v = demo_context();
    v["percentage"] = json!(100.6);
    let runs = ContextData::from_json(&v).exceeded_runs().unwrap();
    assert_eq!(runs[0].text, "Context window exceeded \u{2014} 101% full");
}

#[test]
fn the_banner_s_spans_carry_the_emphasis() {
    let runs = ContextData::from_json(&exceeded()).exceeded_runs().unwrap();
    let spans = banner_spans(&runs);
    assert_eq!(spans.text, SENTENCE);
    let at = |s: &str| {
        let i = SENTENCE.find(s).unwrap();
        i..i + s.len()
    };
    let medium = HighlightStyle {
        font_weight: Some(FontWeight::MEDIUM),
        ..Default::default()
    };
    let dim = HighlightStyle {
        fade_out: Some(DIM_FADE),
        ..Default::default()
    };
    let over = "\u{2014} over the model's context limit. Run ";
    assert_eq!(
        spans.highlights,
        [
            (at(HEADLINE), medium),
            (
                HEADLINE.len()..HEADLINE.len() + 1,
                HighlightStyle::default()
            ),
            (at(over), dim),
            (at("/compact"), dim),
            (at(" to summarize, or "), dim),
            (at("/clear"), dim),
            (at(" to start fresh, to continue."), dim),
        ]
    );
    // `opacity-80`.
    assert!((1. - DIM_FADE - 0.8).abs() < 1e-6);
    let mono = SharedString::new_static(claudius_gpui_theme::fonts::MONO);
    assert_eq!(
        spans.families,
        [(at("/compact"), mono.clone()), (at("/clear"), mono)]
    );
}

#[cfg(target_os = "macos")]
mod view {
    use std::sync::Arc;
    use std::time::Duration;

    use claudius_git::data::GitData;
    use claudius_git::fixture::FixtureGitData;
    use claudius_gpui_theme::ThemeName;
    use claudius_overlays::data::OverlayData;
    use claudius_overlays::fixture::{ContextReply, FixtureOverlayData, demo_context};
    use claudius_overlays::skills::SkillsModel;
    use claudius_overlays::{ContextOverlayView, DiffOverlayView, OverlayEvent, SkillsOverlayView};
    use gpui::{
        AppContext as _, Entity, FontId, IntoElement, Modifiers, ParentElement as _, Render,
        Styled as _, TestAppContext, TestDispatcher, TextLayout, VisualTestContext, div, point, px,
        size,
    };
    use gpui_apple::AppleTextSystem;

    use super::{HEADLINE, SENTENCE, exceeded};

    fn app() -> TestAppContext {
        TestAppContext::build_with_text_system(
            TestDispatcher::new(0),
            None,
            Arc::new(AppleTextSystem::new()),
        )
    }

    fn settle(cx: &mut VisualTestContext) {
        for _ in 0..3 {
            cx.run_until_parked();
            cx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
        }
        cx.run_until_parked();
    }

    fn sel(s: &str) -> &'static str {
        Box::leak(s.to_owned().into_boxed_str())
    }

    fn shown(cx: &mut VisualTestContext, s: &str) -> bool {
        cx.debug_bounds(sel(s)).is_some()
    }

    /// Whether the tooltip with `text` is drawn.
    fn tip(cx: &mut VisualTestContext, text: &str) -> bool {
        shown(cx, &format!("tooltip: {text}"))
    }

    /// Rests the pointer on `target`'s center past the tooltip delay.
    fn hover(cx: &mut VisualTestContext, target: &str) {
        let b = cx
            .debug_bounds(sel(target))
            .unwrap_or_else(|| panic!("{target} isn't on screen"));
        cx.simulate_mouse_move(b.center(), None, Modifiers::none());
        settle(cx);
        cx.executor().advance_clock(Duration::from_millis(600));
        settle(cx);
    }

    /// Moves the pointer off everything (the backdrop's corner).
    fn away(cx: &mut VisualTestContext) {
        cx.simulate_mouse_move(point(px(2.), px(2.)), None, Modifiers::none());
        settle(cx);
        cx.executor().advance_clock(Duration::from_millis(600));
        settle(cx);
    }

    fn open<V: Render + gpui::EventEmitter<OverlayEvent>>(
        app: &mut TestAppContext,
        width: f32,
        make: impl FnOnce(&mut gpui::Context<V>) -> V + 'static,
    ) -> (Entity<V>, &mut VisualTestContext) {
        app.update(|cx| {
            gpui_kit::init(cx);
            claudius_gpui_theme::init(ThemeName::Dark, cx);
            claudius_overlays::bind(cx);
        });
        let (view, cx) = app.add_window_view(move |_, cx| make(cx));
        cx.simulate_resize(size(px(width), px(900.)));
        settle(cx);
        (view, cx)
    }

    /// The app's body font around the overlay (the shell's, Geist).
    struct Host(Entity<ContextOverlayView>);

    impl Render for Host {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl IntoElement {
            div()
                .size_full()
                .font_family(claudius_gpui_theme::fonts::SANS)
                .child(self.0.clone())
        }
    }

    /// The context overlay over `v`, tall enough that every section is in
    /// its scroll view.
    fn context(
        app: &mut TestAppContext,
        v: serde_json::Value,
        width: f32,
    ) -> (Entity<ContextOverlayView>, &mut VisualTestContext) {
        app.update(|cx| {
            gpui_kit::init(cx);
            claudius_gpui_theme::init(ThemeName::Dark, cx);
            claudius_overlays::bind(cx);
        });
        let data: Arc<dyn OverlayData> = Arc::new(FixtureOverlayData::new(ContextReply::Json(v)));
        let (host, cx) = app.add_window_view(move |_, cx| {
            Host(cx.new(|cx| {
                ContextOverlayView::new(Some("s1".into()), Some(data), ThemeName::Dark, cx)
            }))
        });
        cx.simulate_resize(size(px(width), px(1800.)));
        settle(cx);
        let view = cx.read(|cx| host.read(cx).0.clone());
        (view, cx)
    }

    #[test]
    fn context_tooltips_name_each_segment_row_badge_and_plugin() {
        let mut app = app();
        let (_, cx) = context(&mut app, demo_context(), 1200.);
        assert!(
            !tip(cx, "Free space \u{b7} 131,530 tok"),
            "not before a hover"
        );
        let cases = [
            (
                "context-bar-segment-messages",
                "Messages \u{b7} 41,900 tok (61% of used)",
            ),
            (
                "context-bar-segment-skills",
                "Skills \u{b7} 2,400 tok (4% of used)",
            ),
            ("context-bar-free", "Free space \u{b7} 131,530 tok"),
            (
                "agent-cost-row-reviewer",
                "/repo/.claude/agents/reviewer.md",
            ),
            (
                "agent-cost-row-planner",
                "/Users/demo/.claude/plugins/tools/agents/planner.md",
            ),
            (
                "skill-cost-row-release",
                "/repo/.claude/skills/release/SKILL.md",
            ),
            ("skill-plugin-name-lint", "devtools@market"),
            (
                "skill-unused-badge",
                "Not invoked in the last 7 days \u{2014} a prune candidate",
            ),
        ];
        let mut last: Option<&str> = None;
        for (target, text) in cases {
            hover(cx, target);
            assert!(tip(cx, text), "{target}: {text}");
            if let Some(prev) = last {
                assert!(!tip(cx, prev), "{target} still shows {prev}");
            }
            last = Some(text);
        }
        // The badge and the plugin name sit in a row with its own title:
        // the innermost one shows, as the DOM's does.
        assert!(!tip(cx, "/Users/demo/.claude/skills/pdf/SKILL.md"));
        hover(cx, "skill-plugin-name-lint");
        assert!(tip(cx, "devtools@market"));
        assert!(!tip(
            cx,
            "/Users/demo/.claude/plugins/devtools/skills/lint/SKILL.md"
        ));
        // Off it, it closes.
        away(cx);
        assert!(!tip(cx, "devtools@market"));
        // The categories, memory files, MCP rows and deferred tools have none.
        hover(cx, "context-category-row-messages");
        hover(cx, "context-memory-row");
        assert!(!tip(cx, "Messages \u{b7} 41,900 tok (61% of used)"));
    }

    #[test]
    fn rows_without_a_path_or_plugin_id_have_no_tooltip() {
        let mut app = app();
        let mut v = demo_context();
        v["agents"][0]["path"] = serde_json::Value::Null;
        v["agents"][1]["path"] = serde_json::json!("");
        v["skills"]["skillFrontmatter"][2]
            .as_object_mut()
            .unwrap()
            .remove("pluginId");
        v["skills"]["skillFrontmatter"][1]
            .as_object_mut()
            .unwrap()
            .remove("path");
        // `s.pluginName && …`: an empty name draws no span (and no title).
        v["skills"]["skillFrontmatter"][0]["pluginName"] = serde_json::json!("");
        v["skills"]["skillFrontmatter"][0]["pluginId"] = serde_json::json!("x@market");
        let (_, cx) = context(&mut app, v, 1200.);
        assert!(!shown(cx, "skill-plugin-name-pdf"));
        // Without a path (or an empty one) the row has no tooltip; the
        // name hovered next opens its own.
        hover(cx, "agent-cost-row-reviewer");
        assert!(!tip(cx, "/repo/.claude/agents/reviewer.md"));
        assert!(!tip(cx, ""));
        hover(cx, "agent-cost-row-planner");
        assert!(!tip(cx, ""));
        hover(cx, "skill-cost-row-release");
        assert!(!tip(cx, "/repo/.claude/skills/release/SKILL.md"));
        hover(cx, "skill-plugin-name-lint");
        // The lint row's own path shows through the plugin name, which has
        // no title of its own now.
        assert!(tip(
            cx,
            "/Users/demo/.claude/plugins/devtools/skills/lint/SKILL.md"
        ));
        assert!(!tip(cx, "devtools@market"));
        assert!(!tip(cx, ""));
    }

    /// The font each byte of the banner's line was shaped with.
    fn font_at(layout: &TextLayout, ix: usize) -> FontId {
        let lines = layout.line_layouts();
        assert_eq!(lines.len(), 1, "one paragraph");
        lines[0]
            .unwrapped_layout
            .runs
            .iter()
            .find(|r| r.glyphs.iter().any(|g| g.index == ix))
            .map(|r| r.font_id)
            .unwrap_or_else(|| panic!("no glyph at {ix}"))
    }

    #[test]
    fn the_exceeded_banner_is_one_paragraph_with_the_ts_emphasis() {
        let mut app = app();
        let (view, cx) = context(&mut app, exceeded(), 1200.);
        assert!(shown(cx, "context-overlay-exceeded-text"));
        let layout = cx
            .read(|cx| view.read(cx).exceeded_layout())
            .expect("the banner's text");
        assert_eq!(layout.text(), SENTENCE);
        let line = f32::from(layout.line_height());
        assert_eq!(line, 16.);
        // One run of text: the sentence continues on the headline's line
        // (the old pieces were boxes, each wrapping on its own).
        let y0 = layout.position_for_index(0).unwrap().y;
        let over = SENTENCE.find("\u{2014} over").unwrap();
        assert_eq!(layout.position_for_index(over).unwrap().y, y0);
        assert!(
            layout.position_for_index(over).unwrap().x
                > layout.position_for_index(HEADLINE.len()).unwrap().x
        );
        // The runs carry the emphasis: the headline in a heavier face, the
        // commands in the mono face, the rest of the sentence in one face.
        let at = |s: &str| SENTENCE.find(s).unwrap();
        let dim = font_at(&layout, at("over the"));
        assert_eq!(font_at(&layout, at("to summarize")), dim);
        assert_eq!(font_at(&layout, at("to start fresh")), dim);
        assert_ne!(font_at(&layout, 0), dim, "font-medium");
        let mono = font_at(&layout, at("/compact"));
        assert_ne!(mono, dim, "font-mono");
        assert_eq!(font_at(&layout, at("/clear")), mono);
        let text = cx.debug_bounds("context-overlay-exceeded-text").unwrap();
        let rows = layout.wrapped_text().lines().count() as f32;
        assert_eq!(f32::from(text.size.height), rows * line);

        // Narrow, it wraps as one paragraph: several lines, each filled
        // before the next starts.
        let mut app = super::view::app();
        let (view, cx) = context(&mut app, exceeded(), 420.);
        let layout = cx.read(|cx| view.read(cx).exceeded_layout()).unwrap();
        let wrapped = layout.wrapped_text();
        let lines: Vec<&str> = wrapped.lines().collect();
        assert!(lines.len() >= 3, "{wrapped:?}");
        assert_eq!(lines.concat(), SENTENCE);
        let text = cx.debug_bounds("context-overlay-exceeded-text").unwrap();
        assert_eq!(
            f32::from(text.size.height),
            lines.len() as f32 * f32::from(layout.line_height())
        );
        // The headline's line holds more than the headline.
        assert!(
            lines[0].starts_with(HEADLINE) && lines[0].len() > HEADLINE.len() + 1,
            "{lines:?}"
        );
        // No banner under the window.
        let mut app = super::view::app();
        let (view, cx) = context(&mut app, demo_context(), 1200.);
        assert!(!shown(cx, "context-overlay-exceeded-text"));
        assert!(cx.read(|cx| view.read(cx).exceeded_layout()).is_none());
    }

    #[test]
    fn skills_toggles_say_what_a_click_does() {
        let mut app = app();
        let data = Arc::new(FixtureOverlayData::demo());
        let d: Arc<dyn OverlayData> = data;
        let model = SkillsModel::new(
            vec![],
            vec!["pdf".into(), "release".into()],
            vec![],
            Some("/repo".into()),
        );
        let (_, cx) = open(&mut app, 1200., move |cx| {
            SkillsOverlayView::new(model, Some("s1".into()), Some(d), ThemeName::Dark, cx)
        });
        hover(cx, "skills-overlay-toggle-pdf");
        assert!(tip(cx, "pdf is off \u{2014} click to turn on"));
        hover(cx, "skills-overlay-toggle-release");
        assert!(tip(cx, "release is on \u{2014} click to turn off"));
        assert!(!tip(cx, "pdf is off \u{2014} click to turn on"));

        // No workspace: the disabled toggle still explains itself.
        let mut app = super::view::app();
        let d: Arc<dyn OverlayData> = Arc::new(FixtureOverlayData::demo());
        let model = SkillsModel::new(vec![], vec!["pdf".into()], vec![], None);
        let (_, cx) = open(&mut app, 1200., move |cx| {
            SkillsOverlayView::new(model, Some("s1".into()), Some(d), ThemeName::Dark, cx)
        });
        hover(cx, "skills-overlay-toggle-pdf");
        assert!(tip(
            cx,
            "Workspace not resolved yet \u{2014} toggling isn't available"
        ));
    }

    #[test]
    fn diff_rows_name_the_file_and_its_status() {
        let mut app = app();
        let g: Arc<dyn GitData> = Arc::new(FixtureGitData::demo());
        let (_, cx) = open(&mut app, 1200., move |cx| {
            DiffOverlayView::new(Some("w".into()), "0:0", Some(g), ThemeName::Dark, cx)
        });
        for (target, text) in [
            (
                "diff-overlay-file-lib/server/git.ts",
                "lib/server/git.ts \u{2014} Modified",
            ),
            (
                "diff-overlay-file-components/git/BranchPicker.tsx",
                "components/git/BranchSwitcher.tsx \u{2192} components/git/BranchPicker.tsx \u{2014} Renamed",
            ),
            (
                "diff-overlay-file-docs/old-notes.md",
                "docs/old-notes.md \u{2014} Deleted",
            ),
            (
                "diff-overlay-file-lib/client/git-poll.ts",
                "lib/client/git-poll.ts \u{2014} Untracked",
            ),
        ] {
            hover(cx, target);
            assert!(tip(cx, text), "{target}: {text}");
        }
    }
}
