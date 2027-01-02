//! Every route that saves a settings file (`~/.claude/settings.json`,
//! `<cwd>/.claude/settings.json`, `settings.local.json`) or `.mcp.json`,
//! against the real binary:
//!
//! * [`parallel_saves_keep_every_change`] (GF89): many saves of different
//!   keys at once, MCP adds and removes among them. Each save reads the
//!   file, changes it and writes it back, so all the writers of a file have
//!   to share one lock (`withSettingsFileLock`) or one of them undoes
//!   another's change.
//! * [`odd_json_survives_a_save_as_in_the_ts`] (GF482): files holding lone
//!   surrogates, repeated and out-of-order keys and extreme numbers, with
//!   the answers and the rewritten files the TS handlers gave
//!   (`rust/scripts/settings-odd-json-golden.mjs`).
#![cfg(unix)]

mod common;

use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::Barrier;

use common::{Server, World, http};
use serde_json::{Map, Value, json};

/// Rounds of the parallel test: each fires one save of every kind.
const ROUNDS: usize = 12;
/// Padding that makes a read, change and write long enough to overlap.
const PAD: usize = 300_000;
const ADVISORS: [&str; 2] = ["claude-opus-4-8", "claude-sonnet-5"];
const STYLES: [&str; 2] = ["Concise", "Learning"];

fn read(file: &Path) -> Value {
    let text = std::fs::read_to_string(file).unwrap();
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", file.display()))
}

fn names(dir: &Path) -> Vec<String> {
    let mut n: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|n| n.contains(".json"))
        .collect();
    n.sort();
    n
}

/// Fires `requests` at once and checks that each is a 200.
fn all_at_once(port: u16, requests: &[(&str, String, String)]) {
    let start = Barrier::new(requests.len());
    std::thread::scope(|s| {
        for (method, url, body) in requests {
            let start = &start;
            s.spawn(move || {
                start.wait();
                let (status, text) = http(port, method, url, body);
                assert_eq!(status, 200, "{method} {url} {body}: {text}");
            });
        }
    });
}

#[test]
fn parallel_saves_keep_every_change() {
    let world = World::new();
    let user = world.home.join(".claude/settings.json");
    let project = world.project.join(".claude/settings.json");
    let local = world.project.join(".claude/settings.local.json");
    let mcp = world.project.join(".mcp.json");
    let pad = "x".repeat(PAD);
    // Servers the test removes, one a round.
    let old: Map<String, Value> = (0..ROUNDS)
        .map(|r| (format!("old{r}"), json!({ "command": "old" })))
        .collect();
    for f in [&user, &project, &local] {
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        let text = json!({ "pad": pad, "mcpServers": old }).to_string();
        std::fs::write(f, text).unwrap();
    }
    std::fs::write(&mcp, json!({ "pad": pad, "mcpServers": old }).to_string()).unwrap();
    // A save keeps a file's mode, and writes through a link.
    std::fs::set_permissions(&user, std::fs::Permissions::from_mode(0o600)).unwrap();
    let dotfiles = world.project.join("dotfiles.json");
    std::fs::rename(&project, &dotfiles).unwrap();
    symlink(&dotfiles, &project).unwrap();

    let server = Server::spawn(&world, &[]);
    let session = server.create_session(&world);
    let scopes = ["user", "project", "local"];
    let mut lost = Vec::new();
    for r in 0..ROUNDS {
        let mut reqs: Vec<(&str, String, String)> = Vec::new();
        let mut send = |method, url: String, body: Value| {
            let body = if body.is_null() {
                String::new()
            } else {
                body.to_string()
            };
            reqs.push((method, url, body));
        };
        for scope in scopes {
            send(
                "PUT",
                "/api/settings/full".into(),
                json!({ "scope": scope, "patch": { "set": { format!("key{r}"): r } } }),
            );
            send(
                "POST",
                "/api/settings/permissions".into(),
                json!({ "scope": scope, "ruleDelta": { "kind": "deny", "add": [format!("Read(./d{r})")] } }),
            );
            send(
                "POST",
                "/api/settings/additional-dirs".into(),
                json!({ "scope": scope, "add": [format!("/dir{r}")] }),
            );
            send(
                "POST",
                "/api/hooks".into(),
                json!({ "scope": scope, "event": "PreToolUse", "group": {
                    "matcher": format!("M{r}"), "hooks": [{ "type": "command", "command": "true" }] } }),
            );
            send(
                "POST",
                "/api/plugins".into(),
                json!({ "kind": "toggle", "scope": scope, "pluginId": format!("p{r}@m"), "enabled": true }),
            );
            send(
                "POST",
                "/api/mcp".into(),
                json!({ "scope": scope, "name": format!("new{r}"), "config": { "command": "new" } }),
            );
            send(
                "DELETE",
                format!("/api/mcp/old{r}?scope={scope}"),
                Value::Null,
            );
        }
        send(
            "POST",
            "/api/settings/skill-overrides".into(),
            json!({ "name": format!("skill{r}"), "value": "off" }),
        );
        send(
            "POST",
            "/api/settings/auto-mode".into(),
            json!({ "patch": { format!("auto{r}"): [r] } }),
        );
        send(
            "PUT",
            "/api/community/prefs".into(),
            json!({ "nick": format!("nick{r}") }),
        );
        // A session's own saves.
        send(
            "POST",
            format!("/api/sessions/{session}/advisor"),
            json!({ "model": ADVISORS[r % 2] }),
        );
        send(
            "PATCH",
            format!("/api/sessions/{session}/output-style"),
            json!({ "outputStyle": STYLES[r % 2] }),
        );
        all_at_once(server.port, &reqs);
        // One save of its kind a round, so its value is this round's.
        let (u, l) = (read(&user), read(&local));
        for (v, key, want) in [
            (&u, "communityNick", format!("nick{r}")),
            (&u, "advisorModel", ADVISORS[r % 2].to_owned()),
            (&l, "outputStyle", STYLES[r % 2].to_owned()),
        ] {
            if v[key] != json!(want) {
                lost.push(format!("{key} {r}"));
            }
        }
    }

    let mut check = |ok: bool, what: String| {
        if !ok {
            lost.push(what);
        }
    };
    let has = |list: &Value, item: Value| list.as_array().is_some_and(|l| l.contains(&item));
    for (scope, file) in scopes.into_iter().zip([&user, &project, &local]) {
        let v = read(file);
        check(
            v["pad"] == json!(pad),
            format!("{scope}: the untouched key"),
        );
        for r in 0..ROUNDS {
            let at = |what: &str| format!("{scope}: {what} {r}");
            check(v[format!("key{r}")] == json!(r), at("settings key"));
            let p = &v["permissions"];
            let rule = json!(format!("Read(./d{r})"));
            check(has(&p["deny"], rule), at("deny rule"));
            let dir = json!(format!("/dir{r}"));
            check(has(&p["additionalDirectories"], dir), at("folder"));
            let hook = v["hooks"]["PreToolUse"]
                .as_array()
                .is_some_and(|l| l.iter().any(|g| g["matcher"] == json!(format!("M{r}"))));
            check(hook, at("hook"));
            check(
                v["enabledPlugins"][format!("p{r}@m")] == json!(true),
                at("plugin"),
            );
            if scope == "project" {
                let o = &v["skillOverrides"][format!("skill{r}")];
                check(*o == json!("off"), at("skill"));
                continue; // its MCP servers are `.mcp.json`'s
            }
            if scope == "user" {
                check(
                    v["autoMode"][format!("auto{r}")] == json!([r]),
                    at("auto mode"),
                );
            }
            let servers = &v["mcpServers"];
            check(servers.get(format!("new{r}")).is_some(), at("MCP add"));
            check(servers.get(format!("old{r}")).is_none(), at("MCP remove"));
        }
    }
    let servers = read(&mcp)["mcpServers"].clone();
    for r in 0..ROUNDS {
        check(
            servers.get(format!("new{r}")).is_some(),
            format!(".mcp.json: MCP add {r}"),
        );
        check(
            servers.get(format!("old{r}")).is_none(),
            format!(".mcp.json: MCP remove {r}"),
        );
    }
    assert!(lost.is_empty(), "{} lost changes: {lost:#?}", lost.len());

    let mode = std::fs::metadata(&user).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600, "every save kept the mode");
    assert_eq!(std::fs::read_link(&project).unwrap(), dotfiles);
    // No temp file is left behind.
    assert_eq!(names(user.parent().unwrap()), ["settings.json"]);
    assert_eq!(
        names(project.parent().unwrap()),
        ["settings.json", "settings.local.json"]
    );
    assert_eq!(names(&world.project), [".mcp.json", "dotfiles.json"]);
}

#[test]
fn odd_json_survives_a_save_as_in_the_ts() {
    let fx: Value =
        serde_json::from_str(include_str!("fixtures/settings_odd_json_golden.json")).unwrap();
    let odd = fx["odd"].as_str().unwrap();
    let mut world = World::new();
    // The recorder's root is a real path, and the answers name the files as
    // `$HOME` spells them: macOS's temp folder is behind a link (`/var`).
    let root = world.root.path().canonicalize().unwrap();
    world.home = root.join("home");
    world.config = root.join("config");
    let files: Vec<(&String, PathBuf)> = fx["files"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(k, f)| (k, root.join(f.as_str().unwrap())))
        .collect();
    let server = Server::spawn(&world, &[]);
    let cases = fx["cases"].as_array().unwrap();
    let mut differing = Vec::new();
    for c in cases {
        for (_, f) in &files {
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, odd).unwrap();
        }
        let s = |k: &str| c[k].as_str();
        let (method, url, body) = (
            s("method").unwrap(),
            s("url").unwrap(),
            s("body").unwrap_or_default(),
        );
        let (status, text) = http(server.port, method, url, body);
        let text = text.replace(root.to_str().unwrap(), "$ROOT");
        let mut changed = Map::new();
        for (k, f) in &files {
            let now = std::fs::read_to_string(f).unwrap();
            if now != odd {
                changed.insert((*k).clone(), Value::String(now));
            }
        }
        let mut why = Vec::new();
        if json!(status) != c["status"] {
            why.push("status");
        }
        // No plugin that is installed declares these options, so the list
        // leaves their values out.
        let undeclared = r#""options":{"o\ud83d":"\ude00","n":1000}"#;
        let is_list = (method, url) == ("GET", "/api/plugins");
        let want = s("text").map(|want| match is_list {
            true => want.replace(undeclared, r#""options":{}"#),
            false => want.to_owned(),
        });
        if want.is_some_and(|want| want != text) {
            why.push("answer");
        }
        if Value::Object(changed) != c["changed"] {
            why.push("files");
        }
        if !why.is_empty() {
            let body: String = body.chars().take(90).collect();
            differing.push(format!("{method} {url} {body}: {}", why.join(", ")));
        }
    }
    assert!(cases.len() >= 86, "{} cases", cases.len());
    assert!(
        differing.is_empty(),
        "{} of {} cases differ from the TS: {differing:#?}",
        differing.len(),
        cases.len()
    );
}
