//! Screenshots of the AskUserQuestion HTML preview (U08b, U08g, U08h,
//! U08i, U08l, U08m, U08o), light and dark, drawn offscreen by gpui's
//! headless Metal renderer: the live ask in a host that stands in for the
//! chat route (as `tests/prompts_view.rs`).
//!
//! `cargo run -p claudius-prompts --example ask_preview_shots -- <out-dir>
//! [<chromium-dir>]` (from rust/app) writes `<theme>-<scene>.png` at 2x
//! and `<theme>-<scene>-canvas.png`, the preview box alone at
//! [`shots::CANVAS_WIDTH`] CSS px. With a `<chromium-dir>` holding
//! `<scene>.png` (the same fragment in Chromium, at 2x and that width), it
//! also writes `<theme>-<scene>-vs-chromium.png`: the native box left,
//! Chromium's right. macOS only.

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

    use claudius_gpui_theme::{ThemeName, icons::IconAssets};
    use claudius_prompts::ask::questions_of;
    use claudius_prompts::target::samples;
    use claudius_prompts::view::preview::HtmlPreview;
    use claudius_prompts::view::style::Colors;
    use claudius_prompts::{ChatPrompts, FixturePrompts, PromptTarget};
    use gpui::{
        AnyWindowHandle, AppContext as _, Bounds, Context, Entity, HeadlessAppContext, IntoElement,
        Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _,
        Pixels, PlatformInput, Point, Render, Styled as _, Window, WindowBounds, WindowOptions,
        div, point, px, size,
    };
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

    struct Host {
        prompts: ChatPrompts,
        bg: gpui::Hsla,
    }

    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .relative()
                .flex()
                .flex_col()
                .bg(self.bg)
                .child(self.prompts.banner.clone())
                .child(div().flex_1())
                .child(self.prompts.inline.clone())
                .child(self.prompts.overlays.clone())
        }
    }

    /// The preview box's width in the canvas-only shots (and the Chromium
    /// page's).
    pub const CANVAS_WIDTH: f32 = 480.0;
    /// The canvas-only shots' backdrop, cropped away.
    const BACKDROP: [u8; 4] = [128, 128, 128, 255];

    /// The preview box alone, on a flat backdrop.
    struct CanvasHost {
        raw: String,
        preview: Option<HtmlPreview>,
        colors: Colors,
    }

    impl Render for CanvasHost {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            HtmlPreview::sync(&mut self.preview, &self.raw, window, cx);
            let canvas = self
                .preview
                .as_ref()
                .map(|p| p.element(&self.colors, window))
                .unwrap_or_else(|| div().into_any_element());
            div()
                .size_full()
                .bg(gpui::rgb(0x808080))
                .p(px(20.))
                .child(div().w(px(CANVAS_WIDTH)).child(canvas))
        }
    }

    struct Scene {
        name: &'static str,
        seed: &'static str,
        /// The option to pick (and focus) before the shot.
        focus: usize,
    }

    const SCENES: [Scene; 5] = [
        Scene {
            name: "ask-preview-table",
            seed: "ask-preview",
            focus: 0,
        },
        Scene {
            name: "ask-preview-cards",
            seed: "ask-preview",
            focus: 1,
        },
        Scene {
            name: "ask-preview-hostile",
            seed: "ask-hostile",
            focus: 0,
        },
        Scene {
            name: "ask-svg-chart",
            seed: "ask-mockup",
            focus: 0,
        },
        Scene {
            name: "ask-mockup-form",
            seed: "ask-mockup",
            focus: 1,
        },
    ];

    /// Fragments shot as the preview box alone (U08l, U08m, U08o, U08k):
    /// `(name, html)`.
    const CANVAS_SCENES: [(&str, &str); 17] = [
        (
            "ask-preview-border-sides",
            concat!(
                r#"<div style="border-width:6px;border-style:solid;border-color:#d33 #2a2 #33d #e90;padding:8px">four colours, 6px</div>"#,
                r#"<div style="margin-top:8px;border:1px solid #ccc;border-top-color:#c96442;border-left:4px solid #2563eb;padding:6px">longhand top colour, a wider left side</div>"#,
                r#"<p style="margin-top:8px;border-top:3px solid #c33;border-bottom:3px solid #0a7f3f;padding:4px">a paragraph, top and bottom</p>"#,
                r#"<div style="margin-top:8px;border:4px solid;border-color:#d33 #2a2;border-radius:10px;padding:8px">rounded, two colours</div>"#,
                r#"<ul style="margin-top:8px;border-left:4px solid #c96442;border-right:4px solid #2563eb;padding:4px 8px"><li>a list, two side colours</li></ul>"#,
                r#"<div style="margin-top:8px;border-style:solid;border-width:2px 8px;border-color:#111 #e90 #111 #e90;padding:6px">2px top and bottom, 8px sides</div>"#,
                r#"<div style="margin-top:8px;border:2px solid #2563eb;border-bottom-color:transparent;padding:6px">bottom transparent</div>"#,
            ),
        ),
        (
            "ask-preview-dotted",
            concat!(
                r#"<div style="border:1px dotted #1a1a1a;padding:6px">1px dotted</div>"#,
                r#"<div style="margin-top:8px;border:2px dotted #1a1a1a;padding:6px">2px dotted</div>"#,
                r#"<div style="margin-top:8px;border:3px dotted #c96442;padding:6px">3px dotted</div>"#,
                r#"<div style="margin-top:8px;border:4px dotted #2563eb;padding:6px">4px dotted</div>"#,
                r#"<div style="margin-top:8px;border:6px dotted #0a7f3f;padding:6px">6px dotted</div>"#,
                r#"<div style="margin-top:8px;border:3px dotted #c96442;border-radius:12px;padding:8px">3px dotted, radius 12px</div>"#,
                r#"<div style="margin-top:8px;border-top:2px dotted #c33;border-bottom:2px solid #2563eb;border-left:2px dashed #0a7f3f;padding:6px">dotted top, solid bottom, dashed left</div>"#,
                r#"<div style="margin-top:8px;width:101px;height:37px;border:5px dotted #1a1a1a"></div>"#,
            ),
        ),
        (
            "ask-preview-dotted-table",
            concat!(
                r#"<table style="border:1px solid #999"><tr><td style="padding:6px;border-right:2px dotted #c33">dotted right</td><td style="padding:6px">b</td></tr>"#,
                r#"<tr><td style="padding:6px;border-top:3px dotted #2563eb">dotted top</td><td style="padding:6px;border:1px dashed #0a7f3f">dashed cell</td></tr></table>"#,
                r#"<table style="margin-top:12px;border-collapse:collapse"><tr><td style="padding:6px;border-right:3px dotted #c33">dotted</td>"#,
                r#"<td style="padding:6px;border-left:3px dashed #2563eb">dashed wins</td></tr></table>"#,
            ),
        ),
        (
            "ask-preview-dashed",
            concat!(
                r#"<div style="border:1px dashed #1a1a1a;padding:6px">1px dashed</div>"#,
                r#"<div style="margin-top:8px;border:2px dashed #1a1a1a;padding:6px">2px dashed</div>"#,
                r#"<div style="margin-top:8px;border:3px dashed #c96442;padding:6px">3px dashed</div>"#,
                r#"<div style="margin-top:8px;border:4px dashed #2563eb;padding:6px">4px dashed</div>"#,
                r#"<div style="margin-top:8px;border:6px dashed #0a7f3f;padding:6px">6px dashed</div>"#,
                r#"<div style="margin-top:8px;border:3px dashed #c96442;border-radius:12px;padding:8px">3px dashed, radius 12px</div>"#,
                r#"<div style="margin-top:8px;border-top:3px dashed #c33;padding:6px">3px dashed top only</div>"#,
                r#"<div style="margin-top:8px;width:101px;height:37px;border:5px dashed #1a1a1a"></div>"#,
                r#"<table style="margin-top:12px;border-collapse:collapse"><tr><td style="padding:6px;border-right:2px dashed #c33">dashed strip</td>"#,
                r#"<td style="padding:6px">b</td></tr></table>"#,
            ),
        ),
        (
            // U08k3: `double` at 1 to 9 px; the 3-D styles at 4 and 8 px in
            // a dark colour and the page's border colour; rounded, mixed and
            // `currentColor` boxes; collapsed table edges.
            "ask-preview-double-3d",
            concat!(
                r#"<div style="display:flex;gap:8px">"#,
                r#"<div style="width:80px;height:36px;border:1px double #1a1a1a"></div>"#,
                r#"<div style="width:80px;height:36px;border:2px double #1a1a1a"></div>"#,
                r#"<div style="width:80px;height:36px;border:3px double #1a1a1a"></div>"#,
                r#"<div style="width:80px;height:36px;border:6px double #1a1a1a"></div>"#,
                r#"<div style="width:80px;height:36px;border:9px double #1a1a1a"></div></div>"#,
                r#"<div style="margin-top:8px;display:flex;gap:8px">"#,
                r#"<div style="width:104px;height:36px;border:4px groove #1a1a1a"></div>"#,
                r#"<div style="width:104px;height:36px;border:8px groove #1a1a1a"></div>"#,
                r#"<div style="width:104px;height:36px;border-width:4px;border-style:groove"></div>"#,
                r#"<div style="width:104px;height:36px;border-width:8px;border-style:groove"></div></div>"#,
                r#"<div style="margin-top:8px;display:flex;gap:8px">"#,
                r#"<div style="width:104px;height:36px;border:4px ridge #1a1a1a"></div>"#,
                r#"<div style="width:104px;height:36px;border:8px ridge #1a1a1a"></div>"#,
                r#"<div style="width:104px;height:36px;border-width:4px;border-style:ridge"></div>"#,
                r#"<div style="width:104px;height:36px;border-width:8px;border-style:ridge"></div></div>"#,
                r#"<div style="margin-top:8px;display:flex;gap:8px">"#,
                r#"<div style="width:104px;height:36px;border:4px inset #1a1a1a"></div>"#,
                r#"<div style="width:104px;height:36px;border:8px inset #1a1a1a"></div>"#,
                r#"<div style="width:104px;height:36px;border-width:4px;border-style:inset"></div>"#,
                r#"<div style="width:104px;height:36px;border-width:8px;border-style:inset"></div></div>"#,
                r#"<div style="margin-top:8px;display:flex;gap:8px">"#,
                r#"<div style="width:104px;height:36px;border:4px outset #1a1a1a"></div>"#,
                r#"<div style="width:104px;height:36px;border:8px outset #1a1a1a"></div>"#,
                r#"<div style="width:104px;height:36px;border-width:4px;border-style:outset"></div>"#,
                r#"<div style="width:104px;height:36px;border-width:8px;border-style:outset"></div></div>"#,
                r#"<div style="margin-top:8px;display:flex;gap:8px">"#,
                r#"<div style="width:84px;height:40px;border:6px double #2563eb;border-radius:14px"></div>"#,
                r#"<div style="width:84px;height:40px;border:8px ridge #c96442;border-radius:14px"></div>"#,
                r#"<div style="width:84px;height:40px;border:8px inset #c96442;border-radius:14px"></div>"#,
                r#"<div style="width:84px;height:40px;border:9px solid #1a1a1a;border-top-style:double"></div>"#,
                r#"<div style="width:84px;height:40px;border:6px outset"></div></div>"#,
                r#"<table style="margin-top:10px;border-collapse:collapse"><tr>"#,
                r#"<td style="padding:6px 10px;border-right:6px double #c33">double</td>"#,
                r#"<td style="padding:6px 10px;border-left:6px solid #2563eb;border-right:8px ridge #c96442">beats solid</td>"#,
                r#"<td style="padding:6px 10px;border-bottom:8px inset #2563eb">inset as ridge</td></tr></table>"#,
            ),
        ),
        (
            // U08k8, U08k9: collapsed-table junctions as Chromium paints
            // them (each edge whole, in its order, reaching into the
            // junctions it wins), and `border-style: hidden`.
            "ask-preview-table-junctions",
            concat!(
                r#"<div style="display:flex;gap:12px;align-items:flex-start">"#,
                r#"<table><tr><td style="padding:10px 15px;border:6px solid #e11"></td><td style="padding:10px 15px;border:6px solid #0a0"></td></tr>"#,
                r#"<tr><td style="padding:10px 15px;border:6px solid #22d"></td><td style="padding:10px 15px;border:6px solid #f80"></td></tr></table>"#,
                r#"<table><tr><td style="padding:10px 15px;border:9px double #e11"></td><td style="padding:10px 15px;border:9px double #0a0"></td></tr>"#,
                r#"<tr><td style="padding:10px 15px;border:9px double #22d"></td><td style="padding:10px 15px;border:9px double #f80"></td></tr></table>"#,
                r#"<table><tr><td style="padding:10px 15px;border:8px ridge #c96442"></td><td style="padding:10px 15px;border:8px ridge #c96442"></td></tr>"#,
                r#"<tr><td style="padding:10px 15px;border:8px ridge #c96442"></td><td style="padding:10px 15px;border:8px ridge #c96442"></td></tr></table>"#,
                r#"<table><tr><td style="padding:10px 15px;border:8px solid;border-color:#e11 #0a0 #22d #f80"></td><td style="padding:10px 15px;border:8px solid;border-color:#e11 #0a0 #22d #f80"></td></tr>"#,
                r#"<tr><td style="padding:10px 15px;border:8px solid;border-color:#e11 #0a0 #22d #f80"></td><td style="padding:10px 15px;border:8px solid;border-color:#e11 #0a0 #22d #f80"></td></tr></table></div>"#,
                r#"<div style="margin-top:12px;display:flex;gap:12px;align-items:flex-start">"#,
                r#"<table><tr><td style="padding:10px 15px;border:2px solid #e11"></td><td style="padding:10px 15px;border:4px solid #0a0"></td></tr>"#,
                r#"<tr><td style="padding:10px 15px;border:6px solid #22d"></td><td style="padding:10px 15px;border:8px solid #f80"></td></tr></table>"#,
                r#"<table><tr><td style="padding:10px 15px;border:3px dotted #22d"></td><td style="padding:10px 15px;border:3px dotted #22d"></td></tr>"#,
                r#"<tr><td style="padding:10px 15px;border:3px dashed #e11"></td><td style="padding:10px 15px;border:3px dashed #e11"></td></tr></table>"#,
                r#"<table><tr><td style="padding:10px 15px;border:6px double #e11"></td><td style="padding:10px 15px;border:6px solid #0a0"></td></tr>"#,
                r#"<tr><td style="padding:10px 15px;border:6px dashed #22d"></td><td style="padding:10px 15px;border:6px ridge #f80"></td></tr></table>"#,
                r#"<table><tr><td style="padding:10px 15px;border:4px solid #1a1a1a;border-bottom-style:hidden"></td><td style="padding:10px 15px;border:6px double #e11"></td></tr>"#,
                r#"<tr><td style="padding:10px 15px;border:6px solid #22d"></td><td style="padding:10px 15px;border:8px ridge #f80"></td></tr></table></div>"#,
                r#"<div style="margin-top:12px;display:flex;gap:12px;align-items:flex-start">"#,
                r#"<table style="border:6px solid #e11"><tr><td style="padding:10px 15px;border:2px solid #22d"></td><td style="padding:10px 15px;border:2px solid #22d"></td></tr>"#,
                r#"<tr><td style="padding:10px 15px;border:2px solid #22d"></td><td style="padding:10px 15px;border:2px solid #22d"></td></tr></table>"#,
                r#"<table><thead style="border:6px solid #e11"><tr><td style="padding:10px 15px;border:2px solid #1a1a1a"></td><td style="padding:10px 15px;border:2px solid #1a1a1a"></td></tr></thead>"#,
                r#"<tbody style="border:4px solid #22d"><tr style="border:8px solid #0a0"><td style="padding:10px 15px;border:2px solid #1a1a1a"></td><td style="padding:10px 15px;border:2px solid #1a1a1a"></td></tr></tbody></table>"#,
                r#"<table><tr><td style="padding:10px 15px;border:8px solid rgba(238,17,17,0.5)"></td><td style="padding:10px 15px;border:8px solid rgba(238,17,17,0.5)"></td></tr>"#,
                r#"<tr><td style="padding:10px 15px;border:8px solid rgba(238,17,17,0.5)"></td><td style="padding:10px 15px;border:8px solid rgba(238,17,17,0.5)"></td></tr></table>"#,
                r#"<table><tr><td style="padding:10px 15px;border:8px solid #e11"></td><td style="padding:10px 15px;border-left:hidden"></td></tr>"#,
                r#"<tr><td style="padding:10px 15px;border:8px double #22d;border-right-style:hidden"></td><td style="padding:10px 15px;border:2px dotted #0a0"></td></tr></table></div>"#,
                r#"<table style="margin-top:12px"><tr><td style="padding:6px 10px;border:6px solid #e11">a</td><td style="padding:6px 10px;border-right:6px double #22d">b</td>"#,
                r#"<td rowspan="2" style="padding:6px 10px;border:4px solid #0a0">rowspan</td></tr>"#,
                r#"<tr><td colspan="2" style="padding:6px 10px;border:3px dotted #f80">colspan</td></tr></table>"#,
            ),
        ),
        (
            "ask-preview-italic",
            concat!(
                r#"<p style="font-size:28px;line-height:36px">Upright <i>italic</i> <b><em>bold italic</em></b></p>"#,
                r#"<p>Body text with <em>an emphasized phrase</em>, <span style="font-style:italic;font-weight:500">medium italic</span> and "#,
                r#"<span style="font-style:italic;font-weight:600">semibold italic</span>.</p>"#,
                r#"<p><code>mono <i>italic</i> <b><i>bold</i></b></code> and <i>an italic <a href="https://example.com">link</a> that wraps "#,
                r#"onto a second line of the paragraph, slanted throughout</i>.</p>"#,
                r#"<pre style="margin-top:6px">fn <i>slanted</i>(x: u8) {}</pre>"#,
            ),
        ),
        (
            "ask-preview-styled-table",
            concat!(
                r#"<table style="width:100%;border:1px solid #d8d4cc">"#,
                r#"<thead><tr style="background:#f4f1ea">"#,
                r#"<th style="padding:6px 10px;text-align:left">Plan</th>"#,
                r#"<th style="padding:6px 10px">Seats</th>"#,
                r#"<th style="padding:6px 10px;text-align:right">Price</th></tr></thead>"#,
                r#"<tbody><tr><td style="padding:6px 10px;border-top:1px solid #d8d4cc">Starter</td>"#,
                r#"<td style="padding:6px 10px;border-top:1px solid #d8d4cc;text-align:center">1</td>"#,
                r#"<td style="padding:6px 10px;border-top:1px solid #d8d4cc;text-align:right">$0</td></tr>"#,
                r#"<tr style="background:#eef6ff">"#,
                r#"<td style="padding:6px 10px;border-top:1px solid #d8d4cc"><b>Team</b><br>"#,
                r#"<span style="color:#6b6b6b;font-size:12px">most popular</span></td>"#,
                r#"<td style="padding:6px 10px;border-top:1px solid #d8d4cc;text-align:center">5</td>"#,
                r#"<td style="padding:6px 10px;border-top:1px solid #d8d4cc;text-align:right;color:#0a7f3f;font-weight:600">$40</td></tr>"#,
                r#"<tr><td colspan="2" style="padding:6px 10px;border-top:2px solid #1a1a1a;font-weight:600">Total</td>"#,
                r#"<td style="padding:6px 10px;border-top:2px solid #1a1a1a;text-align:right">$40</td></tr>"#,
                r#"</tbody></table>"#,
                r#"<table style="margin-top:12px;border:1px solid #c33">"#,
                r#"<tr><td style="padding:4px;background:#fee">auto width</td>"#,
                r#"<td style="padding:4px 12px;border-left:1px dashed #c33">shrinks to its text</td></tr></table>"#,
            ),
        ),
        (
            "ask-preview-lists",
            concat!(
                r#"<ul><li>A plain item (preflight: no marker, no indent)</li>"#,
                r#"<li style="padding:4px 8px;background:#f4f1ea;border-left:3px solid #c96442;margin-top:4px">"#,
                r#"A styled item with <b>bold</b> and <a href="https://example.com">a link</a></li>"#,
                r#"<li style="color:#0a7f3f;text-align:right">Right-aligned, green</li></ul>"#,
                r#"<ol style="margin-top:8px;padding-left:16px;border:1px solid #d8d4cc;border-radius:6px">"#,
                r#"<li style="padding:2px 0">First step</li>"#,
                r#"<li style="padding:2px 0;font-weight:600">Second step"#,
                r#"<ul style="padding-left:12px;color:#6b6b6b"><li>nested</li><li style="background:#eef6ff">nested, blue</li></ul></li>"#,
                r#"<li style="display:none">hidden</li></ol>"#,
            ),
        ),
        (
            "ask-preview-baselines",
            concat!(
                r#"<p>Tags: <span style="display:inline-block;padding:2px 6px;border:1px solid #d8d4cc;border-radius:4px;background:#f4f1ea">new</span> "#,
                r#"<span style="padding:2px 6px;border-radius:4px;background:#eef;font-size:12px">small chip</span> and "#,
                r##"<span style="font-size:22px">big</span> text <svg width="12" height="12" style="display:inline-block"><rect width="12" height="12" fill="#c96442"/></svg> end</p>"##,
                r#"<div style="display:flex;align-items:baseline;gap:8px;margin-top:8px"><span style="font-size:28px;font-weight:600">$40</span>"#,
                r#"<span style="color:#666">/ month</span><span style="padding:4px 8px;border:1px solid #d8d4cc;border-radius:6px;font-size:12px">billed yearly</span></div>"#,
                r#"<div style="display:flex;align-items:baseline;gap:6px;margin-top:8px"><div style="padding:8px;border:1px solid #ccc"><b>Card</b><br>two lines</div>"#,
                r#"<span>beside</span><div style="width:20px;height:20px;background:#3a7"></div><span style="font-size:11px;color:#666">small</span></div>"#,
                r#"<p style="margin-top:8px"><span style="display:inline-block;padding:4px 8px;background:#eef6ff;border-radius:4px;width:90px">a chip that wraps onto lines</span> after a two-line chip</p>"#,
                r#"<p style="margin-top:8px"><code>code</code> beside <span style="display:inline-block;padding:2px 4px;border:1px solid #ccc;font-size:18px">18px</span> <button style="padding:2px 8px;border:1px solid #999;border-radius:4px">Button</button></p>"#,
                r#"<ul style="list-style:square inside;margin-top:8px"><li>inside square</li></ul>"#,
            ),
        ),
        (
            "ask-preview-svg-effects",
            concat!(
                r##"<svg width="440" height="150" viewBox="0 0 440 150"><defs>"##,
                r##"<filter id="shadow" x="-20%" y="-20%" width="140%" height="140%"><feDropShadow dx="3" dy="4" stdDeviation="4" flood-color="#000" flood-opacity="0.35"/></filter>"##,
                r##"<filter id="blur"><feGaussianBlur stdDeviation="3"/></filter>"##,
                r##"<filter id="glow"><feMorphology operator="dilate" radius="2" in="SourceAlpha" result="d"/><feFlood flood-color="#c96442"/>"##,
                r##"<feComposite in2="d" operator="in"/><feMerge><feMergeNode/><feMergeNode in="SourceGraphic"/></feMerge></filter>"##,
                r##"<filter id="gray"><feColorMatrix type="saturate" values="0"/></filter>"##,
                r##"<pattern id="stripes" width="8" height="8" patternUnits="userSpaceOnUse" patternTransform="rotate(45)"><rect width="4" height="8" fill="#2563eb"/></pattern>"##,
                r##"<pattern id="dots" width="12" height="12" patternUnits="userSpaceOnUse"><circle cx="6" cy="6" r="3" fill="#c96442"/></pattern></defs>"##,
                r##"<rect x="10" y="10" width="100" height="60" rx="8" fill="#fff" stroke="#d8d4cc" filter="url(#shadow)"/>"##,
                r##"<circle cx="180" cy="40" r="28" fill="#2563eb" filter="url(#blur)"/>"##,
                r##"<text x="230" y="50" font-size="22" font-weight="700" fill="#fff" filter="url(#glow)">Glow</text>"##,
                r##"<rect x="320" y="10" width="110" height="60" fill="#c96442" filter="url(#gray)"/>"##,
                r##"<rect x="10" y="85" width="200" height="55" fill="url(#stripes)" stroke="#1a1a1a"/>"##,
                r##"<rect x="230" y="85" width="200" height="55" fill="url(#dots)" stroke="#1a1a1a"/></svg>"##,
            ),
        ),
        (
            "ask-preview-markers",
            concat!(
                r#"<ul style="list-style:disc;padding-left:40px"><li>disc item</li><li style="color:#c96442">coloured disc</li></ul>"#,
                r#"<ul style="list-style:circle;padding-left:40px"><li>circle item</li></ul>"#,
                r#"<ul style="list-style:square;padding-left:40px"><li>square item</li></ul>"#,
                r#"<ol style="list-style:decimal;padding-left:40px"><li>first</li><li>second</li><li value="10">tenth (value)</li><li>eleventh</li></ol>"#,
                r#"<ol style="list-style:upper-roman;padding-left:40px" start="4"><li>four</li><li>five</li></ol>"#,
                r#"<ol style="list-style:lower-alpha;padding-left:40px" reversed><li>c</li><li>b</li><li>a</li></ol>"#,
                r#"<ul style="list-style:disc;padding-left:40px;font-size:28px"><li>big disc</li></ul>"#,
                r#"<ul style="list-style:square inside"><li>inside square</li></ul>"#,
                r#"<ol style="list-style:decimal inside"><li>inside decimal</li></ol>"#,
                r#"<ul style="list-style:disc;padding-left:24px"><li><p style="font-weight:600">a block first</p><p>then more</p></li></ul>"#,
                r#"<ul style="list-style:none;padding-left:40px"><li>none</li></ul>"#,
            ),
        ),
        (
            "ask-preview-svg-img",
            concat!(
                r#"<p>Own size, then <code>width="80"</code>, then base64 with a CSS width:</p>"#,
                r#"<img src="data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' width='40' height='20'><rect width='20' height='20' fill='red'/><rect x='20' width='20' height='20' fill='blue'/></svg>">"#,
                r#"<img width="80" src="data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' width='40' height='20'><rect width='20' height='20' fill='green'/><rect x='20' width='20' height='20' fill='blue'/></svg>">"#,
                r#"<img style="width:50px" src="data:image/svg+xml;base64,PHN2ZyB4bWxucz0naHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmcnIHdpZHRoPScxMCcgaGVpZ2h0PSc1Jz48cmVjdCB3aWR0aD0nMTAnIGhlaWdodD0nNScgZmlsbD0nbWFnZW50YScvPjwvc3ZnPg==">"#,
                r#"<p>Percent-encoded, then a viewBox alone (fills the line):</p>"#,
                r#"<img src="data:image/svg+xml,%3Csvg xmlns=%22http://www.w3.org/2000/svg%22 width=%2224%22 height=%2212%22%3E%3Crect width=%2224%22 height=%2212%22 fill=%22%23f0c000%22/%3E%3C/svg%3E">"#,
                r#"<img src="data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 40 4'><rect width='40' height='4' rx='2' fill='orange'/></svg>">"#,
                r#"<p>Hostile (script, foreignObject, external image and link dropped):</p>"#,
                r#"<img width="120" src="data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' xmlns:xlink='http://www.w3.org/1999/xlink' width='60' height='20'><script>alert(1)</script><rect width='60' height='20' fill='%23ddd'/><image href='https://example.com/x.png' width='60' height='20'/><foreignObject width='60' height='20'><p>html</p></foreignObject><a xlink:href='javascript:alert(1)'><circle cx='30' cy='10' r='8' fill='purple'/></a></svg>">"#,
                r#"<p>No <code>xmlns</code>: a broken image, so its alt:</p>"#,
                r#"<img alt="broken" src="data:image/svg+xml,<svg width='30' height='30'><rect width='30' height='30'/></svg>">"#,
            ),
        ),
        (
            "ask-preview-rounded-dots",
            concat!(
                r#"<div style="display:flex;flex-wrap:wrap;gap:12px">"#,
                r#"<div style="flex:none;width:104px;height:56px;border-style:dotted;border-color:#000;border-width:1px;border-radius:6px"></div>"#,
                r#"<div style="flex:none;width:104px;height:56px;border-style:dotted;border-color:#000;border-width:1px;border-radius:12px"></div>"#,
                r#"<div style="flex:none;width:104px;height:56px;border-style:dotted;border-color:#000;border-width:1px;border-radius:24px"></div>"#,
                r#"<div style="flex:none;width:104px;height:56px;border-style:dotted;border-color:#000;border-width:2px;border-radius:6px"></div>"#,
                r#"<div style="flex:none;width:104px;height:56px;border-style:dotted;border-color:#000;border-width:2px;border-radius:12px"></div>"#,
                r#"<div style="flex:none;width:104px;height:56px;border-style:dotted;border-color:#000;border-width:2px;border-radius:24px"></div>"#,
                r#"<div style="flex:none;width:104px;height:56px;border-style:dotted;border-color:#000;border-width:3px;border-radius:6px"></div>"#,
                r#"<div style="flex:none;width:104px;height:56px;border-style:dotted;border-color:#000;border-width:3px;border-radius:12px"></div>"#,
                r#"<div style="flex:none;width:104px;height:56px;border-style:dotted;border-color:#000;border-width:3px;border-radius:24px"></div>"#,
                r#"<div style="flex:none;width:104px;height:56px;border-style:dotted;border-color:#000;border-width:5px;border-radius:6px"></div>"#,
                r#"<div style="flex:none;width:104px;height:56px;border-style:dotted;border-color:#000;border-width:5px;border-radius:12px"></div>"#,
                r#"<div style="flex:none;width:104px;height:56px;border-style:dotted;border-color:#000;border-width:5px;border-radius:24px"></div>"#,
                r#"<div style="flex:none;width:104px;height:56px;border-style:dotted;border-color:#000;border-width:6px;border-radius:6px"></div>"#,
                r#"<div style="flex:none;width:104px;height:56px;border-style:dotted;border-color:#000;border-width:6px;border-radius:12px"></div>"#,
                r#"<div style="flex:none;width:104px;height:56px;border-style:dotted;border-color:#000;border-width:6px;border-radius:24px"></div>"#,
                r#"<div style="flex:none;width:104px;height:56px;border-style:dashed;border-color:#000;border-width:2px;border-radius:6px"></div>"#,
                r#"<div style="flex:none;width:104px;height:56px;border-style:dashed;border-color:#000;border-width:2px;border-radius:12px"></div>"#,
                r#"<div style="flex:none;width:104px;height:56px;border-style:dashed;border-color:#000;border-width:2px;border-radius:24px"></div>"#,
                r#"<div style="flex:none;width:104px;height:56px;border-style:dashed;border-color:#000;border-width:3px;border-radius:6px"></div>"#,
                r#"<div style="flex:none;width:104px;height:56px;border-style:dashed;border-color:#000;border-width:3px;border-radius:12px"></div>"#,
                r#"<div style="flex:none;width:104px;height:56px;border-style:dashed;border-color:#000;border-width:3px;border-radius:24px"></div>"#,
                r#"<div style="flex:none;width:104px;height:56px;border-style:dashed;border-color:#000;border-width:6px;border-radius:6px"></div>"#,
                r#"<div style="flex:none;width:104px;height:56px;border-style:dashed;border-color:#000;border-width:6px;border-radius:12px"></div>"#,
                r#"<div style="flex:none;width:104px;height:56px;border-style:dashed;border-color:#000;border-width:6px;border-radius:24px"></div>"#,
                r#"<div style="flex:none;width:104px;height:56px;border-style:dotted;border-color:#000;border-width:6px 2px;border-radius:12px"></div>"#,
                r#"<div style="flex:none;width:104px;height:56px;border-style:dashed;border-color:#000;border-width:6px 2px;border-radius:12px"></div>"#,
                r#"</div>"#,
            ),
        ),
        (
            // U08k4: round dots at 4, 5, 6 and 8 px, straight and rounded, placed
            // where Chromium places them (not snapped to device pixels).
            "ask-preview-dot-sizes",
            concat!(
                r#"<div style="display:flex;flex-wrap:wrap;gap:12px">"#,
                r#"<div style="flex:none;width:97px;height:45px;border:4px dotted #000"></div>"#,
                r#"<div style="flex:none;width:103px;height:47px;border:5px dotted #000"></div>"#,
                r#"<div style="flex:none;width:107px;height:49px;border:6px dotted #000"></div>"#,
                r#"<div style="flex:none;width:109px;height:53px;border:8px dotted #000"></div>"#,
                r#"<div style="flex:none;width:104px;height:56px;border:4px dotted #000;border-radius:12px"></div>"#,
                r#"<div style="flex:none;width:104px;height:56px;border:5px dotted #000;border-radius:12px"></div>"#,
                r#"<div style="flex:none;width:104px;height:56px;border:6px dotted #000;border-radius:12px"></div>"#,
                r#"<div style="flex:none;width:104px;height:56px;border:8px dotted #000;border-radius:16px"></div>"#,
                r#"<div style="flex:none;width:104px;height:56px;border:4px dotted #000;border-radius:6px"></div>"#,
                r#"<div style="flex:none;width:104px;height:56px;border:6px dotted #000;border-radius:20px"></div>"#,
                r#"<div style="flex:none;width:104px;height:56px;border:8px dotted #000;border-radius:24px"></div>"#,
                r#"<div style="flex:none;width:104px;height:56px;border:8px dotted #000;border-radius:12px"></div>"#,
                r#"</div>"#,
            ),
        ),
        (
            "ask-preview-rounded-corners",
            concat!(
                r#"<div style="display:flex;flex-wrap:wrap;gap:12px">"#,
                r#"<div style="flex:none;width:104px;height:56px;border-style:dotted;border-color:#000;border-width:6px;border-radius:6px"></div>"#,
                r#"<div style="flex:none;width:104px;height:56px;border-style:dashed;border-color:#000;border-width:6px;border-radius:6px"></div>"#,
                r#"<div style="flex:none;width:104px;height:56px;border-style:dotted;border-color:#000;border-width:3px;border-radius:3px"></div>"#,
                r#"<div style="flex:none;width:104px;height:56px;border-style:dotted;border-color:#000;border-width:5px;border-radius:4px"></div>"#,
                r#"<div style="flex:none;width:104px;height:56px;border-style:dashed;border-color:#000;border-width:3px;border-radius:2px"></div>"#,
                r#"<div style="flex:none;width:104px;height:56px;border-style:dashed;border-color:#000;border-width:4px;border-radius:4px"></div>"#,
                r#"<div style="flex:none;width:104px;height:56px;border-style:dotted;border-color:#000;border-width:2px;border-radius:2px"></div>"#,
                r#"<div style="flex:none;width:104px;height:56px;border-style:dotted;border-color:#000;border-width:1px;border-radius:1px"></div>"#,
                r#"<div style="flex:none;width:104px;height:56px;border-style:dotted;border-color:#000;border-width:6px;border-radius:4px 4px 20px 20px"></div>"#,
                r#"<div style="flex:none;width:104px;height:56px;border-style:dashed;border-color:#000;border-width:6px;border-radius:4px 4px 20px 20px"></div>"#,
                r#"<div style="flex:none;width:104px;height:56px;border-style:dashed;border-color:#000;border-width:6px 4px;border-radius:4px"></div>"#,
                r#"<div style="flex:none;width:104px;height:56px;border-style:dotted;border-color:#c00 #00c;border-width:6px;border-radius:6px"></div>"#,
                r#"<div style="flex:none;width:104px;height:56px;border-style:dashed;border-color:#000;border-width:5px;border-radius:4px 4px 4px 20px"></div>"#,
                r#"<div style="flex:none;width:104px;height:56px;border-style:dotted;border-color:#000;border-width:6px 2px;border-radius:12px"></div>"#,
                r#"<div style="flex:none;width:104px;height:56px;border-style:dashed;border-color:#000;border-width:6px 2px;border-radius:12px"></div>"#,
                r#"<div style="flex:none;width:104px;height:56px;border-style:dashed;border-color:#000;border-width:2px 6px;border-radius:12px"></div>"#,
                r#"<div style="flex:none;width:104px;height:56px;border-style:dotted;border-color:#000;border-width:3px 1px;border-radius:10px"></div>"#,
                r#"<div style="flex:none;width:104px;height:56px;border-style:dashed;border-color:#000;border-width:4px 2px 6px 3px;border-radius:16px"></div>"#,
                r#"<div style="flex:none;width:104px;height:56px;border-style:dotted;border-color:#000;border-width:8px 3px;border-radius:16px"></div>"#,
                r#"<div style="flex:none;width:104px;height:56px;border-style:dashed;border-color:#000;border-width:3px 1px;border-radius:8px"></div>"#,
                r#"<div style="flex:none;width:104px;height:56px;border-style:dotted;border-color:#000;border-width:2px 4px;border-radius:12px"></div>"#,
                r#"</div>"#,
            ),
        ),
        (
            // U08k12, U08k14, U08k15: collapsed borders as Chromium's
            // half-borders, under the cells' text and over their
            // backgrounds; no line of its own for a column only spans cross,
            // none past the last column a cell starts in.
            "ask-preview-collapsed-halves",
            concat!(
                r#"<table><tr><td style="padding:10px 15px;border:2px solid #e11">ab</td><td style="padding:10px 15px;border:4px solid #0a0">ab</td></tr>"#,
                r#"<tr><td style="padding:10px 15px;border:6px solid #22d">ab</td><td style="padding:10px 15px;border:8px solid #f80">ab</td></tr></table>"#,
                r#"<table style="margin-top:10px"><tr><td style="padding:10px 15px;background:#fc0;border-right:12px double #22d">a</td>"#,
                r#"<td style="padding:10px 15px;background:#0cf;border-bottom:9px dashed #e11">b</td></tr></table>"#,
                r#"<table style="margin-top:10px"><tr><td style="padding:4px;border:10px solid #22d">"#,
                r#"<div style="width:30px;white-space:nowrap;color:#e11">overflowing text</div></td>"#,
                r#"<td style="padding:4px 4px 4px 60px;border:10px solid #22d">b</td></tr></table>"#,
                r#"<table style="margin-top:10px"><tr><td colspan="2" style="padding:6px 10px;border:4px dashed #e11">xxxxxxxxxxxxxxxxxxxx</td>"#,
                r#"<td style="padding:6px 10px;border:4px dashed #e11">yy</td></tr>"#,
                r#"<tr><td colspan="2" style="padding:6px 10px;border:4px dashed #22d">z</td><td style="padding:6px 10px;border:4px dashed #22d">w</td></tr></table>"#,
                r#"<table style="margin-top:10px"><tr><td style="padding:6px 10px;border:4px dotted #e11">a</td>"#,
                r#"<td colspan="3" style="padding:6px 10px;border:4px dotted #22d">bbbbbbbbbbbb</td></tr>"#,
                r#"<tr><td colspan="4" style="padding:6px 10px;border:4px dotted #0a0">c</td></tr></table>"#,
            ),
        ),
    ];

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

    fn shoot(
        theme: ThemeName,
        scene: &Scene,
        out: &Path,
        chromium: Option<&Path>,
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
        let fixture = FixturePrompts::new("s1");
        let unknown = samples::seed(&fixture, scene.seed);
        anyhow::ensure!(unknown.is_empty(), "unknown samples {unknown:?}");
        let target: Arc<dyn PromptTarget> = fixture;
        let bg = cx.update(|cx| gpui_kit::component::ActiveTheme::theme(cx).background);
        let (handle, host): (AnyWindowHandle, Entity<Host>) = cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds {
                        origin: Default::default(),
                        size: size(px(1100.), px(760.)),
                    })),
                    focus: false,
                    show: false,
                    ..Default::default()
                },
                cx,
                |_, cx| {
                    cx.new(|cx| Host {
                        prompts: ChatPrompts::new(target, theme, cx),
                        bg,
                    })
                },
            )
        })?;
        draw(&mut cx, handle)?;
        cx.update_window(handle, |_, _, cx| {
            let prompts = host.read(cx).prompts.clone();
            if let Some(v) = prompts.inline.read(cx).view().cloned() {
                v.update(cx, |v, cx| v.pick(scene.focus, cx));
            }
        })?;
        draw(&mut cx, handle)?;
        let image = cx.capture_screenshot(handle)?;
        let path = out.join(format!("{}-{}.png", theme.id(), scene.name));
        image.save(&path)?;
        // The focused option's preview, alone.
        let ask = {
            let f = FixturePrompts::new("s1");
            samples::seed(&f, scene.seed);
            f.state().ask
        };
        let raw = questions_of(ask.as_ref().and_then(|a| a.get("questions")))
            .first()
            .and_then(|q| q.options.get(scene.focus))
            .and_then(|o| o.preview.clone())
            .unwrap_or_default();
        std::fs::write(out.join(format!("{}.fragment.html", scene.name)), &raw)?;
        let canvas = shoot_canvas(theme, raw, None)?;
        canvas.save(out.join(format!("{}-{}-canvas.png", theme.id(), scene.name)))?;
        side_by_side(theme, scene.name, &canvas, out, chromium)?;
        Ok(path)
    }

    /// `<theme>-<name>-vs-chromium.png`: `canvas` left, Chromium's shot of
    /// the same fragment right (when `chromium` holds one).
    fn side_by_side(
        theme: ThemeName,
        name: &str,
        canvas: &image::RgbaImage,
        out: &Path,
        chromium: Option<&Path>,
    ) -> anyhow::Result<()> {
        if let Some(dir) = chromium
            && let Ok(other) = image::open(dir.join(format!("{name}.png")))
        {
            let other = other.to_rgba8();
            let gap = 24;
            let mut both = image::RgbaImage::from_pixel(
                canvas.width() + gap + other.width(),
                canvas.height().max(other.height()),
                image::Rgba(BACKDROP),
            );
            image::imageops::overlay(&mut both, canvas, 0, 0);
            image::imageops::overlay(&mut both, &other, i64::from(canvas.width() + gap), 0);
            both.save(out.join(format!("{}-{name}-vs-chromium.png", theme.id())))?;
        }
        Ok(())
    }

    /// The preview box for `raw` at [`CANVAS_WIDTH`], cropped to itself;
    /// with `drag`, after a left-button drag between those window points
    /// (U08i's selection).
    fn shoot_canvas(
        theme: ThemeName,
        raw: String,
        drag: Option<(Point<Pixels>, Point<Pixels>)>,
    ) -> anyhow::Result<image::RgbaImage> {
        let mut cx = HeadlessAppContext::with_platform(
            Arc::new(AppleTextSystem::new()),
            Arc::new(IconAssets),
            || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
        );
        cx.update(|cx| {
            gpui_kit::init(cx);
            claudius_gpui_theme::init(theme, cx);
        });
        let handle: AnyWindowHandle = cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds {
                        origin: Default::default(),
                        size: size(px(CANVAS_WIDTH + 40.), px(1000.)),
                    })),
                    focus: false,
                    show: false,
                    ..Default::default()
                },
                cx,
                |_, cx| {
                    cx.new(|_| CanvasHost {
                        raw,
                        preview: None,
                        colors: Colors::of(theme),
                    })
                },
            )
            .map(|(h, _)| h)
        })?;
        draw(&mut cx, handle)?;
        if let Some((from, to)) = drag {
            let events = [
                PlatformInput::MouseDown(MouseDownEvent {
                    button: MouseButton::Left,
                    position: from,
                    modifiers: Modifiers::none(),
                    click_count: 1,
                    first_mouse: false,
                }),
                PlatformInput::MouseMove(MouseMoveEvent {
                    position: point((from.x + to.x) / 2., (from.y + to.y) / 2.),
                    pressed_button: Some(MouseButton::Left),
                    modifiers: Modifiers::none(),
                }),
                PlatformInput::MouseMove(MouseMoveEvent {
                    position: to,
                    pressed_button: Some(MouseButton::Left),
                    modifiers: Modifiers::none(),
                }),
                PlatformInput::MouseUp(MouseUpEvent {
                    button: MouseButton::Left,
                    position: to,
                    modifiers: Modifiers::none(),
                    click_count: 1,
                }),
            ];
            for e in events {
                cx.update_window(handle, |_, window, cx| {
                    window.dispatch_event(e, cx);
                })?;
                draw(&mut cx, handle)?;
            }
        }
        let image = cx.capture_screenshot(handle)?;
        // The bounding box of what isn't backdrop.
        let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
        for (x, y, p) in image.enumerate_pixels() {
            if p.0 != BACKDROP {
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x);
                y1 = y1.max(y);
            }
        }
        anyhow::ensure!(x1 >= x0 && y1 >= y0, "nothing drawn");
        Ok(image::imageops::crop_imm(&image, x0, y0, x1 - x0 + 1, y1 - y0 + 1).to_image())
    }

    /// A preview wider than its pane (U08p): a `<pre>` line past the
    /// canvas's edge.
    const WIDE: &str = concat!(
        r#"<p>The pane scrolls sideways when a line is wider than the canvas:</p>"#,
        r#"<pre style="margin-top:6px;padding:8px;background:#f4f1ea;border-radius:4px">"#,
        r#"rsync -av --delete --exclude target --exclude node_modules ./project/ backup:/srv/backups/project-2026-12-05/  # the end of the line</pre>"#,
        r#"<p style="margin-top:6px">Text below wraps at the canvas.</p>"#,
    );

    /// The live ask with [`WIDE`] as its first option's preview, shot
    /// before and after scrolling its pane `dx` px sideways:
    /// `<theme>-ask-preview-wide[-scrolled].png`. Prints the pane's bounds
    /// (for the Chromium page).
    fn shoot_wide(theme: ThemeName, out: &Path, dx: f32) -> anyhow::Result<()> {
        let mut cx = HeadlessAppContext::with_platform(
            Arc::new(AppleTextSystem::new()),
            Arc::new(IconAssets),
            || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
        );
        cx.update(|cx| {
            gpui_kit::init(cx);
            claudius_gpui_theme::init(theme, cx);
        });
        let fixture = FixturePrompts::new("s1");
        fixture.event(serde_json::json!({
            "type": "ask_user_question",
            "requestId": "a1",
            "toolUseId": "toolu_a1",
            "questions": [{
                "question": "Which command?",
                "header": "Command",
                "options": [
                    { "label": "Long line", "description": "A preview wider than its pane", "preview": WIDE },
                    { "label": "Short", "description": "Fits", "preview": "<p>fits</p>" }
                ],
                "multiSelect": false
            }]
        }));
        let target: Arc<dyn PromptTarget> = fixture;
        let bg = cx.update(|cx| gpui_kit::component::ActiveTheme::theme(cx).background);
        let (handle, host): (AnyWindowHandle, Entity<Host>) = cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds {
                        origin: Default::default(),
                        size: size(px(1100.), px(620.)),
                    })),
                    focus: false,
                    show: false,
                    ..Default::default()
                },
                cx,
                |_, cx| {
                    cx.new(|cx| Host {
                        prompts: ChatPrompts::new(target, theme, cx),
                        bg,
                    })
                },
            )
        })?;
        draw(&mut cx, handle)?;
        let image = cx.capture_screenshot(handle)?;
        image.save(out.join(format!("{}-ask-preview-wide.png", theme.id())))?;
        let scroll = cx.update_window(handle, |_, _, cx| {
            let prompts = host.read(cx).prompts.clone();
            prompts
                .inline
                .read(cx)
                .view()
                .map(|v| v.read(cx).preview_scroll().clone())
        })?;
        let scroll = scroll.ok_or_else(|| anyhow::anyhow!("the live ask"))?;
        scroll.set_offset(point(px(-dx), px(0.)));
        draw(&mut cx, handle)?;
        println!("pane {:?} max {:?}", scroll.bounds(), scroll.max_offset());
        let image = cx.capture_screenshot(handle)?;
        image.save(out.join(format!("{}-ask-preview-wide-scrolled.png", theme.id())))?;
        Ok(())
    }

    /// A selection across paragraphs (U08i): the drag starts in the first
    /// paragraph's "native" and ends inside the second one.
    const SELECTION: &str = concat!(
        r#"<p>Selecting <b>native</b> text, a <a href="https://example.com">link</a> and an "#,
        r#"<span style="display:inline-block;padding:0 6px;border:1px solid #d8d4cc;border-radius:4px;background:#f4f1ea">inline chip</span>.</p>"#,
        r#"<p style="color:#555;margin-top:6px">A second paragraph: the drag ends inside it, past the block boundary.</p>"#,
        r#"<p style="margin-top:6px">Untouched.</p>"#,
    );

    pub fn run() -> anyhow::Result<()> {
        let out = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("usage: ask_preview_shots <out-dir>"))?;
        std::fs::create_dir_all(&out)?;
        let chromium = std::env::args_os().nth(2).map(PathBuf::from);
        // `ASK_SHOTS_ONLY=<part>`: only the canvas scenes whose name holds it.
        let only = std::env::var("ASK_SHOTS_ONLY").ok();
        for theme in [ThemeName::Light, ThemeName::Dark] {
            if only.as_deref().is_none_or(|o| "wide".contains(o)) {
                shoot_wide(theme, &out, 300.)?;
            }
            if only.is_some() {
                for (name, raw) in CANVAS_SCENES {
                    if only.as_deref().is_some_and(|o| !name.contains(o)) {
                        continue;
                    }
                    std::fs::write(out.join(format!("{name}.fragment.html")), raw)?;
                    let canvas = shoot_canvas(theme, raw.to_owned(), None)?;
                    let path = out.join(format!("{}-{name}-canvas.png", theme.id()));
                    canvas.save(&path)?;
                    side_by_side(theme, name, &canvas, &out, chromium.as_deref())?;
                    println!("{}", path.display());
                }
                continue;
            }
            for scene in &SCENES {
                let path = shoot(theme, scene, &out, chromium.as_deref())?;
                println!("{}", path.display());
            }
            for (name, raw) in CANVAS_SCENES {
                std::fs::write(out.join(format!("{name}.fragment.html")), raw)?;
                let canvas = shoot_canvas(theme, raw.to_owned(), None)?;
                let path = out.join(format!("{}-{name}-canvas.png", theme.id()));
                canvas.save(&path)?;
                side_by_side(theme, name, &canvas, &out, chromium.as_deref())?;
                println!("{}", path.display());
            }
            // The canvas's text starts at 20 (margin) + 1 (border) + 12
            // (padding).
            let drag = (
                point(px(33. + 70.), px(43.)),
                point(px(33. + 190.), px(72.)),
            );
            let canvas = shoot_canvas(theme, SELECTION.to_owned(), Some(drag))?;
            let path = out.join(format!("{}-ask-preview-selection-canvas.png", theme.id()));
            canvas.save(&path)?;
            println!("{}", path.display());
        }
        Ok(())
    }
}
