//! The chat transcript (U05): `components/chat/MessageList.tsx` and the row
//! components it renders, over `claudius_client::ChatState`.
//!
//! - [`rows`]: the list's decisions as data, no GPUI ([`rows::rows`]);
//!   [`cards`] the tool cards' (U06), over the TS helpers in [`tool_text`].
//! - [`verbose`]: the port of `lib/shared/verbose.ts`.
//! - [`text`]: the string helpers the rows call.
//! - [`source`]: [`source::TranscriptSource`], where the states come from;
//!   [`fixture`] replays recorded logs, [`script`] writes them as code.
//! - [`view`]: [`view::TranscriptView`], the virtualized list on screen;
//!   [`markdown`] keeps the parsed markdown near the viewport, after
//!   `Markdown.tsx`'s pre-passes in [`prepass`]; [`rate_limit`] is the
//!   rate-limit pill's lines.
//! - [`markdown_a11y`]: the markdown's text as accessibility nodes (U22f),
//!   which `TextView` doesn't write; [`text_a11y`] the text drawn without
//!   markdown (U22f4).
//! - [`tips`] and [`spinner`]: the working row's rotating tip and retry
//!   line (U27); [`message_actions`]: a prompt's Copy, Restore files and
//!   Rewind here.
//! - [`splash`]: the new-session splash's chips and greeting (T07b2d).
pub mod bang;
pub mod cards;
pub mod clock;
pub mod find_highlight;
pub mod fixture;
pub mod inline_code;
pub mod link_cwd;
pub mod markdown;
pub mod markdown_a11y;
pub mod markdown_preview;
pub mod math;
pub mod message_actions;
pub mod peer_source;
pub mod prepass;
pub mod rate_limit;
pub mod rows;
pub mod script;
pub mod scroll_gate;
pub mod source;
pub mod spinner;
pub mod splash;
pub mod text;
pub mod text_a11y;
pub mod tips;
pub mod tool_text;
pub mod verbose;
pub mod view;

pub use clock::{ClockOptions, HourCycle};
pub use find_highlight::{FindHighlight, PaintedFindHit, SearchableRow};
pub use source::{TranscriptChange, TranscriptSource};
pub use view::TranscriptView;
