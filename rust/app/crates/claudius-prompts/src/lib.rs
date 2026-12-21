//! The prompt cards (U08): what a live turn blocks on until the user
//! answers it.
//!
//! - [`permission`]: `PermissionPrompt.tsx` (the rule preview, the
//!   auto-mode tip, deny with feedback, the queue count).
//! - [`plan`]: `PlanOverlay.tsx`, `PlanModeBanner.tsx` and the decisions and
//!   toasts `ChatSurface.tsx` wires to them.
//! - [`elicitation`]: `lib/shared/elicitation.ts` and
//!   `McpElicitationPrompt.tsx` (the schema-driven form, the sign-in link).
//! - [`ask`]: `AskUserQuestionPrompt.tsx`, `formatAskAsPrompt` and the
//!   resurrected modal.
//! - [`preview_html`]: the HTML preview (U08b), sanitized (no WebView: the
//!   TS never runs its scripts either); [`preview_css`] its inline-style
//!   subset, [`preview_layout`] the tree the native renderer draws (U08g),
//!   [`preview_svg`] its inline SVG (U08h), [`preview_border`] its boxes'
//!   per-side, dotted, double and 3-D borders (U08k, U08k3).
//! - [`unicode`], [`arm`]: the shared guards (hidden characters, the arm
//!   window, typing focus).
//! - [`target`]: [`target::PromptTarget`], what the cards read and call.
//!
//! The modules above are pure (no GPUI); [`view`] puts them on screen.
pub mod announce;
pub mod arm;
pub mod ask;
pub mod elicitation;
pub mod oblique;
pub mod permission;
pub mod plan;
pub mod preview_border;
pub mod preview_css;
pub mod preview_html;
pub mod preview_layout;
pub mod preview_svg;
pub mod target;
pub mod unicode;
pub mod view;

pub use target::{
    Act, FixturePromptSource, FixturePrompts, PromptSource, PromptState, PromptTarget,
};
pub use view::ChatPrompts;
