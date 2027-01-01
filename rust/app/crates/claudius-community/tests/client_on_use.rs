//! GP29: the chat server's client is made by the first request, not while
//! the app starts. One test: the count is the process's.

use std::sync::atomic::Ordering;

use claudius_community::data::{CLIENTS_BUILT, ChatHttp};
use claudius_transport::{Request, Transport as _};

#[tokio::test]
async fn the_first_request_makes_the_client_and_the_others_share_it() {
    let http = ChatHttp::new();
    let same = http.shared();
    assert_eq!(CLIENTS_BUILT.load(Ordering::Relaxed), 0);
    // Nobody listens on port 1.
    for t in [&same, &http.shared()] {
        assert!(
            t.send(Request::get("http://127.0.0.1:1/rooms"))
                .await
                .is_err()
        );
    }
    assert!(
        http.send(Request::get("http://127.0.0.1:1/rooms"))
            .await
            .is_err()
    );
    assert_eq!(CLIENTS_BUILT.load(Ordering::Relaxed), 1);
}
