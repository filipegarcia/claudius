//! U10b2 shell integration tests:
//! - In-session `TranscriptSearch`: `Cmd+F` opens the find bar over the chat
//!   transcript, typing finds matches and jumps/highlights the matched row in
//!   `TranscriptView`, `Cmd+G` / `Cmd+Shift+G` step matches with wrap-around,
//!   and `Escape` closes the bar and clears the highlight.
//! - Modal `TranscriptViewer`: `open_named_overlay("transcript")` and
//!   `open_transcript_viewer` mount `TranscriptViewerOverlayView` inside the
//!   shell's overlay host, filter by role & query, export, and close on `Escape`.
//!
//! macOS (CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;
use std::time::Duration;

use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::overlays::{OverlayKind, extract_search_entries};
use claudius_app::shell::{Appearance, Shell};
use claudius_chat::TranscriptSource;
use claudius_chat::fixture::FixtureTranscripts;
use claudius_composer::fixture::FixtureComposer;
use claudius_gpui_theme::ThemeName;
use claudius_overlays::transcript_viewer::{
    RoleFilter, TranscriptBlock, TranscriptRow, TranscriptViewerModel,
};
use gpui::{Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;
use serde_json::json;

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

/// [`settle`] past the pause between two reads of a changed chat.
fn settle_find(cx: &mut VisualTestContext) {
    settle(cx);
    cx.executor().advance_clock(Duration::from_millis(500));
    settle(cx);
}

fn open(app: &mut TestAppContext) -> (Entity<Shell>, &mut VisualTestContext) {
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
    let src = FixtureTranscripts::builtin();
    let fx = FixtureComposer::builtin(src.clone(), None);
    let transcripts: Arc<dyn TranscriptSource> = src;
    let (shell, cx) = app.add_window_view(|window, cx| {
        Shell::with_transcripts(
            data,
            transcripts,
            Appearance::Fixed(ThemeName::Dark),
            window,
            cx,
        )
    });
    cx.simulate_resize(size(px(1440.), px(900.)));
    shell.update(cx, |s, cx| s.set_composer_target(fx, cx));
    settle(cx);
    (shell, cx)
}

fn sel(s: &str) -> &'static str {
    Box::leak(s.to_owned().into_boxed_str())
}

fn shown(cx: &mut VisualTestContext, s: &str) -> bool {
    cx.debug_bounds(sel(s)).is_some()
}

fn click(cx: &mut VisualTestContext, s: &str) {
    let b = cx
        .debug_bounds(sel(s))
        .unwrap_or_else(|| panic!("{s} isn't on screen"));
    cx.simulate_click(b.center(), Modifiers::none());
    settle(cx);
}

/// GF32: on macOS Ctrl+F in the message box moves the caret; with no field
/// focused it opens the find bar, as ⌘F (and ⌘⇧F) always do.
#[test]
fn ctrl_f_in_the_message_box_moves_the_caret() {
    let mut app = app();
    let (shell, cx) = open(&mut app);
    let searching = |cx: &mut VisualTestContext| {
        settle(cx);
        cx.read(|cx| shell.read(cx).transcript_search_open())
    };
    let composer = cx.read(|cx| shell.read(cx).composer().unwrap());
    let focus = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| {
            let f = gpui::Focusable::focus_handle(composer.read(cx), cx);
            window.focus(&f, cx);
        });
        settle(cx);
    };
    focus(cx);
    cx.simulate_input("abc");
    cx.simulate_keystrokes("left left left ctrl-f");
    assert!(!searching(cx));
    cx.simulate_input("X");
    settle(cx);
    let text = cx.read(|cx| composer.read(cx).model().value().to_owned());
    assert_eq!(text, "aXbc");
    for keys in ["cmd-f", "cmd-shift-f"] {
        focus(cx);
        cx.simulate_keystrokes(keys);
        assert!(searching(cx), "{keys}");
        cx.simulate_keystrokes("escape");
        assert!(!searching(cx));
    }
    cx.update(|window, cx| window.blur(cx));
    cx.simulate_keystrokes("ctrl-f");
    assert!(searching(cx));
}

#[test]
fn cmd_f_opens_transcript_search_jumps_highlights_and_escape_closes() {
    let mut app = app();
    let (shell, cx) = open(&mut app);

    let (tab, entries) = cx.read(|cx| {
        let s = shell.read(cx);
        let tab = s.chat_tab().expect("active chat tab");
        let tv = s.chat_view(&tab).expect("mounted transcript view");
        (tab, extract_search_entries(tv.read(cx), cx))
    });
    assert!(
        !entries.is_empty(),
        "fixture chat should have searchable transcript entries"
    );
    // Pick a common 2+ char word from the first entry.
    let needle = entries[0]
        .text
        .split_whitespace()
        .find(|w| w.len() >= 3 && w.chars().all(char::is_alphanumeric))
        .expect("a word in the first entry")
        .to_owned();

    assert!(!cx.read(|cx| shell.read(cx).transcript_search_open()));

    // Cmd+F opens the in-session find bar on the chat route.
    cx.simulate_keystrokes("cmd-f");
    settle(cx);
    assert!(cx.read(|cx| shell.read(cx).transcript_search_open()));
    assert!(shown(cx, "transcript-find"));

    let search = cx.read(|cx| shell.read(cx).transcript_search_view().unwrap());
    cx.update(|window, cx| search.update(cx, |v, cx| v.set_query(&needle, window, cx)));
    settle(cx);

    let (count, first_uuid) = cx.read(|cx| {
        let m = search.read(cx).model();
        (m.count(), m.current_message_uuid().map(str::to_owned))
    });
    assert!(count >= 1, "expected at least one match for {needle:?}");
    let first_uuid = first_uuid.expect("current match uuid");

    // The chat TranscriptView highlights the matched message uuid.
    let highlighted = cx.read(|cx| {
        shell
            .read(cx)
            .chat_view(&tab)
            .unwrap()
            .read(cx)
            .search_highlight()
            .map(str::to_owned)
    });
    assert_eq!(highlighted.as_deref(), Some(first_uuid.as_str()));

    // Cmd+G steps next (wrapping if count == 1) and Cmd+Shift+G steps back.
    cx.simulate_keystrokes("cmd-g");
    settle(cx);
    cx.simulate_keystrokes("cmd-shift-g");
    settle(cx);
    cx.read(|cx| {
        assert_eq!(search.read(cx).model().current_index(), Some(0));
    });

    // Escape closes the find bar and clears the highlight.
    cx.simulate_keystrokes("escape");
    settle(cx);
    assert!(!cx.read(|cx| shell.read(cx).transcript_search_open()));
    assert!(!shown(cx, "transcript-find"));
    let highlighted_after = cx.read(|cx| {
        shell
            .read(cx)
            .chat_view(&tab)
            .unwrap()
            .read(cx)
            .search_highlight()
            .map(str::to_owned)
    });
    assert_eq!(highlighted_after, None);

    // Re-opening with Cmd+F restores the last query, input value, match count,
    // and highlight (`TranscriptSearch.tsx:35-37, 72-73`, U21p8).
    cx.simulate_keystrokes("cmd-f");
    settle(cx);
    assert!(cx.read(|cx| shell.read(cx).transcript_search_open()));
    assert!(shown(cx, "transcript-find"));
    let reopened = cx.read(|cx| shell.read(cx).transcript_search_view().unwrap());
    cx.read(|cx| {
        let v = reopened.read(cx);
        assert_eq!(v.input_value(cx), needle);
        let m = v.model();
        assert_eq!(m.query(), needle);
        assert_eq!(m.count(), count);
        assert_eq!(m.current_message_uuid(), Some(first_uuid.as_str()));
    });
    let highlighted_reopened = cx.read(|cx| {
        shell
            .read(cx)
            .chat_view(&tab)
            .unwrap()
            .read(cx)
            .search_highlight()
            .map(str::to_owned)
    });
    assert_eq!(highlighted_reopened.as_deref(), Some(first_uuid.as_str()));

    // Toggling match_case and setting a different query also persists across
    // close and reopen.
    click(cx, "transcript-find-match-case");
    cx.update(|window, cx| {
        reopened.update(cx, |v, cx| v.set_query("zzz-not-in-transcript", window, cx))
    });
    settle(cx);
    cx.read(|cx| {
        let m = reopened.read(cx).model();
        assert!(m.match_case());
        assert_eq!(m.count(), 0);
        assert_eq!(m.status_text(), "No matches");
    });

    cx.simulate_keystrokes("escape");
    settle(cx);
    assert!(!cx.read(|cx| shell.read(cx).transcript_search_open()));

    cx.simulate_keystrokes("cmd-f");
    settle(cx);
    let reopened_again = cx.read(|cx| shell.read(cx).transcript_search_view().unwrap());
    cx.read(|cx| {
        let v = reopened_again.read(cx);
        assert_eq!(v.input_value(cx), "zzz-not-in-transcript");
        let m = v.model();
        assert_eq!(m.query(), "zzz-not-in-transcript");
        assert!(m.match_case());
        assert_eq!(m.count(), 0);
        assert_eq!(m.status_text(), "No matches");
    });
}

// ---------------------------------------------------------------------------
// U21p: transcript-find.spec.ts over its own transcript
// ---------------------------------------------------------------------------

mod find_spec {
    use std::sync::Arc;

    use claudius_app::data::ShellData;
    use claudius_app::fixture::FixtureShellData;
    use claudius_app::overlays::extract_search_entries;
    use claudius_app::shell::{Appearance, Shell};
    use claudius_chat::TranscriptSource;
    use claudius_chat::fixture::{DEMO_START_MS, FixtureTranscripts, ids};
    use claudius_chat::script::Script;
    use claudius_composer::fixture::FixtureComposer;
    use claudius_gpui_theme::ThemeName;
    use gpui::{Entity, TestAppContext, VisualTestContext, px, size};
    use serde_json::{Value, json};

    use super::{click, settle, shown};

    fn user(uuid: &str, text: &str) -> Value {
        json!({ "type": "sdk", "message": { "type": "user", "uuid": uuid,
            "message": { "content": [{ "type": "text", "text": text }] } } })
    }

    fn assistant(uuid: &str, text: &str) -> Value {
        json!({ "type": "sdk", "message": { "type": "assistant", "uuid": uuid,
            "parent_tool_use_id": null,
            "message": { "model": "claude-sonnet-4-6", "content": [{ "type": "text", "text": text }],
                "usage": { "input_tokens": 10, "output_tokens": 10 } } } })
    }

    /// The shell over the spec's transcript (:85-95: four case-insensitive
    /// "d10", two of them upper-case), the late reply (:112) held back.
    fn open(
        app: &mut TestAppContext,
    ) -> (
        Entity<Shell>,
        &mut VisualTestContext,
        Arc<FixtureTranscripts>,
    ) {
        app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
        let mut s = Script::new(ids::DEMO, DEMO_START_MS);
        s.ready().replay_done();
        s.event(user("find-user-1", "Tell me about the D10 rule"));
        s.event(assistant(
            "find-asst-1",
            &[
                "The **D10** reminder says held-out is never visible to contributors.",
                "",
                "A second paragraph mentions d10 again, and inline code `use d10` too.",
            ]
            .join("\n"),
        ));
        let history = s.take();
        s.event(assistant("find-asst-2", "Late arrival: one more d10 here."));
        let src = Arc::new(FixtureTranscripts::new());
        src.insert_streaming(ids::DEMO, &history, s.lines());
        let fx = FixtureComposer::builtin(src.clone(), None);
        let data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
        let transcripts: Arc<dyn TranscriptSource> = src.clone();
        let (shell, cx) = app.add_window_view(|window, cx| {
            Shell::with_transcripts(
                data,
                transcripts,
                Appearance::Fixed(ThemeName::Dark),
                window,
                cx,
            )
        });
        cx.simulate_resize(size(px(1440.), px(900.)));
        shell.update(cx, |s, cx| s.set_composer_target(fx, cx));
        settle(cx);
        (shell, cx, src)
    }

    /// The bar's counter, the text of every hit it found (lower-cased:
    /// the spec's `paintedTexts`), and the row the chat highlights.
    fn find(
        shell: &Entity<Shell>,
        cx: &mut VisualTestContext,
    ) -> (String, Vec<String>, Option<String>) {
        cx.read(|cx| {
            let s = shell.read(cx);
            let m = s
                .transcript_search_view()
                .expect("the find bar is open")
                .read(cx)
                .model()
                .clone();
            let chat = s.chat_view(&s.chat_tab().unwrap()).unwrap().read(cx);
            let entries = extract_search_entries(chat, cx);
            let hits = m
                .matches()
                .iter()
                .map(|h| entries[h.entry_index].text[h.start..h.end].to_lowercase())
                .collect();
            (
                m.status_text(),
                hits,
                chat.search_highlight().map(str::to_owned),
            )
        })
    }

    fn keys(cx: &mut VisualTestContext, k: &str) {
        cx.simulate_keystrokes(k);
        settle(cx);
    }

    fn d10(n: usize) -> Vec<String> {
        vec!["d10".to_owned(); n]
    }

    /// Spec :76-149 (all but the inline paint and the remembered query):
    /// Cmd+F, the counted hits, a late reply picked up, Enter / Shift+Enter
    /// stepping with wrap, Cmd+G from outside the input, match case, a
    /// miss, Esc.
    #[test]
    fn cmd_f_counts_every_hit_steps_with_wrap_and_clears_on_esc() {
        let mut app = super::app();
        let (shell, cx, src) = open(&mut app);
        let user = Some("find-user-1".to_owned());
        let reply = Some("find-asst-1".to_owned());
        let late = Some("find-asst-2".to_owned());

        // :98-103: Cmd+F opens the bar, its input focused.
        keys(cx, "cmd-f");
        assert!(shown(cx, "transcript-find"));
        let search = cx.read(|cx| shell.read(cx).transcript_search_view().unwrap());
        assert!(cx.update(|window, cx| search.read(cx).focus(cx).is_focused(window)));

        // :105-108: typed, four hits; the first one's row is highlighted.
        cx.simulate_input("d10");
        settle(cx);
        assert_eq!(
            find(&shell, cx),
            ("1 of 4 matches".into(), d10(4), user.clone())
        );

        // :110-114: a reply landing while the bar is open is counted.
        assert!(src.advance(ids::DEMO));
        settle(cx);
        assert_eq!(
            find(&shell, cx),
            ("1 of 5 matches".into(), d10(5), user.clone())
        );

        // :116-124: Enter / Shift+Enter step, wrapping at both ends; the
        // highlight follows the current hit's row.
        keys(cx, "enter");
        assert_eq!(find(&shell, cx).0, "2 of 5 matches");
        assert_eq!(find(&shell, cx).2, reply);
        keys(cx, "shift-enter");
        assert_eq!(find(&shell, cx).0, "1 of 5 matches");
        assert_eq!(find(&shell, cx).2, user);
        keys(cx, "shift-enter");
        assert_eq!(find(&shell, cx).0, "5 of 5 matches");
        assert_eq!(find(&shell, cx).2, late);
        keys(cx, "enter");
        assert_eq!(find(&shell, cx).0, "1 of 5 matches");
        assert_eq!(find(&shell, cx).2, user);

        // :126-128: Cmd+G steps from anywhere, not just the input.
        cx.update(|window, cx| window.blur(cx));
        settle(cx);
        assert!(!cx.update(|window, cx| search.read(cx).focus(cx).is_focused(window)));
        keys(cx, "cmd-g");
        assert_eq!(find(&shell, cx).0, "2 of 5 matches");

        // :130-135: match case keeps the three lower-case hits.
        click(cx, "transcript-find-match-case");
        assert_eq!(find(&shell, cx).0, "1 of 3 matches");
        assert_eq!(find(&shell, cx).1, d10(3));
        click(cx, "transcript-find-match-case");
        assert_eq!(find(&shell, cx).0, "1 of 5 matches");

        // :137-140: a miss reads as such, with nothing highlighted.
        click(cx, "transcript-find-input");
        keys(cx, "cmd-a");
        cx.simulate_input("zzz-not-in-transcript");
        settle(cx);
        assert_eq!(find(&shell, cx), ("No matches".into(), vec![], None));

        // :142-145: Esc closes the bar.
        keys(cx, "escape");
        assert!(!shown(cx, "transcript-find"));
        assert!(!cx.read(|cx| shell.read(cx).transcript_search_open()));
    }
}

#[test]
fn transcript_viewer_overlay_opens_filters_exports_and_closes_in_shell() {
    let mut app = app();
    let (shell, cx) = open(&mut app);

    // Opening by name ("transcript") mounts TranscriptViewer over the active chat.
    cx.update(|window, cx| {
        shell.update(cx, |s, cx| {
            assert!(s.open_named_overlay("transcript", window, cx))
        })
    });
    settle(cx);
    assert_eq!(
        cx.read(|cx| shell.read(cx).overlay_kind()),
        Some(OverlayKind::TranscriptViewer)
    );
    assert!(shown(cx, "transcript-viewer"));
    // The tool calls carry their inputs, as the web prints them (GF1120).
    let inputs: Vec<String> = cx.read(|cx| {
        let v = shell.read(cx).transcript_viewer().unwrap();
        let rows = v.read(cx).model().filtered_rows();
        rows.iter()
            .filter_map(|(_, r)| match r {
                TranscriptRow::Assistant { blocks, .. } => Some(blocks),
                _ => None,
            })
            .flatten()
            .filter_map(|b| match b {
                TranscriptBlock::ToolUse { input, .. } => Some(input.clone()),
                _ => None,
            })
            .collect()
    });
    assert!(!inputs.is_empty(), "the fixture chat calls tools");
    for input in &inputs {
        let v: serde_json::Value = serde_json::from_str(input).expect("the input's JSON");
        assert!(v.as_object().is_some_and(|o| !o.is_empty()), "{input}");
        assert!(input.contains("\n  \""), "indented: {input}");
    }

    // Escape closes it.
    cx.simulate_keystrokes("escape");
    settle(cx);
    assert_eq!(cx.read(|cx| shell.read(cx).overlay_kind()), None);

    // Open with explicit fixture JSON messages and test filter + export + close.
    let fixture = vec![
        json!({ "type": "user", "uuid": "u1", "message": { "content": "Build the feature" } }),
        json!({
            "type": "assistant",
            "uuid": "a1",
            "message": { "content": [{ "type": "text", "text": "Feature implemented." }] }
        }),
        json!({ "type": "system", "subtype": "api_error", "uuid": "s1" }),
    ];
    let model =
        TranscriptViewerModel::from_json_messages(Some("sess9999aaaa".into()), "Test", &fixture);
    cx.update(|window, cx| shell.update(cx, |s, cx| s.open_transcript_viewer(model, window, cx)));
    settle(cx);

    assert_eq!(
        cx.read(|cx| shell.read(cx).overlay_kind()),
        Some(OverlayKind::TranscriptViewer)
    );
    assert!(shown(cx, "transcript-viewer-user"));
    assert!(shown(cx, "transcript-viewer-assistant"));
    assert!(shown(cx, "transcript-viewer-system"));

    // Role filter -> Assistant only.
    click(cx, "transcript-viewer-role-assistant");
    cx.read(|cx| {
        let v = shell.read(cx).transcript_viewer().unwrap();
        assert_eq!(v.read(cx).model().role_filter(), RoleFilter::Assistant);
        assert_eq!(v.read(cx).model().filtered_rows().len(), 1);
    });
    assert!(!shown(cx, "transcript-viewer-user"));
    assert!(shown(cx, "transcript-viewer-assistant"));

    // Export emits to shell.
    click(cx, "transcript-viewer-export");
    cx.read(|cx| {
        let (filename, content) = shell
            .read(cx)
            .last_transcript_export()
            .expect("export recorded");
        assert_eq!(filename, "transcript-sess9999.jsonl");
        assert!(content.contains("Build the feature"));
    });

    // Escape closes.
    cx.simulate_keystrokes("escape");
    settle(cx);
    assert_eq!(cx.read(|cx| shell.read(cx).overlay_kind()), None);
}

// ---------------------------------------------------------------------------
// U10b2a: older-history paging in the native find bar (transcript-find-older)
// ---------------------------------------------------------------------------

mod older_paging {
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};

    use claudius_app::data::ShellData;
    use claudius_app::fixture::FixtureShellData;
    use claudius_app::shell::{Appearance, Shell};
    use claudius_chat::{TranscriptChange, TranscriptSource};
    use claudius_client::effect::{FetchOutcome, FetchRequest};
    use claudius_client::state::ChatState;
    use claudius_client::types::{DisplayBlock, DisplayMessage, Role};
    use claudius_gpui_theme::ThemeName;
    use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
    use futures::channel::oneshot;
    use gpui::{Entity, VisualTestContext, px, size};
    use serde_json::json;

    use super::{app, settle, settle_find};

    fn user_msg(uuid: &str, text: &str, created_at: f64) -> Arc<DisplayMessage> {
        let mut m = DisplayMessage::new(uuid, Role::User, vec![DisplayBlock::text(text)]);
        m.created_at = Some(created_at);
        Arc::new(m)
    }

    struct OlderPage {
        messages: Vec<Arc<DisplayMessage>>,
        has_more_above: bool,
    }

    struct PendingSearch {
        url: String,
        tx: oneshot::Sender<FetchOutcome>,
    }

    struct PagedInner {
        session_id: Option<String>,
        state: ChatState,
        pages: VecDeque<OlderPage>,
        /// Who waits for the page in flight; empty for none.
        pending: Vec<oneshot::Sender<()>>,
        load_calls: usize,
        search_urls: Vec<String>,
        pending_searches: VecDeque<PendingSearch>,
        subscribers: Vec<UnboundedSender<TranscriptChange>>,
    }

    #[derive(Clone)]
    struct PagedTranscripts {
        inner: Arc<Mutex<PagedInner>>,
    }

    impl PagedTranscripts {
        /// `initial` under enough live history that neither the bottom nor
        /// a match in it is near the list's top row, which would ask for a
        /// page by itself (GF138).
        fn new(
            initial: Vec<Arc<DisplayMessage>>,
            has_more_above: bool,
            pages: Vec<OlderPage>,
        ) -> Self {
            let filler = ["Filler paragraph."; 8].join("\n\n");
            let mut messages: Vec<_> = (0..12)
                .map(|i| user_msg(&format!("filler-{i}"), &filler, 2_500.0 + f64::from(i)))
                .collect();
            messages.extend(initial);
            let mut state = ChatState::new("tab-paged");
            state.ready = true;
            state.messages = messages;
            state.has_more_above = Some(json!(has_more_above));
            Self {
                inner: Arc::new(Mutex::new(PagedInner {
                    session_id: None,
                    state,
                    pages: pages.into(),
                    pending: Vec::new(),
                    load_calls: 0,
                    search_urls: Vec::new(),
                    pending_searches: VecDeque::new(),
                    subscribers: Vec::new(),
                })),
            }
        }

        fn load_calls(&self) -> usize {
            self.inner.lock().unwrap().load_calls
        }

        fn search_urls(&self) -> Vec<String> {
            self.inner.lock().unwrap().search_urls.clone()
        }

        /// Resolves the oldest pending `/api/sessions/<id>/search` request
        /// with either a single hit (`Some(uuid)`) or an empty `hits` list
        /// (`None`). Returns the request URL that was resolved.
        fn resolve_next_search(&self, oldest_uuid: Option<&str>) -> String {
            let pending = self
                .inner
                .lock()
                .unwrap()
                .pending_searches
                .pop_front()
                .expect("expected an in-flight search request");
            let body = match oldest_uuid {
                Some(uuid) => json!({
                    "hits": [{
                        "messageUuid": uuid,
                        "role": "user",
                        "snippet": "...",
                        "score": 0,
                    }]
                })
                .to_string(),
                None => json!({ "hits": [] }).to_string(),
            };
            let _ = pending
                .tx
                .send(FetchOutcome::Response { status: 200, body });
            pending.url
        }

        /// Resolves the currently in-flight `load_older` request by popping
        /// the next queued older page (or leaving messages unchanged if empty).
        fn resolve_next_page(&self) {
            let mut inner = self.inner.lock().unwrap();
            let done = std::mem::take(&mut inner.pending);
            assert!(!done.is_empty(), "expected an in-flight load_older request");
            inner.state.loading_older = false;
            if let Some(page) = inner.pages.pop_front() {
                let mut combined = page.messages;
                combined.append(&mut inner.state.messages);
                inner.state.messages = combined;
                inner.state.has_more_above = Some(json!(page.has_more_above));
            }
            if let Some(sid) = inner.session_id.clone() {
                inner.subscribers.retain(|tx| {
                    tx.unbounded_send(TranscriptChange {
                        session_id: sid.clone(),
                    })
                    .is_ok()
                });
            }
            for tx in done {
                let _ = tx.send(());
            }
        }
    }

    impl TranscriptSource for PagedTranscripts {
        fn read(&self, session_id: &str, f: &mut dyn FnMut(&ChatState)) -> bool {
            let mut inner = self.inner.lock().unwrap();
            match inner.session_id.as_deref() {
                None => {
                    inner.session_id = Some(session_id.to_owned());
                    inner.state.session_id = Some(session_id.to_owned());
                }
                Some(s) if s != session_id => return false,
                Some(_) => {}
            }
            f(&inner.state);
            true
        }

        fn subscribe(&self) -> UnboundedReceiver<TranscriptChange> {
            let (tx, rx) = unbounded();
            self.inner.lock().unwrap().subscribers.push(tx);
            rx
        }

        fn fetch(&self, req: FetchRequest) -> Option<oneshot::Receiver<FetchOutcome>> {
            let (tx, rx) = oneshot::channel();
            let mut inner = self.inner.lock().unwrap();
            inner.search_urls.push(req.url.clone());
            inner
                .pending_searches
                .push_back(PendingSearch { url: req.url, tx });
            Some(rx)
        }

        fn load_older(&self, session_id: &str) -> Option<oneshot::Receiver<()>> {
            let mut inner = self.inner.lock().unwrap();
            if inner.session_id.as_deref() != Some(session_id) {
                return None;
            }
            if !claudius_chat::text::truthy(inner.state.has_more_above.as_ref()) {
                return None;
            }
            let (tx, rx) = oneshot::channel();
            inner.pending.push(tx);
            // A page in flight is waited for, as the live source does.
            if inner.state.loading_older {
                return Some(rx);
            }
            inner.load_calls += 1;
            inner.state.loading_older = true;
            let sid = session_id.to_owned();
            inner.subscribers.retain(|s| {
                s.unbounded_send(TranscriptChange {
                    session_id: sid.clone(),
                })
                .is_ok()
            });
            Some(rx)
        }
    }

    fn open_paged_with_initial(
        app: &mut gpui::TestAppContext,
        initial: Vec<Arc<DisplayMessage>>,
        pages: Vec<OlderPage>,
    ) -> (
        Entity<Shell>,
        &mut VisualTestContext,
        String,
        PagedTranscripts,
    ) {
        app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
        let data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
        let paged = PagedTranscripts::new(initial, true, pages);
        let transcripts: Arc<dyn TranscriptSource> = Arc::new(paged.clone());
        let (shell, cx) = app.add_window_view(|window, cx| {
            Shell::with_transcripts(
                data,
                transcripts,
                Appearance::Fixed(ThemeName::Dark),
                window,
                cx,
            )
        });
        cx.simulate_resize(size(px(1440.), px(900.)));
        settle(cx);
        let tab = cx.read(|cx| shell.read(cx).chat_tab().expect("active chat tab"));
        (shell, cx, tab, paged)
    }

    fn open_paged(
        app: &mut gpui::TestAppContext,
        pages: Vec<OlderPage>,
    ) -> (
        Entity<Shell>,
        &mut VisualTestContext,
        String,
        PagedTranscripts,
    ) {
        let initial = vec![
            user_msg("live-u-0", "live message zero", 3_000.0),
            user_msg("live-u-1", "live message one", 3_001.0),
        ];
        open_paged_with_initial(app, initial, pages)
    }

    #[test]
    fn find_bar_pages_until_server_oldest_hit_is_loaded_counting_all_matches() {
        let mut app = app();
        // Initial loaded page already has 1 match; older pages 1 and 2 have 3 more.
        let initial = vec![
            user_msg("live-u-0", "live quokka zero", 3_000.0),
            user_msg("live-u-1", "live message one", 3_001.0),
        ];
        let pages = vec![
            // Page 1: contains a match, but NOT the oldest hit (older-p2-a).
            // Must NOT stop early here!
            OlderPage {
                messages: vec![
                    user_msg("older-p1-a", "page one quokka", 2_000.0),
                    user_msg("older-p1-b", "page one, second", 2_001.0),
                ],
                has_more_above: true,
            },
            // Page 2: contains the oldest hit ("older-p2-a") and another match;
            // more history still exists above (page 3 must NOT be fetched).
            OlderPage {
                messages: vec![
                    user_msg("older-p2-a", "the oldest quokka lives up here", 1_000.0),
                    user_msg("older-p2-b", "another quokka sighting", 1_001.0),
                ],
                has_more_above: true,
            },
            // Page 3: older than the server's oldest hit -> must never be requested.
            OlderPage {
                messages: vec![user_msg("older-p3-a", "page three, unused", 500.0)],
                has_more_above: false,
            },
        ];
        let (shell, cx, tab, paged) = open_paged_with_initial(&mut app, initial, pages);

        cx.simulate_keystrokes("cmd-f");
        settle(cx);
        let search = cx.read(|cx| shell.read(cx).transcript_search_view().unwrap());

        cx.update(|window, cx| search.update(cx, |v, cx| v.set_query("quokka", window, cx)));
        settle(cx);

        // Server search is in flight even though the initial page already has 1 match.
        assert_eq!(paged.load_calls(), 0);
        assert_eq!(
            paged.search_urls(),
            vec![format!("/api/sessions/{tab}/search?q=quokka&limit=1")]
        );
        cx.read(|cx| {
            let m = search.read(cx).model();
            assert!(m.loading_older());
            assert_eq!(m.count(), 1);
        });

        // Server reports oldest hit is "older-p2-a" -> kicks off page 1.
        paged.resolve_next_search(Some("older-p2-a"));
        settle(cx);
        assert_eq!(paged.load_calls(), 1);

        // Resolve page 1 (adds a match, count is now 2, but "older-p2-a" is not
        // loaded yet) -> must keep paging to page 2!
        paged.resolve_next_page();
        settle(cx);
        assert_eq!(paged.load_calls(), 2);
        cx.read(|cx| {
            let m = search.read(cx).model();
            assert!(m.loading_older());
            assert_eq!(m.count(), 2);
        });

        // Resolve page 2 ("older-p2-a" lands): stops paging (page 3 not fetched),
        // clears loading_older, counts all 4 matches across all loaded pages,
        // and preserves focus in the find bar input.
        paged.resolve_next_page();
        settle(cx);
        assert_eq!(
            paged.load_calls(),
            2,
            "paging must stop once the server's oldest hit uuid is loaded"
        );
        cx.update(|window, cx| {
            let v = search.read(cx);
            let m = v.model();
            assert!(!m.loading_older());
            assert_eq!(m.count(), 4);
            assert!(
                v.focus(cx).is_focused(window),
                "focus should remain in the find bar input after older matches land"
            );
        });
    }

    #[test]
    fn find_bar_jumps_and_highlights_when_oldest_hit_lands_from_zero_initial_matches() {
        let mut app = app();
        let pages = vec![
            OlderPage {
                messages: vec![user_msg("older-p1-a", "page one, nothing", 2_000.0)],
                has_more_above: true,
            },
            OlderPage {
                messages: vec![
                    user_msg("older-p2-a", "the quokka lives up here", 1_000.0),
                    user_msg("older-p2-b", "another quokka sighting", 1_001.0),
                ],
                has_more_above: true,
            },
        ];
        let (shell, cx, tab, paged) = open_paged(&mut app, pages);

        cx.simulate_keystrokes("cmd-f");
        settle(cx);
        let search = cx.read(|cx| shell.read(cx).transcript_search_view().unwrap());

        cx.update(|window, cx| search.update(cx, |v, cx| v.set_query("quokka", window, cx)));
        settle(cx);
        cx.read(|cx| {
            let m = search.read(cx).model();
            assert!(m.loading_older());
            assert_eq!(m.status_text(), "Searching\u{2026}");
            assert!(!m.is_error_tone());
        });

        paged.resolve_next_search(Some("older-p2-a"));
        settle(cx);
        assert_eq!(paged.load_calls(), 1);

        paged.resolve_next_page();
        settle(cx);
        assert_eq!(paged.load_calls(), 2);

        // The bar stops at page 2 and jumps to its first message, whose place
        // near the top row asks for the page above (GF138): one more call,
        // not the bar's.
        paged.resolve_next_page();
        settle(cx);
        assert_eq!(paged.load_calls(), 3);
        cx.update(|window, cx| {
            let v = search.read(cx);
            let m = v.model();
            assert!(!m.loading_older());
            assert_eq!(m.count(), 2);
            assert_eq!(m.status_text(), "1 of 2 matches");
            assert_eq!(m.current_message_uuid(), Some("older-p2-a"));
            assert!(v.focus(cx).is_focused(window));
            let highlighted = shell
                .read(cx)
                .chat_view(&tab)
                .unwrap()
                .read(cx)
                .search_highlight()
                .map(str::to_owned);
            assert_eq!(highlighted.as_deref(), Some("older-p2-a"));
        });
    }

    /// GF25: a page of messages with no text to search (image-only prompts)
    /// is progress too.
    #[test]
    fn find_bar_pages_past_messages_without_text() {
        let mut app = app();
        let pages = vec![
            OlderPage {
                messages: vec![user_msg("older-p1-a", "", 2_000.0)],
                has_more_above: true,
            },
            OlderPage {
                messages: vec![user_msg("older-p2-a", "the quokka", 1_000.0)],
                has_more_above: false,
            },
        ];
        let (shell, cx, _, paged) = open_paged(&mut app, pages);
        cx.simulate_keystrokes("cmd-f");
        settle(cx);
        let search = cx.read(|cx| shell.read(cx).transcript_search_view().unwrap());
        cx.update(|window, cx| search.update(cx, |v, cx| v.set_query("quokka", window, cx)));
        settle(cx);
        paged.resolve_next_search(Some("older-p2-a"));
        settle(cx);
        paged.resolve_next_page();
        settle(cx);
        assert_eq!(paged.load_calls(), 2);
        paged.resolve_next_page();
        settle_find(cx);
        cx.read(|cx| assert_eq!(search.read(cx).model().count(), 1));
    }

    #[test]
    fn find_bar_pages_nothing_when_server_returns_no_hit() {
        let mut app = app();
        let pages = vec![
            OlderPage {
                messages: vec![user_msg("older-p1-a", "page one, nothing here", 2_000.0)],
                has_more_above: true,
            },
            OlderPage {
                messages: vec![user_msg("older-p2-a", "page two, still nothing", 1_000.0)],
                has_more_above: false,
            },
        ];
        let (shell, cx, tab, paged) = open_paged(&mut app, pages);

        cx.simulate_keystrokes("cmd-f");
        settle(cx);
        let search = cx.read(|cx| shell.read(cx).transcript_search_view().unwrap());

        cx.update(|window, cx| {
            search.update(cx, |v, cx| v.set_query("nonexistent needle", window, cx))
        });
        settle(cx);
        assert_eq!(paged.load_calls(), 0);
        assert_eq!(
            paged.search_urls(),
            vec![format!(
                "/api/sessions/{tab}/search?q=nonexistent%20needle&limit=1"
            )]
        );
        cx.read(|cx| {
            assert_eq!(search.read(cx).model().status_text(), "Searching\u{2026}");
        });

        // Server reports no hits -> must NOT call load_older at all, and shows "No matches".
        paged.resolve_next_search(None);
        settle(cx);
        assert_eq!(
            paged.load_calls(),
            0,
            "when server search returns no hit, find bar must page nothing"
        );
        cx.read(|cx| {
            let m = search.read(cx).model();
            assert!(!m.loading_older());
            assert_eq!(m.count(), 0);
            assert_eq!(m.status_text(), "No matches");
            assert!(m.is_error_tone());
        });
    }

    #[test]
    fn find_bar_ignores_stale_search_response_after_query_change_or_close() {
        let mut app = app();
        let pages = vec![OlderPage {
            messages: vec![user_msg("older-p1-a", "alpha in older history", 2_000.0)],
            has_more_above: false,
        }];
        let (shell, cx, _tab, paged) = open_paged(&mut app, pages);

        cx.simulate_keystrokes("cmd-f");
        settle(cx);
        let search = cx.read(|cx| shell.read(cx).transcript_search_view().unwrap());

        // Start search for "alpha" (in flight), then change query to "beta" before it settles.
        cx.update(|window, cx| search.update(cx, |v, cx| v.set_query("alpha", window, cx)));
        settle(cx);
        cx.update(|window, cx| search.update(cx, |v, cx| v.set_query("beta", window, cx)));
        settle(cx);
        assert_eq!(paged.search_urls().len(), 2);

        // Stale response for "alpha" arrives with an older hit -> must be ignored (0 load_older).
        let stale_url = paged.resolve_next_search(Some("older-p1-a"));
        assert!(stale_url.contains("q=alpha"));
        settle(cx);
        assert_eq!(
            paged.load_calls(),
            0,
            "stale response for previous query must not trigger load_older"
        );

        // Current response for "beta" arrives with no hit -> settles cleanly with 0 load_older.
        let cur_url = paged.resolve_next_search(None);
        assert!(cur_url.contains("q=beta"));
        settle(cx);
        assert_eq!(paged.load_calls(), 0);
        cx.read(|cx| {
            let m = search.read(cx).model();
            assert!(!m.loading_older());
            assert_eq!(m.status_text(), "No matches");
        });

        // Start a search for "gamma", then close the find bar before the server replies.
        cx.update(|window, cx| search.update(cx, |v, cx| v.set_query("gamma", window, cx)));
        settle(cx);
        cx.simulate_keystrokes("escape");
        settle(cx);
        assert!(!cx.read(|cx| shell.read(cx).transcript_search_open()));

        let closed_url = paged.resolve_next_search(Some("older-p1-a"));
        assert!(closed_url.contains("q=gamma"));
        settle(cx);
        assert_eq!(
            paged.load_calls(),
            0,
            "stale response after closing find bar must not trigger load_older"
        );
    }

    #[test]
    fn find_bar_stops_paging_without_looping_when_load_older_makes_no_progress() {
        let mut app = app();
        // Empty queue: resolve_next_page settles with 0 new rows while has_more_above stays true.
        let (shell, cx, _tab, paged) = open_paged(&mut app, Vec::new());

        cx.simulate_keystrokes("cmd-f");
        settle(cx);
        let search = cx.read(|cx| shell.read(cx).transcript_search_view().unwrap());

        cx.update(|window, cx| search.update(cx, |v, cx| v.set_query("missing", window, cx)));
        settle(cx);
        assert_eq!(paged.load_calls(), 0);

        // Server claims an older hit exists, kicking off load_older.
        paged.resolve_next_search(Some("older-never-arrives"));
        settle(cx);
        assert_eq!(paged.load_calls(), 1);

        paged.resolve_next_page();
        settle(cx);

        // Must not loop or re-request after a failed / empty older load.
        assert_eq!(paged.load_calls(), 1);
        cx.read(|cx| {
            let m = search.read(cx).model();
            assert!(!m.loading_older());
            assert_eq!(m.status_text(), "No matches");
        });
    }

    #[test]
    fn find_bar_reopen_preserves_match_case_filtered_count() {
        let mut app = app();
        app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
        let data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
        let initial = vec![
            user_msg("m-0", "d10 alpha D10", 3_000.0),
            user_msg("m-1", "d10 beta d10 D10", 3_001.0),
        ];
        let paged = PagedTranscripts::new(initial, false, Vec::new());
        let transcripts: Arc<dyn TranscriptSource> = Arc::new(paged);
        let (shell, cx) = app.add_window_view(|window, cx| {
            Shell::with_transcripts(
                data,
                transcripts,
                Appearance::Fixed(ThemeName::Dark),
                window,
                cx,
            )
        });
        cx.simulate_resize(size(px(1440.), px(900.)));
        settle(cx);

        // Open, search "d10" (5 case-insensitive matches), toggle match_case (3 matches).
        cx.simulate_keystrokes("cmd-f");
        settle(cx);
        let search = cx.read(|cx| shell.read(cx).transcript_search_view().unwrap());
        cx.update(|window, cx| search.update(cx, |v, cx| v.set_query("d10", window, cx)));
        settle(cx);
        cx.read(|cx| {
            let m = search.read(cx).model();
            assert!(!m.match_case());
            assert_eq!(m.count(), 5);
            assert_eq!(m.status_text(), "1 of 5 matches");
        });

        super::click(cx, "transcript-find-match-case");
        cx.read(|cx| {
            let m = search.read(cx).model();
            assert!(m.match_case());
            assert_eq!(m.count(), 3);
            assert_eq!(m.status_text(), "1 of 3 matches");
        });

        // Escape closes, Cmd+F reopens with "d10", match_case=true, and 3 matches immediately.
        cx.simulate_keystrokes("escape");
        settle(cx);
        assert!(!cx.read(|cx| shell.read(cx).transcript_search_open()));

        cx.simulate_keystrokes("cmd-f");
        settle(cx);
        let reopened = cx.read(|cx| shell.read(cx).transcript_search_view().unwrap());
        cx.read(|cx| {
            let v = reopened.read(cx);
            assert_eq!(v.input_value(cx), "d10");
            let m = v.model();
            assert_eq!(m.query(), "d10");
            assert!(m.match_case());
            assert_eq!(m.count(), 3);
            assert_eq!(m.status_text(), "1 of 3 matches");
        });
    }
}

// ---------------------------------------------------------------------------
// U21p9: inline find-hit painting across transcript rows (transcript-find.spec.ts)
// ---------------------------------------------------------------------------

mod inline_find_highlights {
    use std::sync::{Arc, Mutex};

    use claudius_app::data::ShellData;
    use claudius_app::fixture::FixtureShellData;
    use claudius_app::shell::{Appearance, Shell};
    use claudius_chat::{TranscriptChange, TranscriptSource};
    use claudius_client::state::ChatState;
    use claudius_client::types::{DisplayBlock, DisplayMessage, Role};
    use claudius_gpui_theme::ThemeName;
    use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
    use gpui::{Entity, VisualTestContext, px, size};

    use super::{app, settle};

    fn msg(uuid: &str, role: Role, text: &str, created_at: f64) -> Arc<DisplayMessage> {
        let mut m = DisplayMessage::new(uuid, role, vec![DisplayBlock::text(text)]);
        m.created_at = Some(created_at);
        Arc::new(m)
    }

    struct LiveInner {
        session_id: Option<String>,
        state: ChatState,
        subscribers: Vec<UnboundedSender<TranscriptChange>>,
    }

    #[derive(Clone)]
    struct LiveTranscripts {
        inner: Arc<Mutex<LiveInner>>,
    }

    impl LiveTranscripts {
        fn new(messages: Vec<Arc<DisplayMessage>>) -> Self {
            let mut state = ChatState::new("tab-find");
            state.ready = true;
            state.messages = messages;
            Self {
                inner: Arc::new(Mutex::new(LiveInner {
                    session_id: None,
                    state,
                    subscribers: Vec::new(),
                })),
            }
        }

        fn push(&self, message: Arc<DisplayMessage>) {
            let mut inner = self.inner.lock().unwrap();
            inner.state.messages.push(message);
            if let Some(sid) = inner.session_id.clone() {
                inner.subscribers.retain(|tx| {
                    tx.unbounded_send(TranscriptChange {
                        session_id: sid.clone(),
                    })
                    .is_ok()
                });
            }
        }
    }

    impl TranscriptSource for LiveTranscripts {
        fn read(&self, session_id: &str, f: &mut dyn FnMut(&ChatState)) -> bool {
            let mut inner = self.inner.lock().unwrap();
            inner.session_id = Some(session_id.to_owned());
            f(&inner.state);
            true
        }

        fn subscribe(&self) -> UnboundedReceiver<TranscriptChange> {
            let (tx, rx) = unbounded();
            self.inner.lock().unwrap().subscribers.push(tx);
            rx
        }
    }

    fn open_live(
        app: &mut gpui::TestAppContext,
        messages: Vec<Arc<DisplayMessage>>,
    ) -> (
        Entity<Shell>,
        &mut VisualTestContext,
        String,
        LiveTranscripts,
    ) {
        app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
        let data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
        let live = LiveTranscripts::new(messages);
        let transcripts: Arc<dyn TranscriptSource> = Arc::new(live.clone());
        let (shell, cx) = app.add_window_view(|window, cx| {
            Shell::with_transcripts(
                data,
                transcripts,
                Appearance::Fixed(ThemeName::Dark),
                window,
                cx,
            )
        });
        cx.simulate_resize(size(px(1440.), px(900.)));
        settle(cx);
        let tab = cx.read(|cx| shell.read(cx).chat_tab().expect("active chat tab"));
        (shell, cx, tab, live)
    }

    #[test]
    fn paints_all_hits_distinct_current_updates_on_arrival_match_case_miss_and_clears_on_esc() {
        let mut app = app();
        let initial = vec![
            msg(
                "find-user-1",
                Role::User,
                "Tell me about the D10 rule",
                1_000.0,
            ),
            msg(
                "find-asst-1",
                Role::Assistant,
                "The **D10** reminder says held-out is never visible to contributors.\n\n\
                 A second paragraph mentions d10 again, and inline code `use d10` too.",
                2_000.0,
            ),
        ];
        let (shell, cx, tab, live) = open_live(&mut app, initial);

        cx.simulate_keystrokes("cmd-f");
        settle(cx);
        let search = cx.read(|cx| shell.read(cx).transcript_search_view().unwrap());

        // transcript-find.spec.ts:105-108
        cx.update(|window, cx| search.update(cx, |v, cx| v.set_query("d10", window, cx)));
        settle(cx);

        cx.read(|cx| {
            assert_eq!(search.read(cx).model().status_text(), "1 of 4 matches");
            let tv = shell.read(cx).chat_view(&tab).unwrap();
            let hits = tv.read(cx).painted_find_hits(cx);
            assert_eq!(hits.len(), 4);
            let lower: Vec<String> = hits.iter().map(|h| h.text.to_lowercase()).collect();
            assert_eq!(lower, vec!["d10", "d10", "d10", "d10"]);
            assert_eq!(hits.iter().filter(|h| h.is_current).count(), 1);
            assert!(hits[0].is_current);
            assert_eq!(hits[0].message_uuid, "find-user-1");
            assert_eq!(hits[0].text, "D10");
        });

        // transcript-find.spec.ts:112-114: late arrival message updates painted hits live.
        live.push(msg(
            "find-asst-2",
            Role::Assistant,
            "Late arrival: one more d10 here.",
            3_000.0,
        ));
        settle(cx);

        cx.read(|cx| {
            assert_eq!(search.read(cx).model().status_text(), "1 of 5 matches");
            let tv = shell.read(cx).chat_view(&tab).unwrap();
            let hits = tv.read(cx).painted_find_hits(cx);
            assert_eq!(hits.len(), 5);
            let lower: Vec<String> = hits.iter().map(|h| h.text.to_lowercase()).collect();
            assert_eq!(lower, vec!["d10"; 5]);
        });

        // Step with Cmd+G through occurrences within the same assistant row.
        cx.simulate_keystrokes("cmd-g");
        settle(cx);
        cx.read(|cx| {
            assert_eq!(search.read(cx).model().status_text(), "2 of 5 matches");
            let tv = shell.read(cx).chat_view(&tab).unwrap();
            let hits = tv.read(cx).painted_find_hits(cx);
            assert_eq!(hits.iter().filter(|h| h.is_current).count(), 1);
            assert!(hits[1].is_current);
            assert_eq!(hits[1].message_uuid, "find-asst-1");
            assert_eq!(hits[1].text, "D10");
        });

        cx.simulate_keystrokes("cmd-g");
        settle(cx);
        cx.read(|cx| {
            assert_eq!(search.read(cx).model().status_text(), "3 of 5 matches");
            let tv = shell.read(cx).chat_view(&tab).unwrap();
            let hits = tv.read(cx).painted_find_hits(cx);
            assert_eq!(hits.iter().filter(|h| h.is_current).count(), 1);
            assert!(hits[2].is_current);
            assert_eq!(hits[2].message_uuid, "find-asst-1");
            assert_eq!(hits[2].text, "d10");
        });

        // transcript-find.spec.ts:130-135: Match case keeps only the 3 lowercase "d10".
        search.update(cx, |v, cx| v.toggle_match_case(cx));
        settle(cx);
        cx.read(|cx| {
            assert_eq!(search.read(cx).model().status_text(), "1 of 3 matches");
            let tv = shell.read(cx).chat_view(&tab).unwrap();
            let hits = tv.read(cx).painted_find_hits(cx);
            assert_eq!(hits.len(), 3);
            assert!(hits.iter().all(|h| h.text == "d10"));
            assert_eq!(hits.iter().filter(|h| h.is_current).count(), 1);
            assert!(hits[0].is_current);
        });

        search.update(cx, |v, cx| v.toggle_match_case(cx));
        settle(cx);
        cx.read(|cx| {
            assert_eq!(search.read(cx).model().status_text(), "1 of 5 matches");
            let tv = shell.read(cx).chat_view(&tab).unwrap();
            assert_eq!(tv.read(cx).painted_find_hits(cx).len(), 5);
        });

        // transcript-find.spec.ts:138-140: Miss paints 0 hits.
        cx.update(|window, cx| {
            search.update(cx, |v, cx| v.set_query("zzz-not-in-transcript", window, cx))
        });
        settle(cx);
        cx.read(|cx| {
            assert_eq!(search.read(cx).model().status_text(), "No matches");
            let tv = shell.read(cx).chat_view(&tab).unwrap();
            assert!(tv.read(cx).find_highlight().is_some());
            assert_eq!(tv.read(cx).painted_find_hits(cx).len(), 0);
            assert_eq!(tv.read(cx).search_highlight(), None);
        });

        // transcript-find.spec.ts:143-145: Esc closes the bar and clears highlights.
        cx.simulate_keystrokes("escape");
        settle(cx);
        cx.read(|cx| {
            assert!(!shell.read(cx).transcript_search_open());
            let tv = shell.read(cx).chat_view(&tab).unwrap();
            assert!(tv.read(cx).find_highlight().is_none());
            assert_eq!(tv.read(cx).painted_find_hits(cx).len(), 0);
            assert_eq!(tv.read(cx).search_highlight(), None);
        });

        // transcript-find.spec.ts:147-149: re-opening remembers the last
        // query, the miss.
        cx.simulate_keystrokes("cmd-f");
        settle(cx);
        cx.read(|cx| {
            let search = shell.read(cx).transcript_search_view().unwrap();
            assert_eq!(search.read(cx).input_value(cx), "zzz-not-in-transcript");
            assert_eq!(search.read(cx).model().status_text(), "No matches");
        });
    }
}

/// `transcript-find-older.spec.ts` over the real client: the find bar asks
/// a source that pages as the live one does (`ChatState::load_older`, as
/// `transcripts.rs`'s does), the pages are the spec's JSONL records, and
/// each request is answered as the spec's route answers it (:60-70). The
/// spec's server search (:71-74) has no native counterpart: the find bar
/// pages until a page holds a match.
mod older_paging_spec {
    use std::sync::{Arc, Mutex};

    use claudius_app::data::ShellData;
    use claudius_app::fixture::FixtureShellData;
    use claudius_app::shell::{Appearance, Shell};
    use claudius_chat::{TranscriptChange, TranscriptSource};
    use claudius_client::FixedEnv;
    use claudius_client::effect::{Effect, FetchOutcome, FetchRequest};
    use claudius_client::state::ChatState;
    use claudius_gpui_theme::ThemeName;
    use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
    use futures::channel::oneshot;
    use gpui::{px, size};
    use serde_json::{Value, json};

    use super::{app, settle};

    const NEEDLE: &str = "quokka";

    /// `jsonlUser` (:34-39).
    fn jsonl_user(uuid: &str, text: &str, timestamp: &str) -> Value {
        json!({
            "type": "user",
            "uuid": uuid,
            "timestamp": timestamp,
            "message": { "role": "user", "content": text },
        })
    }

    struct Inner {
        session_id: Option<String>,
        state: ChatState,
        env: FixedEnv,
        in_flight: Option<(FetchRequest, Vec<oneshot::Sender<()>>)>,
        cursors: Vec<String>,
        searches: Vec<String>,
        subscribers: Vec<UnboundedSender<TranscriptChange>>,
    }

    impl Inner {
        fn changed(&mut self) {
            if let Some(sid) = self.session_id.clone() {
                self.subscribers.retain(|tx| {
                    tx.unbounded_send(TranscriptChange {
                        session_id: sid.clone(),
                    })
                    .is_ok()
                });
            }
        }
    }

    #[derive(Clone)]
    struct SpecPages {
        inner: Arc<Mutex<Inner>>,
    }

    impl SpecPages {
        /// The spec's live history (:81-89): twelve prompts, then
        /// `replay_done` with more above.
        fn new() -> Self {
            let mut state = ChatState::new("tab-spec");
            let mut env = FixedEnv::new(1_800_000_000_000.0);
            let filler = (1..=8)
                .map(|i| format!("Filler paragraph {i}."))
                .collect::<Vec<_>>()
                .join("\n\n");
            let mut events = vec![json!({ "type": "ready", "sessionId": "spec-session" })];
            events.extend((0..12).map(|i| {
                json!({
                    "type": "sdk",
                    "message": {
                        "type": "user",
                        "uuid": format!("live-u-{i}"),
                        "message": { "content": [{ "type": "text", "text": format!("live {i}\n\n{filler}") }] },
                    },
                })
            }));
            events.push(json!({ "type": "replay_done", "hasMoreAbove": true }));
            for ev in events {
                env.now += 1000.0;
                let _ = state.on_message(&ev.to_string(), &mut env);
            }
            SpecPages {
                inner: Arc::new(Mutex::new(Inner {
                    session_id: None,
                    state,
                    env,
                    in_flight: None,
                    cursors: Vec::new(),
                    searches: Vec::new(),
                    subscribers: Vec::new(),
                })),
            }
        }

        fn cursors(&self) -> Vec<String> {
            self.inner.lock().unwrap().cursors.clone()
        }

        fn searches(&self) -> Vec<String> {
            self.inner.lock().unwrap().searches.clone()
        }

        fn in_flight(&self) -> bool {
            self.inner.lock().unwrap().in_flight.is_some()
        }

        fn holds(&self, uuid: &str) -> bool {
            let inner = self.inner.lock().unwrap();
            inner.state.messages.iter().any(|m| m.uuid == uuid)
        }

        /// Answers the page in flight as the spec's route does (:60-70).
        /// The live source's waiter and its change feed both wake on the
        /// page landing, in either order: `done_first` picks which.
        fn serve(&self, done_first: bool) {
            let mut guard = self.inner.lock().unwrap();
            let inner = &mut *guard;
            let (req, done) = inner.in_flight.take().expect("a page in flight");
            let page1 = [
                jsonl_user("older-p1-a", "page one, first", "2025-01-02T10:00:00.000Z"),
                jsonl_user("older-p1-b", "page one, second", "2025-01-02T10:01:00.000Z"),
            ];
            let page2 = [
                jsonl_user(
                    "older-p2-a",
                    &format!("the {NEEDLE} lives up here"),
                    "2025-01-01T10:00:00.000Z",
                ),
                jsonl_user("older-p2-b", "page two, second", "2025-01-01T10:01:00.000Z"),
            ];
            let body = match param(&req.url, "before").as_deref() {
                Some("older-p1-a") => json!({ "messages": page2, "hasMore": true }),
                Some("older-p2-a") => json!({ "messages": [], "hasMore": false }),
                _ => json!({ "messages": page1, "hasMore": true }),
            };
            let _ = inner.state.fetch_settled(
                req.id,
                FetchOutcome::Response {
                    status: 200,
                    body: body.to_string(),
                },
                &mut inner.env,
            );
            if !done_first {
                inner.changed();
            }
            for tx in done {
                let _ = tx.send(());
            }
            if done_first {
                inner.changed();
            }
        }
    }

    /// A URL's query parameter (`searchParams.get(key)`).
    fn param(url: &str, key: &str) -> Option<String> {
        let (_, query) = url.split_once('?')?;
        query.split('&').find_map(|kv| {
            let (k, v) = kv.split_once('=')?;
            (k == key).then(|| v.to_owned())
        })
    }

    impl TranscriptSource for SpecPages {
        fn read(&self, session_id: &str, f: &mut dyn FnMut(&ChatState)) -> bool {
            let mut inner = self.inner.lock().unwrap();
            match inner.session_id.as_deref() {
                None => {
                    inner.session_id = Some(session_id.to_owned());
                    inner.state.session_id = Some(session_id.to_owned());
                }
                Some(s) if s != session_id => return false,
                Some(_) => {}
            }
            f(&inner.state);
            true
        }

        fn subscribe(&self) -> UnboundedReceiver<TranscriptChange> {
            let (tx, rx) = unbounded();
            self.inner.lock().unwrap().subscribers.push(tx);
            rx
        }

        /// The spec's search route (:71-74): the needle's one hit is
        /// older-p2-a, any other query has none.
        fn fetch(&self, req: FetchRequest) -> Option<oneshot::Receiver<FetchOutcome>> {
            if !req.url.contains("/search?") {
                return None;
            }
            self.inner.lock().unwrap().searches.push(req.url.clone());
            let hits = if param(&req.url, "q").as_deref() == Some(NEEDLE) {
                json!([{ "messageUuid": "older-p2-a" }])
            } else {
                json!([])
            };
            let (tx, rx) = oneshot::channel();
            let _ = tx.send(FetchOutcome::Response {
                status: 200,
                body: json!({ "hits": hits }).to_string(),
            });
            Some(rx)
        }

        fn load_older(&self, session_id: &str) -> Option<oneshot::Receiver<()>> {
            let mut guard = self.inner.lock().unwrap();
            let inner = &mut *guard;
            if inner.session_id.as_deref() != Some(session_id) {
                return None;
            }
            let (tx, rx) = oneshot::channel();
            // A page in flight is waited for, as the live source does.
            if let Some((_, waiting)) = &mut inner.in_flight {
                waiting.push(tx);
                return Some(rx);
            }
            let req = inner
                .state
                .load_older(&mut inner.env)
                .into_iter()
                .find_map(|e| match e {
                    Effect::Fetch(f) if f.url.contains("/transcript") => Some(f),
                    _ => None,
                })?;
            inner.cursors.extend(param(&req.url, "before"));
            inner.in_flight = Some((req, vec![tx]));
            inner.changed();
            Some(rx)
        }
    }

    /// Both orders of the page's two wake-ups.
    #[test]
    fn a_match_two_pages_up_is_paged_in_each_cursor_fetched_once() {
        for done_first in [false, true] {
            paged_in(done_first);
        }
    }

    fn paged_in(done_first: bool) {
        let mut app = app();
        app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
        let data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
        let pages = SpecPages::new();
        let transcripts: Arc<dyn TranscriptSource> = Arc::new(pages.clone());
        let (shell, cx) = app.add_window_view(|window, cx| {
            Shell::with_transcripts(
                data,
                transcripts,
                Appearance::Fixed(ThemeName::Dark),
                window,
                cx,
            )
        });
        cx.simulate_resize(size(px(1440.), px(900.)));
        settle(cx);
        let tab = cx.read(|cx| shell.read(cx).chat_tab().expect("active chat tab"));
        assert!(!pages.in_flight(), "nothing pages older history by itself");

        // :91-94.
        cx.simulate_keystrokes("cmd-f");
        settle(cx);
        let search = cx.read(|cx| shell.read(cx).transcript_search_view().unwrap());
        cx.update(|window, cx| assert!(search.read(cx).focus(cx).is_focused(window)));
        cx.update(|window, cx| search.update(cx, |v, cx| v.set_query(NEEDLE, window, cx)));
        settle(cx);

        // Page 1, then page 2, each requested once the one before landed.
        pages.serve(done_first);
        settle(cx);
        pages.serve(done_first);
        settle(cx);
        // The bar stops there. The jump left the match at the top of the
        // list, so its top row asks for the page above, as the TS's does
        // (GF138; why the spec reads `cursors.slice(0, 2)`): the last one.
        let bar_done = cx.read(|cx| !search.read(cx).model().loading_older());
        assert!(bar_done, "still paging (done first: {done_first})");
        pages.serve(done_first);
        settle(cx);
        assert!(!pages.in_flight(), "done first: {done_first}");

        // :96: the match's record is paged in.
        assert!(pages.holds("older-p2-a"));
        // :97.
        cx.update(|window, cx| {
            let v = search.read(cx);
            let m = v.model();
            assert_eq!(m.count(), 1);
            assert_eq!(m.status_text(), "1 of 1 match");
            assert_eq!(m.current_message_uuid(), Some("older-p2-a"));
            assert!(v.focus(cx).is_focused(window));
            let chat = shell.read(cx).chat_view(&tab).unwrap();
            assert_eq!(chat.read(cx).search_highlight(), Some("older-p2-a"));
        });
        // :98-100: the live head, then page 1's oldest, each cursor once.
        let cursors = pages.cursors();
        assert_eq!(cursors, ["live-u-0", "older-p1-a", "older-p2-a"]);
        // :71-74: the oldest hit was asked of the search route once.
        let sid = pages.inner.lock().unwrap().session_id.clone();
        let sid = sid.expect("the bar read the session");
        assert_eq!(
            pages.searches(),
            [format!("/api/sessions/{sid}/search?q={NEEDLE}&limit=1")]
        );
    }
}

// ---------------------------------------------------------------------------
// U36c2t: find bar count and HL_CURRENT stay in lockstep with TranscriptView
// ---------------------------------------------------------------------------

mod u36c2t_find_lockstep {
    use std::sync::Arc;

    use claudius_app::data::ShellData;
    use claudius_app::fixture::FixtureShellData;
    use claudius_app::shell::{Appearance, Shell};
    use claudius_chat::TranscriptSource;
    use claudius_chat::fixture::{DEMO_START_MS, FixtureTranscripts, ids};
    use claudius_chat::rows::{Pill, Row, Toggle};
    use claudius_chat::script::Script;
    use claudius_composer::fixture::FixtureComposer;
    use claudius_gpui_theme::ThemeName;
    use gpui::{Entity, TestAppContext, VisualTestContext, px, size};
    use serde_json::json;

    use super::{app, click, settle, settle_find};

    fn open_script<'a>(
        app: &'a mut TestAppContext,
        lines: &[claudius_chat::fixture::EventLine],
    ) -> (Entity<Shell>, &'a mut VisualTestContext, String) {
        app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
        let src = Arc::new(FixtureTranscripts::new());
        src.insert(ids::DEMO, lines);
        let fx = FixtureComposer::builtin(src.clone(), None);
        let fixture = FixtureShellData::builtin();
        let target = claudius_app::status::FixtureShellStatus::new(fixture.clone());
        let data: Arc<dyn ShellData> = Arc::new(fixture);
        let transcripts: Arc<dyn TranscriptSource> = src;
        let (shell, cx) = app.add_window_view(|window, cx| {
            let mut shell = Shell::with_transcripts(
                data,
                transcripts,
                Appearance::Fixed(ThemeName::Dark),
                window,
                cx,
            );
            shell.set_status_target(target, cx);
            shell
        });
        cx.simulate_resize(size(px(1440.), px(900.)));
        shell.update(cx, |s, cx| s.set_composer_target(fx, cx));
        settle(cx);
        let tab = cx.read(|cx| shell.read(cx).chat_tab().expect("active chat tab"));
        click(cx, "verbose-selector");
        click(cx, "verbose-option-verbose");
        (shell, cx, tab)
    }

    #[test]
    fn find_bar_excludes_collapsed_bodies_and_updates_when_expanded() {
        let mut s = Script::new(ids::DEMO, DEMO_START_MS);
        s.ready().replay_done();
        s.user("<system-reminder>\nsecret-needle in reminder\n</system-reminder>\nHello.");
        s.event(json!({
            "type": "sdk",
            "message": {
                "type": "assistant",
                "uuid": "asst-1",
                "parent_tool_use_id": null,
                "message": {
                    "model": "claude-sonnet-4-6",
                    "content": [
                        { "type": "thinking", "thinking": "secret-needle in thinking" },
                        { "type": "tool_use", "id": "toolu_1", "name": "Bash", "input": { "command": "echo secret-needle" } },
                        { "type": "text", "text": "Visible **secret-needle** and [link](https://example.com/secret-needle)." }
                    ],
                    "usage": { "input_tokens": 10, "output_tokens": 10 }
                }
            }
        }));
        s.tool_result("toolu_1", "result secret-needle", false);
        s.result();
        s.compact_summary("secret-needle in compaction summary");
        s.user("After.");
        s.text("msg_2", "Done.");
        s.result();

        let mut app = app();
        let (shell, cx, tab) = open_script(&mut app, &s.lines());

        // Open find bar and search for "secret-needle".
        cx.simulate_keystrokes("cmd-f");
        settle(cx);
        let search = cx.read(|cx| shell.read(cx).transcript_search_view().unwrap());
        cx.update(|window, cx| search.update(cx, |v, cx| v.set_query("secret-needle", window, cx)));
        settle(cx);

        // Only the rendered reply's "secret-needle" counts (1 match):
        // closed reminder body, closed thinking, collapsed tool card, closed
        // compaction summary, and the markdown link URL are all excluded!
        cx.read(|cx| {
            let m = search.read(cx).model();
            assert_eq!(m.count(), 1, "only visible reply match should count");
            assert_eq!(m.status_text(), "1 of 1 match");
            assert_eq!(m.current_message_uuid(), Some("asst-1"));
            let tv = shell.read(cx).chat_view(&tab).unwrap();
            let painted = tv.read(cx).painted_find_hits(cx);
            assert_eq!(painted.len(), 1);
            assert!(painted[0].is_current);
        });

        // Raw markdown "**" has 0 matches in the find bar.
        cx.update(|window, cx| search.update(cx, |v, cx| v.set_query("**", window, cx)));
        settle(cx);
        cx.read(|cx| {
            assert_eq!(search.read(cx).model().count(), 0);
        });

        // Restore "secret-needle", then expand reminder, thinking, tool card,
        // and compaction summary one by one: find bar count & painted hits
        // must stay in exact 1-to-1 lockstep at every step.
        cx.update(|window, cx| search.update(cx, |v, cx| v.set_query("secret-needle", window, cx)));
        settle(cx);

        let (rem_uuid, comp_uuid) = cx.read(|cx| {
            let tv = shell.read(cx).chat_view(&tab).unwrap();
            let rows = &tv.read(cx).transcript().rows;
            let rem = rows
                .iter()
                .find_map(|r| match r {
                    Row::System(s) if matches!(s.pill, Pill::Reminder { .. }) => {
                        Some(s.uuid.clone())
                    }
                    _ => None,
                })
                .expect("reminder pill");
            let comp = rows
                .iter()
                .find_map(|r| match r {
                    Row::System(s) if matches!(s.pill, Pill::Compaction { .. }) => {
                        Some(s.uuid.clone())
                    }
                    _ => None,
                })
                .expect("compaction pill");
            (rem, comp)
        });

        // 1. Open reminder -> count becomes 2.
        cx.update(|_, cx| {
            let tv = shell.read(cx).chat_view(&tab).unwrap();
            tv.update(cx, |v, cx| v.toggle(format!("pill:{rem_uuid}"), cx));
        });
        settle_find(cx);
        cx.read(|cx| {
            assert_eq!(search.read(cx).model().count(), 2);
            let tv = shell.read(cx).chat_view(&tab).unwrap();
            assert_eq!(tv.read(cx).painted_find_hits(cx).len(), 2);
        });

        // 2. Open thinking -> count becomes 3.
        cx.update(|_, cx| {
            let tv = shell.read(cx).chat_view(&tab).unwrap();
            tv.update(cx, |v, cx| {
                v.toggle(Toggle::Thinking("asst-1".into(), 0).key(), cx)
            });
        });
        settle_find(cx);
        cx.read(|cx| {
            assert_eq!(search.read(cx).model().count(), 3);
            let tv = shell.read(cx).chat_view(&tab).unwrap();
            assert_eq!(tv.read(cx).painted_find_hits(cx).len(), 3);
        });

        // 3. Open tool card (input + result) -> count becomes 5.
        cx.update(|_, cx| {
            let tv = shell.read(cx).chat_view(&tab).unwrap();
            tv.update(cx, |v, cx| {
                v.toggle(Toggle::Tool("asst-1".into(), 1).key(), cx)
            });
        });
        settle_find(cx);
        cx.read(|cx| {
            assert_eq!(search.read(cx).model().count(), 5);
            let tv = shell.read(cx).chat_view(&tab).unwrap();
            assert_eq!(tv.read(cx).painted_find_hits(cx).len(), 5);
        });

        // 4. Open compaction summary -> count becomes 6.
        cx.update(|_, cx| {
            let tv = shell.read(cx).chat_view(&tab).unwrap();
            tv.update(cx, |v, cx| v.toggle(format!("pill:{comp_uuid}"), cx));
        });
        settle_find(cx);
        cx.read(|cx| {
            assert_eq!(search.read(cx).model().count(), 6);
            let tv = shell.read(cx).chat_view(&tab).unwrap();
            assert_eq!(tv.read(cx).painted_find_hits(cx).len(), 6);
        });

        // Step through every single match: the N-th match in the find bar must
        // be the EXACT N-th painted hit with `is_current == true`.
        for _ in 0..6 {
            cx.read(|cx| {
                let cur = search.read(cx).model().current_index().expect("current");
                let tv = shell.read(cx).chat_view(&tab).unwrap();
                let painted = tv.read(cx).painted_find_hits(cx);
                let current_positions: Vec<usize> = painted
                    .iter()
                    .enumerate()
                    .filter_map(|(i, h)| h.is_current.then_some(i))
                    .collect();
                assert_eq!(
                    current_positions,
                    vec![cur],
                    "HL_CURRENT must land on the exact find bar index"
                );
            });
            cx.simulate_keystrokes("cmd-g");
            settle(cx);
        }
    }
}

/// GF646: the open find bar reads the chat for a query and when the rows
/// change, not at every redraw, and with an empty query not at all.
#[test]
fn an_idle_find_bar_reads_nothing() {
    let mut app = app();
    let (shell, cx) = open(&mut app);
    let chat = cx.read(|cx| {
        let s = shell.read(cx);
        s.chat_view(&s.chat_tab().unwrap()).unwrap()
    });
    let reads = |cx: &mut VisualTestContext| cx.read(|cx| chat.read(cx).searched());
    // Half a minute of redraws, two a second.
    let idle = |cx: &mut VisualTestContext| {
        for _ in 0..60 {
            chat.update(cx, |_, cx| cx.notify());
            cx.executor().advance_clock(Duration::from_millis(500));
            settle(cx);
        }
    };
    cx.simulate_keystrokes("cmd-f");
    idle(cx);
    assert_eq!(reads(cx), 0, "an empty query");

    let search = cx.read(|cx| shell.read(cx).transcript_search_view().unwrap());
    cx.update(|window, cx| search.update(cx, |v, cx| v.set_query("the", window, cx)));
    settle(cx);
    let count = |cx: &mut VisualTestContext| cx.read(|cx| search.read(cx).model().count());
    let found = count(cx);
    assert!(found > 0);
    cx.executor().advance_clock(Duration::from_secs(1));
    settle(cx);
    let read = reads(cx);
    idle(cx);
    assert_eq!((reads(cx), count(cx)), (read, found), "idle");

    // Rows that keep changing: about two reads a second.
    for _ in 0..40 {
        chat.update(cx, |v, cx| v.refresh(cx));
        cx.executor().advance_clock(Duration::from_millis(50));
        cx.run_until_parked();
    }
    let streamed = reads(cx) - read;
    assert!((1..=6).contains(&streamed), "{streamed} reads in 2 s");
}

/// GF638: the bar gives back the focus it took, and only that.
#[test]
fn closing_the_find_bar_leaves_a_caret_that_moved_on() {
    let mut app = app();
    let (shell, cx) = open(&mut app);
    let composer = cx.read(|cx| shell.read(cx).composer()).unwrap();
    let handle = cx.read(|cx| gpui::Focusable::focus_handle(composer.read(cx), cx));
    let text =
        |cx: &mut VisualTestContext| cx.read(|cx| composer.read(cx).model().value().to_owned());
    // Opened with the focus nowhere, then the message box is clicked.
    cx.update(|window, cx| {
        window.blur(cx);
        shell.update(cx, |s, cx| s.open_transcript_search(window, cx));
    });
    settle(cx);
    assert!(shown(cx, "transcript-find"));
    cx.update(|window, cx| window.focus(&handle, cx));
    settle(cx);
    cx.simulate_input("ab");
    settle(cx);
    cx.simulate_keystrokes("escape");
    settle(cx);
    assert!(!shown(cx, "transcript-find"));
    assert!(cx.update(|window, _| handle.is_focused(window)));
    cx.simulate_input("c");
    settle(cx);
    assert_eq!(text(cx), "abc");
    // Opened from the message box and closed from the bar: back to the box.
    cx.simulate_keystrokes("cmd-f");
    settle(cx);
    assert!(!cx.update(|window, _| handle.is_focused(window)));
    click(cx, "transcript-find-close");
    assert!(!shown(cx, "transcript-find"));
    assert!(cx.update(|window, _| handle.is_focused(window)));
}
