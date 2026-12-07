//! The pills' host (U33): `useAutoContinueAtUsageLimit`'s read and
//! `onCancelAutoContinue`'s request (`MessageList.tsx:229-241`).

use claudius_app::pill_host::{AUTO_CONTINUE_KEY, auto_continue_of, cancel_patch};
use claudius_settings::Scope;
use claudius_settings::data::patch_request;
use serde_json::json;

#[test]
fn only_a_true_turns_it_on() {
    assert_eq!(AUTO_CONTINUE_KEY, "autoContinueAtUsageLimit");
    assert_eq!(
        auto_continue_of(&json!({"autoContinueAtUsageLimit": true})),
        Some(true)
    );
    for v in [
        json!({"autoContinueAtUsageLimit": false}),
        json!({"autoContinueAtUsageLimit": "true"}),
        json!({"autoContinueAtUsageLimit": 1}),
        json!({"autoContinueAtUsageLimit": null}),
        json!({}),
        json!({"other": true}),
        json!([true]),
        json!("autoContinueAtUsageLimit"),
        json!(true),
    ] {
        assert_eq!(auto_continue_of(&v), Some(false), "{v}");
    }
}

/// `data.settings.autoContinueAtUsageLimit` throws on a `null` settings:
/// the hook's state stays as it was.
#[test]
fn a_null_settings_leaves_it_as_it_was() {
    assert_eq!(auto_continue_of(&json!(null)), None);
}

#[test]
fn cancel_puts_a_one_key_patch_for_the_user_scope() {
    let req = patch_request(Scope::User, "/work/my app", &cancel_patch());
    assert_eq!(req.method, "PUT");
    assert_eq!(req.url, "/api/settings/full");
    assert_eq!(
        req.headers,
        [("content-type".to_owned(), "application/json".to_owned())]
    );
    assert_eq!(
        String::from_utf8(req.body.unwrap().to_vec()).unwrap(),
        r#"{"scope":"user","cwd":"/work/my app","patch":{"set":{"autoContinueAtUsageLimit":false},"unset":[]}}"#
    );
}
