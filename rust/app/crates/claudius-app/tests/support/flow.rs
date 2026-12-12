//! What the flow ports share (U21f): a Playwright page as a shell in a test
//! window, the spec helpers every chat spec repeats (`mockChatBackend`'s
//! five routes, `fill`, the bound session), and the transcript's scroll
//! geometry. `#[path]`-included after `canned` and `world`.
//!
//! `flow_chat_smoke.rs` (U21d) still carries its own copies of the first
//! few.
#![allow(dead_code)] // each includer uses a different part

use std::sync::Arc;
use std::time::Duration;

use claudius_app::data::ShellData;
use claudius_app::shell::{Appearance, Shell};
use claudius_app::store::LocalStore;
use claudius_client::types::Role;
use claudius_gpui_theme::ThemeName;
use claudius_ui_driver::Drive as _;
use gpui::{
    Entity, Modifiers, ScrollDelta, ScrollEvent, ScrollSource, TestAppContext, TouchPhase,
    VisualTestContext, point, px, size,
};
use serde_json::Value;

use crate::canned::{CannedShellData, CannedTransport, Reply};
use crate::world::World;

/// A wait's limit: the specs' own timeouts are 5 to 30 s.
pub const LIMIT: Duration = Duration::from_secs(30);

/// Playwright's viewport (playwright.config.ts): 1280 x 800.
pub const VIEWPORT: (f32, f32) = (1280., 800.);

/// A page: the shell in a test window of the viewport's size over `data`,
/// with the store file `store` (a browser context's `localStorage`: a new
/// name is a fresh context, the same name a reload).
pub fn page<'a>(
    app: &'a mut TestAppContext,
    w: &World,
    data: Arc<dyn ShellData>,
    store: &str,
) -> (Entity<Shell>, &'a mut VisualTestContext) {
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let store = LocalStore::open(w.root.path().join(store));
    let (shell, cx) =
        claudius_ui_driver::window(app, size(px(VIEWPORT.0), px(VIEWPORT.1)), |window, cx| {
            Shell::with_store(data, Appearance::Fixed(ThemeName::Dark), store, window, cx)
        });
    cx.settle();
    (shell, cx)
}

/// A page whose chat and strip are on the canned transport `t`.
pub fn canned_page<'a>(
    app: &'a mut TestAppContext,
    w: &World,
    t: &CannedTransport,
    store: &str,
) -> (Entity<Shell>, &'a mut VisualTestContext) {
    let data: Arc<dyn ShellData> = Arc::new(CannedShellData::new(w.data.clone(), t.clone()));
    page(app, w, data, store)
}

/// Closes the page's window (its chat unmounts, its stream closes).
pub fn close(cx: &mut VisualTestContext) {
    cx.update(|window, _| window.remove_window());
    cx.run_until_parked();
}

/// The chat specs' own `mockChatBackend(page, events)`: the session POST
/// answers `session_id`, its stream is `events` as written (no trailing
/// `ready`, unlike `helpers/mock-chat.ts`), and open-tabs, pending-prompts
/// and limits answer empty.
pub fn spec_backend(t: &CannedTransport, session_id: &str, events: Vec<Value>) {
    let id = session_id.to_owned();
    t.route("**/api/sessions", move |r| {
        (r.method == "POST").then(|| Reply::json(serde_json::json!({ "id": id }).to_string()))
    });
    t.route(
        &format!("**/api/sessions/{session_id}/stream*"),
        move |_| Some(Reply::sse(&events)),
    );
    side_routes(t, session_id);
}

/// The three side endpoints every chat spec mocks the same way.
pub fn side_routes(t: &CannedTransport, session_id: &str) {
    t.route("**/api/sessions/open-tabs", |_| {
        Some(Reply::json(r#"{"activeId":null,"tabs":[]}"#))
    });
    t.route(
        &format!("**/api/sessions/{session_id}/pending-prompts"),
        |_| Some(Reply::json(r#"{"asks":[],"permissions":[]}"#)),
    );
    t.route("**/api/limits*", |_| {
        Some(Reply::json(
            r#"{"limits":{"sessionUsd":0,"projectDailyUsd":0}}"#,
        ))
    });
}

/// `expect(composer).toBeEnabled()`: `prompt-input` drawn and enabled (the
/// chat is ready and the box bound to its session).
pub fn open_composer(shell: &Entity<Shell>, cx: &mut VisualTestContext) {
    cx.wait_until_real("the composer, enabled", LIMIT, |cx| {
        cx.drawn("prompt-input")
            && cx.read(|cx| {
                shell.read(cx).composer().is_some_and(|c| {
                    let v = c.read(cx);
                    v.model().session_id().is_some() && !v.model().input_disabled(v.session())
                })
            })
    });
}

/// `locator.fill(text)`: focus the box, clear it, type.
pub fn fill(cx: &mut VisualTestContext, text: &str) {
    cx.click("prompt-input");
    cx.press("cmd-a backspace");
    if !text.is_empty() {
        cx.simulate_input(text);
    }
    cx.settle();
}

/// `expect(composer).toHaveValue(..)`'s value.
pub fn box_text(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> String {
    cx.read(|cx| {
        let c = shell.read(cx).composer().expect("the composer");
        c.read(cx).model().value().to_owned()
    })
}

/// The live chat's bound session, once it is ready (the TS writes it into
/// the URL as `?session=`).
pub fn ready_session(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<String> {
    cx.read(|cx| {
        let st = shell.read(cx).live_chat()?.state();
        st.session_id
            .clone()
            .filter(|id| st.ready && !id.is_empty())
    })
}

/// How many of the chat's messages have `text` in a block
/// (`page.getByText(text)`'s count, on the model; the transcript is checked
/// as drawn by its selector).
pub fn messages_saying(shell: &Entity<Shell>, cx: &mut VisualTestContext, text: &str) -> usize {
    cx.read(|cx| {
        shell.read(cx).live_chat().map_or(0, |c| {
            c.state()
                .messages
                .iter()
                .filter(|m| format!("{:?}", m.blocks).contains(text))
                .count()
        })
    })
}

/// The role of the chat's message `uuid`, if it has it
/// (`[data-message-uuid="<uuid>"]` attached): its own uuid, or one folded
/// into it.
pub fn message_role(shell: &Entity<Shell>, cx: &mut VisualTestContext, uuid: &str) -> Option<Role> {
    cx.read(|cx| {
        let chat = shell.read(cx).live_chat()?;
        let st = chat.state();
        st.messages
            .iter()
            .find(|m| {
                m.uuid == uuid
                    || m.folded_sdk_uuids
                        .as_ref()
                        .is_some_and(|f| f.contains(uuid))
            })
            .map(|m| m.role)
    })
}

/// The shown transcript's rows, by key (`m:<uuid>` a message's row,
/// `s:<uuid>` a system row), in the order they are drawn.
pub fn row_keys(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Vec<String> {
    cx.read(|cx| {
        let s = shell.read(cx);
        let Some(view) = s.chat_tab().and_then(|t| s.chat_view(&t)) else {
            return Vec::new();
        };
        let rows = &view.read(cx).transcript().rows;
        rows.iter().map(|r| r.key()).collect()
    })
}

/// The transcript's scroll geometry, as the specs' `scrollMetrics` reads
/// the MessageList's scroll container.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Metrics {
    pub scroll_top: f32,
    pub dist_from_bottom: f32,
    pub scroll_height: f32,
    pub client_height: f32,
}

pub fn scroll_metrics(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<Metrics> {
    cx.read(|cx| {
        let s = shell.read(cx);
        let view = s.chat_view(&s.chat_tab()?)?;
        let list = view.read(cx).list_state().clone();
        let max = f32::from(list.max_offset_for_scrollbar().y);
        let top = -f32::from(list.scroll_px_offset_for_scrollbar().y);
        let client = f32::from(list.viewport_bounds().size.height);
        Some(Metrics {
            scroll_top: top,
            dist_from_bottom: max - top,
            scroll_height: max + client,
            client_height: client,
        })
    })
}

/// A wheel scroll over the transcript, as a reader scrolls: positive `dy`
/// toward the top.
pub fn wheel(cx: &mut VisualTestContext, dy: f32) {
    let b = cx.bounds("transcript");
    cx.simulate_event(ScrollEvent {
        position: b.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
        modifiers: Modifiers::default(),
        touch_phase: TouchPhase::Moved,
        source: ScrollSource::Pointer,
    });
    cx.settle();
}
