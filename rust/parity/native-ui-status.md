# Native UI parity: the Playwright specs against the native app

Hand-maintained. `rust/app/crates/claudius-app/tests/native_ui_status.rs` (U21c) keeps it honest. There is one row per
`tests/e2e/*.spec.ts`, grouped by page or feature. When a native test starts covering a spec, or a TODO item lands,
update the spec's row in the same change.

Statuses:
- `ported`: a native flow test (`rust/app/crates/*/tests/flow_*.rs`, on the U21b driver) runs the spec's steps and checks its assertions.
- `covered`: native view, model or golden tests check the spec's assertions. There is no flow test.
- `partial`: some of the assertions are checked. The note names the ones that aren't.
- `gap`: the native app has the UI, but no native test checks it.
- `todo:<id>`: the native app doesn't have the UI yet. `<id>` is the open TODO item that adds it, and that item ports the spec.
- `backend`: the spec checks server behaviour, which `bun run test:e2e:rust` proves (`rust/parity/e2e-status.md`). There is nothing native to port.
- `web-only`: dev pages, the marketing site, browser-only behaviour, or `[-]` items.

Columns:
- **native test(s)**: a `; `-separated list, each entry in backticks. An entry is a test file relative to `rust/app/crates/` (`claudius-x/tests/y.rs`, or an in-source test module such as `claudius-x/src/model/tests.rs`), or a root-crate test relative to the repo (`rust/crates/claudius-client/tests/y.rs`). It can end in `::fn_name`. Only files go here; prose goes in the note.
- **value**: H (core flow), M or L. Flow ports go in that order.
- **note**: what isn't covered, where the UI lives, or which item follows.

The check is `cargo test -p claudius-app --test native_ui_status`, run from `rust/app`. It reads the specs from `tests/e2e`. A par clone has no `tests/`, so set `NATIVE_UI_STATUS_SPECS=<a dir of *.spec.ts>` there; without it the check skips and says so on stderr. When the clone's `rust/TODO.md` lags the main tree's, `NATIVE_UI_STATUS_TODO=<file>` points the check at another copy. When it passes, it prints the counts by status.

Seeded on 2026-12-07 from the U21 research, then checked by U21c the same day. The check makes sure every named file and `::fn` exists. Every `covered`, `partial` and `gap` row was also read against its spec, and those rows name the test functions that do the asserting. A note saying "not checked as drawn" means the assertion is made on the model or a golden, not on the view. The `todo`, `backend` and `web-only` rows were checked against the spec's subject only.

## Chat banners and notices

| spec | native test(s) | status | value | note |
|---|---|---|---|---|
| `cc-parity-2.1.302-session-start-error` | `claudius-app/tests/flow_chat.rs::cc_parity_2_1_302_session_start_error`; `rust/crates/claudius-client/src/lifecycle.rs::a_failed_resume_stops_catching_up`; `rust/crates/claudius-client/src/lifecycle.rs::http_error_details`; `rust/crates/claudius-client/tests/client_session_golden.rs::replays_the_ts_golden` | `ported` | H | flow port (U21f), both tests: the session POST aborted and a 500, `session-error` (native `chat-create-error`) drawn with the TS text |
| `cc-parity-2.1.191-cleared-from-banner` | `claudius-app/tests/chat_banners.rs::clear_leaves_the_banner_whose_rewind_goes_back`; `claudius-app/tests/live_banners.rs::the_banners_and_export_over_the_live_chat`; `claudius-composer/src/model/tests.rs::a_remount_drops_the_old_mounts_replies_and_keeps_the_window_storage` | `covered` | M | the banner copy is a constant no test checks |
| `cc-parity-2.1.193-mcp-needs-auth-notice` | `rust/crates/claudius-client/tests/client_session_golden.rs::replays_the_ts_golden` | `covered` | M | startup notice; the pill label is in the client golden, drawn as a generic info pill |
| `cc-parity-2.1.218-fast-mode-model-switch` | `claudius-app/src/chat_banners.rs::the_fast_mode_panel_by_kind`; `rust/crates/claudius-client/tests/client_session_golden.rs::replays_the_ts_golden`; `claudius-app/tests/notices.rs::the_panels_show_in_chat_surface_s_order_and_dismiss` | `covered` | M | the draft's live_notices.rs drives only a cooldown notice |
| `cc-parity-2.1.301-skipped-session` | `claudius-app/tests/live_banners.rs::the_banners_and_export_over_the_live_chat`; `claudius-app/tests/chat_banners.rs::the_skipped_notice_shows_over_the_fresh_session`; `claudius-app/src/chat_banners.rs::the_notice_names_the_session_s_first_8_units_in_mono` | `covered` | M |  |
| `cc-parity-2.1.311-session-exit-hint` |  | `todo:U26` | M | no native UI: the chat's error list and its `session-ended-hint` (ChatSurface.tsx:2821-2850) aren't drawn; only `process_exited` exists in claudius-client. Not in U26's list yet: add it |
| `cc-parity-2.1.316-unknown-model-warning` | `claudius-app/tests/notices.rs::each_panel_fades_after_its_delay`; `rust/crates/claudius-client/src/status.rs::a_chat_command_warning_needs_the_same_session_and_a_new_id` | `covered` | M | the spec mocks the server's warning text |
| `sdk-update-0.3.200-model-switch-rejected` | `claudius-composer/tests/composer_dispatch_golden.rs::the_dispatch_makes_the_calls_the_ts_makes`; `rust/crates/claudius-client/tests/client_session_golden.rs::replays_the_ts_golden`; `claudius-app/tests/notices.rs::the_panels_show_in_chat_surface_s_order_and_dismiss` | `covered` | M |  |
| `cc-parity-2.1.323-unknown-model-1m` | `claudius-app/tests/notices.rs::each_panel_fades_after_its_delay`; `claudius-app/src/chat_banners.rs::the_warning_links_its_last_set_the_window`; `rust/crates/claudius-client/tests/client_session_golden.rs::replays_the_ts_golden` | `partial` | L | Not checked: the “1m tokens” vs “200k” wording; the Rust /model route returns no unknownModelWarning (only the panel is tested, over fixture text) |
| `sdk-update-0.3.251-auto-model-switch-notice` | `claudius-app/src/chat_banners.rs::the_chat_command_panel_shortens_the_model`; `rust/crates/claudius-client/tests/client_session_golden.rs::replays_the_ts_golden`; `claudius-app/tests/notices.rs::the_panels_show_in_chat_surface_s_order_and_dismiss` | `covered` | L | the fallback is the ModelChatCommand panel (reason auto), not the draft's model_switch |

## Composer (PromptInput)

| spec | native test(s) | status | value | note |
|---|---|---|---|---|
| `cc-parity-2.1.275-send-all-queued` | `claudius-app/tests/flow_chat.rs::cc_parity_2_1_275_send_all_queued`; `claudius-composer/tests/view.rs::the_queue_strip_moves_sends_edits_and_removes`; `claudius-composer/tests/view.rs::enter_on_an_empty_box_sends_the_first_queued_prompt_now`; `claudius-composer/src/model/tests.rs::ctrl_enter_sends_every_queued_message_now` | `ported` | H | flow port (U21f), the three tests: `queue-send-all-now` clicked, Ctrl+Enter, and one queued item with no “Send all now” and one Send now |
| `cc-parity-2.1.295-queue-lift-history` | `claudius-app/tests/flow_chat.rs::cc_parity_2_1_295_queue_lift_history`; `claudius-composer/src/model/tests.rs::queue_edit_lifts_the_message_into_the_box_and_history`; `claudius-composer/src/model/tests.rs::history_recall_skips_the_entry_the_draft_already_holds`; `claudius-composer/tests/view.rs::the_queue_strip_moves_sends_edits_and_removes` | `ported` | H | flow port (U21f), both tests: lift A then B (`queue-item-edit`), Cmd+Up recalls A and Cmd+Down returns to B; plain Up on the emptied box restores A |
| `cc-parity-2.1.299-send-failed-restore` | `claudius-app/tests/flow_chat.rs::cc_parity_2_1_299_send_failed_restore`; `claudius-composer/src/model/tests.rs::undelivered_send_returns_to_an_empty_box`; `claudius-composer/src/rules/tests.rs::send_failed_notice_words_each_case`; `rust/crates/claudius-client/tests/client_session_golden.rs::replays_the_ts_golden` | `ported` | H | flow port (U21f): the input POST aborted; the notice, the text back in the box, no bubble, the draft PUT again, the notice gone on an edit |
| `cc-parity-2.1.312-queue-send-now-hint` | `claudius-app/tests/flow_chat.rs::cc_parity_2_1_312_queue_send_now_hint`; `claudius-composer/tests/composer_rules_golden.rs::composer_copy_is_the_ts_copy`; `claudius-composer/src/model/tests.rs::ctrl_enter_sends_every_queued_message_now`; `claudius-composer/src/model/tests.rs::enter_on_an_empty_box_sends_the_first_queued_message_now`; `claudius-composer/tests/a11y.rs::the_send_now_hint_shows_its_title_on_hover` | `ported` | H | flow test (U21f, U21fx) runs the spec: the hint drawn, a hover opens its tooltip, the TS `title` naming (Ctrl+Enter) (:126), a click and Ctrl+Enter hit send-all, Enter and the row's Send now hit send-now. The hint's text compares the constant the view draws (U21d2) |
| `sdk-update-0.3.205-interrupt-still-queued` | `claudius-app/tests/flow_chat.rs::sdk_update_0_3_205_interrupt_still_queued`; `rust/crates/claudius-client/tests/client_session_golden.rs::replays_the_ts_golden`; `claudius-composer/tests/view.rs::stop_interrupts_the_running_turn`; `claudius-chat/tests/change_hints.rs::an_appended_reply_brings_the_pills_that_follow_it` | `ported` | H | flow port (U21f): Stop (`prompt-interrupt`) on a canned running turn, the mocked receipt, the drawn pill row "Stop: 2 queued messages will still run" |
| `cc-parity-2.1.217-emoji-shortcode-autocomplete` | `claudius-composer/tests/pickers_view.rs::a_shortcode_offers_emoji_and_a_pick_inserts_it`; `claudius-composer/tests/pickers_view.rs::the_setting_turns_emoji_completion_off`; `claudius-composer/tests/composer_pickers_golden.rs::the_emoji_rules_replay_the_ts` | `covered` | M | the Settings toggle for this key is only the generic boolean field test |
| `cc-parity-2.1.280-at-mention-filename-ranking` | `rust/crates/claudius-core/tests/fs_list_golden.rs::list_fs_matches_ts`; `rust/crates/claudius-core/src/fs_list.rs::a_directory_never_gets_the_basename_bonus`; `claudius-composer/tests/pickers_view.rs::an_at_lists_the_fixtures_files_and_a_pick_inserts_the_path` | `covered` | M | the ranking is the server's fs/list (golden); the picker keeps its order |
| `cc-parity-2.1.280-invisible-unicode-paste` | `claudius-composer/src/model/tests.rs::a_paste_with_hidden_characters_is_taken_over_cleaned`; `claudius-composer/tests/attach_view.rs::a_crlf_paste_with_hidden_characters_lands_cleaned`; `claudius-composer/src/rules/tests.rs::hidden_chars_notice_words_the_count` | `partial` | M | Not checked: the `!` bash path stripping and noting them; the footer notice as drawn |
| `cc-parity-2.1.292-overlapping-pastes` | `claudius-composer/tests/composer_intake_golden.rs::track_replays_the_layout_effect`; `claudius-composer/tests/composer_intake_golden.rs::pasted_spans_replays_the_ts`; `claudius-composer/tests/composer_intake_golden.rs::send_replays_submits_inline_pastes` | `covered` | M | the draft's model/tests.rs has no paste-inside-a-paste case |
| `cc-parity-2.1.300-recall-no-picker` | `claudius-composer/src/model/menus/tests.rs::a_recalled_prompt_keeps_the_pickers_closed`; `claudius-composer/src/model/tests.rs::cmd_up_recalls_history_and_cmd_down_returns_to_the_draft` | `partial` | M | only inject(recalled) keeping the menu closed. Not checked: Cmd+Up recall of `/comp` and `@` prompts, the first edit reopening, Enter sending as written, a failed `/compact` restored with no menu |
| `cc-parity-2.1.312-cleared-draft` | `claudius-composer/src/model/tests.rs::ctrl_c_when_idle_clears_and_up_restores`; `claudius-composer/src/model/tests.rs::double_escape_clears_within_500ms` | `partial` | M | Not checked: clearing a draft restored from the server (the bug), the DELETE on double Esc, staying empty after a reload |
| `cc-parity-2.1.326-cleared-draft-paste` | `claudius-composer/src/model/tests.rs::a_cleared_paste_comes_back_marked_with_up`; `claudius-composer/src/model/tests.rs::double_escape_clears_within_500ms`; `claudius-composer/tests/composer_rules_golden.rs::cleared_draft_replays_the_ts` | `partial` | M | Not checked: the image coming back on Up (chip, “1 image attached”), the next attach being #2, two images on send |
| `composer-picker-key-select` | `claudius-composer/tests/pickers_view.rs::an_at_lists_the_fixtures_files_and_a_pick_inserts_the_path`; `claudius-composer/tests/pickers_view.rs::tab_inserts_a_command_mid_prompt_and_enter_still_sends`; `claudius-composer/src/model/menus/tests.rs::enter_on_a_slash_typo_is_swallowed` | `covered` | M |  |
| `sdk-update-0.3.245-queued-turn-count` | `claudius-composer/src/rules/tests.rs::sdk_queued_turns_label_pluralizes`; `claudius-composer/src/model/tests.rs::session_view_reads_the_chat_state`; `rust/crates/claudius-client/tests/client_session_golden.rs::replays_the_ts_golden` | `partial` | M | Not checked: the queue strip with only SDK turns (no header, no row buttons), next to our own rows, hiding once drained |
| `cc-parity-2.1.221-emoji-alias-shortcodes` | `claudius-composer/tests/composer_pickers_golden.rs::the_emoji_table_is_the_ts_table`; `claudius-composer/tests/composer_pickers_golden.rs::the_emoji_rules_replay_the_ts`; `claudius-composer/src/emoji/tests.rs::lookup_emoji_shortcode_reads_the_table_then_the_aliases` | `covered` | L | the golden filters “love”, not the spec's “lov” |
| `cc-parity-2.1.257-emoji-alias-shortcodes` | `claudius-composer/tests/composer_pickers_golden.rs::the_emoji_table_is_the_ts_table`; `claudius-composer/tests/composer_pickers_golden.rs::the_emoji_rules_replay_the_ts` | `covered` | L | no golden filter case for “satisf”; alias rows in the picker are checked through “love” |
| `cc-parity-2.1.307-voice-stop-notice` | `claudius-composer/tests/voice_view.rs::a_self_stop_shows_the_notice_until_dismissed`; `claudius-composer/src/voice/tests.rs::describe_self_stop_names_why_and_keeps_the_text`; `claudius-composer/src/voice/tests.rs::a_close_after_stop_is_expected_and_has_no_notice` | `covered` | L | the draft's live_voice.rs only checks a user stop |
| `cc-parity-2.1.309-voice-cert-hint` | `claudius-composer/src/voice/tests.rs::an_upstream_error_frame_tears_down_with_the_error_or_the_certificate_hint`; `rust/crates/claudius-core/src/tls_cert_hint.rs::the_texts_by_cause` | `covered` | L | model level; no view test draws the hint |
| `cc-parity-2.1.311-dictation-stops-on-send` | `claudius-composer/src/model/tests.rs::a_send_stops_dictation_and_drops_what_still_arrives`; `claudius-composer/tests/voice_view.rs::enter_stops_dictation_before_the_text_leaves_and_drops_the_rest`; `claudius-composer/src/model/tests.rs::a_send_that_bounces_keeps_dictating` | `covered` | L | the Send button itself isn't clicked (Enter and submit are) |
| `cc-parity-2.1.312-effort-wait-note` | `rust/crates/claudius-client/tests/client_session_golden.rs::replays_the_ts_golden`; `rust/crates/claudius-client/src/sdk.rs::a_main_thread_request_start_drops_an_applied_effort_wait`; `claudius-composer/src/dispatch/tests.rs::run_native_effort_notes_a_wait`; `claudius-panels/src/card.rs::the_effort_pill_shows_the_applied_level_and_says_where_it_came_from` | `covered` | L | the pill's “· may wait” isn't checked as drawn |
| `cc-parity-2.1.316-cert-cause` | `rust/crates/claudius-core/src/tls_cert_hint.rs::the_texts_by_cause`; `rust/crates/claudius-core/tests/account_oauth_golden.rs::the_cert_hint_matches_the_ts` | `covered` | L | the per-cause texts are claudius-core's, not the draft's voice tests |
| `sdk-update-0.3.277-builtin-command-badge` | `claudius-composer/src/slash/tests.rs::merge_suggestions_upgrades_sdk_rows_from_the_rich_list`; `claudius-composer/tests/composer_pickers_golden.rs::merge_suggestions_replays_the_ts`; `claudius-composer/tests/composer_pickers_golden.rs::the_copy_is_the_ts_copy` | `covered` | L | model and copy level; the drawn `composer-slash-builtin-badge` isn't checked |
| `voice-dictation` | `claudius-app/tests/live_voice.rs::dictation_goes_through_the_voice_routes_to_the_upstream_and_back` | `covered` | L | fake microphone and upstream; the spec needs a live API key |

## Transcript (rows, cards, panels)

| spec | native test(s) | status | value | note |
|---|---|---|---|---|
| `cc-parity-2.1.198-api-retry` | `claudius-app/tests/flow_chat_smoke.rs::cc_parity_2_1_198_api_retry`; `claudius-chat/tests/row_actions.rs::a_retry_replaces_the_tip_and_an_overload_links_the_status_page`; `claudius-chat/src/spinner.rs::the_first_attempt_is_a_generic_line`; `claudius-chat/src/spinner.rs::an_overload_links_the_status_page_at_any_attempt` | `ported` | H | flow port (U21d): the spec's stream is the fake CLI's script (`script_from_events`), so the retry goes through the real engine; the port sends a prompt to start the turn (the spec replays it on load) and opens the 2nd and 3rd sessions with the strip's +. The tip's text is read from `TranscriptView::tip_line`, the link's target from the click |
| `cc-parity-2.1.291-chat-surface` | `claudius-chat/tests/parity_view.rs::a_message_nested_too_deeply_is_plain_text_with_the_note`; `claudius-chat/tests/parity_view.rs::a_hidden_stamp_shows_while_its_row_is_hovered`; `claudius-composer/tests/dispatch_view.rs::message_queued_is_announced_while_a_turn_runs`; `claudius-composer/tests/a11y.rs::message_queued_is_said_by_a_polite_live_region` | `partial` | H | Not checked: the ❯ pointer on the picked row; the deep-nesting note text. The polite live region is `chat-live-announcer` (U22g) |
| `chat-scroll-pin` | `claudius-app/tests/flow_chat.rs::chat_scroll_pin`; `claudius-chat/tests/view.rs::a_reader_who_scrolled_up_is_not_yanked_down`; `claudius-chat/tests/view.rs::the_list_sticks_to_the_bottom_while_a_reply_streams`; `claudius-chat/tests/view.rs::a_reply_appended_while_the_reader_is_up_keeps_their_place` | `ported` | H | flow port (U21f) over the engine, the spec's three tests: a reader who scrolled up stays there, a reader at the bottom follows a burst, a record that sorts to the front leaves them at the bottom. `dev-broadcast` is `Session::broadcast` (the in-process engine keeps dev routes off) |
| `cc-parity-2.1.199-hook-stderr` | `claudius-chat/src/rows/tests.rs::a_failed_hook_is_red_with_its_stderr_and_a_passing_one_plain`; `rust/crates/claudius-client/tests/client_session_golden.rs::replays_the_ts_golden` | `partial` | M | Not checked: the reason opening on a click. Unbuilt: the native pill draws the stderr only when expanded (claudius-chat/src/view.rs `Pill::HookFailure`); the TS shows its first 3 lines by default (`line-clamp-3`, `data-expanded="false"`) |
| `cc-parity-2.1.210-tool-call-elapsed` | `claudius-chat/tests/cards.rs::a_running_timer_ticks_each_second_and_stops_when_the_result_lands`; `claudius-chat/src/cards/tests.rs::a_call_without_a_result_is_running_since_its_start`; `rust/crates/claudius-client/tests/client_session_golden.rs::replays_the_ts_golden` | `covered` | M | card elapsed counter |
| `cc-parity-2.1.247-peer-message-collapse` | `claudius-chat/src/rows/tests.rs::a_peer_message_collapses_to_its_preview_until_clicked`; `claudius-chat/src/rows/tests.rs::a_peer_without_a_name_is_labelled_by_its_address`; `rust/crates/claudius-client/tests/client_session_golden.rs::replays_the_ts_golden` | `partial` | M | Not checked: the replayed-from-disk shapes; the hover tooltip and the open-sender link don't exist natively |
| `cc-parity-2.1.273-mcp-disconnected-notice` | `rust/crates/claudius-client/tests/client_session_golden.rs::replays_the_ts_golden` | `covered` | M | the pill label is in the client golden, drawn as a generic info pill |
| `cc-parity-2.1.295-fork-trailing-bubble` | `claudius-chat/src/message_actions.rs::the_forkable_uuid_drops_only_a_trailing_suffix`; `claudius-chat/tests/row_actions.rs::rewind_here_forks_and_opens_the_fork_or_toasts_why_not`; `claudius-chat/src/message_actions.rs::a_fork_reply_is_the_new_session_or_the_toasts_reason` | `covered` | M | no end-to-end click on a `:trailing` bubble |
| `cc-parity-2.1.296-not-run-row` | `claudius-chat/tests/cards.rs::a_call_auto_mode_skipped_reads_not_run`; `claudius-chat/src/cards/tests.rs::a_call_auto_mode_could_not_check_is_not_run_and_muted`; `claudius-panels/tests/rules.rs::a_tool_rows_time_state_and_lines_follow_the_panel` | `covered` | M |  |
| `cc-parity-2.1.304-compact-summary-tools` | `claudius-chat/tests/parity_view.rs::an_expanded_compaction_lists_the_tools_used_before_it`; `claudius-chat/tests/prepass_golden.rs::split_compact_summary_tools_matches_the_ts`; `claudius-chat/src/rows/tests.rs::a_compaction_is_a_divider_with_its_stats_summary_and_where_earlier_turns_are` | `covered` | M |  |
| `cc-parity-2.1.311-restore-files-copy` | `claudius-chat/tests/row_actions.rs::restore_files_previews_confirms_and_shows_the_result`; `claudius-chat/src/message_actions.rs::the_dialogs_copy_counts_its_files`; `claudius-app/tests/live_row_actions.rs::the_rows_actions_reach_the_server_the_composer_and_the_store` | `partial` | M | Not checked: the note's wording (the point of the change), the dialog title, Cancel |
| `cc-parity-2.1.316-catching-up` | `claudius-chat/src/rows/tests.rs::an_empty_transcript_catching_up_says_so_or_that_the_stream_is_down`; `rust/crates/claudius-client/tests/client_session_golden.rs::replays_the_ts_golden`; `rust/crates/claudius-client/src/lifecycle.rs::a_failed_resume_stops_catching_up` | `covered` | M | the drawn “Catching up…” text has no view test; the draft's live tests only wait for it to end |
| `cc-parity-2.1.323-model-needs-credits` | `claudius-chat/tests/lightbox_panels.rs::a_credits_only_model_gets_its_own_panel`; `claudius-chat/tests/rate_limit_panels_golden.rs::the_hit_panel_shows_the_ts_lines`; `rust/crates/claudius-client/tests/client_helpers_golden.rs::replays_the_ts_helpers` | `covered` | M |  |
| `cc-parity-2.1.323-not-run-rejected` | `claudius-chat/tests/cards.rs::a_rejected_call_reads_not_run_rejected`; `claudius-chat/src/cards/tests.rs::a_call_the_user_rejected_is_not_run_rejected_and_muted`; `claudius-panels/tests/rules.rs::a_tool_rows_time_state_and_lines_follow_the_panel` | `covered` | M | a rule-denied call staying an error is checked in the client golden only |
| `cc-parity-2.1.326-rate-limit-reset-and-hook-stop` | `claudius-chat/tests/lightbox_panels.rs::the_countdowns_tick_to_the_reset_then_the_panel_says_it_has_reset`; `claudius-chat/src/rate_limit.rs::a_rejection_past_its_reset_only_says_so`; `claudius-chat/src/rows/tests.rs::notifications_take_their_priority_tone_and_info_lines_their_level` | `partial` | M | Not checked: the failed hook's stderr shown by default (natively the pill starts collapsed, no `hook-failure-reason`) |
| `cc-parity-2.1.326-rewind-unknown` | `claudius-chat/tests/row_actions.rs::restore_files_previews_confirms_and_shows_the_result` | `covered` | M | the heading and note strings aren't checked, only `restore-files-unknown` |
| `cc-parity-2.1.326-stopped-agent-rows` | `claudius-chat/src/cards/tests.rs::a_tool_in_a_stopped_agent_is_interrupted_not_running`; `claudius-chat/src/tool_text/tests.rs::a_stopped_or_killed_agent_settles_its_calls_as_stopped_and_a_failed_one_as_failed`; `claudius-chat/src/cards/tests.rs::a_stopped_task_is_an_amber_chip_without_a_mark` | `partial` | M | Not checked: a finished sibling call keeping its state, the Stopped title, `tool-call-interrupted` as drawn |
| `sdk-update-0.3.181-credits-required` | `claudius-chat/src/rate_limit.rs::the_hard_stop_next_steps_in_the_ts_order`; `claudius-chat/tests/parity_view.rs::the_rate_limit_pills_carry_their_lines_and_links`; `claudius-chat/tests/lightbox_panels.rs::the_hit_panel_links_report_their_urls` | `covered` | M | contact-admin is model level only |
| `sdk-update-0.3.214-interrupted-badge` | `claudius-chat/src/rows/tests.rs::an_error_frame_is_labelled_with_its_tag_and_an_interrupt_is_flagged` | `partial` | M | the flag only: the drawn “Interrupted” badge has no view test, and no tooltip natively |
| `sdk-update-0.3.261-api-retry-no-response` | `claudius-chat/src/spinner.rs::no_response_has_its_own_copy_and_the_overload_still_wins`; `claudius-chat/tests/row_actions.rs::a_retry_replaces_the_tip_and_an_overload_links_the_status_page`; `rust/crates/claudius-client/tests/client_session_golden.rs::replays_the_ts_golden` | `covered` | M | the copy is in the spinner tests, not the draft's row_actions.rs |
| `sdk-update-0.3.317-session-writes-lost` | `rust/crates/claudius-client/tests/client_modules_golden.rs::replays_the_ts_modules`; `rust/crates/claudius-client/tests/client_session_golden.rs::replays_the_ts_golden` | `covered` | M | drawn as a generic system pill |
| `sticky-user-message` | `claudius-app/tests/flow_chat.rs::sticky_user_message`; `claudius-chat/tests/parity_view.rs::the_latest_prompt_sticks_to_the_top_while_its_turn_scrolls_under_it`; `claudius-chat/tests/jump_wrap.rs::clicking_the_sticky_prompt_scrolls_its_turn_to_the_top` | `ported` | M | flow port (U21f), both tests: the latest prompt (`sticky-prompt`) measured within 16 px of the transcript's top, after a scroll to the bottom and on activation |
| `cc-parity-2.1.205-doctor-fix` | `claudius-doctor/tests/view.rs::a_fix_reruns_and_the_row_turns_ok`; `claudius-doctor/tests/view.rs::warnings_offer_their_fix_and_links_in_their_sections`; `claudius-app/tests/doctor_live.rs::the_doctor_page_runs_over_the_in_process_engine` | `covered` | L |  |
| `cc-parity-2.1.214-memory-modified` | `claudius-app/tests/memory_live.rs::the_memory_page_runs_over_the_in_process_engine`; `claudius-memory/tests/view.rs::a_memory_file_opens_edits_and_saves`; `claudius-memory/tests/rules.rs::fmt_modified_steps_from_just_now_to_the_date` | `covered` | L | the row's size and time text and the label prefix aren't checked as drawn |
| `cc-parity-2.1.233-spinner-tip-agents-removed` | `claudius-chat/src/tips/tests.rs::no_default_tip_suggests_custom_subagents`; `claudius-chat/tests/row_actions.rs::the_working_row_rotates_a_tip_every_nine_seconds`; `claudius-chat/src/tips/tests.rs::default_tips_ids_are_unique_and_the_list_is_the_ts_one` | `covered` | L |  |
| `cc-parity-2.1.247-send-feedback-tool-call` | `claudius-chat/src/cards/tests.rs::a_feedback_draft_is_titled_and_shows_its_text_not_its_json`; `claudius-chat/src/tool_text/tests.rs::a_feedback_draft_is_its_bold_title_and_details` | `covered` | L |  |
| `cc-parity-2.1.292-agent-effort` | `claudius-chat/src/cards/tests.rs::a_task_effort_shows_unless_the_agent_is_a_fork`; `claudius-chat/src/cards/tests.rs::a_task_shows_its_agent_intent_live_activity_and_stats` | `covered` | L | the draft named tests/cards.rs |
| `cc-parity-2.1.299-skill-not-offered` | `claudius-skills/tests/view.rs::the_list_shows_the_project_scope_with_its_names_badges_and_tools`; `claudius-skills/tests/view.rs::a_not_offered_skill_opens_with_its_badge_in_the_editor`; `rust/crates/claudius-core/tests/skills_hooks_golden.rs::module_scenarios_replay_the_ts` | `covered` | L |  |
| `cc-parity-2.1.301-compact-transcript-path` | `claudius-chat/src/rows/tests.rs::a_compaction_is_a_divider_with_its_stats_summary_and_where_earlier_turns_are` | `partial` | L | the native copy differs from the TS (“Earlier messages aren't loaded. Saved in…” vs “…in this resumed session — they're saved in…”); no `compact-earlier-saved`, no view test |
| `cc-parity-2.1.301-get-more-usage` | `claudius-chat/tests/rate_limit_panels_golden.rs::the_hit_panel_shows_the_ts_lines`; `claudius-chat/src/rate_limit.rs::the_hard_stop_next_steps_in_the_ts_order` | `covered` | L | golden and model level; no view test draws `rate-limit-get-more-usage-link` |
| `cc-parity-2.1.301-latex-math` | `claudius-chat/tests/math_view.rs::a_replys_formulas_are_typeset_not_shown_as_tex`; `claudius-chat/tests/math_view.rs::a_prompts_dollars_stay_as_typed`; `claudius-chat/tests/math_golden.rs::the_delimiter_pass_matches_the_ts` | `covered` | L |  |
| `cc-parity-2.1.311-lone-backslash` | `claudius-chat/tests/prepass_golden.rs::preserve_lone_backslashes_matches_the_ts`; `claudius-chat/src/rows/tests.rs::a_reply_keeps_a_lone_backslash_but_its_emphasis_stays`; `claudius-chat/src/prepass.rs::lone_backslashes_between_pairs_and_windows_separators_double` | `covered` | L |  |
| `cc-parity-2.1.326-markdown-paths` | `claudius-chat/tests/prepass_golden.rs::preserve_lone_backslashes_matches_the_ts`; `claudius-chat/tests/prepass_golden.rs::keep_literal_asterisks_matches_the_ts`; `claudius-chat/tests/prepass_golden.rs::the_user_prompt_order_matches_the_ts` | `covered` | L | the pre-passes; the final render isn't checked in a view |
| `cc-parity-2.1.326-memory-readonly` | `claudius-memory/tests/view.rs::the_read_only_notices_and_a_refused_save`; `claudius-memory/tests/rules.rs::a_refused_save_keeps_the_draft_and_says_why`; `claudius-app/tests/memory_live.rs::the_memory_page_runs_over_the_in_process_engine` | `covered` | L | Save disabled before an edit isn't checked |
| `sdk-update-0.3.205-peer-message` | `claudius-chat/src/rows/tests.rs::a_peer_message_collapses_to_its_preview_until_clicked`; `claudius-chat/src/rows/tests.rs::a_peer_without_a_name_is_labelled_by_its_address`; `rust/crates/claudius-client/tests/client_session_golden.rs::replays_the_ts_golden` | `covered` | L |  |
| `sdk-update-0.3.210-bash-timeout-background` | `claudius-panels/tests/rules.rs::a_shells_badges_show_only_while_it_lives`; `claudius-panels/tests/view.rs::a_running_task_and_a_shell_tick_and_stop`; `rust/crates/claudius-client/tests/client_session_golden.rs::replays_the_ts_golden` | `covered` | L | the draft named claudius-chat; the TIMED OUT badge isn't checked as drawn |
| `sdk-update-0.3.214-subagent-retry-badge` | `claudius-chat/src/cards/tests.rs::a_running_task_mid_retry_shows_the_attempt`; `claudius-chat/src/tool_text/tests.rs::a_running_task_shows_the_first_retry_under_it`; `rust/crates/claudius-client/tests/client_session_golden.rs::replays_the_ts_golden` | `covered` | L | the badge's title isn't checked; the draft named tests/cards.rs |
| `sdk-update-0.3.216-rewind-skipped-links` | `claudius-chat/tests/row_actions.rs::restore_files_previews_confirms_and_shows_the_result`; `claudius-chat/src/message_actions.rs::the_dialogs_copy_counts_its_files` | `covered` | L | no warning on the preview isn't checked |
| `sdk-update-0.3.234-effort-init-mirror` | `claudius-panels/src/card.rs::the_effort_pill_shows_the_applied_level_and_says_where_it_came_from`; `claudius-panels/tests/rules.rs::the_card_reads_the_seeded_effort_the_assistant_turns_and_the_first_permission`; `rust/crates/claudius-client/tests/client_session_golden.rs::replays_the_ts_golden` | `covered` | L | the pill isn't checked as drawn |
| `sdk-update-0.3.257-task-resource-links` | `claudius-chat/src/cards/tests.rs::an_mcp_task_lists_its_resource_links_with_a_count_badge`; `claudius-chat/src/cards/tests.rs::an_mcp_task_settles_its_call_by_the_task_status`; `rust/crates/claudius-client/tests/client_session_golden.rs::replays_the_ts_golden` | `covered` | L |  |
| `sdk-update-0.3.268-rate-limit-scope` | `claudius-chat/tests/rate_limit_panels_golden.rs::the_hit_panel_shows_the_ts_lines`; `claudius-chat/src/rate_limit.rs::the_hard_stop_next_steps_in_the_ts_order` | `covered` | L | the draft said gap |
| `sdk-update-0.3.272-resume-reason` | `rust/crates/claudius-client/tests/client_session_golden.rs::replays_the_ts_golden` | `covered` | L | drawn as a generic info pill |
| `sdk-update-0.3.272-staged-write` | `claudius-chat/src/cards/tests.rs::staged_and_detached_results_get_badges_unless_they_failed`; `claudius-chat/src/cards/tests.rs::no_preview_without_a_result_on_an_error_when_staged_or_switched_off`; `rust/crates/claudius-client/tests/client_session_golden.rs::replays_the_ts_golden` | `covered` | L |  |
| `sdk-update-0.3.281-conversation-reset` | `claudius-chat/src/rows/tests.rs::a_conversation_reset_is_a_divider_with_its_time`; `rust/crates/claudius-client/tests/client_session_golden.rs::replays_the_ts_golden`; `rust/crates/claudius-client/tests/client_modules_golden.rs::replays_the_ts_modules` | `covered` | L | the divider is model level, not drawn |
| `workspace-cwd-binding` | `claudius-agents-page/tests/view.rs::a_reply_to_an_earlier_workspace_is_dropped`; `claudius-app/tests/settings_screen.rs::project_and_local_follow_the_active_workspace`; `claudius-app/tests/state.rs::switching_workspaces_selects_loads_and_remembers_pages` | `partial` | L | Not checked: the Agents list re-read on a workspace switch (B's agents, not A's, then back); the draft's agents_live.rs never switches |

## Permission and prompt cards

| spec | native test(s) | status | value | note |
|---|---|---|---|---|
| `cc-parity-2.1.301-hook-ask-reason` | `claudius-app/tests/flow_permissions.rs::cc_parity_2_1_301_hook_ask_reason`; `claudius-prompts/tests/prompts_golden.rs::the_permission_card_renders_what_the_ts_renders`; `claudius-prompts/src/permission.rs::a_hook_ask_without_a_reason_still_shows_its_row` | `ported` | H | permission card; the flow draws `permission-hook-reason`; its text is read from the card model |
| `cc-parity-2.1.310-permission-symlink-target` | `claudius-app/tests/flow_permissions.rs::cc_parity_2_1_310_permission_symlink_target`; `claudius-prompts/tests/prompts_golden.rs::the_permission_card_renders_what_the_ts_renders`; `claudius-prompts/tests/prompts_view.rs::allow_once_and_allow_always_post_their_decisions` | `ported` | H | permission card; the flow draws the symlink row; its text is read from the card model |
| `cc-parity-2.1.314-ask-paste-other` | `claudius-app/tests/flow_permissions.rs::cc_parity_2_1_314_ask_paste_other`; `claudius-app/tests/prompt_field.rs::a_paste_on_the_ask_goes_into_other_and_one_in_a_field_stays_there`; `claudius-prompts/src/ask.rs::append_to_other_spaces_the_paste` | `ported` | H | AskUserQuestion; `option.focus()` is the card's focus (the options aren't focus stops); a paste inside Other is a real paste, so it inserts once |
| `cc-parity-2.1.321-permission-mcp-name` | `claudius-app/tests/flow_permissions.rs::cc_parity_2_1_321_permission_mcp_name`; `claudius-prompts/tests/prompts_golden.rs::the_permission_card_renders_what_the_ts_renders`; `claudius-prompts/tests/prompts_golden.rs::visualize_and_strip_match_the_ts` | `ported` | H | permission card; the flow draws the source badge and the hidden-characters banner; texts read from the card model |
| `sdk-update-0.3.187-subagent-permission` | `claudius-app/tests/flow_permissions.rs::sdk_update_0_3_187_subagent_permission`; `claudius-prompts/tests/prompts_view.rs::allow_once_and_allow_always_post_their_decisions`; `claudius-prompts/tests/prompts_golden.rs::the_permission_card_renders_what_the_ts_renders`; `claudius-prompts/src/permission.rs::badges_for_subagents_and_sdk_servers` | `ported` | H | permission card; flow over a canned stream, with and without the agent badge |
| `sdk-update-0.3.268-permission-hints` | `claudius-app/tests/flow_permissions.rs::sdk_update_0_3_268_permission_hints`; `claudius-prompts/tests/prompts_view.rs::default_to_no_opens_on_the_decline_and_focuses_it`; `claudius-prompts/src/permission.rs::suppress_always_allow_rule_hides_the_grants_and_the_tip`; `claudius-prompts/tests/prompts_golden.rs::the_permission_card_renders_what_the_ts_renders` | `ported` | H | permission card; flow over a canned stream (both hints, then suppress alone); texts read from the card model |
| `sdk-update-0.3.287-prompt-queue` | `claudius-app/tests/flow_permissions.rs::sdk_update_0_3_287_prompt_queue`; `claudius-prompts/tests/prompts_view.rs::the_queue_count_shows_one_of_n_and_counts_down`; `rust/crates/claudius-client/src/prompts.rs::settled_kinds_pick_the_queue`; `claudius-prompts/tests/prompts_view.rs::a_url_without_an_elicitation_id_waits_for_done`; `claudius-chat/src/cards/tests.rs::staged_and_detached_results_get_badges_unless_they_failed` | `ported` | H | permission queue, the four elicitation cases and the detached WebFetch badge, as one flow; the badge's "Continuing in background" is the view's literal (the card's `detached` is checked) |
| `cc-parity-2.1.247-permission-auto-mode-tip` | `claudius-prompts/tests/prompts_view.rs::the_auto_mode_tip_switches_to_auto_and_allows_once`; `claudius-prompts/tests/prompts_view.rs::the_auto_mode_tip_hides_in_auto_mode_and_when_disabled`; `claudius-app/tests/live_composer.rs::the_composer_drives_the_live_chat` | `covered` | M | the draft's narrow_row.rs was wrong; the mode trigger reading Auto afterwards isn't checked |

## Slash commands and their results

| spec | native test(s) | status | value | note |
|---|---|---|---|---|
| `cc-parity-2.1.227-slash-picker-highlight` | `claudius-composer/tests/pickers_view.rs::a_slash_opens_the_commands_and_typing_filters_them`; `claudius-composer/src/slash/tests.rs::highlight_segments_bold_the_matched_runs`; `claudius-composer/src/slash/tests.rs::fuzzy_slash_match_indices_are_code_points` | `covered` | M | the draft's composer_slash.rs has no highlight test; bold is checked as segments |
| `cc-parity-2.1.237-slash-picker-typo` | `claudius-composer/src/model/menus/tests.rs::enter_on_a_slash_typo_is_swallowed`; `claudius-composer/src/model/menus/tests.rs::enter_on_a_leading_slash_runs_a_confident_match`; `claudius-composer/tests/composer_pickers_golden.rs::the_scores_replay_the_ts` | `covered` | M | the draft's composer_slash.rs / dispatch golden have no typo case |
| `cc-parity-2.1.260-advisor-command` | `claudius-composer/tests/composer_dispatch_golden.rs::the_dispatch_makes_the_calls_the_ts_makes`; `claudius-app/tests/live_status.rs::the_status_line_runs_over_the_in_process_engine` | `covered` | M | the draft's cards_host.rs has no advisor case |
| `cc-parity-2.1.277-prompt-invisible-chars` | `claudius-composer/src/model/tests.rs::invisible_characters_are_stripped_and_noted`; `claudius-composer/src/model/tests.rs::bidi_controls_hold_the_send_for_review`; `claudius-composer/tests/focus_view.rs::the_hidden_characters_hold_and_an_undelivered_send_focus_the_box`; `claudius-composer/src/rules/tests.rs::invisible_strip_needs_review_holds_bidi_empty_and_commands` | `covered` | M | the draft's cards_host.rs has none of it; the slash-command hold is rule level |
| `cc-parity-2.1.316-invisible-sent-cleaned` | `claudius-composer/src/model/tests.rs::invisible_characters_are_stripped_and_noted`; `claudius-composer/src/rules/tests.rs::hidden_chars_notice_words_the_count`; `claudius-composer/tests/composer_rules_golden.rs::invisible_unicode_replays_the_ts` | `covered` | M | no test checks that a held send shows no notice |
| `cc-parity-2.1.321-fable-5-2` | `rust/crates/claudius-core/tests/models_golden.rs::constants_match_the_ts`; `claudius-workspaces-ui/tests/view.rs::the_model_list_and_advanced`; `claudius-workspaces-ui/tests/rules.rs::the_model_pick_and_the_root_pick_close_their_pickers` | `covered` | M | the draft named composer_slash.rs and status view.rs (neither mentions Fable); the row's displayName isn't checked as drawn |
| `cc-parity-2.1.326-slash-help` | `claudius-app/tests/flow_chat_smoke.rs::cc_parity_2_1_326_slash_help`; `claudius-app/tests/composer_slash.rs::dash_dash_help_shows_a_claudius_commands_usage_and_forwards_an_sdk_one`; `claudius-app/tests/overlays.rs::the_help_overlay_shows_a_topic_s_usage`; `claudius-composer/tests/composer_dispatch_golden.rs::the_dispatch_makes_the_calls_the_ts_makes`; `claudius-overlays/src/help.rs::the_card_follows_the_topic_until_the_filter_changes` | `ported` | M | flow port (U21d) over `CannedTransport` (the spec's own mockChatBackend and its counters). The usage card's and the toast's text are read from their models (`HelpModel::card`, the composer's toast); the elements are checked as drawn. `chat-toast` is `composer-toast` natively |
| `cc-parity-2.1.257-add-dir-network-path` | `claudius-composer/tests/composer_dispatch_golden.rs::the_dispatch_makes_the_calls_the_ts_makes`; `rust/crates/claudius-server/tests/settings_routes.rs::the_routes_replay_the_ts_handlers` | `covered` | L | the draft's cards_host.rs has no add-dir test; the toast isn't checked as drawn |
| `cc-parity-2.1.261-skill-doctor` | `claudius-app/tests/composer_slash.rs::the_context_skills_and_diff_overlays_open`; `claudius-overlays/tests/u10b1_rules.rs::sections_sort_biggest_first_and_flag_unused_skills`; `claudius-overlays/tests/u10b1_view.rs::context_loads_then_draws_every_section` | `covered` | L |  |
| `cc-parity-2.1.284-rate-limit-options` | `claudius-composer/tests/composer_dispatch_golden.rs::the_dispatch_makes_the_calls_the_ts_makes`; `claudius-composer/tests/composer_pickers_golden.rs::the_registry_is_the_ts_registry`; `claudius-app/tests/composer_slash.rs::a_page_command_goes_through_the_router` | `covered` | L | the draft's cards_host.rs has none of it |
| `cc-parity-2.1.321-fork-status-unavailable` | `claudius-composer/tests/composer_dispatch_golden.rs::the_dispatch_makes_the_calls_the_ts_makes`; `claudius-composer/src/dispatch/tests.rs::fork_confirmation_names_the_worktree_and_its_caveats` | `covered` | L | the draft's cards_host.rs has none of it |
| `cc-parity-2.1.323-fork-worktree-refused` | `claudius-composer/tests/composer_dispatch_golden.rs::the_dispatch_makes_the_calls_the_ts_makes`; `claudius-composer/src/dispatch/tests.rs::fork_confirmation_names_the_worktree_and_its_caveats` | `covered` | L | the draft's cards_host.rs has none of it |
| `prompt-color` | `claudius-composer/tests/dispatch_view.rs::color_red_recolours_the_prompt`; `claudius-app/tests/composer_slash.rs::color_red_recolours_the_prompt`; `rust/crates/claudius-theme/tests/theme_golden.rs::composer_frame_matches_chromium` | `covered` | L | the border through the frame colours, not pixels |
| `sdk-update-0.3.268-reload-plugins-hold` | `claudius-composer/src/dispatch/tests.rs::describe_reload_plugins_result_summarizes_a_held_reload`; `claudius-composer/tests/composer_dispatch_golden.rs::the_dispatch_makes_the_calls_the_ts_makes` | `partial` | L | Not checked: `/reload-plugins force` sending `&force=1`, a held reply fed through the dispatch; the draft's cards_host.rs has none of it |

## Status line, mode and model picker

| spec | native test(s) | status | value | note |
|---|---|---|---|---|
| `cc-parity-2.1.207-disable-auto-mode` | `claudius-app/tests/flow_permissions.rs::cc_parity_2_1_207_disable_auto_mode`; `claudius-status/tests/view.rs::a_disabled_mode_is_not_listed_and_cannot_be_picked`; `claudius-status/tests/view.rs::without_the_setting_auto_is_listed`; `claudius-status/tests/model.rs::disable_auto_mode_disables_auto_and_max_effort_caps` | `ported` | H | mode menu and the /settings row, over the engine. At 1280 px the mode selector runs off the status row, clipped; the flow clicks the part that shows (U21g1) |
| `turn-status` | `claudius-app/tests/flow_chat.rs::turn_status`; `claudius-status/tests/view.rs::the_working_label_and_elapsed_follow_a_running_turn`; `claudius-status/tests/model.rs::pending_is_working_and_disables_compact`; `rust/crates/claudius-client/tests/client_session_golden.rs::replays_the_ts_golden` | `ported` | H | flow port (U21f), the spec's three attaches on a canned stream: `status-line-text` and the dot (`status-line-dot-<status>`) settle on Idle, Working, Idle |
| `advisor-picker` | `claudius-status/tests/sections_view.rs::the_advisor_section_draws_its_rows_and_a_pick_posts_it`; `claudius-status/tests/sections_view.rs::a_refused_pairing_is_flagged_and_a_custom_advisor_shows_read_only`; `claudius-status/tests/status_advisor_golden.rs::advisor_family_matches_the_ts` | `covered` | M | ModelPicker advisor section; the session-card pill is golden-level only |
| `agent-picker` | `claudius-status/tests/seams_view.rs::the_agent_picker_loads_once_and_sets_the_agent`; `claudius-status/tests/model.rs::the_agent_pill_is_default_without_a_main_agent`; `claudius-status/tests/sections_view.rs::escape_closes_each_popover` | `covered` | M | status-line agent picker |
| `cc-parity-2.1.246-turn-duration` | `claudius-status/tests/view.rs::the_working_label_and_elapsed_follow_a_running_turn`; `claudius-status/tests/status_seams_golden.rs::the_done_time_follows_time_format_and_time_zone`; `claudius-status/tests/model.rs::the_done_time_shows_unless_working` | `covered` | M | the literal “done ” prefix isn't checked |
| `cc-parity-2.1.271-deep-in-thought-status` | `claudius-status/tests/view.rs::the_working_label_and_elapsed_follow_a_running_turn`; `claudius-status/tests/status_line_golden.rs::the_helpers_replay_the_ts`; `claudius-status/tests/model.rs::deep_in_thought_after_45_seconds_with_its_title` | `covered` | M |  |
| `cc-parity-2.1.295-rate-limit-extra-usage` | `claudius-chat/src/rate_limit.rs::a_soft_warning_says_whether_extra_usage_carries_on`; `claudius-chat/tests/parity_view.rs::the_rate_limit_pills_carry_their_lines_and_links`; `claudius-chat/src/rows/tests.rs::a_rate_limit_pill_shows_from_the_threshold_with_its_headline` | `covered` | M | the draft named claudius-status; the off state is model-level |
| `cc-parity-2.1.299-bare-model-picker` | `claudius-app/tests/live_slash.rs::slash_commands_reach_the_live_session_as_the_ts_sends_them`; `claudius-composer/src/dispatch/tests.rs::run_native_model_and_effort_use_the_picker_when_claimed`; `claudius-composer/src/dispatch/tests.rs::handle_send_opens_the_fast_picker_only_when_claimed` | `covered` | M | the draft named live_status.rs |
| `cc-parity-2.1.300-fast-credits-off` | `rust/crates/claudius-client/tests/client_session_golden.rs::replays_the_ts_golden`; `rust/crates/claudius-core/tests/session_fake.rs::a_credits_rejected_notice_turns_fast_mode_off`; `claudius-chat/src/rows/tests.rs::notifications_take_their_priority_tone_and_info_lines_their_level` | `covered` | M | the draft named live_status.rs |
| `cc-parity-2.1.302-subagent-disconnected` | `claudius-chat/src/cards/tests.rs::a_running_task_while_disconnected_is_dimmed_without_its_pulse_or_retry`; `claudius-panels/tests/rules.rs::the_activity_header_follows_the_turn_the_stream_and_the_session`; `claudius-status/tests/view.rs::the_reconnecting_badge_shows_while_the_stream_is_down` | `covered` | M | the badge is a model flag, not checked as drawn; the draft's tests/cards.rs has no disconnect case |
| `cc-parity-2.1.314-mode-change-refused` | `claudius-app/src/chat_banners.rs::the_mode_panels_name_the_modes`; `claudius-app/tests/notices.rs::the_panels_show_in_chat_surface_s_order_and_dismiss`; `rust/crates/claudius-client/tests/client_session_golden.rs::replays_the_ts_golden` | `covered` | M | the draft said partial over narrow_row.rs (a layout test); the announcement is U22m |
| `cc-parity-2.1.316-model-1m-picker` | `claudius-status/tests/status_line_golden.rs::the_helpers_replay_the_ts`; `claudius-status/tests/model.rs::the_current_row_is_checked_and_tags_effort_and_fast`; `claudius-status/tests/model.rs::the_effort_chips_are_auto_the_levels_and_ultracode` | `covered` | M | the draft named live_status.rs |
| `cc-parity-2.1.316-opus48-fast-deprecation` | `rust/crates/claudius-client/tests/client_session_golden.rs::replays_the_ts_golden`; `claudius-app/src/chat_banners.rs::the_fast_mode_panel_by_kind`; `claudius-chat/src/rows/tests.rs::notifications_take_their_priority_tone_and_info_lines_their_level` | `partial` | M | Not checked: the picker row's `model-picker-fast-deprecation` warning and its absence on Opus 5.5 |
| `cc-parity-2.1.321-fast-mode-label` | `claudius-status/tests/status_line_golden.rs::the_helpers_replay_the_ts`; `claudius-status/tests/model.rs::the_current_row_is_checked_and_tags_effort_and_fast`; `claudius-status/tests/model.rs::the_ultracode_and_fast_toggles_flip_the_current_value` | `partial` | M | Not checked: the credits note when the SDK reports fast on (fast_mode_state) |
| `model-picker` | `claudius-status/tests/view.rs::picking_a_model_an_effort_and_fast_mode`; `claudius-status/tests/view.rs::the_model_picker_shows_a_failed_load`; `claudius-status/tests/sections_view.rs::escape_closes_each_popover` | `covered` | M | the draft's live_status.rs only opens it |
| `sdk-update-0.3.170-fable-model` | `claudius-status/tests/model.rs::the_current_row_is_checked_and_tags_effort_and_fast`; `claudius-status/tests/model.rs::the_model_list_skips_rows_without_a_value`; `claudius-status/tests/view.rs::picking_a_model_an_effort_and_fast_mode` | `covered` | L | generic: the picker draws the server's list; no test uses a Fable row |
| `sdk-update-0.3.197-sonnet-5-advisor` | `claudius-status/tests/status_advisor_golden.rs::advisor_options_match_the_ts`; `claudius-status/tests/sections_view.rs::the_advisor_section_draws_its_rows_and_a_pick_posts_it` | `covered` | L | the click is tested on another row with the same handler |
| `sdk-update-0.3.219-fast-mode-disabled-reason` | `claudius-status/tests/model.rs::the_fast_chip_shows_for_a_state_other_than_off`; `claudius-app/src/chat_banners.rs::the_fast_mode_panel_by_kind`; `claudius-status/tests/status_line_golden.rs::the_helpers_replay_the_ts` | `covered` | L | the draft said gap |
| `cc-parity-2.1.210-mode-change-announce` | `claudius-app/tests/live_status.rs::the_status_line_runs_over_the_in_process_engine`; `claudius-composer/tests/a11y.rs::a_permission_mode_change_is_said_by_a_polite_live_region`; `claudius-composer/tests/a11y.rs::the_mode_region_goes_with_the_selector_and_a_new_mount_starts_silent` | `covered` | M | the live region is the composer's (U22g), next to the box, not inside the selector; live_status.rs picks Plan from the menu, then Accept edits comes from the server |

## Right rail (session card, goal, activity)

| spec | native test(s) | status | value | note |
|---|---|---|---|---|
| `cc-parity-2.1.295-stop-self-paced-loop` | `claudius-panels/tests/view.rs::a_loop_cancels`; `claudius-panels/src/rows.rs::a_wakeup_counts_down_then_reads_due_now_and_stopped_once_cancelled`; `claudius-panels/tests/panels_golden.rs::scheduled_loops` | `partial` | M | Not checked: the wake-up ×'s label; the click-to-cancel flow only on a cron loop |
| `cc-parity-2.1.319-earlier-subagents` | `claudius-panels/tests/view.rs::a_running_task_and_a_shell_tick_and_stop`; `claudius-chat/tests/open_task.rs::open_opens_the_task_card_and_scrolls_its_row_to_the_top`; `claudius-chat/tests/cards.rs::a_task_opens_on_its_subagents_trail_and_its_returned_report` | `partial` | M | Not checked: Message filling the composer (golden text only), the “Earlier in this session” header, the completed chip |
| `cost-tile` | `claudius-panels/tests/rules.rs::the_token_tiles_read_the_usage`; `rust/crates/claudius-client/src/sdk.rs::a_reply_ends_a_retry_and_prices_on_the_current_model`; `rust/crates/claudius-client/tests/client_session_golden.rs::replays_the_ts_golden` | `covered` | L | no view test draws `token-tile-cost` |
| `goal-showcase` | `claudius-panels/tests/view.rs::the_goal_banner_shows_hides_edits_and_clears` | `covered` | L | marketing-flavoured; texts checked as drawn only |
| `sdk-update-0.3.241-nested-task-depth` | `claudius-panels/tests/rules.rs::a_nested_subagent_is_badged_from_depth_two`; `rust/crates/claudius-client/tests/client_session_golden.rs::replays_the_ts_golden` | `covered` | L | the badge isn't checked as drawn |
| `sdk-update-0.3.245-wakeup-noop` | `claudius-panels/tests/rules.rs::a_scheduled_loops_row_follows_the_widget`; `rust/crates/claudius-client/tests/client_session_golden.rs::replays_the_ts_golden` | `covered` | L | the chip isn't checked as drawn |
| `sdk-update-0.3.273-task-notification-worker-restart` | `claudius-panels/tests/panels_golden.rs::the_panels_inline_helpers`; `claudius-panels/src/tasks.rs::task_status_label_marks_a_worker_restart`; `rust/crates/claudius-client/tests/client_session_golden.rs::replays_the_ts_golden` | `covered` | L | model and golden level; no view test draws `task-status-*` |
| `sdk-update-0.3.301-cron-next-fire` | `claudius-panels/tests/rules.rs::a_scheduled_loops_row_follows_the_widget`; `rust/crates/claudius-client/tests/client_modules_golden.rs::replays_the_ts_modules` | `covered` | L | no view test draws `loop-next-fire` |

## Notifications

| spec | native test(s) | status | value | note |
|---|---|---|---|---|
| `cc-parity-2.1.207-blocked-session-peek` | `claudius-app/tests/notifications_live.rs::the_notifications_center_runs_over_the_in_process_engine`; `claudius-notifications/tests/rules.rs::a_row_reads_as_the_drawer_draws_it` | `covered` | M | the non-actionable case is checked with session_idle, not session_error |
| `cc-parity-2.1.283-notification-expand` | `claudius-notifications/tests/view.rs::the_drawer_lists_the_rows_as_the_tsx_draws_them`; `claudius-notifications/tests/rules.rs::a_row_reads_as_the_drawer_draws_it` | `partial` | M | Not checked: the expanded line wrapping, and the row staying unread after the toggle |
| `notifications` | `claudius-app/tests/notifications_live.rs::the_notifications_center_runs_over_the_in_process_engine`; `claudius-notifications/tests/view.rs::mark_all_read_clears_every_workspace_then_the_list`; `claudius-notifications/tests/view.rs::escape_and_a_click_outside_close_the_drawer` | `covered` | M | the session-error mapping is in the core bus golden |

## Overlays

| spec | native test(s) | status | value | note |
|---|---|---|---|---|
| `cc-parity-2.1.216-context-and-compact` | `claudius-app/tests/context_banner.rs::the_copy_tone_and_button_follow_the_state`; `claudius-app/tests/context_banner.rs::the_threshold_comes_from_the_store`; `rust/crates/claudius-client/src/sdk.rs::a_failed_compaction_is_reported_once` | `partial` | M | “Compaction failed” and the budget error reach `state.errors` only: the chat has no session-error banner (U26) |
| `cc-parity-2.1.260-diff-panel` | `claudius-app/tests/composer_slash.rs::the_context_skills_and_diff_overlays_open`; `claudius-overlays/tests/u10b1_view.rs::diff_lists_files_and_opens_the_first`; `claudius-overlays/tests/u10b1_view.rs::diff_states`; `claudius-app/tests/u10b1_overlays_live.rs::the_overlays_run_over_the_in_process_engine` | `covered` | M |  |
| `sdk-update-0.3.304-context-usage` | `claudius-overlays/tests/u10b1_view.rs::context_loads_then_draws_every_section`; `claudius-overlays/tests/u10b1_rules.rs::sections_sort_biggest_first_and_flag_unused_skills`; `claudius-overlays/tests/u10b1a.rs::context_tooltips_name_each_segment_row_badge_and_plugin` | `partial` | M | Not checked: an older CLI's reply drawing no MCP-instruction or agent rows |
| `cc-parity-2.1.280-skills-toggle` | `claudius-app/tests/u10b1_overlays_live.rs::the_overlays_run_over_the_in_process_engine`; `claudius-overlays/tests/u10b1_rules.rs::rows_join_the_frontmatter_and_overrides`; `claudius-overlays/tests/u10b1_view.rs::skills_list_three_columns_and_toggle` | `covered` | L |  |
| `cc-parity-2.1.300-diff-rename` | `claudius-overlays/tests/u10b1_rules.rs::status_char_keeps_a_staged_rename_edited_again`; `claudius-overlays/tests/u10b1_rules.rs::display_path_arrows_a_rename_or_copy`; `claudius-overlays/tests/u10b1a.rs::diff_rows_name_the_file_and_its_status` | `covered` | L | the draft's u10b1_view.rs has no rename or delete badge |

## Shell: tabs, rails, workspaces

| spec | native test(s) | status | value | note |
|---|---|---|---|---|
| `app-functionality` | `claudius-app/tests/flow_chat_smoke.rs::app_functionality`; `claudius-app/tests/live_composer.rs::the_composer_drives_the_live_chat`; `claudius-app/tests/shell_chrome.rs::below_lg_the_workspaces_are_a_drawer`; `claudius-app/tests/workspaces_live.rs::workspaces_are_created_edited_and_removed_over_the_in_process_engine` | `ported` | H | flow port (U21d), the spec's five tests: type and a click on Send (`prompt-send`) reach the mocked session POST, the drawer toggle, the settings cog, POST /api/workspaces, and the New workspace form. The stream to idle is U21f's (`turn-status`) |
| `cc-parity-2.1.196-readable-session-names` | `claudius-app/tests/flow_shell.rs::cc_parity_2_1_196_readable_session_names`; `claudius-app/tests/tabs.rs::labels_fall_back_override_title_date_id`; `claudius-app/tests/tabs.rs::readable_labels_read_like_intl` | `ported` | H | flow port (U21h), both tests, on the canned page with the spec's routes (`GET /api/sessions` answers one untitled session with `createdAt`): its tab's label has " at ", is the whole `readableSessionLabel` text and isn't the id prefix. No screenshot |
| `session-resume` | `claudius-app/tests/flow_chat.rs::session_resume`; `claudius-app/tests/deep_links_live.rs::deep_links_drive_the_live_chat`; `claudius-app/tests/resting_tab_live.rs::a_restored_tab_starts_no_cli_until_the_user_acts_in_it`; `claudius-app/tests/tab_store_live.rs::the_window_keeps_one_session_storage_across_chat_mounts` | `ported` | H | flow port (U21f) over the engine. Reload is a new window on the same store: the restored tab rests on the session (U23) and no session is made. `/?session=<id>` in a fresh context is the session deep link |
| `session-tab-switch` | `claudius-app/tests/flow_shell.rs::session_tab_switch`; `claudius-app/tests/shell.rs::data_changes_reach_the_screen`; `claudius-app/tests/tabs.rs::the_chats_merged_list_drives_the_dots_and_lends_disk_titles`; `claudius-app/tests/live_shell.rs::the_shell_runs_over_the_in_process_engine`; `claudius-app/tests/resting_tab_live.rs::a_restored_tab_starts_no_cli_until_the_user_acts_in_it`; `claudius-app/tests/tabs.rs::the_chats_tab_is_labelled_by_its_live_title` | `ported` | H | flow test (U21h, U21fx) runs the six tests on the engine: rename, +, the tab clicked back, `dev-broadcast` and `dev-reap` (called on the engine), reload; the title on the chat, the ACTIVE tab's label right after the rename (:134-137, :264-267; the chat's live title labels its tab, ChatSurface.tsx:2358), the label of the inactive, reaped and reloaded tab, the sentinel back on switch-back, the status line past Starting. `recap-banner-title` is read from the chat's `session_title`: there is no RecapBanner yet (U26) |
| `session-tabs-overflow` | `claudius-app/tests/flow_shell.rs::session_tabs_overflow`; `claudius-app/tests/shell.rs::narrow_windows_overflow_into_the_menu`; `claudius-app/tests/tabs.rs::overflow_fits_left_to_right_and_keeps_the_active_tab` | `ported` | H | flow port (U21h) on the engine at 700 px: seven tabs, the chevron's count (its `title`), visible + hidden = 7 with the active one visible, the menu listing exactly the hidden tabs, a pick closes it and shows the tab active. The menu is found by its node (`tabs-overflow-menu` has no selector) |
| `session-tabs-pin` | `claudius-app/tests/flow_shell.rs::session_tabs_pin`; `claudius-app/tests/tabs.rs::pins_sort_first_and_reorder_stays_in_its_group`; `claudius-app/tests/tabs.rs::hydrate_keeps_ids_bound_before_it_and_sorts_pins_first`; `claudius-app/tests/shell.rs::close_all_asks_first` | `ported` | H | flow port (U21h) on the engine at 1600 px: three tabs, the last one's pin clicked (`session-tab-pin`), first in the strip and pressed, `pinned` in `GET open-tabs`, the same after a reload, and the only tab left after Close all + the confirm |
| `sse-stream-recovery` | `claudius-app/tests/flow_chat.rs::sse_stream_recovery`; `rust/crates/claudius-client/tests/client_session_golden.rs::replays_the_ts_golden`; `claudius-status/tests/view.rs::the_reconnecting_badge_shows_while_the_stream_is_down` | `ported` | H | flow port (U21f), both tests on a per-connection canned script: the Reconnecting badge with the stale transcript kept, the rebuilt transcript, 5+ stream attempts, and the slash picker's SDK command after a rebuild with no `system:init` |
| `focus-mode` | `claudius-app/tests/flow_shell.rs::focus_mode`; `claudius-app/tests/shell.rs::focus_mode_hides_the_rails_on_the_chat`; `claudius-app/tests/live_rail.rs::the_rail_runs_over_the_in_process_engine`; `claudius-app/tests/status_fixture.rs::the_focus_toggle_cycles_focus_and_the_verbosity_is_cached` | `ported` | M | flow port (U21h) on the spec's canned conversation: `focus-toggle` clicked off → focus → zen → off; `left-nav` (`nav-rail`), `right-rail`, `workspace-switcher` (`workspace-rail`), `session-header` and `verbose-selector` drawn or gone at each level. "Zen Mode" is the level's label constant with `focus-toggle-label` drawn. No screenshot |
| `session-tabs-new-button-position` | `claudius-app/tests/flow_shell.rs::session_tabs_new_button_position` | `ported` | M | flow port (U21h), both tests, on drawn bounds: at 1600 px `+` is within 8 px of the last tab and more than 200 px left of Close all; at 700 px with seven tabs it hugs the last visible tab, left of the chevron and of Close all |
| `sidenav-reorder` | `claudius-app/tests/flow_shell.rs::sidenav_reorder`; `claudius-app/tests/nav.rs::a_saved_order_goes_first_then_the_rest_in_place`; `claudius-app/tests/shell.rs::workspace_tiles_and_shortcuts_switch`; `rust/crates/claudius-server/tests/workspaces.rs::replays_the_ts_golden` | `ported` | M | flow port (U21h) on the engine: `navOrder` PATCHed, a new page draws the first four tiles in that order (by their bounds), the GET reports it, and `[]` restores the default order. The spec leaves the drag out; the native rail has no drag to reorder yet (U21h3) |
| `workspace-context-menu` | `claudius-app/tests/flow_shell.rs::workspace_context_menu`; `claudius-app/tests/workspaces_live.rs::workspaces_are_created_edited_and_removed_over_the_in_process_engine`; `claudius-workspaces-ui/tests/view.rs::a_color_patches_the_icon_and_an_image_can_go_back_to_a_letter`; `claudius-workspaces-ui/tests/rules.rs::the_menu_labels` | `ported` | M | flow port (U21h) on the engine: a workspace made with a letter icon, its tile right-clicked, `workspace-context-menu-<id>` drawn with the name as its header, the #5588dd swatch clicked, the menu gone and `GET /api/workspaces/<id>` reporting the color. The swatch is clicked by its selector: it has no "Use color …" name natively (U21h4) |
| `workspace-redirects` | `claudius-app/tests/flow_shell.rs::workspace_redirects`; `claudius-app/tests/route.rs::r1_the_root_opens_the_active_workspace_or_the_splash`; `claudius-app/tests/route.rs::r2_a_bare_scoped_path_joins_the_active_workspace`; `claudius-app/tests/route.rs::r4_and_the_guard_send_an_unknown_workspace_home`; `claudius-app/tests/route.rs::r5_the_splash_leaves_once_a_workspace_exists` | `ported` | M | flow port (U21h), the five tests, on the engine with two workspaces: `/?probe=1`, `/git?probe=1`, `/dev/chat-empty?probe=1`, `/welcome` (the splash never drawn) and a stale id each land on the active workspace's page; the kept query is checked on the rule's redirect (a native route carries no stray query); the stale id mounts no chat and makes no session. A window has no cookie to clear |
| `workspace-route-memory` | `claudius-app/tests/flow_shell.rs::workspace_route_memory`; `claudius-app/tests/state.rs::switching_workspaces_selects_loads_and_remembers_pages`; `claudius-app/tests/shell.rs::workspace_tiles_and_shortcuts_switch`; `claudius-app/tests/live_shell.rs::the_shell_runs_over_the_in_process_engine` | `ported` | M | flow port (U21h) on the engine: A selected by API, `/git` opened, `claudius.workspace.lastPath` holds it; B's tile (found by its `title`) lands on B's root, `/files` is stored under B; A's tile goes back to `/<A>/git` |
| `workspace-shortcut-numbers` | `claudius-app/tests/flow_shell.rs::workspace_shortcut_numbers`; `claudius-app/tests/shell_fixes.rs::the_first_nine_workspace_tiles_carry_their_number_chip` | `ported` | M | flow test (U21h, U21fx) on the engine with eleven workspaces: nine chips under the TS test id (`workspace-shortcut-number-<id>`), saying 1-9 in rail order, each on its own tile, none past the ninth; each of the first nine tiles' `title` names its own "Shortcut: …n" and chord ⌘⌥n, its accessible name doesn't end with the digit, and tiles ten and eleven have neither. A chip's text is read from the rule that draws it (`shortcuts::workspace_chip`; U21d2) |
| `cc-parity-2.1.216-sandbox-filesystem-disabled` | `claudius-workspaces-ui/tests/view.rs::the_model_list_and_advanced`; `claudius-workspaces-ui/tests/rules.rs::the_sandbox_lists_go_out_only_with_the_sandbox_on`; `claudius-workspaces-ui/tests/rules.rs::turning_the_sandbox_off_clears_its_nested_options` | `covered` | L | the draft said gap |
| `cc-parity-2.1.248-restricted-mode` | `claudius-workspaces-ui/tests/view.rs::the_model_list_and_advanced`; `claudius-workspaces-ui/tests/rules.rs::a_new_workspace_sends_its_letter_icon_and_the_defaults`; `claudius-app/tests/workspaces_fixture.rs::the_dialogs_create_edit_reorder_and_delete_in_the_rail` | `covered` | L |  |

## Sessions page (/sessions)

| spec | native test(s) | status | value | note |
|---|---|---|---|---|
| `cc-parity-2.1.314-session-delete` | `claudius-app/tests/sessions_screen.rs::a_failed_delete_shows_the_error`; `claudius-app/tests/sessions_screen.rs::delete_on_the_list_asks_first`; `rust/crates/claudius-core/tests/session_delete.rs::deleted_sessions_stay_deleted` | `covered` | H | sessions |
| `cc-parity-2.1.326-sessions-search-older` | `claudius-app/tests/sessions_list.rs::while_a_page_loads_load_more_waits_and_the_older_search_says_so`; `claudius-app/tests/sessions_list.rs::a_no_match_query_loads_older_pages_up_to_the_ceiling`; `claudius-app/tests/sessions_screen.rs::a_query_with_no_match_says_so` | `covered` | H | sessions |
| `session-account-attribution` | `claudius-app/tests/sessions_list.rs::rows_carry_the_pages_columns`; `claudius-app/tests/sessions_screen.rs::the_sessions_route_draws_the_workspaces_list` | `partial` | M | sessions. Not checked: no badge on an unpinned session, none with one account configured |

## Settings (/settings)

| spec | native test(s) | status | value | note |
|---|---|---|---|---|
| `cc-parity-2.1.245-model-picker-setting` | `claudius-app/tests/settings_screen.rs::the_model_picker_adds_names_and_removes_entries`; `rust/crates/claudius-core/tests/models_golden.rs::curation_matches_the_ts` | `covered` | H | settings; the draft is checked, Save is the generic path |
| `cc-parity-2.1.271-model-pricing-multiplier` | `claudius-app/tests/settings_screen.rs::the_pricing_multiplier_warns_above_its_ceiling`; `claudius-settings/tests/rules.rs::the_pricing_multiplier_warns_outside_its_range` | `partial` | M | settings. Not checked: the relabelled copy (“Pricing multiplier”, “marked-up internal chargeback rate”) |
| `cc-parity-2.1.295-advisor-unavailable` | `claudius-settings/tests/ts_ports.rs::saved_fable_with_an_authoritative_list_without_it_opens_on_no_advisor`; `claudius-settings/tests/ts_ports.rs::saved_fable_without_an_authoritative_list_stays_checked`; `claudius-settings/tests/rules.rs::a_saved_fable_the_account_lacks_opens_on_no_advisor` | `partial` | M | picker state only. Not checked: `advisor-setting-unavailable` drawn with its sentence, the saved advisorModel left alone |
| `cc-parity-2.1.300-plan-chat-size` | `claudius-chat/src/cards/tests.rs::exit_plan_mode_shows_its_plan_as_markdown_with_a_suffix`; `claudius-prompts/tests/prompts_view.rs::discarding_the_edits_accepts_the_original`; `claudius-gpui-theme/tests/density.rs::chat_column_follows_the_window_and_the_user_s_size` | `partial` | M | the plan previews following the Chat size looks unbuilt, not just untested: the transcript uses ChatSize::default() and the previews hard-code 14 / 15 px |
| `cc-parity-2.1.304-auto-compact-suffix` | `claudius-app/tests/settings_screen.rs::the_auto_compact_window_reads_suffixes_warns_and_edits_per_model`; `claudius-settings/tests/rules.rs::window_copy_matches_the_page`; `claudius-settings/tests/ts_ports.rs::k_scales_by_a_thousand_in_any_case_with_an_optional_space` | `covered` | M |  |
| `cc-parity-2.1.237-settings-spellcheck` | `claudius-app/src/settings.rs::default_on_switches_remove_the_key_when_on` | `partial` | L | the toggle's write is checked; the composer has no spellcheck (GPUI Textarea has none: a deliberate gap) |
| `cc-parity-2.1.238-keybinding-flavor` |  | `gap` | L | settings catalog: keybindingFlavor (catalog.rs, Shell); readline keys untested. The field kind is tested on other keys; no test names this one (U21i) |
| `cc-parity-2.1.247-feedback-drafts-setting` |  | `gap` | L | settings catalog: feedbackDrafts (catalog.rs, Storage & sessions). The field kind is tested on other keys; no test names this one (U21i) |
| `cc-parity-2.1.275-sync-claude-ai-skills` |  | `gap` | L | settings catalog: syncClaudeAiSkills (the Plugins card in claudius-app/src/settings.rs). The field kind is tested on other keys; no test names this one (U21i) |
| `sdk-update-0.3.219-workflow-size-guideline` |  | `gap` | L | settings catalog: workflowSizeGuideline (catalog.rs). The field kind is tested on other keys; no test names this one (U21i) |
| `sdk-update-0.3.245-prompt-cache-ttl` |  | `gap` | L | settings catalog: promptCacheTtl, subagentPromptCacheTtl (catalog.rs). The field kind is tested on other keys; no test names this one (U21i) |
| `sdk-update-0.3.246-sync-claude-ai-plugins` |  | `gap` | L | settings catalog: syncClaudeAiPlugins (the Plugins card in claudius-app/src/settings.rs). The field kind is tested on other keys; no test names this one (U21i) |
| `sdk-update-0.3.248-desktop-cleanup-days` |  | `gap` | L | settings catalog: desktopSessionCleanupPeriodDays (catalog.rs, Number). The field kind is tested on other keys; no test names this one (U21i) |
| `sdk-update-0.3.267-max-effort-level` |  | `gap` | L | settings catalog: maxEffortLevel (catalog.rs); the picker cap is tested, not the row. The field kind is tested on other keys; no test names this one (U21i) |
| `sdk-update-0.3.268-plugin-gateway-settings` |  | `gap` | L | settings catalog: prependPlugins, appendPlugins, gatewayInternalNetworks (catalog.rs, string lists). The field kind is tested on other keys; no test names this one (U21i) |
| `sdk-update-0.3.269-bash-edit-diff-settings` |  | `gap` | L | settings catalog: bashEditDiffEnabled (catalog.rs, Boolean). The field kind is tested on other keys; no test names this one (U21i) |
| `sdk-update-0.3.283-max-prose-width-settings` |  | `gap` | L | settings catalog: maxProseWidth (catalog.rs, Number). The field kind is tested on other keys; no test names this one (U21i) |
| `sdk-update-0.3.292-idle-compaction` | `claudius-settings/tests/ts_ports.rs::idle_compaction_lives_under_context_and_compaction`; `claudius-app/tests/settings_screen.rs::a_boolean_field_writes_true_false_or_nothing` | `covered` | L | the view drives the shared boolean field on another key |
| `sdk-update-0.3.319-shell-reply-settings` |  | `gap` | L | settings catalog: disableWindowsBashCommandSplit, disableReplyCheck (catalog.rs, Boolean). The field kind is tested on other keys; no test names this one (U21i) |

## Permissions page (/permissions)

| spec | native test(s) | status | value | note |
|---|---|---|---|---|
| `cc-parity-2.1.193-recent-denials` | `claudius-app/tests/flow_permissions.rs::cc_parity_2_1_193_recent_denials`; `claudius-permissions/tests/view.rs::mounting_reads_the_rules_the_session_and_its_denials`; `claudius-permissions/tests/rules.rs::denials_read_with_a_404_as_none` | `ported` | H | /permissions over a canned page; the "Recent Denials" heading is the view's literal |
| `cc-parity-2.1.210-permission-rule-warning` | `claudius-permissions/tests/lint.rs::permission_rule`; `claudius-permissions/tests/lint.rs::icon_titles_and_warning_texts`; `claudius-permissions/tests/view.rs::saved_rules_carry_their_lint_icons` | `covered` | H |  |
| `cc-parity-2.1.246-auto-mode-tab` | `claudius-app/tests/flow_permissions.rs::cc_parity_2_1_246_auto_mode_tab`; `claudius-permissions/tests/rules.rs::auto_mode_shows_on_the_account_side_only`; `claudius-permissions/tests/view.rs::the_auto_mode_tab_reads_edits_and_commits_on_blur`; `claudius-app/tests/permissions_live.rs::the_permissions_page_runs_over_the_in_process_engine` | `ported` | H | /permissions over a canned page |
| `cc-parity-2.1.257-block-reads-outside-working-dirs` | `claudius-permissions/tests/view.rs::the_flags_are_disabled_until_the_read_lands`; `claudius-permissions/tests/rules.rs::requests_match_the_ts_bodies` | `covered` | H | the view toggles on to off, the reverse of the spec; the `true` body is checked in rules |
| `cc-parity-2.1.319-deny-instead-of-prompting` | `claudius-app/tests/flow_permissions.rs::cc_parity_2_1_319_deny_instead_of_prompting`; `claudius-permissions/tests/view.rs::the_account_side_shows_the_user_file_its_deny_flag_and_the_tabs`; `claudius-permissions/tests/rules.rs::requests_match_the_ts_bodies` | `ported` | H | /permissions over a canned page; the label is the flag's title and note, read from the model |
| `cc-parity-2.1.326-permissions-save-error` | `claudius-app/tests/flow_permissions.rs::cc_parity_2_1_326_permissions_save_error`; `claudius-permissions/tests/view.rs::a_failed_save_shows_the_banner_through_the_rollback_until_one_lands`; `claudius-permissions/tests/rules.rs::a_failed_save_keeps_its_message_through_the_rollback_read`; `claudius-app/tests/permissions_live.rs::the_permissions_page_runs_over_the_in_process_engine` | `ported` | H | /permissions over a canned page |
| `sdk-update-0.3.312-auto-mode-settings` | `claudius-app/tests/flow_permissions.rs::sdk_update_0_3_312_auto_mode_settings`; `claudius-permissions/tests/view.rs::the_auto_mode_tab_reads_edits_and_commits_on_blur`; `claudius-permissions/tests/rules.rs::classify_all_shell_patches_its_key_in_place`; `claudius-app/tests/shell_fixes.rs::the_settings_page_scrolls_by_wheel_inside_the_shell` | `ported` | H | /permissions over a canned page, then the two /settings rows over the engine (the user file on disk), each scrolled into view by the wheel at the spec's window size (U21fx) |
| `sdk-update-0.3.314-block-writes-outside-working-dirs` | `claudius-permissions/tests/rules.rs::flags_are_disabled_while_loading_and_patch_their_file`; `claudius-permissions/tests/rules.rs::requests_match_the_ts_bodies`; `claudius-permissions/tests/view.rs::mounting_reads_the_rules_the_session_and_its_denials` | `covered` | H | reads staying unchecked when writes toggles isn't checked explicitly (separate fields) |
| `cc-parity-2.1.246-bash-wildcard-warning` | `claudius-permissions/tests/lint.rs::bash_wildcard`; `claudius-permissions/tests/lint.rs::icon_titles_and_warning_texts`; `claudius-permissions/tests/view.rs::saved_rules_carry_their_lint_icons` | `covered` | M |  |
| `cc-parity-2.1.260-trailing-rule-invalid` | `claudius-permissions/tests/lint.rs::trailing_garbage`; `claudius-permissions/tests/lint.rs::icon_titles_and_warning_texts`; `claudius-permissions/tests/view.rs::typing_a_rule_shows_its_warnings_and_enter_adds_it` | `covered` | M |  |
| `cc-parity-2.1.323-bash-env-wildcard-warning` | `claudius-permissions/tests/lint.rs::icon_titles_and_warning_texts`; `claudius-permissions/tests/view.rs::typing_a_rule_shows_its_warnings_and_enter_adds_it`; `claudius-permissions/tests/view.rs::saved_rules_carry_their_lint_icons` | `covered` | M |  |

## Workspace page (/[ws]/workspace)

| spec | native test(s) | status | value | note |
|---|---|---|---|---|
| `cc-parity-2.1.321-default-permission-mode` | `claudius-workspace-page/tests/view.rs::the_sections_and_their_fields`; `claudius-workspaces-ui/tests/view.rs::the_mode_and_agent_selects_take_the_browsers_keys` | `partial` | M | Not checked: the labels the spec is about (“(auto — Claudius default)”, “Not set”, no “Inherit”), and Auto checked for an auto workspace |
| `workspace-move-sessions` | `claudius-workspace-page/tests/view.rs::a_new_root_asks_and_moves_the_sessions`; `claudius-app/tests/workspace_page_live.rs::the_workspace_page_saves_moves_and_deletes_over_the_in_process_engine`; `rust/crates/claudius-server/tests/sessions_all.rs::relocated_cwds` | `covered` | M |  |

## Page: agents-page

| spec | native test(s) | status | value | note |
|---|---|---|---|---|
| `cc-parity-2.1.218-agent-name-colon` | `claudius-agents-page/tests/view.rs::a_refused_save_shows_the_routes_error`; `claudius-app/tests/agents_live.rs::the_agents_page_runs_over_the_in_process_engine` | `covered` | L |  |
| `sdk-update-0.3.271-omit-claude-md` | `claudius-agents-page/tests/view.rs::the_list_shows_the_project_scope_with_models_tools_and_badges`; `claudius-agents-page/tests/rules.rs::the_boolean_badges_need_true_itself` | `covered` | L | the draft said gap |
| `sdk-update-0.3.296-auto-compact-window` | `claudius-agents-page/tests/view.rs::the_list_shows_the_project_scope_with_models_tools_and_badges`; `claudius-agents-page/tests/rules.rs::compact_window_rounds_to_thousands_from_a_thousand_up` | `covered` | L | the draft said gap |

## Page: community

| spec | native test(s) | status | value | note |
|---|---|---|---|---|
| `community-nav` | `claudius-community/tests/view.rs::the_cache_is_written_and_unmount_closes`; `claudius-community/tests/view.rs::switching_rooms`; `claudius-community/tests/rules.rs::the_last_room_and_its_cache_come_back` | `partial` | L | Not checked: the rooms list fetched and drawn again after leaving and coming back (the regression); only the stream reopening is |

## Page: cost

| spec | native test(s) | status | value | note |
|---|---|---|---|---|
| `cc-parity-2.1.214-tool-caps` | `claudius-cost/tests/view.rs::the_limits_panel_saves_the_tool_caps`; `claudius-cost/tests/data.rs::the_requests` | `covered` | L |  |
| `cc-parity-2.1.245-loops-breakdown` | `claudius-cost/tests/view.rs::the_spend_view_draws_the_report`; `claudius-cost/tests/view.rs::loading_then_the_states_of_an_empty_project`; `claudius-cost/tests/format.rs::tokens` | `covered` | L | the cell texts are checked through the formatters, not as drawn |

## Page: doctor

| spec | native test(s) | status | value | note |
|---|---|---|---|---|
| `cc-parity-2.1.206-doctor-claude-md` | `claudius-doctor/tests/view.rs::warnings_offer_their_fix_and_links_in_their_sections`; `claudius-app/tests/doctor_screen.rs::the_doctor_route_draws_the_doctor_page`; `claudius-doctor/tests/rules.rs::a_row_offers_its_fix_or_link_only_while_not_ok` | `covered` | L | the detail and link texts are fixture data, not checked as drawn |
| `cc-parity-2.1.283-prompt-audit` | `claudius-doctor/tests/view.rs::warnings_offer_their_fix_and_links_in_their_sections`; `claudius-doctor/tests/view.rs::the_deep_link_scrolls_the_prompt_audit_to_the_top`; `claudius-app/tests/doctor_screen.rs::the_doctor_route_draws_the_doctor_page` | `covered` | L | the heading and link texts aren't checked as drawn |

## Page: files

| spec | native test(s) | status | value | note |
|---|---|---|---|---|
| `cc-parity-2.1.299-files-encoding` | `claudius-files/tests/model.rs::a_read_only_file_never_saves_page_tsx_199`; `claudius-files/tests/model.rs::a_file_in_another_encoding_saves_back_in_it_page_tsx_501`; `claudius-files/tests/rules_golden.rs::the_page_s_prompts_and_labels_are_the_ts` | `partial` | L | Not checked: the read-only banner and the encoding badge as drawn, the text unchanged after typing, no dirty mark; the draft's view.rs has none of it |
| `cc-parity-2.1.301-files-binary-search` | `claudius-files/tests/view.rs::a_binary_file_shows_the_placeholder_and_save_is_off`; `claudius-files/tests/model.rs::a_search_error_shows_with_no_results_file_tree_tsx_96`; `claudius-files/tests/rules_golden.rs::the_save_title_and_the_binary_placeholder_are_the_ts` | `partial` | L | Not checked: the editor back after opening a text file, the search error clearing on a later search, the “Search failed: permission denied” wording |
| `files-empty-state` | `claudius-files/tests/model.rs::an_empty_root_says_how_many_entries_are_hidden_file_tree_tsx_302`; `claudius-files/tests/model.rs::a_folder_that_fails_to_list_shows_its_error_in_the_row_file_tree_tsx_222`; `claudius-files/tests/rules.rs::an_empty_folder_row_says_empty_or_its_hidden_count_file_tree_tsx_457` | `covered` | L | model and rule level, no view test |

## Page: git

| spec | native test(s) | status | value | note |
|---|---|---|---|---|
| `cc-parity-2.1.316-git-slow-poll` | `claudius-git/tests/rules.rs::the_poll_delay_is_at_least_the_base_and_three_times_the_last_run_capped_at_a_minute`; `claudius-git/tests/rules.rs::the_poll_keeps_one_request_in_flight_and_a_forced_run_supersedes_it` | `covered` | L | the draft said gap |
| `git-file-window` | `claudius-git/tests/u31_page.rs::the_url_mode_is_kept_when_it_applies_else_the_files_group`; `claudius-git/tests/u31_view.rs::a_known_path_shows_its_diff_in_the_url_mode`; `claudius-git/tests/u31_view.rs::a_missing_path_says_so_and_fetches_nothing` | `covered` | L |  |

## Page: hooks

| spec | native test(s) | status | value | note |
|---|---|---|---|---|
| `cc-parity-2.1.295-hook-onfailure-block` | `claudius-hooks/tests/view.rs::the_add_form_checks_then_posts_the_group`; `claudius-hooks/tests/rules.rs::on_failure_reads_as_a_flag_or_an_ignored_badge`; `claudius-hooks/tests/rules.rs::a_command_hook_builds_in_the_ts_key_order` | `covered` | L | the hint and toggle texts aren't checked, only drawn |
| `cc-parity-2.1.300-agent-hook-model` | `claudius-hooks/tests/rules.rs::a_legacy_agent_hook_shows_its_name_and_the_badge`; `claudius-hooks/tests/rules.rs::prompt_and_agent_hooks_keep_the_prompt_as_typed`; `claudius-hooks/tests/rules.rs::http_prompt_agent_and_mcp_tool_lines` | `covered` | L | the “What to verify” label and the gone “Agent name” field aren't checked |
| `sdk-update-0.3.219-directory-added-hook` | `claudius-hooks/tests/rules.rs::the_sdk_additions_have_their_rows`; `claudius-hooks/tests/rules.rs::every_category_is_ordered_and_labelled`; `claudius-hooks/tests/view.rs::the_search_filters_events_and_says_when_nothing_matches` | `covered` | L | the description is only checked non-empty |
| `sdk-update-0.3.236-posttooluse-classifier-context` | `claudius-hooks/tests/rules.rs::the_sdk_additions_have_their_rows`; `claudius-hooks/tests/rules.rs::every_category_is_ordered_and_labelled` | `covered` | L | only the classifierContext substring is checked |
| `sdk-update-0.3.251-model-switch-hooks` | `claudius-hooks/tests/rules.rs::the_sdk_additions_have_their_rows`; `claudius-hooks/tests/rules.rs::every_category_is_ordered_and_labelled` | `partial` | L | Not checked: the two descriptions, and a “ModelSwitch” search showing the section |

## Page: keybindings

| spec | native test(s) | status | value | note |
|---|---|---|---|---|
| `cc-parity-2.1.293-keybinding-key-warning` | `claudius-keybindings/tests/view.rs::a_key_warning_follows_the_typing`; `claudius-keybindings/tests/rules.rs::warns_on_whitespace_next_to_a_plus_between_two_keys_with_the_fixed_form`; `claudius-keybindings/tests/rules.rs::a_lone_space_is_the_space_key_and_a_trailing_space_after_plus_names_ctrl_space` | `covered` | L |  |

## Page: mcp

| spec | native test(s) | status | value | note |
|---|---|---|---|---|
| `cc-parity-2.1.218-mcp-whitespace-warning` | `claudius-mcp/tests/view.rs::a_row_expands_to_its_target_error_warning_info_config_and_tools`; `claudius-mcp/tests/rules.rs::the_list_reads_the_route_answer`; `rust/crates/claudius-core/tests/mcp_config_golden.rs::whitespace_warnings_match_the_ts` | `covered` | L |  |
| `cc-parity-2.1.268-mcp-needs-auth-badge` | `claudius-mcp/tests/rules.rs::status_tones_follow_status_tones`; `claudius-mcp/tests/view.rs::mounting_reads_the_sessions_then_the_list_with_the_session` | `covered` | L | the badge text is the raw status; only drawn is checked |
| `cc-parity-2.1.284-mcp-reconnect-all` | `claudius-mcp/tests/view.rs::reconnect_all_retries_the_failed_and_unauthenticated_servers`; `claudius-mcp/tests/view.rs::the_button_is_hidden_when_every_server_is_connected` | `covered` | L | the “(2)” is checked as a count, not as drawn text |
| `sdk-update-0.3.274-mcp-source-badge` | `claudius-mcp/tests/view.rs::mounting_reads_the_sessions_then_the_list_with_the_session`; `claudius-mcp/tests/rules.rs::a_status_reads_as_react_prints_it` | `covered` | L |  |
| `sdk-update-0.3.280-mcp-tool-ui-badge` | `claudius-mcp/tests/view.rs::a_row_expands_to_its_target_error_warning_info_config_and_tools`; `claudius-mcp/tests/rules.rs::the_ui_resource_badge_needs_a_ui_scheme_string` | `covered` | L | the chip text and tooltip aren't checked |

## Page: memory

| spec | native test(s) | status | value | note |
|---|---|---|---|---|
| `cc-parity-2.1.277-memory-agents-fallback` | `claudius-memory/tests/view.rs::the_read_only_notices_and_a_refused_save`; `claudius-memory/tests/rules.rs::scope_files_read_writable_only_when_false`; `rust/crates/claudius-core/tests/skills_hooks_golden.rs::module_scenarios_replay_the_ts` | `covered` | L | the badge copy is a constant no test checks |

## Page: plugins

| spec | native test(s) | status | value | note |
|---|---|---|---|---|
| `cc-parity-2.1.275-plugin-install-marketplace` | `claudius-plugins/tests/view.rs::the_install_form_sends_shows_the_line_clears_and_rereads_later`; `claudius-plugins/tests/rules.rs::composed_ref_adds_the_marketplace_flag_only_with_a_source`; `claudius-plugins/tests/rules.rs::the_install_form_sends_the_composed_ref_and_clears_on_ok` | `covered` | M |  |
| `cc-parity-2.1.295-marketplace-name` |  | `todo:U13p2` | L | the marketplaces section |
| `cc-parity-2.1.295-plugin-option-constructor` |  | `todo:U13p1` | L | the plugin options form |
| `cc-parity-2.1.295-plugin-settings-invalid` | `claudius-plugins/tests/view.rs::a_settings_file_that_doesnt_load_shows_the_banner_and_the_install_line`; `claudius-plugins/tests/view.rs::a_refused_toggle_shows_the_error_until_the_scope_changes`; `claudius-plugins/tests/rules.rs::a_scope_switch_clears_the_toggle_error` | `partial` | L | test 3 (`plugin-option-*`) is todo:U13p1 |
| `cc-parity-2.1.296-marketplace-reserved-name` |  | `todo:U13p2` | L | the marketplaces section |
| `cc-parity-2.1.323-plugins` | `claudius-plugins/tests/view.rs::the_tabs_count_true_entries_and_the_rows_show_their_badges`; `claudius-plugins/tests/view.rs::enabled_here_toggles_the_active_scope_and_rereads`; `claudius-plugins/tests/rules.rs::the_version_list_fix_line_names_the_tabs_or_this_one` | `partial` | L | test 2 (marketplace add accepts npm / gh names) is todo:U13p2 |
| `cc-parity-2.1.325-plugin-trust-warnings` | `claudius-plugins/tests/rules.rs::the_trust_notes_are_the_engines_words`; `claudius-plugins/tests/view.rs::mounting_finds_the_session_and_reads_the_list_with_it`; `claudius-plugins/tests/view.rs::the_empty_page_says_so` | `partial` | L | test 2 (the marketplace add note) is todo:U13p2 |
| `sdk-update-0.3.214-plugin-version` | `claudius-plugins/tests/view.rs::the_tabs_count_true_entries_and_the_rows_show_their_badges`; `claudius-plugins/tests/rules.rs::row_title_version_and_source_lines` | `covered` | L |  |
| `sdk-update-0.3.283-plugin-load-errors` | `claudius-plugins/tests/view.rs::the_load_errors_show_the_managed_lock`; `claudius-plugins/tests/view.rs::the_empty_page_says_so`; `claudius-plugins/tests/rules.rs::the_listing_reads_scopes_installed_and_errors` | `covered` | L | the type and message are checked as read, the rows as drawn |
| `sdk-update-0.3.325-plugin-managed-lock` | `claudius-plugins/tests/rules.rs::describe_managed_lock_words_enabled_vs_disabled_and_cleans_the_text`; `claudius-plugins/tests/view.rs::the_load_errors_show_the_managed_lock` | `covered` | L |  |

## Page: schedule

| spec | native test(s) | status | value | note |
|---|---|---|---|---|
| `cc-parity-2.1.221-schedule-run-attached` | `claudius-schedule/tests/view.rs::selecting_a_job_shows_its_skip_banner_and_live_run`; `claudius-schedule/tests/rules.rs::the_runs_and_loops_answers` | `partial` | L | Not checked: the attached / unattended chip text and tooltip, the run detail pane |
| `cc-parity-2.1.302-schedule-runs` | `claudius-schedule/tests/view.rs::selecting_a_job_shows_its_skip_banner_and_live_run`; `claudius-schedule/tests/rules.rs::active_skip_2_1_302`; `claudius-schedule/tests/rules.rs::a_runs_line_has_its_duration_cost_and_note` | `covered` | L | the “Last run didn't start” heading and the age suffix aren't checked |
| `cc-parity-2.1.312-schedule-effort` | `claudius-schedule/tests/view.rs::the_effort_select_takes_the_browsers_keys`; `claudius-schedule/tests/view.rs::the_form_saves_a_job_and_selects_it`; `claudius-schedule/tests/rules.rs::the_new_job_form_submits_trimmed_and_drops_empty_options`; `claudius-app/tests/schedule_live.rs::the_schedule_page_runs_over_the_in_process_engine` | `partial` | L | the effort select landed with U37a. Not checked: no `schedule-stat-effort` for a Default job, and the stat's text |

## Page: skills

| spec | native test(s) | status | value | note |
|---|---|---|---|---|
| `cc-parity-2.1.291-skills-doctor` | `claudius-skills/tests/view.rs::the_list_shows_the_project_scope_with_its_names_badges_and_tools`; `claudius-skills/tests/rules.rs::skill_md_name_returns_the_skill_md_name_only_when_it_differs_from_the_folder`; `claudius-skills/tests/view.rs::the_search_filters_rows_and_says_no_skills_match`; `rust/crates/claudius-server/tests/doctor.rs::doctor_golden` | `covered` | L | the exact “ · code-review” text isn't checked |
| `cc-parity-2.1.321-bamum-skill-names` | `rust/crates/claudius-core/src/skill_names.rs::the_blank_drawn_bamum_letter`; `rust/crates/claudius-core/tests/skills_hooks_golden.rs::name_rules_match_ts`; `claudius-skills/tests/view.rs::a_not_offered_skill_opens_with_its_badge_in_the_editor` | `covered` | L | the draft named claudius-prompts; the page tests use U+3164, only the shared rule uses U+16910 |

## Page: usage

| spec | native test(s) | status | value | note |
|---|---|---|---|---|
| `cc-parity-2.1.311-refused-sign-in-code` | `claudius-usage/tests/view.rs::the_browser_sign_in`; `claudius-usage/tests/rules.rs::the_browser_sign_in`; `rust/crates/claudius-core/tests/account_oauth_golden.rs::the_refused_code_predicate_matches_the_ts` | `covered` | L | the sentence is pinned in the core golden; the view checks the error is drawn |

## Not built yet: U09r

| spec | native test(s) | status | value | note |
|---|---|---|---|---|
| `resume-from-summary` |  | `todo:U09r` | M | ResumeFromSummaryBanner, the other loop's U09r work in progress |

## Not built yet: U10b2

| spec | native test(s) | status | value | note |
|---|---|---|---|---|
| `transcript-find` |  | `todo:U10b2` | M | TranscriptSearch (Cmd+F) |
| `transcript-find-older` |  | `todo:U10b2` | M | TranscriptSearch reaching older history |

## Not built yet: U10d1

| spec | native test(s) | status | value | note |
|---|---|---|---|---|
| `cc-parity-2.1.269-output-style-command` |  | `todo:U10d1` | L |  |
| `cc-parity-2.1.275-status-account` |  | `todo:U10d1` | L |  |
| `cc-parity-2.1.319-rename-warning` |  | `todo:U10d1` | L |  |

## Not built yet: U10d2

| spec | native test(s) | status | value | note |
|---|---|---|---|---|
| `cc-parity-2.1.208-usage-staleness` |  | `todo:U10d2` | M |  |
| `cc-parity-2.1.251-cost-overlay-cache-spend` |  | `todo:U10d2` | M |  |
| `cc-parity-2.1.299-usage-behaviors` |  | `todo:U10d2` | L |  |
| `cc-parity-2.1.323-usage-hours-wording` |  | `todo:U10d2` | L |  |
| `sdk-update-0.3.169-plan-usage` |  | `todo:U10d2` | L |  |
| `sdk-update-0.3.190` | `claudius-panels/tests/panels_golden.rs` | `todo:U10d2` | L | test 2 is the cost overlay's per-model windows; test 1's “Weekly limit (overage incl.)” label is in the panels golden |
| `sdk-update-0.3.305-usage-recommendations` |  | `todo:U10d2` | L |  |

## Not built yet: U14e1

| spec | native test(s) | status | value | note |
|---|---|---|---|---|
| `whats-new` | `claudius-app/tests/release_notes_live.rs` | `todo:U14e1` | L | the What's new window is U14e1; the release-notes history page half is native (release_notes_live.rs) |

## Not built yet: U26

| spec | native test(s) | status | value | note |
|---|---|---|---|---|
| `session-management` | `claudius-app/tests/shell.rs` | `todo:U26` | H |  |
| `session-rename-shortcut` |  | `todo:U26` | H |  |
| `cc-parity-2.1.204-token-expiring-notice` |  | `todo:U26` | M |  |
| `goal` | `claudius-panels/tests/view.rs` | `todo:U26` | M |  |
| `cc-parity-2.1.309-feedback-refusal` |  | `todo:U26` | L |  |
| `cc-parity-2.1.319-sign-in-ends` |  | `todo:U26` | L |  |

## Backend only

| spec | native test(s) | status | value | note |
|---|---|---|---|---|
| `cc-parity-2.1.222-diff-raw-content` |  | `backend` | M | (fails on Rust, pre-existing: failing-specs.txt); claudius-git page; textconv is backend; the one red spec |
| `cc-parity-2.1.309-session-history` | `rust/crates/claudius-server/tests/sessions_all.rs::untitled_db_only_rows_list_only_while_live`; `rust/crates/claudius-server/tests/cc2309_rename.rs::rename_route_matches_the_ts` | `backend` | M | the draft said todo:U34. The fixes are the server's (/api/sessions/all leaves out abandoned untitled sessions; a non-live rename updates the index); the native /sessions list draws what the route returns |
| `settings-backup` | `rust/crates/claudius-server/tests/settings_bundle.rs::flow`; `claudius-app/tests/settings_screen.rs::choose_file_posts_the_file_and_the_dialog_walks_the_pauses` | `backend` | M | the spec is API only (export, a missing_root pause, heal, done); the native dialog posts the heal decision |
| `commit-draft` |  | `backend` | L | (API only: /api/workspaces/:id/git/commit-draft) |
| `markdown-tmp-image` |  | `backend` | L | (API /api/local-image); native image rows: claudius-chat |
| `mcp-integration` |  | `backend` | L | (API only: /api/mcp) |

## Web-only

| spec | native test(s) | status | value | note |
|---|---|---|---|---|
| `ask-rail-preview` | `claudius-prompts/tests/ask_preview_view.rs` | `web-only` | L | dev harness |
| `cc-parity-2.1.238-transcript-viewer-markdown` |  | `web-only` | L | (dev page); native transcript viewer is U10b2; dev harness |
| `cc-parity-2.1.238-user-prompt-markdown` |  | `web-only` | L | (dev page); claudius-chat user markdown (rows tests); dev harness |
| `cc-parity-2.1.260-workflow-json-pretty` | `claudius-chat/tests/cards.rs` | `web-only` | L | dev harness |
| `chat-screenshots` |  | `web-only` | L | (dev pages, marketing shots); native shots: claudius-app/examples/*_shots.rs |
| `chat-verbose` | `claudius-app/tests/transcript_verbose.rs` | `web-only` | L | dev harness |
| `customization-database-notebooks` |  | `web-only` | L | [-] U14g; customization pages |
| `customization-description` |  | `web-only` | L | [-] U17 |
| `customization-docker` |  | `web-only` | L | [-] U14g |
| `customization-minecraft` |  | `web-only` | L | [-] U17 (dev preview) |
| `customization-pipeline` |  | `web-only` | L | [-] U14g |
| `customization-showcase` |  | `web-only` | L | [-] U17 |
| `customization-synthwave` |  | `web-only` | L | [-] U17 |
| `customization-tracker` |  | `web-only` | L | [-] U14g |
| `customizations-drawer` |  | `web-only` | L | [-] U17 |
| `customize-chat-route` |  | `web-only` | L | [-] U17 |
| `notifications-multi-tab` | `claudius-notifications/tests/view.rs` | `web-only` | L | browser-only multi-tab |
| `site-marketing` |  | `web-only` | L | (marketing site) |
| `site-screenshots` |  | `web-only` | L | (marketing screenshots); native: claudius-app/examples/*_shots.rs (U36) |
| `tool-call-answer-pill` | `claudius-chat/tests/cards.rs`; `claudius-app/tests/cards_host.rs` | `web-only` | L | dev harness |
