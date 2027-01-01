//! GF1061: the Plugins page's Install runs `claude plugin install`, and says
//! how it ended.
#![cfg(unix)]

mod common;

use std::os::unix::fs::PermissionsExt;
use std::time::Duration;

use common::{Server, World, fake_bin, http, read_until};
use serde_json::{Value, json};

const CLI: &str = r#"#!/bin/sh
if [ "$1" != plugin ]; then exec "$FAKE" "$@"; fi
echo "$PWD $*" >> "$CALLS"
echo 'Cloning...'
case "$3" in
  good@shop) echo '{"command":"install","outcome":"ok","message":"Installed good@shop (scope: user)"}' ;;
  *) echo '{"command":"install","outcome":"failed","message":"Plugin not found in shop"}'; exit 1 ;;
esac
"#;

#[test]
fn install_runs_the_cli_and_says_how_it_ended() {
    let world = World::new();
    let cli = world.root.path().join("claude.sh");
    std::fs::write(&cli, CLI).unwrap();
    std::fs::set_permissions(&cli, std::fs::Permissions::from_mode(0o755)).unwrap();
    let calls = world.root.path().join("calls");
    let fake = fake_bin().display().to_string();
    let env = [("FAKE", fake.as_str()), ("CALLS", calls.to_str().unwrap())];
    let server = Server::spawn_args(&world, &cli, &[], &env);
    let id = server.create_session(&world);
    let mut chat = server.open_stream(&id);
    read_until(&mut chat, r#""type":"tips""#, Duration::from_secs(10));
    let input = |text: &str| -> (u16, Value) {
        let body = json!({"text": text}).to_string();
        let path = format!("/api/sessions/{id}/input");
        let (status, answer) = http(server.port, "POST", &path, &body);
        (status, serde_json::from_str(&answer).unwrap())
    };

    let (status, answer) = input("/plugin install good@shop --marketplace acme/shop");
    assert_eq!((status, &answer["ok"]), (200, &json!(true)), "{answer}");
    read_until(
        &mut chat,
        "Installed good@shop (scope: user)",
        Duration::from_secs(10),
    );

    let (status, answer) = input("/plugin install bad@shop");
    assert_eq!(
        (status, answer),
        (500, json!({"error": "Plugin not found in shop"}))
    );

    let project = std::fs::canonicalize(&world.project).unwrap();
    let want = [
        "good@shop --json --marketplace acme/shop",
        "bad@shop --json",
    ]
    .map(|a| format!("{} plugin install {a}\n", project.display()));
    assert_eq!(std::fs::read_to_string(&calls).unwrap(), want.concat());
}
