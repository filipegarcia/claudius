# Claudius → Rust: parity gaps and audits

Gaps between the original Claudius (TS / React / Electron) and the Rust version, from a
read-only audit of `feat/rust-port-2026-11-16` at `a2f9373a` on 2026-12-30, plus the audits
still to run. The main queue is [TODO.md](TODO.md); its loop protocol, gates and markers apply
here too, as do the parity rules in [PORT_PLAN.md](PORT_PLAN.md).

Markers: `[ ]` todo, `[~]` in progress, `[x]` done, `[!]` blocked, `[?]` needs a user decision,
`[-]` won't do. IDs: `GF` is a fix, `GA` is an audit, `GP` is speed, memory or size.

## Rules

1. **Every audit finding goes into this file.** An audit isn't done until each gap it confirmed is
   a new `GF` item here (next free number), with:
   - what is missing, and its effect on the user
   - the TS source (file and symbol) and the Rust location
   - how it was confirmed, and `found by GAnn`
   - an acceptance test
2. Before filing, search `rust/` under other names, and search TODO.md, PORT_PLAN.md and this file.
   If TODO.md already tracks it, link that ID instead of filing a duplicate.
3. If a finding shows that another area needs checking, add a new `GA` item for it.
4. Can't confirm it by reading? File it marked "unconfirmed", with the check that would settle it.
5. Close an audit with the date, the commit audited, what was covered, what was skipped, and the
   `GF` / `GA` IDs it filed. Write "no findings" if there were none.
6. Audits only read and file. Fixes are separate items.
7. A passing e2e spec or a `ported` row isn't proof by itself: specs that inject an event pass even
   when the Rust backend never sends it (GF02), and a settings test passes when nothing reads the
   setting (GF08).
8. Don't run e2e, `next dev` or the native app from a shell inside the desktop app.

## 1. Fixes: backend (web UI on Rust, and the native app)

- [~] **GF01** Idle cleanup can end a session whose background agents are still running. After `/clear` or closing the tab, the session is removed after the idle window (60 min by default), and its agents, workflows and teammates die with it. Highest priority: it loses work.
  - TS: `scheduleReap` in `lib/server/session-manager.ts`, `hasLiveBackgroundAgents` in `session.ts`, `lib/server/background-agent-keepalive.ts` (CC 2.1.319, `007eef1d`).
  - Rust: `schedule_reap` in `claudius-core/src/session_manager.rs` checks only pending prompts and armed loops.
  - Accept: port the cases of `tests/unit/cc-parity-2.1.319-background-agent-keepalive.test.ts`: a live agent re-arms the timer; shells, monitors, MCP tasks and `ambient` tasks don't count; 4 h without a task event makes the session reapable again.
  - Plan (claimed 2026-12-30): Port `background-agent-keepalive.ts` as a pure helper, expose the live-agent check on `Session`, and make `schedule_reap` re-arm while it holds, with the 4 h staleness cap.
- [ ] **GF90** Security: Rust looks for the `claude` program in the opened workspace, and its parent folders, before its own install. High priority, next in the backend. Found by GA07.
  - Effect: a repo holding `node_modules/@anthropic-ai/claude-agent-sdk-<platform>-<arch>/claude` has that file run as the agent as soon as a session, commit message or scheduled job starts there. An untrusted repo can run its own code; an ordinary one can silently supply another CLI version.
  - TS: the SDK resolves the program only from its own install.
  - Rust: `locate` in `claudius-agent/src/binary.rs` tries `search_from` first, and `query.rs` passes the session's cwd. The process cwd, tried next, needs the same care. Affects the standalone server and Electron on the Rust backend; the packaged native app has its own copy.
  - Confirmed: by reading both sides.
  - Accept: with a fake CLI in the workspace's `node_modules` and another in the server's own install, every caller runs the server's. A workspace copy is never run, even when no other CLI exists. Development runs from this repo, the tests and `CLAUDIUS_CLAUDE_BIN` still work. Update the search order in PORT_PLAN.md.
- [ ] **GF52** Automatic recovery from a thinking-block error can retry without limit, spending API calls: a failed turn resets its own attempt count. High priority, next in the backend. Found by GA02.
  - TS: `consume()` in `lib/server/session.ts` calls `noteThinkingRecoverySuccess` only when `is_error !== true`, since an API-error turn also ends with `subtype: "success"` (`083fcac70`, CC 2.1.318).
  - Rust: the `subtype == "success"` branch in `claudius-core/src/session.rs` calls `note_thinking_recovery_success` (`session_manager.rs`) every time; it clears both `thinking_recovery_attempts` and `dead_restart_attempts`.
  - Confirmed: by reading both sides. Unconfirmed: whether the failed turn's result is always processed before the session is torn down; the test settles it.
  - Accept: a fake CLI that sends the 400 and then `{subtype: "success", is_error: true}` on every attempt stops after 3 with the give-up message, and doesn't clear the dead-restart count; a result with `is_error` false or absent still clears both. Compare every other statement in that branch with the TS too.
- [ ] **GF53** After several recoveries in a row, the "may have run already" note lists only the last attempt's tool calls, so the model may repeat edits or commands that already ran. Do it with GF52. Found by GA02.
  - TS: `recoverInPlace` in `lib/server/session-manager.ts` merges each attempt's calls into `thinkingRecoveryDropped` without duplicates; `noteThinkingRecoverySuccess` clears it (CC 2.1.349).
  - Rust: `run_thinking_replay_recovery` in `session.rs` uses only the current plan's `dropped_tool_uses`.
  - Confirmed: by reading, and a search for any accumulator.
  - Accept: attempt 1 drops `Edit a.ts` and attempt 2 drops `Bash x`: the second reminder lists both once. After a clean turn, the next recovery lists only its own.
- [ ] **GF62** The same "may have run already" note has the wrong contents: it lists reads and searches, which can push real edits past the 12-item limit; it uses `pattern` as a target; it lacks the description for `Agent` and `Task`; and it doesn't strip reminder tags from model-written text. Do it with GF52 and GF53. Found by GA05.
  - TS: `lib/server/thinking-replay-recovery.ts` (`READ_ONLY_TOOLS`, CC 2.1.349). Rust: `claudius-core/src/thinking_replay.rs`.
  - Confirmed: by reading.
  - Accept: 12 `Read` calls and one `Edit` list only the `Edit`; an `Agent` call shows its description; a target holding a reminder tag comes out stripped.
- [ ] **GF76** Closing or reloading a tab at the wrong moment drops the request halfway, because axum drops a handler when its client disconnects and a TS handler always finishes. HTTP server only (standalone, `claudiusd`, remote mode); the native app's in-process requests already run on their own task. High priority. Found by GA08.
  - Effects: a session whose start was dropped can't be used until the server restarts (its `starting` entry and lock stay); a dropped delete, workspace move or account switch leaves a dead session bound; a dropped move relocates the transcripts but not `rootPath`, so the chats seem to disappear; a `!` command's output reaches neither the chat nor the model; a dropped price refresh turns off automatic refresh.
  - TS: `create` and `remove` in `session-manager.ts`, `move-sessions/route.ts`, the `!` commands in `session.ts`, `refreshPricing` in `litellm-pricing.ts`.
  - Rust: no layer in `claudius-server/src/lib.rs` prevents it. Suggested: one outer layer that runs each handler on its own task and awaits it, as `claudius-transport/src/in_process.rs` does. Stream bodies must still end on disconnect, and a panic must still answer as today.
  - Confirmed: by reading both sides and hyper; not reproduced. Unconfirmed: whether Electron's proxy passes a disconnect on.
  - Accept: drop each request midway against a slow fake CLI. The next POST and stream get a working session with one CLI; the delete, move and switch complete; the `!` output shows in a new stream and the next turn's context; a stale price read still refreshes. A dropped stream still frees its subscriber.
- [ ] **GF77** Two requests at once can start two CLIs on one transcript, which truncates the chat and orphans a session. Affects the native app too. High priority. Found by GA08.
  - TS: `create` publishes to `starting` before its first `await` and removes the entry only after registering.
  - Rust: `create_with` in `claudius-core/src/session_manager.rs` checks the maps, releases the lock, does file work, then inserts without checking again; it also removes `starting` before `register`. `restart_if_dead` has the same shape. The session lock doesn't help: it accepts the same process.
  - Confirmed: by reading; how often it happens is unconfirmed.
  - Accept: on a multi-thread runtime, N simultaneous `create({resume})` calls give one `Session` and one spawn; the same for `restart_if_dead`.
- [ ] **GF78** A message sent while a session is closing is lost, though the route answers ok. The window is as long as the CLI takes to exit, up to 5 s: idle cleanup just as you return, an account switch, a recovery. Affects the native app too. High priority; do it with GF77. Found by GA08.
  - TS: `end()` never awaits, so there is no such window.
  - Rust: `remove` in `session_manager.rs` unbinds the id only after `end()` has waited for the CLI. Meanwhile `done` is true but `is_dead()` is false, so callers get the closing session and `send_input_value` returns Ok without sending.
  - Confirmed: by reading.
  - Accept: with a fake CLI that is slow to exit, a message or stream arriving during the close reaches a fresh session and is answered, and the two CLIs never write the transcript at the same time.
- [ ] **GF02** No early warning that the claude.ai sign-in is ending. The native banner has the copy, but the backend never sends the event.
  - TS: `noteSignInEnding` in `session.ts`, `signInEndToWarn` in `token-expiry.ts` (CC 2.1.318, `007eef1d`).
  - Rust: `credential_expires_at` appears nowhere in `rust/`.
  - Accept: a fake-CLI result with `credential_expires_at` inside 10 days broadcasts `token_expiring_required` with `kind: "sign_in"` once per session, and never on transcript replay. Cases: `cc-parity-2.1.318-sign-in-ends.test.ts`.
- [ ] **GF03** The feedback survey is still offered after an organization refused feedback, and on providers it can't be sent from (Bedrock, Vertex, Foundry, gateways).
  - TS: `noteFeedbackRefused`, `isFeedbackRefused` and `surveyAllowedForProvider` in `lib/server/feedback-survey.ts`, and their callers in `session.ts` (CC 2.1.319, `007eef1d`).
  - Rust: `claudius-core/src/feedback_survey.rs` has neither gate. `feedback_refusal.rs` already parses the refusal.
  - Accept: port `cc-parity-2.1.319-feedback-survey-refused.test.ts`. A failure without a reason must not stop the survey.
- [ ] **GF04** `CLAUDE_CODE_DISABLE_ULTRATHINK` is ignored, so the keyword still adds its reminder.
  - TS: `resolveUltrathinkDisabled`, called at session start in `session.ts` (CC 2.1.316).
  - Rust: the `ultrathink_reminder_body` call in `claudius-core/src/session.rs` is unconditional.
  - Accept: honoured from the query env and from each settings scope's `env` block (user < project < local); a restricted session counts the query env only.
- [ ] **GF05** A question the user skipped isn't reported as `unanswered: "skipped"`.
  - TS: the `reportUnanswered` option in `lib/shared/events.ts` (SDK 0.3.312).
  - Rust: nothing in `claudius-core` or the app crates sets it. Find where the answer is built, for both the web and native clients.
  - Accept: sent only when `system/init` advertised `ask_user_question_unanswered_v1`; `answers[q]` stays `""`.
- [ ] **GF20** Forking a session drops transcript records the SDK carries over: `isolation-latch`, `session-owner` with `restricted`, `hybrid-organization`, `curious-sprout`, `ended-by-model`, `memory-mode`, and `stated` on `tools-used`. The latch matters most: a held session's fork would start without the hold. Found by GA03.
  - TS: `fork` in `lib/server/sessions-store.ts` calls the SDK's `forkSession` (0.3.358 bundle: class `ig` reads the records, `B4` writes them).
  - Rust: `load`, `Loaded` and `build` in `claudius-core/src/fork.rs`.
  - Confirmed: by reading both sides. Unconfirmed: whether the CLI writes these in Claudius sessions; find where it writes and reads `isolation-latch`.
  - Accept: `fork-golden.mjs` gains a case per record type (the latch with `side: "web"` and another side, two `tools-used` lines with `stated`, `memory-mode` with a remapped `afterUuid`), and `fork_golden` replays them.
- [ ] **GF21** Some sessions are missing from the list or have a different first prompt: one whose only usable text is a cross-session message isn't listed, and a `claude-vscode` session whose prompt starts with a tag loses its fallback. Found by GA03 (first part from TODO.md R15).
  - TS: SDK `uu` with `EG`, and the `entrypoint === "claude-vscode"` branch of `ii`.
  - Rust: `info_from_head_tail` and `prompt_of_entry_as` in `claudius-core/src/sessions_store.rs`.
  - Confirmed: by reading.
  - Accept: `list-sessions-golden.mjs` gains both cases, for the listing and for `getSessionInfo`.
- [ ] **GF22** Transcripts with host-run tool calls are read differently: the SDK hides calls in `hostHiddenToolUseIds`, shows the calls they ran, and adds `isVirtual` and `host-row` rows; Rust shows the hidden call and omits the rest. Found by GA03 (from TODO.md R15).
  - TS: SDK `getSessionMessages` (`HZ`, `qy`, `Zy`, `Jy`).
  - Rust: `reference_session_messages` in `claudius-core/src/transcript.rs`, and `transcript_index.rs`.
  - Confirmed: by reading. Unconfirmed: whether Claudius sessions ever contain these rows; check that first, since it sets the priority.
  - Accept: `session-messages-golden.mjs` gains hidden, `withheld`, virtual and `host-row` cases, and both Rust pipelines match.
- [ ] **GF23** A fork cut at a message misses `state:kept` plugin rows and, after `/compact`, the `invoked_skills`, `command_permissions` and `goal_status` attachments. A title derived from the first prompt can include injected `hostText`. Low priority. Found by GA03 (from TODO.md R15).
  - TS: SDK `W4`, `M4` and `HW`.
  - Rust: the `up_to_message_id` branch of `build` in `fork.rs`; `prompt_of_entry_as` with `shown` in `sessions_store.rs`.
  - Confirmed: by reading.
  - Accept: fork goldens for a cut at `/compact` with those attachments, the same followed by `/goal`, a `state:kept` row, and a first prompt with `hostText`.
- [ ] **GF27** The goal tool says "Nothing changed" when the database write fails, so the model is told there is no active goal. Low priority. Found by GA03.
  - TS: `markGoalAchieved` in `lib/server/session.ts` lets the write error through, so the tool call returns an error.
  - Rust: `mark_goal_achieved` in `claudius-core/src/session.rs` turns the error into `false`.
  - Confirmed: by reading.
  - Accept: a failed write gives a tool result with `isError` and the database message; the goal is unchanged and no `goal_changed` event is sent.
- [?] **GF28** Both backends, TS included: a session lock from another hostname is never treated as stale. If macOS renames the machine and the owner then crashes, the session stays "open elsewhere" until someone clicks "Take over". Needs a decision, since a fix changes the original too. Found by GA03.
  - TS: `isStaleLock` in `session-locks.ts`. Rust: `is_stale_lock` in `session_locks.rs`.
- [ ] **GF63** `/cost` shows "43%" instead of "42.7%": `plan_usage` never carries `utilizationPrecise`. Found by GA05.
  - TS: `preciseField` in `lib/shared/plan-usage.ts`, used in `session.ts` for the five windows and each `modelScoped` entry; sent only for a finite number, between `utilization` and `resetsAt`.
  - Rust: `plan_usage_event` in `claudius-core/src/session_consume.rs`. The overlay reads the field, but its test injects it.
  - Confirmed: by reading and grep.
  - Accept: `utilization_precise: 42.7` gives `utilizationPrecise: 42.7` in windows and `modelScoped`, in TS key order; absent, null or non-number values omit it. Correct row 572 of `parity/native-ui-status.md`.
- [ ] **GF64** A background task closed on resume loses its type and reason, and the native app doesn't label it "(unfinished)" (SDK 0.3.337). Backend and native. Found by GA05.
  - TS: `captureTaskState` in `session.ts` (copies `task_type` when none is known), `parseTaskEndReason` in `lib/shared/events.ts`, the label and tooltip in `BackgroundTasksPanel.tsx`.
  - Rust: the `task_notification` arm in `claudius-core/src/session.rs`; `row_to_entry` in `session_tasks_db.rs` keeps only `worker_restart`; `task_status_label` and `task_status_title` in `claudius-panels/src/tasks.rs`.
  - Confirmed: by reading.
  - Accept: a lone `task_notification` with `task_type: "local_workflow"` and `reason: "unfinished_at_resume"` gives a new subscriber both fields, read back through the database; a known type isn't overwritten; the panels golden gains the label and tooltip. Correct row 373 of `parity/native-ui-status.md`.
- [ ] **GF65** "Always allow" on a call that auto mode couldn't check still sends a standing grant. Low priority: both UIs hide the button, so only a stale or custom client can send it. Found by GA05.
  - TS: the `!pending.meta.autoModeUnchecked` guard in `session.ts` (SDK 0.3.339). Rust: `resolve_permission` in `session.rs` has none.
  - Unconfirmed: whether the CLI drops the grant anyway.
  - Accept: `allow_always_session` and `allow_always_save` on an unchecked ask reply with no `updatedPermissions`.
- [ ] **GF66** A queued message held by Stop can still be sent when releasing the hold fails. Low priority. Found by GA05.
  - TS: every drain respects the hold (`9029caec2`, CC 2.1.352). Rust: `spawn_drain_queue_after_success` in `session.rs` passes `false`; TODO.md calls the two equivalent, but that predates the TS change.
  - Accept: pass `true`; with a failing release, the held message stays queued.
- [ ] **GF67** Small backend differences, low priority. Found by GA05.
  - Rust flushes the queue after denying a blocking permission; the TS doesn't.
  - `set_model_value` treats `advisorModel: ""` as set and sends `advisor_disabled_on_model_change`.
  - The session stream lacks `Connection: keep-alive`.
  - A comment in `claudius-server/src/sessions.rs` ("TODO S31") is out of date.
  - Accept: each matches the TS, or is recorded as deliberate in PORT_PLAN.md.
  - `engine_env_from` in `claudius-core/src/engine_env.rs` parses `settings.json` with plain `serde_json`, so a file starting with a byte-order mark loses its `env` block in the telemetry and connectivity checks (from GA02).
- [ ] **GF79** Requests from a worktree folder run `git worktree list` every time, on an async worker and with no timeout. Low priority. Found by GA08.
  - TS: `trusted-cwd.ts` caches accepted folders and each root's worktree list for 5 s. Rust: `claudius-core/src/trusted_cwd.rs` caches only the root list.
  - Accept: 20 requests from one worktree within 5 s run `git` at most once per root; a rejection is still never cached.
- [?] **GF80** Both backends, TS included: an API error can become a commit message or a customization description, or be announced as "Claude finished a turn", because four places ignore `is_error` on a `subtype: "success"` result. Needs a decision, since a fix changes the original too. Found by GA08.
  - TS: `commit-message.ts`, `customization-description.ts`, `updater/apply.ts`, `notification-bus.ts`. Rust: the files of the same names.
- [ ] **GF88** Doctor's API connectivity check says only "fetch failed" instead of the code, such as `ECONNREFUSED` or `ENOTFOUND`, which is what tells the user what to fix. Web and native. Found by GA02.
  - TS: `errorCode` and `runApiConnectivity` in `lib/server/api-connectivity.ts` (CC 2.1.331, `fe99c9869`).
  - Rust: `probe_with_https_client` in `claudius-core/src/api_connectivity.rs` always returns `code: None`; `FetchError` carries no code. The unit test passes a code that production never produces.
  - Confirmed: by reading.
  - Accept: through the real `HttpsClient`, a refused port gives `failed after N ms: ECONNREFUSED`, an unknown host gives `ENOTFOUND`, and an untrusted certificate gives the hint plus its code.
- [ ] **GF89** Adding or removing an MCP server at the same moment as another settings save can lose one of the two changes. The window is short. Found by GA02.
  - TS: `lib/server/mcp.ts` uses `withSettingsFileLock`, one queue per file for every writer (CC 2.1.330, `2d39fe2e6`).
  - Rust: `upsert_server` and `remove_server` in `claudius-core/src/mcp_config.rs` use their own `FILE_LOCKS`.
  - Confirmed: by reading.
  - Accept: with the user settings lock held, `upsert_server(User, ...)` waits, and both keys survive; `.mcp.json` writes stay serialized.
- [ ] **GF91** In the packaged native app, resumed sessions start without `--await-initialize`, so the CLI loads the conversation before it gets the system prompt addition, agents, hooks and goal server. The visible effect is unconfirmed. Found by GA07.
  - TS: the SDK adds the flag for `resume` when no program path is given. Rust: `resolve_claude_bin` (`claudius-app/src/engine.rs`) gives a path, so `reads_initialize_at_boot` (`claudius-agent/src/options.rs`) returns false.
  - Settle: resume a session that has a DB agent and a system prompt addition, with and without the flag, and compare `system:init`, the hooks and the first turn.
  - Accept: a resume with the app's own copy passes the flag; a user-chosen `CLAUDIUS_CLAUDE_BIN` still doesn't.
- [ ] **GF92** One environment variable that isn't valid UTF-8 stops every session from starting, because `std::env::vars()` panics on it; on a resume, the session also stays locked. Low priority. Found by GA07.
  - TS: Node decodes the environment lossily. Rust: `claudius-core/src/session.rs`, `claudius-agent/src/options.rs`, `claudius-core/src/engine_env.rs`; `accounts.rs` already does it right.
  - Accept: with a variable holding byte `0xFF`, a session, a commit message and the doctor all work.
- [?] **GF93** Security, both backends, TS included: a session brought back by a background request, instead of by opening it, loses its workspace limits: restricted mode, sandbox, budget and turn caps, fallback model, extra directories, system prompt addition, plan instructions, the 1M setting and `persistSession`. Needs a decision, since a fix changes the original too. Found by GA07.
  - TS: `getOrResumeSession` in `lib/server/session-resume.ts` passes only cwd, model, agent and permission mode; `app/api/sessions/route.ts` applies every default. Rust: `get_or_resume` in `session_manager.rs` does the same.
  - Confirmed: by reading. How often it happens is unconfirmed: a tab switch normally sends the full request first.
  - Accept: in a workspace with restricted mode and the sandbox on, end an idle session, then call `GET /context`: the new CLI gets `CLAUDE_CODE_RESTRICTED=1`, `--disallowedTools` and the sandbox settings.
- [ ] **GF94** Small differences in how the CLI is started, low priority. Found by GA07.
  - `DEBUG_CLAUDE_AGENT_SDK`: the SDK accepts only `1`, `true`, `yes` and `on`; Rust also treats `no` and `off` as on, and doesn't add `--debug-file`.
  - `permissionMode: null` on a resume request: the TS skips `resumePermissionMode`, Rust applies it.
  - An inherited `CLAUDE_AGENT_SDK_VERSION` is kept instead of replaced.
  - Accept: a unit test for each. Add the CLI to the inherited-environment note in PORT_PLAN.md.

## 2. Fixes: native app

- [ ] **GF06** Chat code blocks have no Copy or Execute button.
  - TS: `components/chat/CodeBlock.tsx`.
  - Rust: `claudius-chat/src/markdown.rs`. The vendored gpui-base has a `code_block_actions` hook that no app crate calls; it hides the language label when set, so the label must be drawn again.
  - Accept: Copy on every block. Execute only on assistant shell fences starting with `!`, never on user, peer or historic user text (`allowExecute`), run against the pane's own session, with the sudo prompt and output panel.
- [~] **GF07** The "Where were we?" recap never appears by itself on return; only `/recap` works.
  - TS: `lib/client/useAwayRecap.ts`, called in `ChatSurface.tsx`.
  - Rust: `RequestRecap` is sent only from `claudius-composer/src/dispatch.rs`. `Shell::set_window_hidden` is the likely trigger.
  - Accept: origin `away` after 5 minutes hidden, not with a draft typed, and only when the TS `enabled` conditions hold.
  - Plan (claimed 2026-12-30): Port the `useAwayRecap` state machine as a tested helper, drive it from the window hidden / shown signal, and send `RequestRecap` with origin `away` under the TS `enabled` conditions.
- [ ] **GF08** `maxProseWidth` can be edited and saved but has no effect in chat.
  - TS: `lib/client/useProseMaxWidth.ts`, `lib/client/prose-width.ts`, `Markdown.tsx`.
  - Rust: only `claudius-settings` knows the key.
  - Accept: a layout test that prose is capped while tables and code blocks keep the full width. Correct the `2.1.283-max-prose-width-settings` row in `parity/native-ui-status.md`.
- [ ] **GF09** Dead ends for the deferred Customize UI: the rail's Customizations tile does nothing when clicked, and the palette's "Customize" opens a placeholder. Either hide both or say that customizing is web-only. Building the UI itself stays deferred (TODO.md U17).
  - Rust: `claudius-app/src/ui.rs`, `claudius-app/src/screens.rs` (`placeholder`), `claudius-overlays/src/palette.rs`.
- [ ] **GF10** The permission card lacks many of the TS explanatory tooltips, such as why a hook or safety check asked. The reasons themselves are drawn. List the missing ones first.
  - TS: `components/chat/PermissionPrompt.tsx`. Rust: `claudius-prompts`.
  - From GA22: the queue count's tooltip ("2 more waiting after this one"); `PermissionCard::queue_title` is set but only a test reads it.
- [ ] **GF11** No OS notifications or badges on Windows and Linux: `claudius-os-notifications` uses `NoDesktop` there. Needed before native packages for those platforms (TODO.md U20h).
- [ ] **GF12** Dictation looks macOS-only: `claudius-audio-mac` is the only microphone crate. Unconfirmed; check the non-macOS build path first. Same timing as GF11.
- [ ] **GF14** The docked "auto mode blocked this" permission card is never shown, so the user can't see or allow a blocked action. High priority. Found by GA01.
  - TS: `session.pendingNonBlockingPermission` in `ChatSurface.tsx` (CC 2.1.347).
  - Rust: `DockedPermission` is built in `claudius-prompts/src/view/mod.rs`, but no `claudius-app` pane draws it (main and split in `screens.rs`, pop-out in `chat_window.rs`), while `composer_host.rs` counts the card as up. The backend does send `nonBlocking`.
  - Confirmed: by grep and reading the three layouts; the tests that draw the card mount it in their own host.
  - Accept: a `claudius-app` test where a `nonBlocking` request draws `permission-nonblocking-dock` above the composer in all three panes, and "Allow once" posts the decision. Correct the `cc-parity-2.1.347-nonblocking-permission` row in `parity/native-ui-status.md`.
- [ ] **GF15** Escape doesn't answer prompts in a pop-out chat window: it doesn't deny a permission, cancel an MCP prompt or reach the plan card. Buttons work. Found by GA01.
  - TS: the window listeners in `PermissionPrompt.tsx` and `McpElicitationPrompt.tsx`; a pop-out is a full `ChatSurface`.
  - Rust: `ChatPrompts::key_down` is called only from `Shell::prompt_key`; `chat_window.rs` has no key listener.
  - Confirmed: by reading the callers and the pop-out's root element.
  - Accept: in a pop-out, Escape denies a permission and cancels an elicitation, with the typing guard and held-key rule applied.
- [ ] **GF16** Chat toasts never expire: they stay until the next send or a remount. Found by GA01.
  - TS: `showToast` in `ChatSurface.tsx` (2.2 s, or `WARNING_TOAST_MS` = 6 s for warnings; a newer toast owns the timer).
  - Rust: `claudius-composer/src/model.rs` (`Action::Toast { text, .. }`) and `claudius-app/src/overlays.rs` drop the duration; `ComposerView::show_toast` has no timer.
  - Confirmed: by reading every use of `toast` in the composer's `view.rs`.
  - Accept: plain toasts clear at 2.2 s and warnings at 6 s; an older timer never clears a newer toast. Cover `/rename`, the rename overlay, and the page, rail and row toasts.
- [ ] **GF17** Renaming from the session header hides the "may not last" warning, and a failed rename puts the title back with no reason and loses the typed name. Best after GF16. Found by GA01.
  - TS: `onRecapRename` in `ChatSurface.tsx`, `commitEdit` in `RecapBanner.tsx`.
  - Rust: `claudius-app/src/chat_surface_banners.rs`: `on_action_resolved` never reads `warning`; `commit_recap_edit` closes the editor before the reply.
  - Confirmed: by reading the whole path; the existing test covers only success.
  - Accept: a `warning` reply shows the toast for 6 s. A failed reply leaves the editor open with the draft and the error, without moving focus. Narrow the `2.1.319-rename-warning` row in `parity/native-ui-status.md`.
- [ ] **GF18** The 400 ms Escape guard on prompts misses keys the composer handles, such as Enter, so a quick Escape can deny a prompt the user hasn't seen. Low priority. Found by GA01.
  - TS: `noteFieldKeydown` in `lib/client/prompt-arm.ts`, a window capture listener.
  - Rust: the key interceptor in `claudius-composer/src/view.rs` stops handled keys before the bubble-phase `prompt_key`, the only path to `note_field_keydown`.
  - Confirmed: by reading the vendored gpui dispatch.
  - Accept: through the real composer: type, wait 1.1 s, press Enter, show a prompt, press Escape within 400 ms: nothing is posted. A second Escape after 400 ms denies. Also settle (unconfirmed) whether clicking Allow on the first of two queued prompts clears the typing evidence, as any click does in the TS.
  - GA02 answered the open question by reading: clicking Allow doesn't clear the typing evidence, because the card's backdrop blocks the listener in `view/overlays.rs`. Fix it here too.
- [ ] **GF19** Split and pop-out panes don't show the sign-in-ending banner. deps: GF02. Found by GA01.
  - TS: `TokenExpiringPanel` in `ChatSurface.tsx`, with no check on the pane type.
  - Rust: `token_expiring_el` is mounted only in the main pane (`claudius-app/src/screens.rs`); `split_chat` and `chat_window.rs` lack it.
  - Confirmed: by reading both layouts.
  - Accept: the event draws `token-expiring-panel` in each pane type.
- [ ] **GF24** Closing a What's new window opened by hand marks the version as seen even when the notes failed to load, so it never opens by itself. Dev builds also auto-open it; the TS does so only in production. Low priority. Found by GA03.
  - TS: `close` in `components/updater/WhatsNewWindow.tsx` only clears the view.
  - Rust: `close_whats_new` in `claudius-app/src/release_notes.rs` always saves the version.
  - Confirmed: by reading.
  - Accept: with notes unavailable and an older last-seen version, opening and closing by hand leaves last-seen unchanged; `whats_new_auto_opens_on_newer_version_and_dismiss_records_last_seen` still passes.
- [ ] **GF25** The native find bar can stop loading history early, when a page adds messages but none with searchable text. Low priority. Found by GA03.
  - TS: `jumpToUuid` in `lib/client/use-session.ts` stops only when a page has no new messages, history ends, or it hits 200 pages.
  - Rust: `on_search_older_settled` in `claudius-app/src/overlays.rs`; `made_progress` counts search entries.
  - Confirmed: by reading. Unconfirmed: how often a whole page has no searchable text.
  - Accept: a middle page of image-only prompts doesn't stop paging, and the match beyond it is counted.
- [ ] **GF29** A tab showing "Open in another Claudius window" can take the session over by itself: it keeps polling `/context`, and once the other process exits the next poll resumes the session here and takes its lock. Found by GA03.
  - TS: `useContextWatcher(session.resting ? null : session.sessionId, ...)` in `ChatSurface.tsx`.
  - Rust: `StatusProps::of` (`claudius-status/src/line.rs`) and `sync_context` (`view.rs`) don't check `ChatState::resting()`; `LiveStatus` (`claudius-app/src/status.rs`) checks only the app-level resting state.
  - Confirmed: by reading the whole path.
  - Accept: with `resting_id == session_id` (after a 409 on switch, and after `claim_lost`), no `/context` request is sent; polling starts again after "Take over".
- [ ] **GF30** The goal editor in the banner takes no images or @-mentions; `/goal` in the main composer does support images. Found by GA03.
  - TS: `GoalBanner.tsx` mounts a full `PromptInput`; `handleGoalSubmit` in `ChatSurface.tsx` uses `planGoalSubmit`.
  - Rust: `GoalBannerView::submit` in `claudius-panels/src/goal_view.rs` is a plain one-line input; `plan_goal_submit` (`claudius-composer/src/dispatch/helpers.rs`) is ported but only tests call it.
  - Confirmed: by reading both sides.
  - Accept: images can be pasted or dropped and @-mentions work. An image alone is sent and leaves the goal unchanged. Text plus an image sets the goal without image tokens, then sends both once.
- [ ] **GF31** Switching to or resuming a session never shows "Catching up…": until the first replayed message arrives, a long conversation shows the empty-session splash. "Disconnected, reconnecting" is missing from the same spot. Found by GA02.
  - TS: `ChatSurface.tsx` passes `session.catchingUp` to `MessageList`; `transcriptPlaceholder` uses it (`00f818e02`, `64d27fde3`).
  - Rust: `claudius-chat/src/rows.rs` reads `opts.catching_up`, not `state.catching_up`, and `TranscriptView::set_catching_up` is called only from a test. The client state and the drawing are right.
  - Confirmed: by reading, and a grep of every caller.
  - Hint: `ViewOptions` change tracking and `changed_between` (`transcripts.rs`) treat the flag as irrelevant, and a test asserts that. Clearing the flag must redraw even when the replay was empty.
  - Accept: an app-level test (main and split pane) with `replay_done` held back shows `catching-up`, or `catching-up-disconnected` while reconnecting; afterwards the messages, or the splash for an empty session. Also hold back the `POST /api/sessions` reply: the developer card ("CHAT · SESSION") must not show (unconfirmed).
- [ ] **GF32** On macOS, Ctrl+F in the message box opens the find bar instead of moving the caret forward. Found by GA02.
  - TS: `isFindChord` in `lib/client/composer-keys.ts` (CC 2.1.330, `b8fbbece9`).
  - Rust: `is_find_chord` (`claudius-composer/src/rules.rs`) is ported but only tests call it; the handler in `claudius-app/src/chrome.rs` accepts Cmd or Ctrl with no typing check, and refuses Shift, which the TS allows.
  - Confirmed: by reading, not at runtime.
  - Accept: on macOS with the composer focused, Ctrl+F moves the caret and find stays closed; Cmd+F opens it, and so does Ctrl+F with no field focused. Elsewhere Ctrl+F still opens find from the composer.
- [ ] **GF33** The Git page can't copy a file's path with Cmd/Ctrl+C on a focused change row, and shows no "Copied" marker. Low priority. Found by GA02.
  - TS: `copyPath` and the key handler in `components/git/ChangesList.tsx`.
  - Rust: `bind` in `claudius-git/src/view.rs` has no copy binding; `CopyPath` is only in the context menu.
  - Confirmed: by reading and grep.
  - Accept: Cmd/Ctrl+C (no Shift or Alt) puts the relative path on the clipboard and shows the marker for 1.2 s; an existing text selection is copied instead.
- [ ] **GF34** Unconfirmed: letter shortcuts may fail on non-Latin keyboard layouts (Russian, Greek, Hebrew). Found by GA02.
  - TS: `isLetterKey` also accepts the physical key (`79291fe36`, `ebf4a5f12`).
  - Rust: the helper is ported (`claudius-composer/src/rules.rs`, `claudius-files/src/rules.rs`), but no real physical key reaches it.
  - To settle: read how gpui's macOS code fills `Keystroke.key`, or try Ctrl+C in the composer, Cmd+S in Files and Cmd+F in chat on a Russian layout.
  - Accept: those shortcuts work on a Russian layout on each supported platform.
- [ ] **GF54** Dictation keeps recording after the window is hidden; the TS stops the microphone after 30 s with a notice. High priority (privacy). Found by GA22.
  - TS: the `visibilitychange` effect in `lib/client/useVoice.ts` (`VOICE_HIDDEN_STOP_MS`, CC 2.1.332).
  - Rust: `Composer::voice_visibility_changed` (`claudius-composer/src/model/dictation.rs`) is called only by a test; `Shell::set_window_hidden` (`claudius-app/src/shell.rs`) tells only the chat state.
  - Confirmed: by a grep of every caller, and reading the shell path.
  - Accept: an app-level test hides the window while dictating: at 30 s capture stops and the notice shows; showing it sooner cancels the timer; dictation started while hidden is covered. Correct the `cc-parity-2.1.332-dictation-stops` row in `parity/native-ui-status.md`.
- [ ] **GF55** The `/model`, `/effort` and `/advisor` argument menus don't know the session's current values. In an `opus[1m]` session, picking the `opus` row drops the 1M tag; `/effort` offers levels the model doesn't support and ignores the `maxEffortLevel` cap; the current model and advisor are never ticked. Found by GA22.
  - TS: `PromptInput.tsx` passes `currentModel`, `useMaxEffortLevel(cwd)` and `currentAdvisor` to `slashArgOptions` (`lib/shared/slash-args.ts`).
  - Rust: `set_slash_arg_context` (`claudius-composer/src/model/menus.rs`) is called only by a test; the fallback reads fields that `GET /api/sessions/:id/model` never sends.
  - Confirmed: by reading, including both routes' replies.
  - Accept, with the route's real reply: in an `opus[1m]` session the `opus` row is ticked and Enter submits `opus[1m]`; a model without effort support offers no effort rows; a user cap of `high` hides higher levels; the current advisor is ticked; all of it updates after a model change. Correct the `cc-parity-2.1.335-slash-arg-completion` row.
  - Also from GA02, to check here: Enter on an arrowed row should insert and submit (CC 2.1.335), but `pick_slash_arg` only inserts, and it picks with Ctrl, Shift or Alt held.
- [ ] **GF56** The `@` and `/` menus don't follow the caret: moving to another word leaves the old menu open, so Enter or Tab can pick a row meant for the word you left. Found by GA22.
  - TS: the textarea's `onSelect` in `PromptInput.tsx`, with `followCaretToken` (CC 2.1.347).
  - Rust: `Composer::caret_moved` (`claudius-composer/src/model.rs`) has no caller; the view handles only `InputEvent::Change`.
  - Confirmed: by reading. Unconfirmed: what text a stale pick replaces; a view test settles it.
  - Accept: in the real composer, moving the caret to another word closes the menu and Enter sends normally; moving within the token searches again with the part before the caret; a closed menu stays closed. Correct the `cc-parity-2.1.347-composer` row.
- [ ] **GF57** `/help` shows "Provided by the SDK." for SDK and plugin commands, with no description, argument hint or aliases, and can't find them by those. Found by GA22.
  - TS: `useSdkCommands(sessionId)` in `components/overlays/HelpOverlay.tsx`.
  - Rust: `HelpOverlayView::set_rich_commands` (`claudius-overlays/src/view/help.rs`) has no caller; the composer already loads the list (`load_sdk_commands`).
  - Accept: with a `/commands` reply holding a description, hint and alias, `/help` shows them, finds the command by alias, and shows the hint on its usage card; a failed fetch keeps today's text. Check the `cc-parity-2.1.326-slash-help` row.
- [ ] **GF58** The rail's context bar tooltip shows "0 / 0 tokens" next to the right percentage. Low priority. Found by GA22.
  - TS: `components/panels/widgets/ContextBar.tsx`. Rust: `claudius-panels/src/view.rs` always sets `total_tokens` and `max_tokens` to `None`; `claudius-status/src/picker.rs` drops `maxTokens`.
  - Accept: a `/context` reply of 124,000 of 200,000 gives "124,000 / 200,000 tokens (62.0%)".
- [ ] **GF59** The What's New and update windows can't be dragged off what they cover. Low priority. Found by GA22.
  - TS: the `draggable` prop in `WhatsNewWindow.tsx` and `UpdateModal.tsx`; the logic is in `Overlay.tsx`.
  - Rust: `draggable: true` is set but `claudius-overlays/src/view/frame.rs` never reads it; `Drag`, `clamp_offset` and `on_resize` in `frame.rs` are unused.
  - Accept: dragging the header moves the window, a drag starting on a header button doesn't, and the window stays on screen, including after a resize.
- [ ] **GF60** Unconfirmed, low priority: in remote mode, links to the app's own address open in the system browser. Found by GA22.
  - TS: `internal-allow` in `electron/main.ts`. Rust: `set_internal_handler` (`claudius-app/src/link_target.rs`) is called only by a test.
  - To settle: list which chat links reach `link_target::open` with an app address when `CLAUDIUS_APP_REMOTE` is set. Accept: such a link opens inside the app.
- [ ] **GF61** Cleanup, low priority: about 25 unused duplicates with no user effect. The list is under GA22. Remove each one or mark it test-only, after checking that its tests carry no unique parity case. Found by GA22.
- [ ] **GF68** The notice says the session "refused" a permission mode when it switched to another one instead. Found by GA02.
  - TS: `modeChangeRefusedText(requested, mode, kind)` in `components/chat/ModeChangeRefusedNoticePanel.tsx`.
  - Rust: `mode_change_refused_text` in `claudius-app/src/chat_banners.rs` takes no `kind`; the client does set `kind: "substituted"` (`claudius-client/src/prompts.rs`).
  - Confirmed: by reading.
  - Accept: `kind: "substituted"`, requested `plan`, mode `acceptEdits` reads "Asked for Plan: the session switched to Accept edits instead."; without a `kind`, today's text stays.
- [ ] **GF69** The Skills overlay doesn't say why a toggle wasn't saved: the switch keeps its old state with no message. Found by GA02.
  - TS: `toggle` and `toggleError` in `components/overlays/SkillsOverlay.tsx`, with `settingsRequestFailedMessage`.
  - Rust: `set_skill_override` in `claudius-overlays/src/data.rs` returns an `Option`, so the reason is lost; `view/skills.rs` draws no error. The backend sends the message.
  - Confirmed: by reading and grep.
  - Accept: a 422 with an `error` shows that text; a 500 without a body shows "Not saved: couldn't update .claude/settings.json (HTTP 500)."; a rejected request shows the "couldn't reach Claudius" text. The switch stays put, and the next successful toggle clears the error.
- [ ] **GF70** The MCP page's "Remove on claude.ai" link opens the app's not-found page. Found by GA02.
  - TS: `mcpRemoveHint` in `lib/client/useMcp.ts`, an external link.
  - Rust: `claudius-mcp/src/view.rs` sends `McpEvent::Navigate`, which reaches `Shell::open_url` (in-app routes only). The Plugins page does it right with `PluginsEvent::External`. A crate test pins the wrong event.
  - Confirmed: by reading the whole path.
  - Accept: through the shell, the link opens externally and the route doesn't change; `/plugins` and `/settings#mcp` still navigate in the app.
- [ ] **GF71** The Schedule page shows only "HTTP 500" when `jobs.json` can't be read, not which file to fix. Found by GA02.
  - TS: `app/[workspaceId]/schedule/page.tsx`. Rust: `read_jobs` in `claudius-schedule/src/data.rs` ignores the body, though the backend sends the reason.
  - Confirmed: by reading.
  - Accept: a 500 with an `error` shows that text; an empty body still shows "HTTP 500".
- [ ] **GF72** Plans, subagent text and saved transcripts skip some of the shared Markdown handling, so "3~5 days ... 7~10 days" is struck through there, and the too-deep and too-costly checks are missing. Found by GA02.
  - TS: `components/chat/Markdown.tsx` applies `singleTilde: false` and both checks for every caller.
  - Rust: `md_text` in `claudius-chat/src/cards.rs`, `preview_state` in `claudius-prompts/src/view/plan.rs`, `prompt_prose` and `reply_prose` in `claudius-app/src/sessions/transcript.rs`. Suggested: one shared prepare function.
  - Confirmed: by reading. Unconfirmed: whether very deep Markdown can hang or crash the app here. Test that first; if it does, this is high priority.
  - Accept: each surface shows the example unstruck, still strikes `~~x~~`, and shows too-deep or too-costly text as plain text.
- [ ] **GF73** A card opened by the find bar can't be closed with a click, and stays open after the find bar closes. Low priority. Found by GA02.
  - TS: `openedBySearch` and `prevSearchHit` in `components/chat/ToolCall.tsx`. Rust: the `open` expression in `claudius-chat/src/cards.rs`, with `toggle` in `view.rs`.
  - Accept: a click closes a search-opened card while the query stays, and it stays closed afterwards. A closed default-open card reopens on a new match and closes again when the search ends.
- [ ] **GF74** The Settings links `#mcp` and `#rate-limit-warning` open the page without scrolling to their section. Low priority. Found by GA02.
  - Rust: `sync_hash` in `claudius-app/src/settings/self_update_anchor.rs` handles only `#self-update`.
  - Accept: each link puts its section at the top, and `#self-update` still works.
- [ ] **GF75** Dropping a file into a `!` command spaces it differently and doesn't focus the composer. Low priority. Found by GA02.
  - TS: the `!` branch of `ingestFiles` in `PromptInput.tsx`. Rust: `ingest` in `claudius-composer/src/model.rs`, and `view.rs`.
  - Accept: a drop before ` | wc` leaves one space, a drop after a newline adds none, and the composer has focus afterwards.
- [ ] **GF81** Holding Enter in the composer can send an unfinished message, or run a slash command that was only just completed. High priority. Found by GA02.
  - TS: `isHeldRepeat` in `lib/client/composer-keys.ts`, used in `PromptInput.tsx` and in the @, `/`, `:` and argument pickers (CC 2.1.330, `c500c8dc8`).
  - Rust: `rules::is_held_repeat` is ported, but `claudius-composer/src/view.rs` always passes `false` for `repeat`: it uses `intercept_keystrokes`, whose event has no `is_held`; only `KeyDownEvent` does. When connecting it, narrow the check in `model.rs`, which swallows every repeated Enter and Tab.
  - Confirmed: by reading, including the vendored dispatch.
  - Accept: a view test with `KeyDownEvent { is_held: true }` after a pick: nothing is sent, picked or run, while Shift+Enter and list continuation still repeat. Correct the `cc-parity-2.1.330-held-enter` row.
- [ ] **GF82** `/cost` shows usage credits 100 times too high, and hides the row once the monthly limit is reached. Found by GA02.
  - TS: `creditsToMajorUnits` and `extraUsageAtMonthlyLimit` in `lib/shared/plan-usage.ts`, used in `CostOverlay.tsx` (CC 2.1.329, `7a4e6cfbf`).
  - Rust: `claudius-overlays/src/view/cost.rs` formats the raw values and filters on `is_enabled` only. The web UI on Rust is fine.
  - Confirmed: by reading and search.
  - Accept: 2500 of 5000 USD shows `$25.00 / $50.00`; JPY, KRW and VND aren't divided; disabled with used at or above the limit keeps the row with "Monthly limit reached."; disabled below the limit hides it.
- [ ] **GF83** In a reopened question, Enter on Submit, Next, Back, Minimize or the X can send an option the user didn't choose; a typed "Other" answer is dropped for the highlighted option. Found by GA02.
  - TS: `onOtherControl` in `AskUserQuestionPrompt.tsx` (CC 2.1.330, `d8f0cb5cf`).
  - Rust: `key_in_window` in `claudius-prompts/src/view/ask.rs` checks only the "Other" button; `PromptOverlays::enter_taken` also cancels the button's own click.
  - Confirmed: by reading. Check that Tab reaches those buttons from the "Other" field.
  - Accept: typed "Other", focus on Submit, Enter sends the typed text. Nothing picked, focus on X, Back or Minimize, Enter sends nothing. Enter on an option row still picks. Correct the `cc-parity-2.1.330-question-enter-arrows` row.
- [ ] **GF84** A chat link to a folder opens it on the Files page as an empty, editable file, and saves it as the last-open file. Found by GA02.
  - TS: `onPick`, `linkedDir` and `linkedSelection` in `files/page.tsx`, and `FileTree.tsx` (CC 2.1.332, `26e99ee37`).
  - Rust: `parse_file` in `claudius-files/src/data.rs` ignores `entries` and defaults `content` to `""`; `picked` in `model.rs` then opens it.
  - Confirmed: by reading. Check whether saving that buffer could write anything.
  - Accept: `?path=src/lib`, answered with a listing, expands and selects `src/lib/`, opens no buffer and stores no last-open entry. Correct the `cc-parity-2.1.332-markdown-links` row.
- [ ] **GF85** Enter adds a line instead of sending when a message ends in a `:word` that matches no emoji, such as `see :foo`. Found by GA02.
  - TS: the Enter gate in `PromptInput.tsx` (CC 2.1.331, `e7aa4c6df`). Rust: `claudius-composer/src/model.rs` requires `emoji_query.is_none()`; keep Tab's gate. Same commit: `resolve_held_at_enter` in `model/menus.rs` submits where a list line should continue.
  - Confirmed: by reading.
  - Accept: `see :zzz` and Enter sends; `:smi` and Enter still picks; `- foo @nomatch` and a quick Enter continues the list.
- [ ] **GF86** The `spinnerVerbs` setting has no effect: the row always says "Claude is working...". Low priority. Found by GA02.
  - TS: `pickSpinnerVerb` in `lib/shared/spinner-verbs.ts` (CC 2.1.332, `f150d78b4`). Rust: the backend sends the normalised shape, and `claudius-chat/src/view/working_view.rs` normalises it again, which always gives `None`.
  - Accept: a test fed the backend's real frame shows a configured verb and honours `includeDefault`. Correct the `cc-parity-2.1.332-spinner-verbs` row. Check how the SDK merges arrays across scopes.
- [ ] **GF87** On the docked "auto mode blocked this" card, a long description is cut off and can't be scrolled. Low priority; do it with GF14. Found by GA02.
  - TS: `max-h-16 overflow-y-auto` in `PermissionPrompt.tsx`. Rust: `render_docked` in `claudius-prompts/src/view/permission.rs`.
  - Accept: a 20-line description scrolls to its end.

### Split pane and pop-out window (all found by GA20, at `e9011c2c7`, by reading both sides)

In the TS every pane is a full `ChatSurface` (`CS` below). In the native app most hosts are `Shell` methods tied to the main pane. `app/` is `rust/app/crates/claudius-app/src/`.

- [ ] **GF35** Groundwork: a per-pane host context, so the banner, overlay, status, row, pill and card hosts act on the pane they belong to instead of `live_chat()`, `composer()` and `chat_tab()`. Needed by GF36, GF37, GF39, GF41, GF43 and GF45. High priority.
  - Accept: main-pane behaviour unchanged (existing tests pass), and a two-chat test shows each host resolving its own pane.
- [ ] **GF36** Slash commands typed in the split pane act on the main pane's session: `/rename` renames the wrong session, `/output-style` sets the wrong one, `/context`, `/cost`, `/status`, `/skills`, `/diff` and `/worktrees` show the wrong one, `/resume` and `/rewind` replace the main pane, bare `/model`, `/effort`, `/fast`, `/advisor` and `/goal` open the main session's picker or editor, and toasts appear in the main composer. High priority. deps: GF35.
  - TS: CS `openSessionHere`; the split doesn't claim the rail picker; bare `/advisor` toasts "In the split pane, use /advisor <model> or /advisor off".
  - Rust: `on_composer_event` in `app/composer_host.rs`, also subscribed in `app/split_view.rs`; `open_named_overlay` in `app/overlays.rs`.
  - Accept: with two live chats, each command run in the split reaches only the split's session, and the `/advisor` toast matches.
- [ ] **GF37** Transcript buttons in the split pane act on the main pane or do nothing: tip commands and splash examples are sent there, Switch to Sonnet and lower effort change it, Edit & retry fills its composer, "Rewind here" opens the fork there, Reopen does nothing. High priority. deps: GF35.
  - TS: the `MessageList` handlers in CS.
  - Rust: `app/row_host.rs` (`sync` also hands the split the main chat's session and plan latch), `app/pill_host.rs`, `reopen_ask` in `app/card_host.rs`.
  - Accept: a two-chat test clicks each one in the split; only the split's chat, composer or tab changes.
- [ ] **GF38** Shift+Tab changes the wrong session's permission mode: from the split or a pop-out, outside a text field, it cycles the main session; in their own composers it does nothing. High priority.
  - TS: gated on the active pane in CS.
  - Rust: `intercept_shift_tab` (`app/shortcuts.rs`) is app-wide and never checks the window; `Shell::shift_tab` (`app/status.rs`) reads the main composer. The status line's Escape interceptor (`claudius-status/src/view.rs`) has the same flaw.
  - Accept: Shift+Tab in each pane, from the empty composer and from outside a field, changes only that pane's mode. Escape in a pop-out leaves the main window's popover open.
- [ ] **GF39** In a pop-out, most slash commands and transcript buttons do nothing: `/help`, `/context`, `/cost`, `/status`, `/skills`, `/diff`, bare `/rename`, `/worktrees`, `/output-style`, `/mobile`, `/resume`, `/rewind`, `/exit`, navigation, `/focus`, `/zen`, `/theme`, `/copy`, `/export`, bare `/model`, `/advisor` and `/goal`; and tips, splash examples, Switch to Sonnet, lower effort, Edit & retry, cost settings, cancel auto-continue, file links, Open in editor and Reopen. "Rewind here" creates the fork but never opens it. High priority. deps: GF35.
  - TS: the window variant mounts every overlay and handles all of these.
  - Rust: `app/chat_window.rs` handles only `External` and `Store`, then `_ => {}`; `set_on_action` and `set_host_facts` are never called there.
  - Accept: a pop-out test runs each command and button and sees the overlay, request or toast in that window.
- [ ] **GF40** A pop-out loses its chat when the session changes, for example on `/clear`: it stays on the old id, and docking brings the old session back. High priority.
  - TS: switches in place.
  - Rust: `on_live_chat` (`app/chat_window.rs`) never updates `self.session_id` or the registry key; `shown_state` returns nothing for the old id. Unconfirmed: what the window draws then.
  - Accept: after `/clear` the pop-out shows the new chat, sends to it, and docks the new id.
- [ ] **GF41** A read-only split can't be taken over, and the claim rules differ: no claim or banner in the split; the pop-out's banner lacks "Open as new session" and its automatic claim never expires, so it can take a session back much later. High priority. deps: GF35.
  - TS: explicit opens call `requestClaim`, valid for 10 s; a split restored on load doesn't claim; `TabClaimBanner` is in every variant.
  - Rust: `app/split_view.rs`, `app/chat_window.rs`, `dock_session`. Unconfirmed: whether a normal dock misses its claim; test a dock with a slow bind.
  - Accept: an explicit split open claims and a restored one doesn't; both panes show the full banner; no automatic claim after 10 s, or for a session another process owns.
- [ ] **GF42** The session cost cap isn't enforced in the split or pop-out: sending continues past it, with no banner or audit entry. High priority (spending).
  - TS: `sendDisabled = capBreached || readOnly`, with the banner and audit, in CS.
  - Rust: `set_send_paused` is called only for the main composer (`app/limits.rs`).
  - Accept: past the cap each pane blocks sending, shows the banner and records the breach once.
- [ ] **GF43** The split and pop-out lack the session notices: status line, loading bar, session header and goal; todos banner; feedback, overload, credits and auth-failed; fast mode, model switch, model chat command, advisor disabled, auto mode off and mode change refused; skipped session, open elsewhere, memory limit and cleared-from; error list, session-ended hint and create error; resume from summary, context warning and recap. A failed send or sign-in shows no reason there. Split into batches when claimed. deps: GF35.
  - TS: mounted without a variant check in CS.
  - Rust: only the main pane mounts them (`app/screens.rs`); `sync_surface_banners`, `sync_notices` and `sync_memory_notice` serve only the main chat. Cmd+Opt+T in the split bumps `split.title_edit`, which only tests read.
  - Accept: a table test puts each state on the split and pop-out chat; the element appears only in that pane and its buttons act on that session.
- [ ] **GF44** The pop-out has no Activity rail: no tasks, shell output, todos or model picker.
  - TS: shown when `!isFocus && !isSplitPane` in CS, so the split deliberately has none.
  - Accept: a pop-out shows its session's rail, and focus mode hides it.
- [ ] **GF45** Transcript display settings reach only the main pane. The split lacks verbose level, clock options, timestamps, retry levers, auto-continue and the HTML preview server; the pop-out lacks the first five plus file links, card settings, transcript size and tip context. deps: GF35.
  - Rust: `app/status.rs`, `app/pill_host.rs`, `app/webview_host.rs`.
  - Accept: changing each setting updates all three panes live, and an HTML preview renders in the split.
- [ ] **GF46** A permission prompt that defaults to No takes focus while you type in a pop-out, so the next Enter or Space can deny it.
  - TS: `typing-focus.ts` keeps focus in the field.
  - Rust: `set_field_probe` and `set_focus_probe` are never set in `app/chat_window.rs`.
  - Accept: with a draft focused in a pop-out, a `defaultToNo` prompt leaves focus in the composer.
- [ ] **GF47** Find and shortcuts are incomplete: find in the split can't load older pages; the pop-out has no find bar, Cmd+Opt+T rename or focus-mode shortcut.
  - Rust: `load_older` uses the main transcript source (`app/transcripts.rs`, `app/overlays.rs`). Unconfirmed: whether Cmd/Ctrl+W works in a pop-out, whose root lacks the `ClaudiusShell` key context.
  - Accept: find reaches an older match in the split; each shortcut works in a pop-out on every platform.
- [ ] **GF48** The workflow card's Resume button does nothing in any pane, the main one included.
  - TS: `ComposerDraftProvider` in CS; `WorkflowBlock.tsx`.
  - Rust: `set_on_inject_draft` (`claudius-chat/src/view.rs`) has no caller, and nothing in `claudius-app` reads `injected_drafts`.
  - Accept: in each pane, Resume fills and focuses that pane's composer without sending.
- [ ] **GF49** Low priority. Dropping files on the whole pane, and dictation, work only in the main pane (`set_wide_drop_target` and `set_voice` in `app/composer_host.rs`). Also, no pane announces a waiting prompt again to screen readers when you return to the window: only a test calls `announce_waiting_on_return`.
  - Accept: a drop on the transcript attaches in that pane, the mic writes to that pane's draft, and hiding and showing each window announces its waiting prompt once.
- [ ] **GF50** Low priority. Session state isn't kept in step outside the main pane: sessions aren't marked read, a dead stream in a pop-out isn't revived at once on return (`visibility_changed` is never called), the pop-out's window title is fixed at open, and the split tab's dot and label ignore its live state.
  - Accept: one test per item.
- [ ] **GF51** Correct `parity/native-ui-status.md`: the `split-view`, workflow resume and waiting-prompt rows say "covered", but their tests don't check GF36 to GF38, GF41 to GF43, GF48 or GF49.

## 3. Fixes: docs

- [x] **GF13** PORT_PLAN.md's known gaps still say CC 2.1.319's rename `warning` isn't ported; R14w did it. Remove the line, and add the open `GF` items to the known gaps. — done 2026-12-30: stale line replaced by a pointer to the open `GF` items.
- [ ] **GF26** Stale notes. The module doc of `claudius-core/src/files_preview.rs` still calls serving an empty file as empty a deliberate difference (`c3f930c0f` fixed the TS), and PORT_PLAN.md describes fork and message parity as SDK 0.3.327 / 0.3.312 while the code has 0.3.358 parts. Link GF20 to GF23 there. Found by GA03.
  - Also the module doc of `claudius-mcp/src/page.rs`, which says the TS shows no error.

## 4. Audits

**For every audit: add each finding to this file as a new `GF` item, per the Rules above.**
Order: GA01 to GA03 first, since partly ported commits are where the confirmed backend gaps came from.

- [x] **GA01** Commit `007eef1d` (CC 2.1.318 / 2.1.319), item by item. GF01 to GF03 come from it. Check the rest: `/rename`, `denyInsteadOfPrompting` and the pre-approved goal tool, and the 400 ms Escape guard on permission and MCP prompts. **Add findings here.**
  - Plan (claimed 2026-12-30): List every behaviour changed by `007eef1d`, trace each one in the Rust backend and native app, and return findings ready to file.
  - Done 2026-12-30 at `6cd1dd689`, by reading only. Covered every behaviour in the commit. Backend: only GF01 to GF03. Native: filed GF14 to GF19 and GA20. Skipped: whether the TS unit tests have Rust equivalents, and input-method keys in `key_down` (CC 2.1.329; check in GA16).
- [~] **GA02** Every TS commit in `9d51930c..51f58472` (308 commits), one by one, not by identifier search. For each, name the Rust counterpart, "not applicable" or a finding. Split into batches by CC version. **Add findings here.**
  - List: `git log --no-merges --oneline 9d51930c..51f58472 -- app lib components electron`
  - Plan (claimed 2026-12-30): batches of about 32, oldest first. Batch 1: `88705b112` to `d2955de15` (31 commits, CC 2.1.314 to 2.1.319).
  - Batch 1 done 2026-12-30 at `e9011c2c7`, by reading only: all 31 commits. Filed GF31 to GF34 and GA22. `007eef1d` is GA01. Batch 2 (claimed 2026-12-30): the next 34 commits, `50b78b5c9` to `be81a172b` (CC 2.1.319 to 2.1.323).
  - Batch 2 done 2026-12-30 at `ce869b2bf`, by reading only: all 34 commits. Filed GF52 and GF53. Extra for GF43: the resume-from-summary offer.
  - Batch 3 (claimed 2026-12-30): the next 36 commits, `688d32a67` to `a5d9f9bb4` (CC 2.1.323 to 2.1.328).
  - Batch 3 done 2026-12-30 at `fdf9c9b0f`, by reading only: all 36 commits. No backend gap; filed GF68 to GF75. Not checked: the auto-continue cancel patch, the `/add-dir` toast, Escape in the restore dialog, the backend `writable` probe, `override_audits`, and the wording of YAML errors.
  - Batch 4 (claimed 2026-12-30): commits 103 to 140 of the list (CC 2.1.328 on).
  - Batch 4 done 2026-12-30 at `b71b94615`, by reading only: all 38 commits. Filed GF81 to GF89. Unconfirmed: whether the "Other" box aligns right-to-left.
  - Batch 5 (claimed 2026-12-30): commits 141 to 180 of the list.
- [x] **GA03** The same for `51f58472..HEAD` (64 commits at `a2f9373a`; it includes work done on the port branch). Also file the "Not ported" list under TODO.md R15 where it still applies. **Add findings here.**
  - Plan (claimed 2026-12-30): First batch: the oldest 32 of the 64 commits. Classify each as counterpart, not applicable or finding.
  - Second batch (claimed 2026-12-30): the newest 32 commits, `0fe1fe8e6` to `19765fdac`, run alongside the first.
  - First batch done 2026-12-30 at `6cd1dd689`, by reading only: all 32 commits and the R15 "Not ported" list. Filed GF20 to GF26 and GA21. From the R15 list, unnamed rows are dropped (the SDK filters them out) and the "Sandbox off" doctor row is already implemented. Skipped: visual checks, and whether each TS test has a Rust equivalent.
  - Second batch done 2026-12-30 at `0b019e84d`, by reading only: all 32 commits. Filed GF27 to GF30. Not read: the native window-button code (`traffic_lights.rs`) and `claudius-bundle/src/plist.rs`. All 64 commits are covered.
- [~] **GA04** Settings: for every key in the native settings catalog, find what reads it and changes behaviour. A key that is only saved is a finding, as in GF08. **Add findings here.**
  - Plan (claimed 2026-12-30): take each key in the native settings catalog, find what reads it in the TS and in Rust (backend and native), and whether a change applies live or only to new sessions as in the TS.
- [x] **GA05** Server events: for each event type and optional field the TS sends, find the Rust code that sends it, not just the client code that reads it, as in GF02. **Add findings here.**
  - Plan (claimed 2026-12-30): list every event type and optional field in `lib/shared/events.ts`, find where the TS sends each one and under what condition, then the Rust code that sends it.
  - Done 2026-12-30 at `2eb894e33`, by reading only: every event type, including the notifications, schedule and voice streams. No event type is missing, none is sent only by Rust, and replay buffering matches. Filed GF62 to GF67. The reverse check was a grep for literal type names. Not compared: the wording of voice upstream errors.
- [ ] **GA06** Injected specs: list the `ported` and passing specs that inject events or mock routes, and check the backend really produces what they inject. **Add findings here.**
- [x] **GA07** Agent SDK options, field by field: what `session.ts` passes to `query()` against what Rust passes, including env vars and per-scope settings. **Add findings here.**
  - Plan (claimed 2026-12-30): list every field and env var the TS passes to `query()`, per session kind, then the Rust value and the condition for it.
  - Done 2026-12-30 at `8164120d9` against SDK 0.3.358, by reading only: every option for all 7 `query()` callers. The values the app sets match. Filed GF90 to GF94 and GA25. Not done: a comparison of live arguments and environment, and Windows paths.
- [x] **GA08** Session and background behaviour without a route: timers, cleanup, restarts, boot tasks and notifications, comparing conditions line by line, as in GF01. **Add findings here.**
  - Include every place that treats `subtype: "success"` as a clean turn, and its `is_error` handling (see GF52).
  - Plan (claimed 2026-12-30): list every timer, sweep, boot task and retry limit in `lib/server`, then compare its condition, interval and cleanup with the Rust one.
  - Done 2026-12-30 at `b71b94615`, by reading only: every timer, sweep, limit, boot task and restart path. Timer values and guards match almost everywhere. Filed GF76 to GF80. By grep only: the updater's `apply`, PR badge, git, docker, doctor, connectivity and preview download. Not covered: `customization-build` and the session-titles cache.
- [ ] **GA09** MCP and plugins: connection states, approval, OAuth, config scopes, install, update and errors. **Add findings here.**
- [ ] **GA10** Accounts, OAuth and sign-in: login, refresh, expiry, switching and account pinning. **Add findings here.**
- [ ] **GA11** Voice: streaming, stop and error handling, language, and platform support (settles GF12). **Add findings here.**
- [ ] **GA12** Updater: the web updater, the native self-update, and failure recovery. **Add findings here.**
- [ ] **GA13** Native chat and composer, component by component against `components/chat/**`: every button, menu, hover action, empty state and error state. **Add findings here.**
  - Check that a leading `/mcp__server__prompt` that isn't listed yet is sent on Enter (CC 2.1.336); the composer seems to have no such check.
- [ ] **GA14** The other native pages, panels and overlays, control by control. The first audit only matched names and text. Split by page. **Add findings here.**
- [ ] **GA15** Automatic client behaviour: every effect in `lib/client/**` that acts without a click (visibility, focus, timers, polling), as in GF07. **Add findings here.**
  - Check that every native poll respects both resting states, the app's and the client's (see GF29).
- [ ] **GA16** Keyboard shortcuts: every default binding, its scope and its conflicts, on each platform. **Add findings here.**
- [ ] **GA17** Theme colours, light and dark, against `app/globals.css`. **Add findings here.**
- [ ] **GA18** Work outside the audited branch: `gitlab/main` (229 commits not in HEAD), the stashes, and the clones in `rust/target/par`. Read only; delete nothing. **Add findings here.**
- [ ] **GA19** Runtime check, by the user or from a terminal outside the desktop app: `bun run test:e2e:rust`, then use the native app for visual fidelity, performance, VoiceOver and IME. See also TODO.md section 9. **Add findings here.**
- [x] **GA20** Everything `ChatSurface` mounts and handles, against the native split pane and pop-out window. Neither draws the session header, feedback, auth-failed, overload or notice strips. Filed from GA01. **Add findings here.**
  - Also from GA03: `OpenElsewhereNotice` and `MemoryIndexLimitNotice` are mounted only in the main pane (`claudius-app/src/screens.rs`).
  - Plan (claimed 2026-12-30): list what `ChatSurface` mounts and handles per variant, then check each one in the main, split and pop-out panes, skipping GF14, GF15 and GF19.
  - Done 2026-12-30 at `e9011c2c7`, by reading only: every element, listener, shortcut and automatic effect of `ChatSurface` in the main, split and pop-out panes. Filed GF35 to GF51 and GA23. Not traced per pane: prompt colour, prose width and reduced motion.
- [ ] **GA21** The SDK's transcript functions at 0.3.358 (`listSessions`, `getSessionInfo`, `getSessionMessages`, `forkSession`) against the Rust ones, function by function. The R15 list missed GF20 and part of GF21, so there may be more. Filed from GA03. **Add findings here.**
- [x] **GA22** Ported code that only tests call: every `pub` function, setter and view in `rust/` with no caller outside tests, checked for a missing connection. GF14, GF30, GF31 and GF32 are all this pattern, which neither an identifier search nor a passing test catches. Filed from GA02. **Add findings here.**
  - Plan (claimed 2026-12-30): a script lists the candidates, then each one is read against the TS caller.
  - Done 2026-12-30 at `5e57c77df`, by reading and a scan of 871 files and 21,927 definitions: 1,461 with no caller outside tests, 521 left after dropping fixtures and accessors, about 200 looked up and 50 read. The rest were judged by name only. Filed GF54 to GF61 and GA24; GF48 and GF49 came up again.
  - It can't catch trait and render code, common names, code called behind a condition that never holds, or features never ported.
  - For GF61: core `accounts::should_warn_token_expiring`, `base_divergence_label`, `events::pick_spinner_verb`, `scrub_host_env`, `prompt_caching_off`, `own_request_cert_failure_hint`, `managed_rules_only_from_sources`, `Session::edit_queued` with `update_by_uuid`, `queue_db::clear_all`, `transcript_has_missing_parent`; client `start_sessions_poll`; app `rewind_timeout_message`, `describe_api_retry`, `reply_html_pane_spec`, `rules::outgoing_prompt_text`, `count_diff_lines`, `org_decision_toggle_error`, `escape_denies`, `model_deprecation_date`, `Overlay::on_minimize`, `viewer_rows_from_session_rows`.
  - Not checked: what the plugin page shows when a reply has no error text, and what happens when a chat row can't be drawn (`UNRENDERABLE_MESSAGE_NOTE` is unused).
  - Add to GF61: `escape_denies_with_typing`, `escape_cancels` and `is_before_prompt_armed` in `claudius-prompts` (from GA02).
- [ ] **GA23** What `app/layout.tsx` gives every window (updater banner, What's New, command palette, shortcut help, pane labels), in the native pop-out. Also per pane: prompt colour, prose width and reduced motion. Filed from GA20. **Add findings here.**
- [ ] **GA24** The `covered` rows in `parity/native-ui-status.md` whose only evidence is a crate-level test (`u42_parity`, `u43_parity`, `u44_parity`): check that the app really connects each one. GF14, GF48, GF49 and GF54 to GF56 all sat behind such rows. Filed from GA22. **Add findings here.**
- [ ] **GA25** Control calls to a running CLI (`setModel`, `applyFlagSettings`, `setMcpServers`, permission mode, effort and the rest), field by field. Filed from GA07. **Add findings here.**

## 4b. Speed, memory and size (requested by the user, 2026-12-30)

Goal: a faster, lighter and smaller app with **all functionality kept**. Rules for every `GP` item:

- Measure before and after on the same machine and data, and record both in [parity/perf.md](parity/perf.md). No gain above the noise: don't merge it; close the item with the figures.
- No feature, format or parity change to get a gain. A trade-off the user would notice becomes a `[?]` item.
- Reuse `rust/scripts/perf/` (backend benchmarks and memory budget). Earlier work: TODO.md F01 to F07 (backend), I46 (sluggish long chat, on the TS backend) and N13 to N19 (bundle size). Don't redo it, and don't reopen a `[-]` item without new figures.
- Use synthetic transcripts (`gen-transcripts.mjs`), never the user's real sessions. Timings need a quiet machine: record the load average, and don't time while another build runs.

- [ ] **GP01** Baseline for the native app, which has no benchmark harness: time to first window, time to open a chat, idle memory (RSS and footprint) and idle CPU, per-page memory, and binary size by crate. Do this first; the other native items compare against it.
  - Accept: a repeatable script in `rust/scripts/perf/`, two runs that agree within the noise, and a table in `parity/perf.md`. If it needs a window on screen, say so and give the user the command.
- [ ] **GP02** Long-session check, native app: 1k, 10k and 50k messages, a transcript of about 100 MB, large tool outputs and many images. Measure opening, loading older messages, scrolling, find, typing delay, Enter to layout, streaming a reply, switching tabs, and memory after each. deps: GP01.
  - Accept: figures for each size, and whether the cost grows with session length. File every slow or growing case as its own `GP` item.
- [ ] **GP03** Long-session check, backend: a live session fed thousands of turns, tasks and tool calls through the fake CLI, plus reconnects, resumes and several open sessions. Look for memory that never comes back (replay buffer, task and agent maps, caches, subscribers) and for work that grows with history.
  - Accept: a soak test with memory and CPU over time; memory settles after the sessions close. File each leak or growing cost as its own `GP` item.
  - Leads from GA08: stream channels have no size limit, so a slow client buffers without end; `subagent_msgs` has no limit on tasks (same in the TS); `persist_task` writes SQLite while holding the session lock; transcript replay and `git` block async workers.
- [ ] **GP04** Native startup time: find what runs before the first window (database, migrations, fonts, themes, syntax grammars, workspace and session listing) and defer or parallelize what isn't needed to draw it. deps: GP01.
- [ ] **GP05** Typing and Enter delay in a long chat: a keystroke must not redo layout, markdown or snapshot work for the transcript. The user already reported this once on the Electron app (TODO.md I46). deps: GP02.
- [ ] **GP06** Rendering cost while streaming and scrolling: rows re-parsed or re-measured without changing, highlighting of blocks off screen, and markdown parsed twice when a row is created (PORT_PLAN.md notes it). deps: GP02.
- [ ] **GP07** Idle CPU and battery: timers, polls and animations that keep running when the window is hidden or nothing changes, in the native app and the backend. Keep the TS's visible behaviour. deps: GP01.
- [ ] **GP08** Native memory: transcripts kept for tabs that aren't shown, decoded images, highlighter and font caches, and duplicate copies between client, store and view. Bound each cache. deps: GP01, GP02.
- [ ] **GP09** Backend memory: re-run the F07 budget on the current tip, then look at the largest holders at idle, held and peak. deps: GP03.
  - Leads from GA08: never pruned while the process runs: `thinking_recovery_attempts`, `dead_restart_attempts`, and the notification bus's `last_user_input_at`, `per_workspace` and changelog entries. Each scheduled run keeps all its events and transcript in memory.
- [ ] **GP10** Backend speed: re-run `rust/scripts/perf/` on the current tip, compare with the recorded results, fix any regression, then take the slowest routes (listing, search, cost, git).
- [ ] **GP11** Native binary size (about 90 MB stripped): break it down by crate, then try release settings (`codegen-units`, fat LTO, `opt-level` per crate), unused features, duplicate dependency versions, and compressed syntax grammars and assets. Check that a setting doesn't cost speed, and that `panic = "abort"` is safe before trying it. deps: GP01.
- [ ] **GP12** Server binary size (about 25 MB stripped): the same breakdown and options, including embedded UI, data tables and Unicode data.
- [ ] **GP13** Shipped bundle size: list what is in the current `Claudius.app` and the native package after N13 to N19, largest first, including the bundled `claude` CLI, and file a `GP` item for each part that can be dropped, shared or compressed.
- [ ] **GP14** Keep the gains: size and memory limits checked in CI with a clear failure message, set from the final figures. deps: GP09, GP11, GP12.

## 5. Known and deferred (tracked in TODO.md, not repeated as tasks)

- Rust in tagged releases, signing, the real update test, and Rust as the default: U20a, U20f, U19h, T01 to T03.
- Native Customize UI: U17. Docker, Tracker, Database, Notebooks and Pipeline pages: U14g.
- Native Windows and Linux packages: U20h.
- `POST /api/heapdump` answers 501, since there is no Node runtime.
