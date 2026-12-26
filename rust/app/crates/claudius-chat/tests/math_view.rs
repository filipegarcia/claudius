//! U05b's math in a headless GPUI window (`TestAppContext`, CoreText): a
//! reply's formulas are typeset (an image, not the TeX), inline ones sit on
//! the text's baseline, a display formula wider than the bubble scrolls
//! sideways, a theme change draws them again, invalid TeX shows as its
//! source, and a prompt's dollars stay as typed; scrolling through more
//! formulas than the cache holds frees the ones it drops from GPUI's asset
//! cache and sprite atlas (U05l); a depthless inline formula is drawn, not
//! shown as its TeX (U05p); each formula is a Math node named by its TeX, as
//! drawn (U22c1, through `claudius-a11y`'s probe). macOS (the CoreText text
//! system).

#![cfg(target_os = "macos")]

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use claudius_chat::TranscriptView;
use claudius_chat::fixture::{DEMO_START_MS, FixtureTranscripts};
use claudius_chat::script;
use claudius_gpui_theme::ThemeName;
use gpui::{
    Bounds, Entity, Image, Modifiers, Pixels, RenderImage, ScrollDelta, ScrollEvent, ScrollSource,
    TestAppContext, TestDispatcher, TouchPhase, VisualTestContext, point, px, size,
};
use gpui_apple::AppleTextSystem;

fn app() -> TestAppContext {
    let cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
    });
    cx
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

/// A transcript of one turn: `prompt`, then `reply`.
fn open<'a>(
    app: &'a mut TestAppContext,
    prompt: &str,
    reply: &str,
) -> (Entity<TranscriptView>, &'a mut VisualTestContext) {
    let src = FixtureTranscripts::new();
    src.insert("s", &script::turn("s", DEMO_START_MS, prompt, reply));
    let source: Arc<dyn claudius_chat::TranscriptSource> = Arc::new(src);
    let (view, cx) = app.add_window_view(|_, cx| {
        let mut v = TranscriptView::new(source, "s", ThemeName::Dark, cx);
        v.set_now(DEMO_START_MS + 3_600_000.0, cx);
        v
    });
    cx.simulate_resize(size(px(900.), px(900.)));
    settle(cx);
    (view, cx)
}

/// The element drawn with `kind:tex` (`math-image`, `math-inline`,
/// `math-block`, `math-error`).
fn at(cx: &mut VisualTestContext, kind: &str, tex: &str) -> Option<Bounds<Pixels>> {
    cx.debug_bounds(Box::leak(format!("{kind}:{tex}").into_boxed_str()))
}

fn image(cx: &mut VisualTestContext, tex: &str) -> Bounds<Pixels> {
    at(cx, "math-image", tex).unwrap_or_else(|| panic!("{tex} is drawn"))
}

/// What the app does on a theme change: the global theme (the text's
/// color), then the view's.
fn theme(view: &Entity<TranscriptView>, cx: &mut VisualTestContext, name: ThemeName) {
    cx.update(|_, cx| {
        claudius_gpui_theme::apply(name, cx);
        view.update(cx, |v, cx| v.set_theme(name, cx));
    });
    settle(cx);
}

fn rendered(view: &Entity<TranscriptView>, cx: &mut VisualTestContext) -> usize {
    cx.update(|_, cx| view.read(cx).math_images().rendered())
}

#[test]
fn a_replys_formulas_are_typeset_not_shown_as_tex() {
    let mut app = app();
    let (view, cx) = open(
        &mut app,
        "Typeset $$x^2$$ please",
        "Inline $a^2+b^2=c^2$ and a block:\n\n$$\n\\int_0^1 x\\,dx = \\tfrac12\n$$\n\nIt costs $5 and $10.",
    );
    assert!(at(cx, "math-inline", "a^2+b^2=c^2").is_some());
    assert!(at(cx, "math-block", "\\int_0^1 x\\,dx = \\tfrac12").is_some());
    image(cx, "a^2+b^2=c^2");
    // The prompt's `$$x^2$$` and the reply's prices aren't math.
    assert!(at(cx, "math-image", "x^2").is_none());
    assert!(at(cx, "math-image", "5 and ").is_none());
    // Drawn once at this size (the window's first frame was another size).
    let n = rendered(&view, cx);
    settle(cx);
    assert_eq!(rendered(&view, cx), n);
}

#[test]
fn inline_formulas_sit_on_the_texts_baseline() {
    let mut app = app();
    // `x` has no depth, `y` descends, `\frac` rises and descends: on one
    // baseline their tops and bottoms differ by exactly their boxes.
    let (_, cx) = open(
        &mut app,
        "q",
        "See $$x$$ and $$y$$ and $$\\frac{a}{b}$$ here.",
    );
    let (x, y, frac) = (image(cx, "x"), image(cx, "y"), image(cx, "\\frac{a}{b}"));
    // KaTeX's boxes (em of the math font): x 0.431 / 0, y 0.431 / 0.194,
    // \frac{a}{b} in text style 0.695 / 0.345.
    let em = f64::from(x.size.height) / 0.4306;
    let baseline = |b: Bounds<Pixels>, height: f64| f64::from(b.origin.y) + height * em;
    let bx = baseline(x, 0.4306);
    assert!((baseline(y, 0.4306) - bx).abs() < 1.0, "{x:?} {y:?}");
    assert!((baseline(frac, 0.6954) - bx).abs() < 1.0, "{x:?} {frac:?}");
    assert!(
        y.bottom() > x.bottom() + px(1.),
        "y descends below the baseline"
    );
    assert!(
        frac.origin.y < x.origin.y - px(1.),
        "the fraction rises above x"
    );
    // The math font is 1.21 the text's 14 px (900 px wide).
    assert!((em - 14. * 1.21).abs() < 0.75, "em {em}");
    // The text's baseline: an inline error is a line of the text, and it
    // sits on the same baseline as the formulas around it.
    let (_, cx) = open(&mut app, "q", "See $$x$$ and $$\\frac{1}{$$ here.");
    let x = image(cx, "x");
    let err = at(cx, "math-error", "\\frac{1}{").expect("the error is drawn");
    assert!(
        x.bottom() > err.origin.y + (err.size.height * 0.5) && x.bottom() < err.bottom(),
        "the formula's baseline is inside the text line: {x:?} {err:?}"
    );
}

#[test]
fn formulas_rasterize_at_the_windows_scale_factor() {
    let mut app = app();
    let (view, cx) = open(&mut app, "q", "Inline $$x$$ here.");
    let scale = cx.update(|window, _| window.scale_factor());
    assert!(scale > 1., "the test window is a Retina one: {scale}");
    // The image's logical size is the formula's box at the math font.
    let em = f32::from(image(cx, "x").size.height) / 0.4306;
    let sizes = cx.update(|_, cx| view.read(cx).math_images().sizes("x"));
    assert!(
        // (The drawn height snaps to the pixel grid.)
        sizes.iter().any(|px| (px / scale - em).abs() < 0.75),
        "{sizes:?} for {em} px per em at {scale}x"
    );
}

#[test]
fn display_math_wider_than_the_bubble_scrolls_sideways() {
    let mut app = app();
    let wide: String = (0..40).map(|i| format!("a_{{{i}}}+")).collect::<String>() + "z";
    let (_, cx) = open(
        &mut app,
        "q",
        &format!("Wide:\n\n$$\n{wide}\n$$\n\nNarrow:\n\n$$\nx=1\n$$"),
    );
    let wide_box = at(cx, "math-block", &wide).expect("drawn");
    let wide_img = image(cx, &wide);
    assert!(
        wide_img.size.width > wide_box.size.width,
        "{wide_img:?} in {wide_box:?}"
    );
    assert_eq!(
        wide_img.origin.x, wide_box.origin.x,
        "a wide formula starts at the left"
    );
    // The narrow one is centered in its block.
    let nb = at(cx, "math-block", "x=1").expect("drawn");
    let ni = image(cx, "x=1");
    let left = ni.origin.x - nb.origin.x;
    let right = nb.right() - ni.right();
    assert!(
        (left - right).abs() < px(1.),
        "centered: {left:?} vs {right:?}"
    );
    // A vertical wheel over a wide display formula must not scroll it
    // sideways (U36c2z).
    cx.simulate_event(ScrollEvent {
        position: wide_box.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-200.))),
        modifiers: Modifiers::default(),
        touch_phase: TouchPhase::Moved,
        source: ScrollSource::Pointer,
    });
    settle(cx);
    assert_eq!(
        image(cx, &wide).origin.x,
        wide_img.origin.x,
        "vertical wheel must not scroll wide display math sideways"
    );
    // A sideways wheel over it scrolls it, and only it.
    cx.simulate_event(ScrollEvent {
        position: wide_box.center(),
        delta: ScrollDelta::Pixels(point(px(-200.), px(0.))),
        modifiers: Modifiers::default(),
        touch_phase: TouchPhase::Moved,
        source: ScrollSource::Pointer,
    });
    settle(cx);
    let after = image(cx, &wide);
    assert!(
        after.origin.x < wide_img.origin.x - px(100.),
        "{wide_img:?} -> {after:?}"
    );
    assert_eq!(after.origin.y, wide_img.origin.y);
    assert_eq!(image(cx, "x=1").origin.x, ni.origin.x);
}

#[test]
fn a_theme_change_draws_the_formulas_again() {
    let mut app = app();
    let (view, cx) = open(&mut app, "q", "Inline $$x^2$$ and\n\n$$\ny^2\n$$");
    let before = rendered(&view, cx);
    // Another frame draws from the cache.
    settle(cx);
    assert_eq!(rendered(&view, cx), before);
    theme(&view, cx, ThemeName::Light);
    settle(cx);
    assert_eq!(
        rendered(&view, cx),
        before + 2,
        "both drawn in the new color"
    );
    image(cx, "x^2");
    image(cx, "y^2");
    // Back to dark: still cached.
    theme(&view, cx, ThemeName::Dark);
    settle(cx);
    assert_eq!(rendered(&view, cx), before + 2);
}

#[test]
fn invalid_tex_shows_as_its_source() {
    let mut app = app();
    let (view, cx) = open(
        &mut app,
        "q",
        "Broken $$\\frac{1}{$$ inline, and\n\n$$\n\\begin{pmatrix} a\n$$\n\nfine $$x$$.",
    );
    assert!(at(cx, "math-error", "\\frac{1}{").is_some());
    assert!(at(cx, "math-error", "\\begin{pmatrix} a").is_some());
    assert!(at(cx, "math-image", "\\frac{1}{").is_none());
    image(cx, "x");
    assert!(rendered(&view, cx) > 0);
}

#[test]
fn a_prompts_dollars_stay_as_typed() {
    let mut app = app();
    let (view, cx) = open(&mut app, "Is $$x^2$$ and $5 typeset?", "No.");
    assert!(at(cx, "math-image", "x^2").is_none());
    assert_eq!(rendered(&view, cx), 0);
}

#[test]
fn the_math_turn_typesets_every_formula() {
    let mut app = app();
    let src = FixtureTranscripts::new();
    src.insert("s", &script::math_turn("s", DEMO_START_MS));
    let source: Arc<dyn claudius_chat::TranscriptSource> = Arc::new(src);
    let (view, cx) =
        app.add_window_view(|_, cx| TranscriptView::new(source, "s", ThemeName::Light, cx));
    cx.simulate_resize(size(px(900.), px(2000.)));
    settle(cx);
    for tex in ["n", "\\theta", "e^{i\\pi} + 1 = 0"] {
        assert!(at(cx, "math-inline", tex).is_some(), "{tex}");
    }
    assert!(
        at(
            cx,
            "math-block",
            "\\sum_{k=1}^{n} k^2 = \\frac{n(n+1)(2n+1)}{6}"
        )
        .is_some()
    );
    assert!(at(cx, "math-error", "\\frac{1}{2").is_some());
    // 4 inline, 3 display, at each size the window was drawn at.
    assert_eq!(rendered(&view, cx) % 7, 0);
}

/// What GPUI holds for the formulas seen so far: (in the asset cache, with
/// atlas tiles), counted over every image the view ever cached.
fn held(
    seen: &[Arc<Image>],
    renders: &HashMap<u64, Arc<RenderImage>>,
    cx: &mut VisualTestContext,
) -> (Vec<u64>, Vec<u64>) {
    cx.update(|window, cx| {
        let cached = seen
            .iter()
            .filter(|i| i.is_asset_cached(cx))
            .map(|i| i.id())
            .collect();
        let tiled = seen
            .iter()
            .filter(|i| {
                renders
                    .get(&i.id())
                    .is_some_and(|r| window.has_image_atlas_entry(r))
            })
            .map(|i| i.id())
            .collect();
        (cached, tiled)
    })
}

#[test]
fn scrolling_past_the_cache_frees_the_formulas_it_drops() {
    const KEPT: usize = 6;
    let mut app = app();
    // 24 turns, a display formula in each reply: about three to a screen.
    let src = FixtureTranscripts::new();
    let mut s = script::Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    for i in 0..24 {
        s.user(&format!("Formula {i}?")).running(true);
        s.text(
            &format!("msg_{i}"),
            &format!("Here:\n\n$$\nx_{{{i}}}^2 + y_{{{i}}}\n$$\n\nThat is formula {i}."),
        );
        s.result().running(false);
    }
    src.insert("s", &s.lines());
    let source: Arc<dyn claudius_chat::TranscriptSource> = Arc::new(src);
    let (view, cx) = app.add_window_view(|_, cx| {
        let v = TranscriptView::new(source, "s", ThemeName::Dark, cx);
        v.math_images().set_capacity(KEPT);
        v
    });
    cx.simulate_resize(size(px(900.), px(500.)));
    settle(cx);
    let mut seen: Vec<Arc<Image>> = Vec::new();
    let mut renders: HashMap<u64, Arc<RenderImage>> = HashMap::new();
    let mut tiled_ever = 0;
    // From the bottom (where the transcript opens) up to the first turn.
    for _ in 0..30 {
        cx.update(|window, cx| {
            for img in view.read(cx).math_images().images() {
                // Only what GPUI already loaded: fetching would load it.
                if img.is_asset_cached(cx)
                    && let Some(r) = img.clone().get_render_image(window, cx)
                {
                    renders.entry(img.id()).or_insert(r);
                }
                if !seen.iter().any(|s| s.id() == img.id()) {
                    seen.push(img);
                }
            }
        });
        let (cached, tiled) = held(&seen, &renders, cx);
        assert!(cached.len() <= KEPT, "{} images cached", cached.len());
        assert!(tiled.len() <= KEPT, "{} images in the atlas", tiled.len());
        tiled_ever = tiled_ever.max(tiled.len());
        cx.simulate_event(ScrollEvent {
            position: point(px(450.), px(250.)),
            delta: ScrollDelta::Pixels(point(px(0.), px(200.))),
            modifiers: Modifiers::default(),
            touch_phase: TouchPhase::Moved,
            source: ScrollSource::Pointer,
        });
        settle(cx);
    }
    assert!(
        at(cx, "math-image", "x_{0}^2 + y_{0}").is_some(),
        "scrolled to the first turn"
    );
    assert!(
        seen.len() >= 3 * KEPT,
        "drew {} formulas, more than the {KEPT} kept",
        seen.len()
    );
    // The check sees tiles: the formulas on screen have them.
    assert!(tiled_ever > 0, "no formula ever had an atlas tile");
    let kept: HashSet<u64> = cx.update(|_, cx| {
        let images = view.read(cx).math_images().images();
        images.iter().map(|i| i.id()).collect()
    });
    assert_eq!(kept.len(), KEPT, "the cache is full, and no fuller");
    let (cached, tiled) = held(&seen, &renders, cx);
    let dropped: Vec<&Arc<Image>> = seen.iter().filter(|i| !kept.contains(&i.id())).collect();
    assert!(dropped.len() >= 2 * KEPT, "{} dropped", dropped.len());
    for img in dropped {
        assert!(
            !cached.contains(&img.id()),
            "a dropped formula is still decoded"
        );
        assert!(
            !tiled.contains(&img.id()),
            "a dropped formula still has tiles"
        );
    }
    // A dropped formula scrolled back into view is drawn again.
    let before = rendered(&view, cx);
    for _ in 0..30 {
        cx.simulate_event(ScrollEvent {
            position: point(px(450.), px(250.)),
            delta: ScrollDelta::Pixels(point(px(0.), px(-200.))),
            modifiers: Modifiers::default(),
            touch_phase: TouchPhase::Moved,
            source: ScrollSource::Pointer,
        });
        settle(cx);
    }
    image(cx, "x_{23}^2 + y_{23}");
    assert!(rendered(&view, cx) > before);
}

/// gpui-base measures an inline formula's box rounded to device pixels and
/// draws the TeX as text when the baseline lies below that box; a depthless
/// formula's baseline is its bottom, so `A`, `x^{y^{(...)}}` and
/// `x^{\binom{n}{k}}` (heights that round down at this size) showed as TeX.
#[test]
fn a_depthless_inline_formula_is_drawn_not_shown_as_tex() {
    let mut app = app();
    let texs = [
        r"x_{\left( \sum_i a_i \right)}",
        r"\frac{\left( \sum_{i} x \right)}{2}",
        r"x^{y^{\left( \sum_i a \right)}}",
        r"x^{\binom{n}{k}}",
        "x^2",
        r"e^{i\pi}",
        r"\hat{x}",
        "A",
        r"\xrightarrow{f}",
    ];
    let reply = format!(
        "Inline: {}, in a line of text long enough to wrap onto a second line.",
        texs.map(|t| format!("$${t}$$")).join(", ")
    );
    let (_, cx) = open(&mut app, "q", &reply);
    assert_eq!(cx.update(|window, _| window.scale_factor()), 2.0);
    let as_text: Vec<_> = texs
        .iter()
        .filter(|t| at(cx, "math-image", t).is_none())
        .collect();
    assert!(as_text.is_empty(), "shown as TeX: {as_text:?}");
    // Still on the text's baseline: `A` and `x^2` have no depth, so their
    // bottoms line up (within the half pixel the floor may lift one).
    let (a, x2) = (image(cx, "A"), image(cx, "x^2"));
    assert!((a.bottom() - x2.bottom()).abs() <= px(1.), "{a:?} {x2:?}");
}

/// U22c1: both math chains end in `.a11y()`, so the probe sees each drawn
/// formula: a Math node in the tree, named by its TeX (U05l's mutants M10,
/// no role, and M11, no label, fail here).
#[test]
fn each_drawn_formula_is_a_math_node_named_by_its_tex() {
    use claudius_a11y::{Role, probe};
    probe::enable();
    let mut app = app();
    let (_, cx) = open(
        &mut app,
        "q",
        "Inline $a^2+b^2=c^2$ and a block:\n\n$$\n\\int_0^1 x\\,dx\n$$",
    );
    let math: Vec<(String, Option<Role>, Option<String>, bool)> = cx.update(|window, _| {
        probe::all(window)
            .into_iter()
            .filter(|s| s.path.last().is_some_and(|id| id.starts_with("math-")))
            .map(|s| {
                (
                    s.path.last().unwrap().clone(),
                    s.role(),
                    s.name().map(str::to_owned),
                    s.in_tree(),
                )
            })
            .collect()
    });
    assert_eq!(math.len(), 2, "{math:?}");
    let inline = math
        .iter()
        .find(|(id, ..)| id.starts_with("math-inline-"))
        .expect("the inline formula is probed");
    assert_eq!(inline.1, Some(Role::Math));
    assert_eq!(inline.2.as_deref(), Some("a^2+b^2=c^2"));
    assert!(inline.3, "in the tree");
    let block = math
        .iter()
        .find(|(id, ..)| id.starts_with("math-block-"))
        .expect("the display formula is probed");
    assert_eq!(block.1, Some(Role::Math));
    assert_eq!(block.2.as_deref(), Some("\\int_0^1 x\\,dx"));
    assert!(block.3, "in the tree");
}

/// Logical px per em of the math font: KaTeX's 1.21 of the reply's 14 px
/// text (`inline_formulas_sit_on_the_texts_baseline` checks it).
const EM: f32 = 14. * claudius_chat::math::KATEX_SCALE;

/// Within a pixel: GPUI snaps each edge to the 2x device grid.
fn near(got: Pixels, want: f32, what: &str) {
    assert!(
        (f32::from(got) - want).abs() <= 1.,
        "{what}: {got:?}, want {want}"
    );
}

/// U05z7: ink KaTeX draws past its box (`\smash`'s body, a one-symbol
/// `\mathop` moved by CSS `top`, `\cancel`'s stroke) is the raster's, not
/// the line's. The inline element is KaTeX's box on the text's baseline,
/// which is all gpui-base's line holds; the raster is drawn past it,
/// offset by the ink above the box (until U05z7 the element was the
/// raster).
#[test]
fn an_inline_formula_is_its_box_and_its_ink_is_drawn_past_it() {
    let mut app = app();
    // (tex, KaTeX's height and depth, the raster's), em of the math font
    // (`math_golden`'s `ink_past_katexs_box_is_the_rasters_not_the_lines`).
    let cases = [
        (r"\smash{x^2}", 0.0, 0.0, 0.8141, 0.0),
        (r"\coloneqq", 0.4306, 0.0, 0.4653, 0.0),
        (r"\mathop{\Huge x}", 1.0712, 0.0, 1.0712, 0.2856),
        (r"\cancel{x}", 0.4306, 0.0, 0.6306, 0.2),
        (r"\smash[b]{\rule[-2em]{0.5em}{2em}}", 0.0, 0.0, 0.0, 2.0),
    ];
    let reply = format!(
        "See $$x$$ and {}.",
        cases.map(|c| format!("$${}$$", c.0)).join(" and ")
    );
    let (_, cx) = open(&mut app, "q", &reply);
    // `x` has no depth: its bottom is the line's baseline.
    let x = image(cx, "x");
    near(x.size.height, 0.4306 * EM, "x");
    let baseline = f32::from(x.bottom());
    for (tex, kh, kd, ih, id) in cases {
        let el = at(cx, "math-inline", tex).unwrap_or_else(|| panic!("{tex} is drawn"));
        let img = image(cx, tex);
        near(
            el.size.height,
            ((kh + kd) * EM).max(1.),
            &format!("{tex}'s box"),
        );
        near(el.origin.y, baseline - kh * EM, &format!("{tex}'s box top"));
        near(
            img.origin.y,
            baseline - ih * EM,
            &format!("{tex}'s raster top"),
        );
        near(img.size.height, (ih + id) * EM, &format!("{tex}'s raster"));
        assert_eq!(img.origin.x, el.origin.x, "{tex}");
        assert_eq!(img.size.width, el.size.width, "{tex}");
    }
}

/// U05z7: a line holding a formula whose ink reaches far past its box is
/// as tall as one holding a plain formula (the browser's line holds
/// KaTeX's struts, and its ink overflows). Before U05z7 a smashed 2 em
/// rule made its line 2 em tall.
#[test]
fn ink_past_the_box_does_not_make_the_line_taller() {
    let mut app = app();
    // From the baseline of the paragraph above to the one below.
    let mut pitch = |mid: &str| {
        let (_, cx) = open(
            &mut app,
            "q",
            &format!("One $$a$$ line.\n\nTwo {mid} line.\n\nThree $$b$$ line."),
        );
        f32::from(image(cx, "b").bottom() - image(cx, "a").bottom())
    };
    let plain = pitch("$$c$$");
    for mid in [
        r"$$\smash{\rule{0.5em}{2em}}$$",
        r"$$\smash[b]{\rule[-2em]{0.5em}{2em}}$$",
        r"$$\smash{\left( \frac{\frac{a}{b}}{\frac{c}{d}} \right)}$$",
        r"$$\smash{x^2}$$ and $$\cancel{x}$$ and $$\coloneqq$$",
    ] {
        let got = pitch(mid);
        assert!(
            (got - plain).abs() <= 0.5,
            "{mid}: {got} px, plain {plain} px"
        );
    }
}

/// U05z7b: a display block is Chromium's line and the padding
/// (`.katex-display`'s `0.25em`): `.katex-html` is a block, so its line is
/// at least the struts on it and reaches past them where KaTeX's box does
/// (`math_display_line` holds the line to headless Chromium's). Ink past
/// the block is cut at its edge (`overflow-y: hidden`): the scroller is
/// the block. Until U05z7b the block was the box and its padding, and the
/// scroller reached over the ink (U05z7).
#[test]
fn a_display_block_is_chromiums_line_and_clips_its_ink() {
    let mut app = app();
    // (tex, the raster's height and depth in em, display style; Chromium's
    // baseline from the line's top and the line in px).
    let cases = [
        ("x=1", 0.6444, 0.0, 15., 21.3125),
        (r"\smash{x^2}", 0.8641, 0.0, 15., 20.3125),
        (r"\coloneqq", 0.4653, 0.0, 15., 20.3125),
        (r"\mathop{\Huge x}", 1.0712, 0.2856, 35., 50.5625),
        (r"\cancel{x}", 0.6306, 0.2, 15., 20.3125),
        // Chromium's is 33 / 38.3125: KaTeX 0.16's `\smash` is a `.vlist`
        // table, which grows to a rule's CSS height (not a glyph's).
        (r"\smash{\rule{0.5em}{2em}}", 2.0, 0.0, 15., 20.3125),
        (
            r"\smash[b]{\rule[-2em]{0.5em}{2em}}",
            0.0,
            2.0,
            15.,
            20.3125,
        ),
        (r"\frac{a}{b}", 1.1076, 0.686, 18.765625, 30.375),
    ];
    let reply = cases
        .map(|c| format!("$$\n{}\n$$", c.0))
        .join("\n\nBetween the blocks.\n\n");
    let (_, cx) = open(&mut app, "q", &reply);
    let pad = 14. * 0.25;
    for (tex, ih, id, baseline, line) in cases {
        let block = at(cx, "math-block", tex).unwrap_or_else(|| panic!("{tex} is drawn"));
        let scroll = at(cx, "math-scroll", tex).expect("its scroller");
        let img = image(cx, tex);
        near(
            block.size.height,
            line + 2. * pad,
            &format!("{tex}'s block"),
        );
        // The baseline is the line's, under the padding, and the raster's
        // top is its ink above it.
        let base = f32::from(block.origin.y) + pad + baseline;
        near(img.origin.y, base - ih * EM, &format!("{tex}'s raster top"));
        near(img.size.height, (ih + id) * EM, &format!("{tex}'s raster"));
        // The scroller is the block, so GPUI's scroll mask cuts the ink
        // at the block's edge.
        assert_eq!(scroll, block, "{tex}");
    }
}

/// U05z7a: a zero-width formula (`\mathllap{x}`, `\mathrlap{x}`,
/// `\mathclap{x}`) floors at the 1 px inline box (gpui-base's
/// `InlineMetrics::is_valid` requires `width > 0`), not its ink width,
/// while its raster is drawn at `left = -ink_left * em` with width
/// `ink_width * em` so its ink paints over the surrounding text instead
/// of widening the line.
#[test]
fn a_zero_width_formula_takes_no_width_and_shifts_its_raster() {
    let mut app = app();
    let cases = [
        (r"\mathllap{x}", 0.5715, 0.5715),
        (r"\mathrlap{x}", 0.5715, 0.0),
        (r"\mathclap{x}", 0.5715, 0.5715 / 2.0),
    ];
    let reply = format!(
        "Before $${}$$ and $${}$$ and $${}$$ after.",
        cases[0].0, cases[1].0, cases[2].0,
    );
    let (_, cx) = open(&mut app, "q", &reply);
    for (tex, ink_w, ink_left) in cases {
        let el = at(cx, "math-inline", tex).unwrap_or_else(|| panic!("{tex} is drawn"));
        let img = image(cx, tex);
        assert!(
            f32::from(el.size.width) <= 1.,
            "{tex}'s inline box is the 1 px floor, not its ink: {el:?}"
        );
        near(img.size.width, ink_w * EM, &format!("{tex}'s raster width"));
        near(
            img.origin.x,
            f32::from(el.origin.x) - ink_left * EM,
            &format!("{tex}'s raster left"),
        );
    }

    // A wide zero-width rule (`\mathllap{\rule{4em}{0.5em}}`) does not
    // widen the line between the flanking formulas (unlike before U05z7a,
    // when its box was 4 em wide).
    let wide_lap = r"\mathllap{\rule{4em}{0.5em}}";
    let (_, cx) = open(
        &mut app,
        "q",
        &format!("Inline $$a$$ $${wide_lap}$$ $$b$$ here."),
    );
    let el = at(cx, "math-inline", wide_lap).expect("wide lap is drawn");
    let img = image(cx, wide_lap);
    assert!(
        f32::from(el.size.width) <= 1.,
        "wide lap box is 1 px floor: {el:?}"
    );
    near(img.size.width, 4.0 * EM, "wide lap raster width");
    near(
        img.origin.x,
        f32::from(el.origin.x) - 4.0 * EM,
        "wide lap raster left",
    );

    // Display blocks: the 0-wide box (1 px floor) is centered in the block,
    // and the raster is shifted left by `ink_left * em` from the box's left.
    let display_reply = cases
        .map(|(tex, ..)| format!("$$\n{tex}\n$$"))
        .join("\n\nBetween.\n\n");
    let (_, cx) = open(&mut app, "q", &display_reply);
    for (tex, ink_w, ink_left) in cases {
        let block = at(cx, "math-block", tex).unwrap_or_else(|| panic!("{tex} block is drawn"));
        let img = image(cx, tex);
        near(img.size.width, ink_w * EM, &format!("{tex} display width"));
        near(
            img.origin.x,
            f32::from(block.center().x) - ink_left * EM,
            &format!("{tex} display raster left"),
        );
    }
}
