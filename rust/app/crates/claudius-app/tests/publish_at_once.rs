//! A change on a quiet chat is shown at once (GP35), not a frame later.

#[path = "support/gate.rs"]
mod gate;

use std::sync::Arc;
use std::time::{Duration, Instant};

use claudius_app::chat::{LiveChat, PUBLISH_EVERY};
use claudius_app::tab_store::TabPage;
use gate::Gated;

#[test]
fn a_quiet_chat_shows_a_change_at_once() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let (chat, _ui) = LiveChat::spawn_on(
        rt.handle(),
        Arc::new(Gated::new()),
        "wks_a",
        "http://localhost/wks_a?new=1",
        "/wks_a",
        TabPage::new(),
    );
    let mut changes = chat.changes();
    // The quickest of some, for a busy machine.
    let quickest = (0..20)
        .map(|_| {
            std::thread::sleep(Duration::from_millis(50));
            let begun = Instant::now();
            let seq = chat.act(|_, _| Vec::new());
            rt.block_on(changes.wait_for(|s| s.applied >= seq)).unwrap();
            begun.elapsed()
        })
        .min()
        .unwrap();
    eprintln!("from the call to its snapshot: {quickest:?}");
    assert!(quickest < PUBLISH_EVERY / 2, "{quickest:?}");
}
