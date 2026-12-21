//! The chat composer (U07a, U07b): `components/chat/PromptInput.tsx` (the editor
//! and everything around sending), `QueueIndicator.tsx` and
//! `PromptSuggestions.tsx`, over `claudius_client::ChatState`.
//!
//! - [`rules`]: the pure TS helpers it calls (prompt history, the draft
//!   flush, the failed-send placement, markdown lists, the invisible
//!   Unicode strip, `commandNeedsSudo`, ...), replayed against the TS.
//! - [`model`]: [`model::Composer`], the component's state and handlers
//!   as a state machine (keys, history, drafts, send / queue / stop, `!`
//!   bash mode, the queue strip's actions), returning what to do.
//! - [`target`]: [`target::ComposerTarget`], what the composer reads and
//!   calls on the session; [`fixture`] implements it over claudius-chat's
//!   `FixtureTranscripts` (a sent prompt shows, the demo replies).
//! - [`view`]: [`view::ComposerView`], the GPUI view under the transcript.
//! - [`slash`], [`mention`], [`emoji`] (U07b): the pickers' pure rules
//!   (the slash command list and its fuzzy match, the `@` file / agent
//!   mentions, the `:shortcode:` table), replayed against the TS; the
//!   model keeps the open menu ([`model::PickerState`], [`model::Menu`])
//!   and the view draws it over the box.
//!
//! - [`dispatch`] (U07d, U10c): ChatSurface's `handleSend` and
//!   `runNative`, pure: the composer's send becomes the [`dispatch::Action`]s
//!   the TS performs (a native command, a slash send, a toast, the help
//!   overlay, the pending ask's decline, "Message queued.").
//!
//! - [`intake`] (U07c): the attachments' pure rules (the image tokens and
//!   checks, a dropped file's `@path`, the large pastes' ranges and the
//!   send's `inline_pastes`), replayed against the TS. A clipboard image or
//!   file paste, a file drop and the paperclip's open dialog attach through
//!   [`model::Composer::ingest`].
//!
//! - [`voice`] (U07c3): voice dictation, pure (`useVoice`'s session, the
//!   upload batches, the SSE transcript, the self-stop notice, the
//!   worklet's resampler, the join onto typed text); the model owns one,
//!   the view runs it over the host's [`view::VoiceLink`] and
//!   [`view::AudioSource`] and draws the mic button.
//!
//! - [`wide_drop`] (U07c4): the whole-chat drop zone's `dragOver`; the
//!   host's chat container takes the drops and draws the view's overlay.
//!
//! - [`resize`] (U21c2l): the drag-to-resize handle's rules
//!   (`userMaxPx`: its bounds, the reset gestures, the stored height).
//!
//! - [`focus`] (U07f, U07h): PromptInput's focus rules (the box takes focus
//!   when the session becomes ready and when the window regains focus,
//!   not from another text field or under a permission card) and the
//!   pickers' window keys, pure; the view applies them.
pub mod cleared;
pub mod dispatch;
pub mod emoji;
pub mod fixture;
pub mod focus;
pub mod intake;
pub mod mention;
pub mod model;
pub mod resize;
pub mod rules;
pub mod slash;
pub mod slash_args;
pub mod target;
pub mod view;
pub mod voice;
pub mod wide_drop;

pub use cleared::{MemSessionStorage, SessionStorage};
pub use model::{Composer, Out, SessionView};
pub use target::{ComposerTarget, Resolutions, SessionCall};
pub use view::{ComposerEvent, ComposerView, FocusProbe, HostFacts};
