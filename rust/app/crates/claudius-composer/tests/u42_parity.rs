//! U42 parity tests covering CC 2.1.328–2.1.352 across history/drafts/paste,
//! keys, `/` & `@` pickers, voice dictation, and held-by-stop queue rows.

use claudius_client::AttachedImage;
use claudius_client::effect::{FetchId, FetchOutcome, TimerId};
use claudius_client::env::FixedEnv;
use claudius_client::state::ChatState;
use claudius_composer::dispatch::{self, Action, SendFacts};
use claudius_composer::mention::{self, AtMenuKeyAction, HeldEnterOutcome, PickerItem};
use claudius_composer::model::{Composer, Incoming, Key, Menu, Out, Selection, SessionView};
use claudius_composer::rules::{self, InjectionMerge, LiftedPrompt, PickerShape, SentPrompt};
use claudius_composer::slash::SdkCommand;
use claudius_composer::slash_args::{
    SlashArgCommand, SlashArgContext, SlashArgModel, apply_slash_arg, slash_arg_options,
    slash_arg_token_before_caret,
};
use claudius_composer::target::SessionCall;
use claudius_composer::voice::{
    self, MicToggleAction, MicTone, SelfStop, StreamEvent, VOICE_HIDDEN_STOP_MS,
    VOICE_SEND_TAIL_TIMEOUT_MS, VoiceOut,
};
use serde_json::{Value, json};

fn img(ord: f64, data: &str) -> AttachedImage {
    AttachedImage {
        id: format!("id-{ord}"),
        ordinal: ord,
        data: data.into(),
        media_type: "image/png".into(),
    }
}

fn ok_json(body: &str) -> FetchOutcome {
    FetchOutcome::Response {
        status: 200,
        body: body.into(),
    }
}

fn seeded() -> Composer {
    let mut c = Composer::new();
    let outs = c.bind(Some("s1"));
    for o in outs {
        if let Out::Fetch(r) = o {
            if r.url.ends_with("/prompt-draft") {
                c.fetch_settled(r.id, &ok_json(r#"{"text":"","images":[]}"#));
            } else if r.url.ends_with("/prompt-color") {
                c.fetch_settled(r.id, &ok_json(r#"{"color":null}"#));
            } else if r.url.ends_with("/commands") {
                c.fetch_settled(r.id, &ok_json(r#"{"commands":[]}"#));
            }
        }
    }
    c
}

fn view_ready() -> SessionView {
    SessionView {
        session_id: Some("s1".into()),
        ready: true,
        cwd: Some("/work".into()),
        ..SessionView::default()
    }
}

fn fetch_id(outs: &[Out], needle: &str) -> Option<FetchId> {
    outs.iter().find_map(|o| match o {
        Out::Fetch(r) if r.url.contains(needle) => Some(r.id),
        _ => None,
    })
}

fn timer_id(outs: &[Out], ms: f64) -> Option<TimerId> {
    outs.iter().find_map(|o| match o {
        Out::SetTimer { id, ms: m } if (*m - ms).abs() < 0.01 => Some(*id),
        _ => None,
    })
}

fn sent_texts(outs: &[Out]) -> Vec<String> {
    outs.iter()
        .filter_map(|o| match o {
            Out::Call {
                call: SessionCall::Send { text, .. },
                ..
            } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

// ------------------------------------------------------------------ 1. History, drafts, images & paste

#[test]
fn history_keeps_draft_while_browsing_and_recalls_images_without_collapsing_distinct_shots() {
    let mut c = seeded();
    let v = SessionView {
        sent: vec![
            SentPrompt {
                text: "look [Image #1]".into(),
                at: Some(1.0),
                images: vec![img(1.0, "AAA")],
            },
            SentPrompt {
                text: "look [Image #1]".into(),
                at: Some(2.0),
                images: vec![img(1.0, "BBB")],
            },
        ],
        ..view_ready()
    };
    let entries = rules::build_prompt_history_entries(&v.sent, &[]);
    assert_eq!(
        entries.len(),
        2,
        "same words + different screenshot must not collapse"
    );
    assert_eq!(entries[0].images[0].data.as_ref(), "AAA");
    assert_eq!(entries[1].images[0].data.as_ref(), "BBB");

    // Draft with its own image
    let mut env = FixedEnv::new(0.0);
    c.ingest(
        vec![Incoming::Image {
            path: None,
            name: "draft.png".into(),
            media_type: "image/png".into(),
            size: 3,
            data: Some("DDD".into()),
        }],
        0,
        &mut env,
    );
    let draft_text = format!("{}my draft", c.value());
    c.edited(&draft_text, draft_text.len(), false);

    let up = Key {
        key: "ArrowUp".into(),
        meta: true,
        ..Key::default()
    };
    let down = Key {
        key: "ArrowDown".into(),
        meta: true,
        ..Key::default()
    };
    let sel = Selection {
        start: c.value().len(),
        end: c.value().len(),
    };
    // Browse up: untouched recalled prompt still saves stashed draft on debounce!
    let o = c.key(&up, sel, &v, 0.0, false);
    assert!(o.handled);
    assert_eq!(c.value(), "look [Image #1]");
    assert_eq!(c.images().len(), 1);
    assert_eq!(c.images()[0].data.as_ref(), "BBB");
    let save_t = timer_id(&o.out, claudius_composer::model::DRAFT_SAVE_MS).expect("save timer");
    let save_outs = c.timer_fired(save_t);
    let put_body = save_outs
        .iter()
        .find_map(|o| match o {
            Out::Fetch(r) if r.method == "PUT" => r.body.clone(),
            _ => None,
        })
        .expect("PUT draft");
    assert!(
        put_body.contains("my draft"),
        "stashed draft saved while browsing: {put_body}"
    );
    assert!(
        put_body.contains("DDD"),
        "stashed image saved while browsing: {put_body}"
    );

    // Browse up again -> older distinct screenshot
    let sel = Selection {
        start: c.value().len(),
        end: c.value().len(),
    };
    c.key(&up, sel, &v, 0.0, false);
    assert_eq!(c.images()[0].data.as_ref(), "AAA");

    // Browse down twice -> back to draft + draft image
    let sel = Selection {
        start: c.value().len(),
        end: c.value().len(),
    };
    c.key(&down, sel, &v, 0.0, false);
    let sel = Selection {
        start: c.value().len(),
        end: c.value().len(),
    };
    c.key(&down, sel, &v, 0.0, false);
    assert_eq!(c.value(), "[Image #1] my draft");
    assert_eq!(c.images()[0].data.as_ref(), "DDD");
}

#[test]
fn draft_typed_before_seed_is_saved_once_seed_lands() {
    let mut c = Composer::new();
    let bind_outs = c.bind(Some("s1"));
    let seed_id = fetch_id(&bind_outs, "/prompt-draft").expect("seed GET");
    // User types before seed GET resolves.
    let edit_outs = c.edited("typed early", 11, false);
    assert!(timer_id(&edit_outs, claudius_composer::model::DRAFT_SAVE_MS).is_none());
    // Seed lands: must not clobber, and MUST arm the debounced save!
    let seed_outs = c.fetch_settled(seed_id, &ok_json(r#"{"text":"old","images":[]}"#));
    assert_eq!(c.value(), "typed early");
    assert!(timer_id(&seed_outs, claudius_composer::model::DRAFT_SAVE_MS).is_some());
}

#[test]
fn outgoing_prompt_text_keeps_first_line_indent_and_drops_stray_image_space() {
    assert_eq!(
        rules::outgoing_prompt_text("    const x = 1;\n    y()  "),
        "    const x = 1;\n    y()"
    );
    assert_eq!(
        rules::outgoing_prompt_text("  // comment\n  code()"),
        "  // comment\n  code()"
    );
    assert_eq!(rules::outgoing_prompt_text("  /compact  "), "/compact");
    assert_eq!(rules::outgoing_prompt_text("  !ls  "), "!ls");
    assert_eq!(
        rules::outgoing_prompt_text("[Image #1] \nnext line"),
        "[Image #1]\nnext line"
    );
}

#[test]
fn edit_and_retry_keeps_existing_draft_and_avoids_duplicate() {
    assert_eq!(
        rules::resolve_injection_merge("recalled", false, true, "my draft", 0),
        InjectionMerge::Append
    );
    assert_eq!(
        rules::resolve_injection_merge("recalled", false, true, "my draft\nrecalled", 0),
        InjectionMerge::Keep
    );
    let mut c = seeded();
    c.edited("my draft", 8, false);
    c.inject_keep_draft("refused prompt", Vec::new(), true);
    assert_eq!(c.value(), "my draft\nrefused prompt");
    // Second click doesn't duplicate.
    c.inject_keep_draft("refused prompt", Vec::new(), true);
    assert_eq!(c.value(), "my draft\nrefused prompt");
}

#[test]
fn image_dropped_into_bash_mode_inserts_shell_quoted_path() {
    let mut c = seeded();
    c.observe(&view_ready());
    c.edited("!cat", 4, false);
    let mut env = FixedEnv::new(0.0);
    c.ingest(
        vec![Incoming::Image {
            path: Some("/work/my shot's.png".into()),
            name: "my shot's.png".into(),
            media_type: "image/png".into(),
            size: 100,
            data: Some("AAAA".into()),
        }],
        4,
        &mut env,
    );
    assert!(c.images().is_empty(), "bash mode must not attach image");
    assert_eq!(c.value(), "!cat 'my shot'\\''s.png' ");
}

// ------------------------------------------------------------------ 2. Keys

#[test]
fn shift_up_down_and_selection_do_not_recall_history_and_held_enter_does_not_send() {
    assert!(!rules::is_history_recall_key(
        "ArrowUp", true, false, true, false
    ));
    assert!(!rules::is_history_recall_key(
        "ArrowUp", true, false, false, true
    ));
    assert!(rules::is_history_recall_key(
        "ArrowUp", true, false, false, false
    ));

    // macOS Ctrl+F while typing moves caret instead of opening find.
    assert!(!rules::is_find_chord(
        "f", "KeyF", false, true, false, true, true
    ));
    assert!(rules::is_find_chord(
        "f", "KeyF", true, false, false, true, true
    ));
    assert!(rules::is_find_chord(
        "f", "KeyF", false, true, false, false, true
    ));

    // Held Enter repeat is swallowed without sending.
    let mut c = seeded();
    let v = view_ready();
    c.edited("hello", 5, false);
    let held_enter = Key {
        key: "Enter".into(),
        repeat: true,
        ..Key::default()
    };
    let o = c.key(&held_enter, Selection { start: 5, end: 5 }, &v, 0.0, false);
    assert!(o.handled);
    assert!(sent_texts(&o.out).is_empty());
    assert_eq!(c.value(), "hello");
}

// ------------------------------------------------------------------ 3. Pickers

/// CC 2.1.354 (`tests/unit/cc-parity-2.1.354-model-repick.test.ts`): Enter
/// on the `/model` menu's checked row of an `opus[1m]` session re-submits
/// `opus[1m]`, not the plain alias; a pinned id that only resolves to the
/// alias row still picks the alias.
#[test]
fn cc_2_1_354_the_model_menu_keeps_a_tagged_current_model() {
    let models = |current: &str| SlashArgContext {
        models: Some(vec![
            SlashArgModel {
                value: "opus".into(),
                display_name: Some("Opus".into()),
                resolved_model: Some("claude-opus-5-6".into()),
                ..SlashArgModel::default()
            },
            SlashArgModel {
                value: "sonnet".into(),
                display_name: Some("Sonnet".into()),
                resolved_model: Some("claude-sonnet-5-6".into()),
                ..SlashArgModel::default()
            },
        ]),
        current_model: Some(current.into()),
        ..SlashArgContext::default()
    };
    let rows = |current: &str| {
        slash_arg_options(SlashArgCommand::Model, "", &models(current))
            .into_iter()
            .map(|o| (o.value, o.label, o.current))
            .collect::<Vec<_>>()
    };
    let row = |v: &str, l: &str, c: bool| (v.to_owned(), l.to_owned(), c);
    assert_eq!(
        rows("opus[1m]"),
        [
            row("opus[1m]", "Opus", true),
            row("sonnet", "Sonnet", false)
        ]
    );
    assert_eq!(
        rows("opus"),
        [row("opus", "Opus", true), row("sonnet", "Sonnet", false)]
    );
    assert_eq!(
        rows("claude-opus-5-6[1m]"),
        [row("opus", "Opus", true), row("sonnet", "Sonnet", false)]
    );
}

#[test]
fn slash_arg_menu_options_and_enter_vs_tab_behavior() {
    let ctx = SlashArgContext {
        models: Some(vec![SlashArgModel {
            value: "claude-opus-5-5".into(),
            display_name: Some("Opus 5.5".into()),
            supported_effort_levels: vec![
                "low".into(),
                "medium".into(),
                "high".into(),
                "xhigh".into(),
                "max".into(),
            ],
            supports_effort: true,
            supports_adaptive_thinking: Some(true),
            ..SlashArgModel::default()
        }]),
        current_model: Some("claude-opus-5-5".into()),
        max_effort_level: Some("high".into()),
        current_effort: Some("high".into()),
        ..SlashArgContext::default()
    };
    let tok = slash_arg_token_before_caret("/effort ", 8).expect("token");
    assert_eq!(tok.command, SlashArgCommand::Effort);
    let opts = slash_arg_options(tok.command, &tok.partial, &ctx);
    let vals: Vec<&str> = opts.iter().map(|o| o.value.as_str()).collect();
    // Capped at high, includes auto + ultracode on/off (uncapped has xhigh).
    assert_eq!(
        vals,
        vec![
            "low",
            "medium",
            "high",
            "auto",
            "ultracode on",
            "ultracode off"
        ]
    );
    assert!(opts.iter().find(|o| o.value == "high").unwrap().current);
    assert_eq!(
        apply_slash_arg("/effort ", &tok, "medium"),
        "/effort medium"
    );

    // In composer: Enter without arrowing runs what you typed; Tab completes row 0.
    let mut c = seeded();
    c.set_slash_arg_context(ctx);
    let v = view_ready();
    c.edited("/color bl", 9, false);
    assert!(matches!(c.menu(), Some(Menu::SlashArg(m)) if m.hi.is_none()));
    let o = c.key(
        &Key::named("Tab"),
        Selection { start: 9, end: 9 },
        &v,
        0.0,
        false,
    );
    assert!(o.handled);
    assert_eq!(c.value(), "/color blue");
}

#[test]
fn non_ascii_slash_dispatch_user_alias_and_add_dir_normalization() {
    // Non-ASCII NFD SDK command matched by NFC typed head
    let facts = SendFacts {
        session_id: Some("s1".into()),
        slash_commands: vec!["cafe\u{301}".into()],
        ..SendFacts::default()
    };
    let actions = dispatch::handle_send("/caf\u{e9} arg1", false, false, &facts);
    assert!(
        actions
            .iter()
            .any(|a| matches!(a, Action::Send { text, .. } if text == "/cafe\u{301} arg1"))
    );

    // User command named `new` beats built-in `/clear` alias `new`
    let sdk = vec![SdkCommand {
        name: "new".into(),
        builtin: Value::Null,
        ..SdkCommand::default()
    }];
    assert!(dispatch::helpers::user_command_owns_alias(
        "new",
        Some(&sdk)
    ));
    let facts_alias = SendFacts {
        session_id: Some("s1".into()),
        sdk_commands: Some(sdk),
        ..SendFacts::default()
    };
    let actions = dispatch::handle_send("/new", false, false, &facts_alias);
    assert!(
        actions
            .iter()
            .any(|a| matches!(a, Action::Send { text, .. } if text == "/new"))
    );

    // `/add-dir` normalizes quoted, escaped, dropped (`@`) and `file://` paths
    assert_eq!(
        dispatch::helpers::normalize_path_arg(r#""/tmp/My Dir""#),
        "/tmp/My Dir"
    );
    assert_eq!(
        dispatch::helpers::normalize_path_arg(r#"/tmp/My\ Dir"#),
        "/tmp/My Dir"
    );
    assert_eq!(
        dispatch::helpers::normalize_path_arg(r#"@"/tmp/a b""#),
        "/tmp/a b"
    );
    assert_eq!(
        dispatch::helpers::normalize_path_arg("file:///tmp/My%20Dir"),
        "/tmp/My Dir"
    );
}

#[test]
fn at_menu_waits_for_search_sends_unmatched_on_settle_quotes_paths_and_follows_token() {
    assert_eq!(mention::at_menu_key_action(true, 3), AtMenuKeyAction::Hold);
    assert_eq!(mention::at_menu_key_action(false, 0), AtMenuKeyAction::Pass);
    assert_eq!(
        mention::held_enter_outcome("foo", "foo", false, 0),
        HeldEnterOutcome::Send
    );
    assert_eq!(mention::at_mention_token("my file.ts"), r#"@"my file.ts""#);
    assert_eq!(mention::at_mention_token("café.md"), r#"@"café.md""#);
    assert_eq!(
        mention::item_token(&PickerItem::File {
            rel_path: "my file.ts".into(),
            dir: false,
        }),
        r#""my file.ts""#
    );

    // Highlight resets when filter changes even if visible count stays equal.
    assert!(rules::should_reset_highlight(
        PickerShape {
            filter: "a",
            count: 16
        },
        PickerShape {
            filter: "ab",
            count: 16
        }
    ));

    // Guarded splice replaces entire token including tail after caret and reuses trailing space.
    assert_eq!(
        mention::splice_caret_token(
            "see @foo|bar next".replace('|', "").as_str(),
            8,
            '@',
            "foo",
            "src/foo.ts"
        ),
        Some(("see @src/foo.ts next".into(), 16))
    );

    // Held Enter while `@` search is loading sends once search returns 0 rows.
    let mut c = seeded();
    let v = view_ready();
    c.observe(&v);
    let outs = c.edited("hi @nobody", 10, false);
    let fs_id = fetch_id(&outs, "/api/fs/list").expect("fs list GET");
    let o = c.key(
        &Key::named("Enter"),
        Selection { start: 10, end: 10 },
        &v,
        0.0,
        false,
    );
    assert!(o.handled);
    assert!(sent_texts(&o.out).is_empty(), "held while searching");
    let settled = c.fetch_settled(fs_id, &ok_json(r#"{"entries":[],"truncated":true}"#));
    assert_eq!(sent_texts(&settled), vec!["hi @nobody"]);
}

// ------------------------------------------------------------------ 4. Voice dictation

#[test]
fn voice_self_stops_immediate_cancel_and_a_held_send() {
    assert_eq!(
        voice::mic_toggle_action(false, false),
        MicToggleAction::Start
    );
    assert_eq!(
        voice::mic_toggle_action(true, false),
        MicToggleAction::Cancel
    );
    assert_eq!(voice::mic_toggle_action(true, true), MicToggleAction::Stop);

    // Immediate cancel while starting tears down at once.
    let mut c = seeded();
    c.toggle_voice("v1".into(), "en");
    assert_eq!(c.voice().mic_tone(), MicTone::Starting);
    let cancel_outs = c.toggle_voice("v2".into(), "en");
    assert!(!c.voice().listening());
    assert!(
        cancel_outs
            .iter()
            .any(|o| matches!(o, Out::Voice(VoiceOut::CloseStream)))
    );

    // Editing while dictating stops and explains why.
    let mut c = seeded();
    c.toggle_voice("v1".into(), "en");
    c.voice_capture_started("v1");
    c.edited("typed", 5, false);
    assert!(!c.voice().listening());
    assert_eq!(
        c.voice().footer_notice(),
        Some(voice::describe_self_stop(&SelfStop::Edited).as_str())
    );

    // Hidden window for 30s stops and explains why.
    let mut c = seeded();
    c.toggle_voice("v1".into(), "en");
    c.voice_capture_started("v1");
    let vis_outs = c.voice_visibility_changed(true);
    let hid_t = timer_id(&vis_outs, VOICE_HIDDEN_STOP_MS).expect("30s hidden timer");
    c.timer_fired(hid_t);
    assert!(!c.voice().listening());
    assert_eq!(
        c.voice().footer_notice(),
        Some(voice::describe_self_stop(&SelfStop::Hidden).as_str())
    );

    // One Escape leaves a held Send as it is (two clear the box, and it with
    // them), and so does a click on the mic; what was heard goes at the latest
    // when the wait runs out.
    let mut c = seeded();
    let v = view_ready();
    c.toggle_voice("v1".into(), "en");
    c.voice_capture_started("v1");
    c.voice_stream(
        "v1",
        StreamEvent::Message {
            event_type: "message".into(),
            data: r#"{"type":"TranscriptText","data":"draft"}"#.into(),
        },
    );
    let hold_outs = c.submit(&v);
    assert!(c.voice_send_held());
    let tail = timer_id(&hold_outs, VOICE_SEND_TAIL_TIMEOUT_MS).expect("the wait's timer");
    let sel = Selection { start: 5, end: 5 };
    let esc = c.key(&Key::named("Escape"), sel, &v, 1000.0, false);
    assert!(!esc.handled && c.voice_send_held());
    assert!(sent_texts(&c.toggle_voice("v2".into(), "en")).is_empty());
    assert!(c.voice_send_held());
    let outs = c.timer_fired(tail);
    assert!(!c.voice_send_held());
    assert!(!c.voice().listening());
    assert_eq!(sent_texts(&outs), ["draft"]);
    assert_eq!(c.value(), "");
}

// ------------------------------------------------------------------ 5. Queue strip held-by-stop

#[test]
fn session_view_reads_held_by_stop_queue_rows() {
    let mut state = ChatState::new("tab-1");
    state.queue = vec![json!({
        "id": "q1",
        "text": "after stop",
        "heldByStop": true
    })];
    let v = SessionView::of(&state);
    assert_eq!(v.queue.len(), 1);
    assert!(v.queue[0].held_by_stop);
    assert_eq!(
        rules::QUEUE_HELD_HEADER,
        "Held after Stop \u{b7} sends after your next message"
    );
    // Lifted prompt history still compiles with SentPrompt images field.
    let _ = rules::build_prompt_history(
        &v.sent,
        &[LiftedPrompt {
            text: "a".into(),
            at: 1.0,
        }],
    );
}

/// GF104: the argument menu lists 16 rows at most, and another command's
/// list starts with nothing highlighted, however long it is.
#[test]
fn the_argument_menu_is_capped_and_starts_over_for_another_command() {
    let models = (0..40)
        .map(|i| SlashArgModel {
            value: format!("model-{i}"),
            ..SlashArgModel::default()
        })
        .collect();
    let mut c = seeded();
    c.set_slash_arg_context(SlashArgContext {
        models: Some(models),
        ..SlashArgContext::default()
    });
    let v = view_ready();
    c.edited("/model ", 7, false);
    assert!(matches!(c.menu(), Some(Menu::SlashArg(m)) if m.rows.len() == 16));
    let sel = Selection { start: 7, end: 7 };
    c.key(&Key::named("ArrowDown"), sel, &v, 0.0, false);
    assert!(matches!(c.menu(), Some(Menu::SlashArg(m)) if m.hi.is_some()));
    c.edited("/advisor ", 9, false);
    assert!(matches!(c.menu(), Some(Menu::SlashArg(m)) if m.hi.is_none()));
}
