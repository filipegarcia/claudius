//! A reply's markdown images as `MarkdownFilePreview` cards (U21p11f2b), in
//! a headless GPUI window (CoreText): the card is mounted in the reply's
//! markdown, its image is fetched through the preview URL by the host's
//! loader (a fake here, answering a 1x1 PNG), its two buttons share the
//! disclosure, "Open file" opens the Files page and the image zooms into
//! the transcript's lightbox. The `markdown-tmp-image` spec's first half.
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

#[path = "support/samples.rs"]
mod samples;

use std::sync::{Arc, Mutex};

use claudius_chat::TranscriptView;
use claudius_chat::cards::FileLink;
use claudius_chat::fixture::{CARDS_ROOT, DEMO_START_MS, EventLine, FixtureTranscripts};
use claudius_chat::markdown::MarkdownBlocks;
use claudius_chat::rows::Row;
use claudius_chat::script;
use claudius_chat::view::{CardAction, Fetched, ImageLoader};
use claudius_gpui_theme::ThemeName;
use futures::channel::oneshot;
use gpui::{Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;

/// A 1x1 transparent PNG (the spec's `PNG_1X1`).
const PNG_1X1: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0x64, 0x60, 0xf8, 0x5f,
    0x0f, 0x00, 0x02, 0x87, 0x01, 0x80, 0xeb, 0x47, 0xba, 0x92, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

fn app() -> TestAppContext {
    let cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Light, cx);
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

fn drawn(cx: &mut VisualTestContext, selector: &'static str) -> bool {
    cx.debug_bounds(selector).is_some()
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let b = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"));
    cx.simulate_click(b.center(), Modifiers::default());
    settle(cx);
}

fn source(lines: &[EventLine]) -> Arc<FixtureTranscripts> {
    let src = FixtureTranscripts::new();
    src.insert("one", lines);
    Arc::new(src)
}

fn update(
    view: &Entity<TranscriptView>,
    cx: &mut VisualTestContext,
    f: impl FnOnce(&mut TranscriptView, &mut gpui::Context<TranscriptView>),
) {
    cx.update(|_, cx| view.update(cx, f));
    settle(cx);
}

fn read<R>(
    view: &Entity<TranscriptView>,
    cx: &mut VisualTestContext,
    f: impl FnOnce(&TranscriptView) -> R,
) -> R {
    cx.update(|_, cx| f(view.read(cx)))
}

/// A transcript of one turn answering `reply`, in a 1000 x 800 window under
/// a `Root` (the lightbox is a deferred, window-wide element).
fn open<'a>(
    app: &'a mut TestAppContext,
    reply: &str,
) -> (Entity<TranscriptView>, &'a mut VisualTestContext) {
    use gpui::AppContext as _;
    let src = source(&script::turn("one", DEMO_START_MS, "Show me", reply));
    let mut transcript = None;
    let (_, cx) = app.add_window_view(|window, cx| {
        let v = cx.new(|cx| TranscriptView::new(src, "one", ThemeName::Light, cx));
        transcript = Some(v.clone());
        gpui_kit::base::Root::new(v, window, cx)
    });
    cx.simulate_resize(size(px(1000.), px(800.)));
    settle(cx);
    (transcript.unwrap(), cx)
}

/// A loader that answers every URL with the 1x1 PNG and logs it.
fn loader() -> (ImageLoader, Arc<Mutex<Vec<String>>>) {
    let log = Arc::new(Mutex::new(Vec::new()));
    let seen = log.clone();
    let loader: ImageLoader = Arc::new(move |url: &str| {
        seen.lock().unwrap().push(url.to_owned());
        let (tx, rx) = oneshot::channel();
        let _ = tx.send(Some(Fetched {
            content_type: Some("image/png".into()),
            body: PNG_1X1.to_vec(),
        }));
        rx
    });
    (loader, log)
}

/// The reply's markdown block bounds.
fn block(view: &Entity<TranscriptView>, cx: &mut VisualTestContext) -> gpui::Bounds<gpui::Pixels> {
    let state = read(view, cx, |v| {
        v.transcript().rows.iter().find_map(|r| match r {
            Row::Assistant(m) => v.markdown_state(&m.uuid, 0),
            _ => None,
        })
    })
    .expect("the reply's markdown");
    cx.update(|_, cx| state.read(cx).bounds())
}

#[test]
fn a_tmp_image_is_a_card_loaded_through_local_image() {
    let mut app = app();
    let shot = "/tmp/claudius-e2e-img-x/shot.png";
    let (view, cx) = open(
        &mut app,
        &format!("Here is the capture:\n\n![shot]({shot})"),
    );
    // The card, full width, under the text; no workspace, so no "Open file".
    assert!(drawn(cx, "md-preview-card:shot.png"));
    assert!(drawn(cx, "md-preview-chevron:shot.png"));
    assert!(drawn(cx, "md-preview-toggle:shot.png"));
    assert!(!drawn(cx, "md-preview-open:shot.png"));
    let card = cx.debug_bounds("md-preview-card:shot.png").unwrap();
    let text = block(&view, cx);
    assert!(card.origin.y > text.origin.y + px(20.), "{card:?} {text:?}");
    assert!(
        (card.size.width - text.size.width).abs() < px(1.),
        "{card:?} {text:?}"
    );
    // No loader yet: the alt text, as a broken image.
    assert!(drawn(cx, "md-preview-broken:shot.png"));
    assert!(!drawn(cx, "md-preview-image:shot.png"));

    let (loader, log) = loader();
    update(&view, cx, |v, cx| v.set_image_loader(Some(loader), cx));
    let url = "/api/local-image?path=%2Ftmp%2Fclaudius-e2e-img-x%2Fshot.png";
    assert_eq!(*log.lock().unwrap(), vec![url.to_owned()]);
    assert_eq!(read(&view, cx, |v| v.preview_image(url)), Some(true));
    assert!(!drawn(cx, "md-preview-broken:shot.png"));
    let image = cx
        .debug_bounds("md-preview-image:shot.png")
        .expect("the image");
    assert_eq!(image.size.height, px(1.), "the 1x1 PNG decodes to its size");
    // Drawn again, it isn't fetched again.
    settle(cx);
    assert_eq!(log.lock().unwrap().len(), 1);
}

/// A loader that answers every URL with `body`.
fn answering(body: Vec<u8>) -> ImageLoader {
    Arc::new(move |_: &str| {
        let (tx, rx) = oneshot::channel();
        let _ = tx.send(Some(Fetched {
            content_type: Some("image/png".into()),
            body: body.clone(),
        }));
        rx
    })
}

/// GF906: a photo that its metadata turns has an upright box in a reply.
#[test]
fn a_turned_photo_stands_upright_in_a_reply() {
    let mut app = app();
    let (view, cx) = open(&mut app, "![shot](/tmp/shot.png)");
    let loader = answering(samples::turned_photo());
    update(&view, cx, |v, cx| v.set_image_loader(Some(loader), cx));
    let image = cx.debug_bounds("md-preview-image:shot.png").unwrap().size;
    let shape = f32::from(image.width) / f32::from(image.height);
    assert!((shape - 0.75).abs() < 0.01, "{image:?}");
}

/// GF902: a GIF moves in a reply and enlarged, without a draw.
#[test]
fn a_gif_moves_in_a_reply_and_enlarged() {
    let mut app = app();
    let (view, cx) = open(&mut app, "![shot](/tmp/shot.png)");
    let loader = answering(samples::moving_gif());
    update(&view, cx, |v, cx| v.set_image_loader(Some(loader), cx));
    let moves = |cx: &mut VisualTestContext, place: &str| {
        let count = |cx: &mut VisualTestContext| {
            cx.update(|window, _| (window.live_ticks(), window.frames_drawn()))
        };
        let before = count(cx);
        for _ in 0..100 {
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(10));
            cx.run_until_parked();
        }
        let after = count(cx);
        let changes = after.0 - before.0;
        assert!(
            (9..=11).contains(&changes),
            "{place}: {changes} in a second"
        );
        assert_eq!(after.1, before.1, "{place}: no draws");
    };
    moves(cx, "a reply");
    click(cx, "md-preview-zoom:shot.png");
    assert!(drawn(cx, "transcript-lightbox-image"));
    moves(cx, "enlarged");
}

#[test]
fn only_a_new_loader_fetches_again_what_failed() {
    let mut app = app();
    let (view, cx) = open(&mut app, "![shot](/tmp/claudius-e2e-img-x/shot.png)");
    let url = "/api/local-image?path=%2Ftmp%2Fclaudius-e2e-img-x%2Fshot.png";
    // A loader whose server has no image (a 404): the alt text.
    let fails = Arc::new(Mutex::new(0));
    let count = fails.clone();
    let failing: ImageLoader = Arc::new(move |_: &str| {
        *count.lock().unwrap() += 1;
        let (tx, rx) = oneshot::channel();
        let _ = tx.send(None);
        rx
    });
    update(&view, cx, |v, cx| {
        v.set_image_loader(Some(failing.clone()), cx)
    });
    assert_eq!(*fails.lock().unwrap(), 1);
    assert_eq!(read(&view, cx, |v| v.preview_image(url)), Some(false));
    assert!(drawn(cx, "md-preview-broken:shot.png"));
    // The host hands the same loader on every sync: no refetch.
    update(&view, cx, |v, cx| v.set_image_loader(Some(failing), cx));
    assert_eq!(*fails.lock().unwrap(), 1);
    // Another (the chat came up): what failed is fetched again.
    let (loader, log) = loader();
    update(&view, cx, |v, cx| v.set_image_loader(Some(loader), cx));
    assert_eq!(*log.lock().unwrap(), vec![url.to_owned()]);
    assert!(drawn(cx, "md-preview-image:shot.png"));
}

#[test]
fn either_button_collapses_and_expands_the_image() {
    let mut app = app();
    let (view, cx) = open(&mut app, "![shot](/tmp/shot.png)");
    let (loader, log) = loader();
    update(&view, cx, |v, cx| v.set_image_loader(Some(loader), cx));
    assert!(drawn(cx, "md-preview-zoom:shot.png"));
    let open_h = cx
        .debug_bounds("md-preview-card:shot.png")
        .unwrap()
        .size
        .height;

    click(cx, "md-preview-toggle:shot.png");
    assert!(!drawn(cx, "md-preview-zoom:shot.png"), "collapsed");
    let closed_h = cx
        .debug_bounds("md-preview-card:shot.png")
        .unwrap()
        .size
        .height;
    assert!(closed_h < open_h, "{closed_h:?} < {open_h:?}");
    click(cx, "md-preview-chevron:shot.png");
    assert!(drawn(cx, "md-preview-image:shot.png"), "open again");
    click(cx, "md-preview-chevron:shot.png");
    assert!(!drawn(cx, "md-preview-zoom:shot.png"));
    click(cx, "md-preview-toggle:shot.png");
    assert!(drawn(cx, "md-preview-image:shot.png"));
    assert_eq!(log.lock().unwrap().len(), 1, "one fetch per URL");
    assert!(read(&view, cx, |v| v.actions().is_empty()));
}

#[test]
fn a_workspace_image_opens_files_and_zooms_into_the_lightbox() {
    let mut app = app();
    let (view, cx) = open(&mut app, "The layout:\n\n![diagram](docs/diagram.png:4)");
    let (loader, log) = loader();
    update(&view, cx, |v, cx| {
        v.set_image_loader(Some(loader), cx);
        v.set_file_link(
            Some(FileLink {
                workspace_id: "ws1".into(),
                cwd: CARDS_ROOT.into(),
            }),
            cx,
        );
    });
    let url = "/api/workspaces/ws1/files?path=docs%2Fdiagram.png&serve=1";
    assert!(log.lock().unwrap().iter().any(|u| u == url), "{log:?}");
    assert!(drawn(cx, "md-preview-image:diagram.png"));

    click(cx, "md-preview-open:diagram.png");
    let actions = read(&view, cx, |v| v.actions().to_vec());
    let [CardAction::OpenFiles(link)] = actions.as_slice() else {
        panic!("{actions:?}")
    };
    assert_eq!(link.href, "/ws1/files?path=docs%2Fdiagram.png");
    assert_eq!(
        (link.workspace_id.as_str(), link.rel_path.as_str()),
        ("ws1", "docs/diagram.png")
    );
    assert!(
        drawn(cx, "md-preview-image:diagram.png"),
        "the card stays open"
    );

    assert_eq!(read(&view, cx, |v| v.lightbox()), None);
    click(cx, "md-preview-zoom:diagram.png");
    assert_eq!(read(&view, cx, |v| v.lightbox()), Some("diagram".into()));
    assert!(drawn(cx, "transcript-lightbox"));
    assert!(drawn(cx, "transcript-lightbox-image"), "the card's image");
    let focused = cx.update(|window, cx| view.read(cx).lightbox_focus().is_focused(window));
    assert!(focused, "the zoom moves the focus to the lightbox");
    click(cx, "transcript-lightbox-close");
    assert_eq!(read(&view, cx, |v| v.lightbox()), None);
}

#[test]
fn html_starts_closed_and_only_workspace_html_gets_a_frame() {
    let mut app = app();
    let (view, cx) = open(
        &mut app,
        "![report](out/report.html)\n\n![page](/tmp/page.html)",
    );
    update(&view, cx, |v, cx| {
        v.set_file_link(
            Some(FileLink {
                workspace_id: "ws1".into(),
                cwd: CARDS_ROOT.into(),
            }),
            cx,
        )
    });
    assert!(drawn(cx, "md-preview-card:report.html"));
    assert!(drawn(cx, "md-preview-open:report.html"));
    assert!(!drawn(cx, "md-preview-frame:report.html"), "closed");
    assert!(!drawn(cx, "html-preview-frame"), "no pane while closed");
    click(cx, "md-preview-toggle:report.html");
    assert!(drawn(cx, "md-preview-frame:report.html"));
    // U21p11f3: the open workspace page is U06c's web view frame, its
    // title the stand-in under the pane.
    assert!(drawn(cx, "html-preview-frame"));
    assert!(!drawn(cx, "md-preview-open:page.html"));
    click(cx, "md-preview-chevron:page.html");
    assert!(drawn(cx, "md-preview-html:page.html"));
    // The outside page is only the note: still the one frame.
    assert_eq!(
        cx.debug_bounds("html-preview-frame").map(|b| b.size.height),
        Some(gpui::px(300.))
    );
    assert!(!drawn(cx, "md-preview-zoom:page.html"));
}

#[test]
fn images_alone_stack_full_width_and_one_in_a_line_stays_in_it() {
    let mut app = app();
    let (view, cx) = open(
        &mut app,
        "![a](/tmp/a.png)\n![b](/tmp/b.png)\n\nSee ![chart](/tmp/chart.png) here.",
    );
    let (loader, _) = loader();
    update(&view, cx, |v, cx| v.set_image_loader(Some(loader), cx));
    let text = block(&view, cx);
    let a = cx.debug_bounds("md-preview-card:a.png").unwrap();
    let b = cx.debug_bounds("md-preview-card:b.png").unwrap();
    assert!(b.origin.y >= a.origin.y + a.size.height, "{a:?} {b:?}");
    for card in [a, b] {
        assert!(
            (card.size.width - text.size.width).abs() < px(1.),
            "{card:?}"
        );
    }
    // In its line, after "See ", as wide as its content.
    let chart = cx.debug_bounds("md-preview-card:chart.png").unwrap();
    assert!(chart.origin.y > b.origin.y + b.size.height);
    assert!(
        chart.origin.x > text.origin.x + px(20.),
        "{chart:?} {text:?}"
    );
    assert!(chart.size.width < text.size.width / 2., "{chart:?}");
    assert!(drawn(cx, "md-preview-image:chart.png"));
}

/// A loader that answers each URL with a 400 x 300 picture of its own.
fn svg_loader() -> (ImageLoader, Arc<Mutex<usize>>) {
    let fetches = Arc::new(Mutex::new(0));
    let count = fetches.clone();
    let loader: ImageLoader = Arc::new(move |url: &str| {
        *count.lock().unwrap() += 1;
        let (tx, rx) = oneshot::channel();
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="400" height="300"><desc>{url}</desc></svg>"#
        );
        let _ = tx.send(Some(Fetched {
            content_type: Some("image/svg+xml".into()),
            body: svg.into_bytes(),
        }));
        rx
    });
    (loader, fetches)
}

/// GF1122: the decoded pictures of a chat that isn't shown are freed, and
/// come back without another fetch.
#[test]
fn a_hidden_chat_frees_its_decoded_pictures() {
    let mut app = app();
    let reply: Vec<String> = (0..50).map(|i| format!("![p{i}](/tmp/p{i}.svg)")).collect();
    let (view, cx) = open(&mut app, &reply.join("\n\n"));
    let (loader, fetches) = svg_loader();
    update(&view, cx, |v, cx| v.set_image_loader(Some(loader), cx));
    settle(cx);
    let pictures = read(&view, cx, |v| v.decoded_pictures());
    assert_eq!(pictures.len(), 50);
    let held = |cx: &mut VisualTestContext| -> usize {
        cx.update(|window, _| {
            let held = pictures.iter().filter(|p| window.has_image_atlas_entry(p));
            held.map(|p| p.as_bytes(0).unwrap().len()).sum()
        })
    };
    let before = held(cx);
    assert!(before >= 50 * 400 * 300 * 4, "{before}");

    // Another chat takes the window, in the frame that hides this one.
    cx.update(|window, cx| {
        view.update(cx, |v, cx| v.set_shown(false, cx));
        window.replace_root(cx, |window, cx| {
            gpui_kit::base::Root::new(gpui::AppContext::new(cx, |_| gpui::Empty), window, cx)
        });
    });
    settle(cx);
    assert_eq!(held(cx), 0, "of {before} bytes");
    assert!(read(&view, cx, |v| v.decoded_pictures()).is_empty());

    let asked = *fetches.lock().unwrap();
    update(&view, cx, |v, cx| v.set_shown(true, cx));
    let again = view.clone();
    cx.update(|window, cx| {
        window.replace_root(cx, |window, cx| {
            gpui_kit::base::Root::new(again, window, cx)
        });
    });
    settle(cx);
    assert_eq!(read(&view, cx, |v| v.decoded_pictures()).len(), 50);
    assert_eq!(*fetches.lock().unwrap(), asked);
}

/// GF1122: past a chat's limit the pictures scrolled away are freed, and the
/// ones on screen stay.
#[test]
fn a_chat_s_pictures_keep_to_its_limit() {
    let mut app = app();
    let mut s = script::Script::new("one", DEMO_START_MS);
    s.ready().replay_done();
    for i in 0..40 {
        s.user("Show me").running(true);
        s.text(&format!("msg_{i}"), &format!("![p{i}](/tmp/p{i}.svg)"));
        s.result().running(false);
    }
    let src = source(&s.lines());
    let (view, cx) = app.add_window_view(|_, cx| {
        let mut v = TranscriptView::new(src, "one", ThemeName::Light, cx);
        v.set_picture_bytes(5 * 400 * 300 * 4);
        v
    });
    cx.simulate_resize(size(px(1000.), px(800.)));
    settle(cx);
    let (loader, _) = svg_loader();
    update(&view, cx, |v, cx| v.set_image_loader(Some(loader), cx));
    let mut most = 0;
    for _ in 0..60 {
        update(&view, cx, |v, cx| {
            v.list_state().scroll_by(px(-300.));
            cx.notify();
        });
        most = most.max(read(&view, cx, |v| v.decoded_pictures()).len());
    }
    assert!((1..=10).contains(&most), "{most} held at once");
}

/// GP08: past a chat's limit the files scrolled away are let go too. Scrolled
/// back to, one is fetched again and its row keeps its height meanwhile.
#[test]
fn a_chat_s_picture_files_keep_to_a_limit() {
    let mut app = app();
    let mut s = script::Script::new("one", DEMO_START_MS);
    s.ready().replay_done();
    for i in 0..40 {
        s.user("Show me").running(true);
        s.text(&format!("msg_{i}"), &format!("![p{i}](/tmp/p{i}.svg)"));
        s.result().running(false);
    }
    let src = source(&s.lines());
    let (view, cx) =
        app.add_window_view(|_, cx| TranscriptView::new(src, "one", ThemeName::Light, cx));
    cx.simulate_resize(size(px(1000.), px(800.)));
    settle(cx);
    let (quick, fetches) = svg_loader();
    // Answers once `hold` is off.
    let hold = Arc::new(Mutex::new(false));
    let waiting = Arc::new(Mutex::new(Vec::new()));
    let loader: ImageLoader = {
        let (hold, waiting) = (hold.clone(), waiting.clone());
        Arc::new(move |url: &str| {
            let answer = quick(url);
            if !*hold.lock().unwrap() {
                return answer;
            }
            let (tx, rx) = oneshot::channel();
            waiting.lock().unwrap().push((tx, answer));
            rx
        })
    };
    update(&view, cx, |v, cx| v.set_image_loader(Some(loader), cx));
    let file = read(&view, cx, |v| v.picture_file_bytes()) / *fetches.lock().unwrap();
    let scroll = |cx: &mut VisualTestContext, by: f32| {
        update(&view, cx, |v, cx| {
            v.list_state().scroll_by(px(by));
            cx.notify();
        });
        read(&view, cx, |v| v.picture_file_bytes()) / file
    };
    let all = (0..100).map(|_| scroll(cx, -500.)).max().unwrap();
    assert!(all >= 38, "{all} files without the limit");
    assert_eq!(*fetches.lock().unwrap(), 40);

    update(&view, cx, |v, _| v.set_kept_bytes(6 * file, usize::MAX));
    let most = (0..100).map(|_| scroll(cx, 500.)).max().unwrap();
    eprintln!("{most} files of {all}");
    assert!(most <= 10, "{most} files");
    // Each scrolled back to was fetched once more, and none while on screen.
    let again = *fetches.lock().unwrap();
    assert!((60..=80).contains(&again), "{again} fetches");
    for _ in 0..10 {
        scroll(cx, 0.);
    }
    assert_eq!(*fetches.lock().unwrap(), again);

    // Up to one that was let go, which takes its time.
    *hold.lock().unwrap() = true;
    for _ in 0..12 {
        scroll(cx, -300.);
    }
    let heights = |cx: &mut VisualTestContext| {
        read(&view, cx, |v| {
            let rows = 0..v.list_state().item_count();
            rows.filter_map(|i| v.list_state().bounds_for_item(i))
                .map(|b| (b.origin.y, b.size.height))
                .collect::<Vec<_>>()
        })
    };
    let before = heights(cx);
    assert!(!waiting.lock().unwrap().is_empty());
    for (tx, mut answer) in waiting.lock().unwrap().drain(..) {
        let _ = tx.send(answer.try_recv().unwrap().flatten());
    }
    settle(cx);
    assert!(!read(&view, cx, |v| v.decoded_pictures()).is_empty());
    assert_eq!(heights(cx), before);
}

/// GP08: a text's layout is kept for the rows of the last draw only.
#[test]
fn a_chat_keeps_the_layouts_of_the_rows_it_drew() {
    let mut app = app();
    let mut s = script::Script::new("one", DEMO_START_MS);
    s.ready().replay_done();
    for i in 0..60 {
        s.user("Quote it").running(true);
        // Nested too deep to be formatted: shown as plain text.
        s.text(&format!("msg_{i}"), &format!("{}x{i}", "> ".repeat(70)));
        s.result().running(false);
    }
    let src = source(&s.lines());
    let (view, cx) =
        app.add_window_view(|_, cx| TranscriptView::new(src, "one", ThemeName::Light, cx));
    cx.simulate_resize(size(px(1000.), px(800.)));
    settle(cx);
    let mut most = 0;
    for _ in 0..40 {
        update(&view, cx, |v, cx| {
            v.list_state().scroll_by(px(-500.));
            cx.notify();
        });
        most = most.max(read(&view, cx, |v| v.laid_out_texts()));
    }
    eprintln!("{most} layouts of 60 texts");
    assert!((1..=30).contains(&most), "{most} layouts");
}

/// Twenty turns with a reply of `bytes` each.
fn long_replies(bytes: usize) -> Arc<FixtureTranscripts> {
    let mut s = script::Script::new("one", DEMO_START_MS);
    s.ready().replay_done();
    for i in 0..20 {
        s.user("Write").running(true);
        let line = format!("Reply {i} says *this* again.\n\n");
        s.text(&format!("msg_{i}"), &line.repeat(bytes / line.len()));
        s.result().running(false);
    }
    source(&s.lines())
}

/// GP08: the parsed texts are bounded by their bytes, not by their number
/// alone; those on screen stay, whatever they take.
#[test]
fn a_chat_s_parsed_texts_keep_to_a_limit() {
    let mut app = app();
    let src = long_replies(3000);
    let (view, cx) =
        app.add_window_view(|_, cx| TranscriptView::new(src, "one", ThemeName::Light, cx));
    cx.simulate_resize(size(px(1000.), px(800.)));
    settle(cx);
    let through = |cx: &mut VisualTestContext, by: f32| {
        let mut most = 0;
        for _ in 0..80 {
            update(&view, cx, |v, cx| {
                v.list_state().scroll_by(px(by));
                cx.notify();
            });
            most = most.max(read(&view, cx, |v| v.markdown_stats().text));
        }
        most
    };
    let all = through(cx, -1000.);
    assert!(all > 50_000, "{all} bytes without the limit");
    update(&view, cx, |v, _| v.set_kept_bytes(usize::MAX, 12_000));
    let most = through(cx, 1000.);
    eprintln!("{most} bytes of {all}");
    assert!(most <= 21_000, "{most} of {all} bytes");

    // Under what the screen holds: redraws parse nothing again.
    update(&view, cx, |v, _| v.set_kept_bytes(usize::MAX, 1));
    settle(cx);
    let created = read(&view, cx, |v| v.markdown_stats().created);
    for _ in 0..10 {
        update(&view, cx, |_, cx| cx.notify());
    }
    let after = read(&view, cx, |v| v.markdown_stats());
    assert_eq!(after.created, created);
    assert!(after.live > 0);
}

/// GP08: a chat that isn't shown keeps the texts of its last screen, and its
/// first frame back parses none of them.
#[test]
fn a_hidden_chat_keeps_its_last_screen_s_texts() {
    let mut app = app();
    let src = long_replies(600);
    let (view, cx) =
        app.add_window_view(|_, cx| TranscriptView::new(src, "one", ThemeName::Light, cx));
    cx.simulate_resize(size(px(1000.), px(800.)));
    settle(cx);
    for _ in 0..30 {
        update(&view, cx, |v, cx| {
            v.list_state().scroll_by(px(-700.));
            cx.notify();
        });
    }
    let before = read(&view, cx, |v| v.markdown_stats());
    assert!(before.live >= 30, "{before:?}");
    cx.update(|window, cx| {
        view.update(cx, |v, cx| v.set_shown(false, cx));
        window.replace_root(cx, |_, _| gpui::Empty);
    });
    settle(cx);
    let hidden = read(&view, cx, |v| v.markdown_stats());
    assert!((1..=16).contains(&hidden.live), "{hidden:?}");
    update(&view, cx, |v, cx| v.set_shown(true, cx));
    let again = view.clone();
    cx.update(|window, cx| {
        window.replace_root(cx, |window, cx| {
            gpui_kit::base::Root::new(again, window, cx)
        });
    });
    settle(cx);
    assert_eq!(
        read(&view, cx, |v| v.markdown_stats().created),
        hidden.created
    );
}

struct Document(MarkdownBlocks, Arc<str>);

impl gpui::Render for Document {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        let text = self.1.clone();
        self.0
            .element("doc", &text, false, ThemeName::Light, 14., cx)
    }
}

/// GF1122: a picture in plain markdown is freed with its text.
#[test]
fn a_document_s_pictures_go_with_it() {
    let mut app = app();
    let text = "![p](data:image/svg+xml,%3Csvg%20xmlns=%22http://www.w3.org/2000/svg%22%20width=%2240%22%20height=%2230%22/%3E)";
    let (doc, cx) =
        app.add_window_view(|_, _| Document(MarkdownBlocks::with_capacity(4), text.into()));
    settle(cx);
    let pictures = cx.read(|cx| doc.read(cx).0.pictures("doc"));
    let drawn = pictures.drawn();
    assert_eq!(drawn.len(), 1);
    let held =
        |cx: &mut VisualTestContext| cx.update(|window, _| window.has_image_atlas_entry(&drawn[0]));
    assert!(held(cx));
    drop(pictures);
    doc.update(cx, |d, cx| {
        d.0.clear();
        d.1 = "gone".into();
        cx.notify();
    });
    settle(cx);
    assert!(!held(cx));
}
