//! gpui-kit's own test API (`gpui_kit::test`, its `test-support` feature),
//! for elements registered with `.test_support()`: find, click, drag and
//! press by element id ([`TestWindowExt`], on `Window`), the AccessKit role
//! and label queries ([`TestQueryExt`]: `find_by_label`,
//! `find_all_by_role`), step-wise pointer and key events
//! ([`TestEventExt`]), IME composition through an input handler
//! ([`TestInput`]: `compose_text`, `commit_text`), and paint-time text
//! observation ([`TestTextExt`]: `.test_text()`, `.test_alt_text()`,
//! [`TextSnapshot`]).
//!
//! The native UI's elements carry `debug_selector`s, not `.test_support()`
//! registrations, so [`crate::Drive`] is the everyday driver; these are for
//! role and name queries on the controls that opt in (U22's `pressable`
//! can), for opting plain text elements into [`crate::Drive::drawn_text`],
//! and for `claudius_a11y::probe` where they don't.

pub use gpui_kit::base::TestTextExt;
pub use gpui_kit::base::test_support::TextSnapshot;
pub use gpui_kit::test::{
    ClickOptions, ElementSnapshot, ScopedWindow, TestAppContextExt, TestEventExt, TestInput,
    TestQueryExt, TestSupportExt, TestWindowExt,
};
