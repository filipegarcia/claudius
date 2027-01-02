//! Saves that must not lose what is on disk, against the real binary. The TS
//! routes lose it in each of these, so nothing here is recorded:
//!
//! * "New skill", "New agent" and MCP "Add" over an existing entry (GF365);
//! * CLAUDE.md after a failed read (GF367);
//! * a save over a file that changed since it was opened (GF368);
//! * a grouped setting that got another entry meanwhile (GF984);
//! * a project whose folder is gone (GF896);
//! * a file of an extra folder, once an earlier folder is removed (GF497).
#![cfg(unix)]

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use claudius_core::save_guard::text_hash;
use common::{Server, World, http};
use serde_json::{Value, json};

fn call(port: u16, method: &str, url: &str, body: &Value) -> (u16, Value) {
    let body = match body {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        v => v.to_string(),
    };
    let (status, text) = http(port, method, url, &body);
    let v = serde_json::from_str(&text).unwrap_or(Value::String(text));
    (status, v)
}

fn put(file: &Path, text: &str) {
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, text).unwrap();
}

fn read(file: &Path) -> String {
    fs::read_to_string(file).unwrap()
}

fn says(answer: &(u16, Value), status: u16, needle: &str) {
    assert_eq!(answer.0, status, "{}", answer.1);
    let error = answer.1["error"].as_str().unwrap_or_default();
    assert!(error.contains(needle), "{needle:?} in {}", answer.1);
}

/// `const TEMPLATE = `…`` of a page, named as its `onCreate` names it.
fn template(page: &str, from: &str, name: &str) -> String {
    let page = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../app/[workspaceId]")
        .join(page);
    let text = read(&page);
    let (_, rest) = text.split_once("const TEMPLATE = `").unwrap();
    let (template, _) = rest.split_once("`;").unwrap();
    let named = template.replacen(&format!("name: {from}"), &format!("name: {name}"), 1);
    assert_ne!(named, template);
    named
}

#[test]
fn creating_an_entry_never_replaces_one() {
    let world = World::new();
    let claude = world.project.join(".claude");
    let skill = claude.join("skills/mine/SKILL.md");
    let agent = claude.join("agents/Rev.md");
    put(&skill, "my skill\n");
    put(&agent, "my agent\n");
    let linked = world.root.path().join("elsewhere");
    fs::create_dir(&linked).unwrap();
    std::os::unix::fs::symlink(&linked, claude.join("skills/linked")).unwrap();
    let mcp = world.project.join(".mcp.json");
    put(
        &mcp,
        r#"{"mcpServers":{"s":{"command":"a","env":{"T":"1"}}}}"#,
    );
    let server = Server::spawn(&world, &[]);

    let new = |kind: &str, name: &str| {
        let raw = template(&format!("{kind}s/page.tsx"), &format!("my-{kind}"), name);
        let body = json!({ "scope": "project", "name": name, "raw": raw });
        call(server.port, "PUT", &format!("/api/{kind}s"), &body)
    };
    says(&new("skill", "mine"), 409, "already exists");
    says(&new("skill", "linked"), 409, "already exists");
    says(&new("agent", "Rev"), 409, "already exists");
    assert_eq!(read(&skill), "my skill\n");
    assert_eq!(fs::read_dir(&linked).unwrap().count(), 0);
    assert_eq!(new("skill", "other").0, 200);
    assert_eq!(new("agent", "other").0, 200);
    if claude.join("agents/rev.md").exists() {
        says(&new("agent", "rev"), 409, "already exists");
    }
    assert_eq!(read(&agent), "my agent\n");

    let before = read(&mcp);
    let add = |name: &str| {
        let body = json!({ "scope": "project", "name": name, "config": { "command": "b" } });
        call(server.port, "POST", "/api/mcp", &body)
    };
    says(&add("s"), 409, "already exists");
    assert_eq!(read(&mcp), before);
    assert_eq!(add("t").0, 200);
}

#[test]
fn a_claude_md_that_cannot_be_read_is_not_editable() {
    let world = World::new();
    let file = world.project.join("CLAUDE.md");
    put(&file, "kept\n");
    put(&world.project.join("CLAUDE.local.md"), "local\n");
    fs::set_permissions(&file, fs::Permissions::from_mode(0o000)).unwrap();
    if fs::read(&file).is_ok() {
        return; // root
    }
    let server = Server::spawn(&world, &[]);
    let (status, v) = call(server.port, "GET", "/api/claudemd", &Value::Null);
    assert_eq!(status, 200, "{v}");
    let project = &v["scopes"][1];
    assert_eq!(project["exists"], true);
    assert_eq!(project["editable"], false);
    let why = project["readOnlyReason"].as_str().unwrap();
    assert!(why.contains("EACCES"), "{why}");
    assert_eq!(v["scopes"][3]["content"], "local\n");
    assert_eq!(v["scopes"][3]["editable"], true);
}

/// A save of a text, with its `baseHash` if any.
type Save<'a> = dyn Fn(&str, Option<&str>) -> (u16, Value) + 'a;

/// Opens a file, changes it on disk, and saves: refused, and only the same
/// save sent again replaces it. With `baseHash` it doesn't matter what the
/// server answered since.
fn stale(port: u16, file: &Path, open: &str, save: &Save) {
    put(file, "one\n");
    let open = || assert_eq!(call(port, "GET", open, &Value::Null).0, 200);
    open();
    assert_eq!(save("two\n", None).0, 200, "{file:?}");
    assert_eq!(save("three\n", None).0, 200, "its own save is known");
    put(file, "theirs\n");
    says(&save("mine\n", None), 409, "changed on disk");
    assert_eq!(read(file), "theirs\n");
    assert_eq!(save("mine\n", None).0, 200);
    assert_eq!(read(file), "mine\n");
    // Another window has seen the change; this one hasn't.
    put(file, "theirs\n");
    open();
    let refused = save("mine\n", Some(&text_hash("mine once\n")));
    says(&refused, 409, "changed on disk");
    assert_eq!(refused.1["code"], "stale");
    assert_eq!(save("fine\n", Some(&text_hash("theirs\n"))).0, 200);
    assert_eq!(read(file), "fine\n");
}

#[test]
fn a_save_over_a_changed_file_is_refused() {
    let world = World::new();
    let claude = world.project.join(".claude");
    put(&claude.join("rules/r.md"), "");
    let server = Server::spawn(&world, &[]);
    let port = server.port;
    let root = world.project.to_str().unwrap();
    let ws = json!({ "name": "p", "rootPath": root });
    let ws = call(port, "POST", "/api/workspaces", &ws).1;
    let id = ws["workspace"]["id"]
        .as_str()
        .or(ws["id"].as_str())
        .unwrap();

    let with_base = |mut body: Value, base: Option<&str>| {
        if let Some(b) = base {
            body["baseHash"] = json!(b);
        }
        body
    };
    let files = format!("/api/workspaces/{id}/files?path=n.txt");
    stale(port, &world.project.join("n.txt"), &files, &|text, base| {
        let base = base.map(|b| format!("&baseHash={b}")).unwrap_or_default();
        call(port, "PUT", &format!("{files}{base}"), &json!(text))
    });
    stale(
        port,
        &world.project.join("CLAUDE.md"),
        "/api/claudemd",
        &|text, base| {
            let body = json!({ "scope": "project", "content": text });
            call(port, "PUT", "/api/claudemd", &with_base(body, base))
        },
    );
    let rule = "/api/memory/rules?scope=project";
    stale(
        port,
        &claude.join("rules/r.md"),
        &format!("{rule}&file=r.md"),
        &|text, base| {
            let body = with_base(json!({ "body": text }), base);
            call(port, "PATCH", &format!("{rule}&filename=r.md"), &body)
        },
    );
    for (kind, file) in [("skills", "skills/s/SKILL.md"), ("agents", "agents/s.md")] {
        let url = format!("/api/{kind}");
        stale(port, &claude.join(file), &url, &|text, base| {
            let body = json!({ "scope": "project", "name": "s", "raw": text });
            call(port, "PUT", &url, &with_base(body, base))
        });
    }

    // No refusal without a change, whatever the encoding; nor for the save
    // after that.
    let utf16 = [
        vec![0xff, 0xfe],
        "one\r\n"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect(),
    ];
    for (n, bytes) in [
        b"\xef\xbb\xbfone\r\n".to_vec(),
        b"one\r\n\n".to_vec(),
        Vec::new(),
        utf16.concat(),
    ]
    .iter()
    .enumerate()
    {
        let (file, files) = (
            format!("e{n}.txt"),
            format!("/api/workspaces/{id}/files?path=e{n}.txt"),
        );
        let rule_url = format!("{rule}&file=e{n}.md");
        for f in [
            world.project.join(&file),
            claude.join(format!("rules/e{n}.md")),
            world.project.join("CLAUDE.md"),
        ] {
            fs::write(f, bytes).unwrap();
        }
        for url in [files.as_str(), &rule_url, "/api/claudemd"] {
            assert_eq!(call(port, "GET", url, &Value::Null).0, 200, "{url} {n}");
        }
        for text in ["two\r\n", "\u{feff}three", "four\n"] {
            assert_eq!(
                call(port, "PUT", &files, &json!(text)).0,
                200,
                "{n} {text:?}"
            );
            let saved = json!({ "scope": "project", "content": text });
            let got = call(port, "PUT", "/api/claudemd", &saved);
            assert_eq!(got.0, 200, "{n} {text:?}: {got:?}");
            let url = format!("{rule}&filename=e{n}.md");
            let got = call(port, "PATCH", &url, &json!({ "body": text }));
            assert_eq!(got.0, 200, "{n} {text:?}: {got:?}");
        }
    }

    // Deleted meanwhile, then through Claudius: only the first is a surprise.
    let file = world.project.join("n.txt");
    fs::remove_file(&file).unwrap();
    says(&call(port, "PUT", &files, &json!("x")), 409, "deleted");
    assert!(!file.exists());
    put(&file, "back");
    assert_eq!(call(port, "GET", &files, &Value::Null).0, 200);
    assert_eq!(call(port, "DELETE", &files, &Value::Null).0, 200);
    assert_eq!(call(port, "PUT", &files, &json!("x")).0, 200);
    // CLAUDE.md appeared while AGENTS.md was open in its place.
    let (claude_md, agents_md) = (
        world.project.join("CLAUDE.md"),
        world.project.join("AGENTS.md"),
    );
    fs::remove_file(&claude_md).unwrap();
    put(&agents_md, "agents\n");
    assert_eq!(call(port, "GET", "/api/claudemd", &Value::Null).0, 200);
    put(&claude_md, "new\n");
    let body = json!({ "scope": "project", "content": "agents, edited\n" });
    says(&call(port, "PUT", "/api/claudemd", &body), 409, "changed");
    assert_eq!(read(&claude_md), "new\n");
}

#[test]
fn a_setting_saved_keeps_the_entries_added_meanwhile() {
    let world = World::new();
    let file = world.project.join(".claude/settings.json");
    put(&file, r#"{"env":{"A":"1"}}"#);
    let server = Server::spawn(&world, &[]);
    let port = server.port;
    let settings = || serde_json::from_str::<Value>(&read(&file)).unwrap();
    let save = |patch: Value| {
        let body = json!({ "scope": "project", "patch": patch });
        call(port, "PUT", "/api/settings/full", &body)
    };
    assert_eq!(call(port, "GET", "/api/settings/full", &Value::Null).0, 200);
    put(&file, r#"{"env":{"A":"1","B":"2"}}"#);
    let env = |v: Value| json!({ "set": { "env": v } });
    assert_eq!(save(env(json!({ "A": "1", "C": "3" }))).0, 200);
    assert_eq!(settings()["env"], json!({ "A": "1", "B": "2", "C": "3" }));
    // The page never saw B: its next save doesn't remove it either.
    assert_eq!(save(json!({ "unset": ["env"] })).0, 200);
    assert_eq!(settings(), json!({ "env": { "B": "2" } }));

    // A switch turned elsewhere: the page's choice counts, as in the TS.
    put(&file, r#"{"env":{"B":"2"},"auto":true}"#);
    assert_eq!(save(json!({ "set": { "auto": false } })).0, 200);
    assert_eq!(settings()["auto"], false);
    assert_eq!(save(json!({ "unset": ["auto"] })).0, 200);

    // The same entry on both sides, by what this page says it read.
    let both = json!({ "set": { "env": { "B": "mine" } }, "base": { "env": { "B": "1" } } });
    says(&save(both.clone()), 409, "\"env\" changed");
    assert_eq!(settings(), json!({ "env": { "B": "2" } }));
    assert_eq!(save(both).0, 200);
    assert_eq!(settings(), json!({ "env": { "B": "mine" } }));
}

#[test]
fn a_project_folder_that_is_gone_is_not_made_again() {
    let world = World::new();
    let root = world.root.path().canonicalize().unwrap().join("moved");
    fs::create_dir(&root).unwrap();
    let server = Server::spawn(&world, &[]);
    let port = server.port;
    let cwd = root.to_str().unwrap();
    let ws = json!({ "name": "p", "rootPath": cwd });
    let ws = call(port, "POST", "/api/workspaces", &ws).1;
    let id = ws["workspace"]["id"]
        .as_str()
        .or(ws["id"].as_str())
        .unwrap();
    fs::rename(&root, root.with_extension("away")).unwrap();

    let raw = "---\nname: x\n---\n";
    let files = format!("/api/workspaces/{id}/files?path=a/b.txt");
    let hook = json!({ "matcher": "", "hooks": [{ "type": "command", "command": "true" }] });
    let shown = [
        ("PUT", files.clone(), json!("x")),
        ("POST", format!("{files}&kind=file"), Value::Null),
        ("PATCH", format!("{files}&newPath=c.txt"), Value::Null),
        (
            "PUT",
            "/api/claudemd".into(),
            json!({ "scope": "project-claude", "cwd": cwd, "content": "x" }),
        ),
        (
            "POST",
            format!("/api/memory/rules?scope=project&cwd={cwd}"),
            json!({ "filename": "r.md", "body": "x" }),
        ),
        (
            "PUT",
            "/api/skills".into(),
            json!({ "scope": "project", "cwd": cwd, "name": "x", "raw": raw }),
        ),
        (
            "PUT",
            "/api/agents".into(),
            json!({ "scope": "project", "cwd": cwd, "name": "x", "raw": raw }),
        ),
        (
            "PUT",
            "/api/settings/full".into(),
            json!({ "scope": "local", "cwd": cwd, "patch": { "set": { "a": 1 } } }),
        ),
        (
            "POST",
            "/api/settings/permissions".into(),
            json!({ "scope": "project", "cwd": cwd, "ruleDelta": { "kind": "deny", "add": ["Read(./x)"] } }),
        ),
        (
            "POST",
            "/api/settings/additional-dirs".into(),
            json!({ "scope": "project", "cwd": cwd, "add": ["/x"] }),
        ),
        (
            "POST",
            "/api/mcp".into(),
            json!({ "scope": "project", "cwd": cwd, "name": "x", "config": { "command": "x" } }),
        ),
        (
            "POST",
            "/api/mcp".into(),
            json!({ "scope": "local", "cwd": cwd, "name": "x", "config": { "command": "x" } }),
        ),
    ];
    for (method, url, body) in shown {
        let got = call(port, method, &url, &body);
        assert!(got.0 >= 400, "{method} {url}: {got:?}");
        says(
            &got,
            got.0,
            "doesn't exist. The folder was moved or deleted",
        );
        assert!(!root.exists(), "{method} {url} made the folder");
    }
    // Answered without a text, as any other failure there.
    for (method, url, body) in [
        (
            "POST",
            "/api/hooks",
            json!({ "scope": "project", "cwd": cwd, "event": "Stop", "group": hook }),
        ),
        (
            "POST",
            "/api/plugins",
            json!({ "kind": "toggle", "scope": "project", "cwd": cwd, "pluginId": "p@m", "enabled": true }),
        ),
        ("GET", &format!("/api/open-tabs?cwd={cwd}"), Value::Null),
        ("GET", &format!("/api/agents/db?cwd={cwd}"), Value::Null),
        ("GET", &format!("/api/cost?cwd={cwd}"), Value::Null),
    ] {
        let (status, _) = call(port, method, url, &body);
        assert!(method == "GET" || status >= 400, "{method} {url}: {status}");
        assert!(!root.exists(), "{method} {url} made the folder");
    }
}

#[test]
fn a_file_of_an_extra_folder_stays_in_it() {
    let world = World::new();
    let root = world.root.path().canonicalize().unwrap();
    let dirs: Vec<String> = ["x", "y", "z"]
        .map(|d| root.join(d).display().to_string())
        .into();
    for d in &dirs {
        put(&Path::new(d).join("f.txt"), d);
    }
    let server = Server::spawn(&world, &[]);
    let port = server.port;
    let ws = json!({ "name": "p", "rootPath": world.project, "defaults": { "additionalDirectories": dirs } });
    let ws = call(port, "POST", "/api/workspaces", &ws).1;
    let id = ws["workspace"]["id"]
        .as_str()
        .or(ws["id"].as_str())
        .unwrap();
    let files =
        |root: &str, more: &str| format!("/api/workspaces/{id}/files?root={root}&path=f.txt{more}");

    // Opened by an old address, the page goes on with the id it is given.
    let open = call(port, "GET", &files("extra:1", ""), &Value::Null).1;
    assert_eq!(open["rootPath"], json!(dirs[1]));
    let y = open["rootId"].as_str().unwrap();
    let roots = call(
        port,
        "GET",
        &format!("/api/workspaces/{id}/roots"),
        &Value::Null,
    )
    .1;
    assert_eq!(roots["roots"][2]["id"], json!(y));

    let without_x = json!({ "defaults": { "additionalDirectories": [dirs[1], dirs[2]] } });
    let (status, v) = call(port, "PATCH", &format!("/api/workspaces/{id}"), &without_x);
    assert_eq!(status, 200, "{v}");
    let z = Path::new(&dirs[2]).join("f.txt");
    assert_eq!(call(port, "PUT", &files(y, ""), &json!("saved")).0, 200);
    assert_eq!(read(&Path::new(&dirs[1]).join("f.txt")), "saved");
    assert_eq!(
        call(port, "PATCH", &files(y, "&newPath=g.txt"), &Value::Null).0,
        200
    );
    assert!(Path::new(&dirs[1]).join("g.txt").exists());
    let gone = files(y, "").replace("f.txt", "g.txt");
    assert_eq!(call(port, "DELETE", &gone, &Value::Null).0, 200);
    assert_eq!(read(&z), dirs[2]);
    // Its own folder removed: nowhere, not its neighbour.
    let without_y = json!({ "defaults": { "additionalDirectories": [dirs[2]] } });
    call(port, "PATCH", &format!("/api/workspaces/{id}"), &without_y);
    says(
        &call(port, "PUT", &files(y, ""), &json!("lost")),
        404,
        "unknown root",
    );
    assert_eq!(read(&z), dirs[2]);
}

/// A backup whose first two workspaces can't take it: each is asked about,
/// and Skip goes on to the next (GF1040).
#[test]
fn an_import_goes_on_past_a_workspace_it_cannot_use() {
    let world = World::new();
    let root = world.root.path().canonicalize().unwrap();
    let (broken, good) = (root.join("broken"), root.join("good"));
    let commented = "{\n  // mine\n  \"a\": 1\n}\n";
    put(&broken.join(".claude/settings.local.json"), commented);
    fs::create_dir(&good).unwrap();
    let server = Server::spawn(&world, &[]);
    let port = server.port;
    let list = || {
        call(port, "GET", "/api/workspaces", &Value::Null)
            .1
            .to_string()
    };
    let ws = |id: &str, path: &str| {
        json!({ "meta": { "id": id, "name": id, "rootPath": path },
            "projectSettings": { "p": 1 }, "localSettings": { "b": 2 } })
    };
    let bundle = json!({ "version": 1, "system": {}, "customizations": [], "workspaces": [
        ws("w1", r"C:\work\one"),
        ws("w2", broken.to_str().unwrap()),
        ws("w3", good.to_str().unwrap()),
    ] });
    let (status, first) = call(port, "POST", "/api/settings/import", &bundle);
    assert_eq!(
        (status, &first["state"]),
        (200, &json!("paused")),
        "{first}"
    );
    assert_eq!(first["pause"]["workspace"]["id"], "w1");
    let import = first["importId"].as_str().unwrap().to_owned();
    let skip = |i: usize| {
        let body = json!({ "wsIndex": i, "decision": { "kind": "skip" } });
        call(
            port,
            "POST",
            &format!("/api/settings/import/{import}/resolve"),
            &body,
        )
        .1
    };
    let second = skip(0);
    assert_eq!(second["pause"]["workspace"]["id"], "w2", "{second}");
    let name = second["pause"]["workspace"]["name"].as_str().unwrap();
    assert!(name.contains("settings.local.json"), "{name}");
    let done = skip(1);
    assert_eq!(done["state"], "done", "{done}");
    assert!(good.join(".claude/settings.local.json").exists());
    assert_eq!(read(&broken.join(".claude/settings.local.json")), commented);
    assert!(!broken.join(".claude/settings.json").exists());
    let rows = list();
    assert!(rows.contains(good.to_str().unwrap()), "{rows}");
    assert!(!rows.contains(broken.to_str().unwrap()), "{rows}");
}

/// "Overwrite local" changes the workspace the question names, keeps what the
/// backup doesn't have, and an answer sent twice counts once (GF791, GF1041).
#[test]
fn an_import_overwrites_the_workspace_it_asked_about() {
    let world = World::new();
    let root = world.root.path().canonicalize().unwrap();
    let (one, two) = (root.join("one"), root.join("two"));
    fs::create_dir(&one).unwrap();
    fs::create_dir(&two).unwrap();
    let server = Server::spawn(&world, &[]);
    let port = server.port;
    let add = |name: &str, root: &Path| {
        let body = json!({ "name": name, "rootPath": root });
        let (status, made) = call(port, "POST", "/api/workspaces", &body);
        assert_eq!(status, 201, "{made}");
        let id = made["id"].as_str().or(made["workspace"]["id"].as_str());
        id.unwrap_or_else(|| panic!("{made}")).to_owned()
    };
    // `first` has the folder of the backup's workspace, `second` its id.
    let first = add("First", &one);
    let second = add("Second", &two);
    let file = world.home.join(".claude/.claudius/workspaces.json");
    let mut stored: Value = serde_json::from_str(&read(&file)).unwrap();
    for ws in stored["workspaces"].as_array_mut().unwrap() {
        if ws["id"] == *second {
            ws["commitPrefix"] = json!("ABC");
            ws["defaults"] = json!({ "maxTurns": 7, "model": "opus" });
        }
    }
    fs::write(&file, stored.to_string()).unwrap();
    // Its settings go where it is, not in the backup's folder (GF698).
    let meta = json!({ "id": second, "name": "Backup", "rootPath": one,
        "defaults": { "model": "sonnet" } });
    let other = json!({ "id": first, "name": "Third", "rootPath": one });
    let bundle = json!({ "version": 1, "system": {}, "customizations": [],
        "workspaces": [{ "meta": meta, "projectSettings": { "p": 1 } }, { "meta": other }] });
    let (_, asked) = call(port, "POST", "/api/settings/import", &bundle);
    assert_eq!(asked["pause"]["existing"]["id"], *second, "{asked}");
    let url = format!(
        "/api/settings/import/{}/resolve",
        asked["importId"].as_str().unwrap()
    );
    let answer = json!({ "wsIndex": 0, "decision": { "kind": "overwrite" } });
    for _ in 0..2 {
        let (_, next) = call(port, "POST", &url, &answer);
        assert_eq!(next["state"], "paused", "{next}");
        assert_eq!(next["pause"]["existing"]["id"], *first, "{next}");
        // Every question comes before the first write (GF698).
        assert_eq!(next["log"], json!([]), "{next}");
    }
    let skip = json!({ "wsIndex": 1, "decision": { "kind": "skip" } });
    let (_, done) = call(port, "POST", &url, &skip);
    assert_eq!(done["log"][0]["action"], "updated", "{done}");
    assert_eq!(done["log"][1]["action"], "skipped", "{done}");
    let stored: Value = serde_json::from_str(&read(&file)).unwrap();
    let row = |id: &str| {
        let all = stored["workspaces"].as_array().unwrap();
        all.iter().find(|w| w["id"] == *id).unwrap().clone()
    };
    // "Pick new folder" and then Overwrite stays with the picked folder.
    let four = root.join("four");
    fs::create_dir(&four).unwrap();
    let fourth = add("Fourth", &four);
    let gone = root.join("gone");
    let lost = json!({ "id": "lost", "name": "Picked", "rootPath": gone });
    let bundle = json!({ "version": 1, "system": {}, "customizations": [],
        "workspaces": [{ "meta": lost, "projectSettings": { "p": 1 } }] });
    let (_, asked) = call(port, "POST", "/api/settings/import", &bundle);
    assert_eq!(asked["pause"]["kind"], "missing_root", "{asked}");
    let url = format!(
        "/api/settings/import/{}/resolve",
        asked["importId"].as_str().unwrap()
    );
    let pick = json!({ "wsIndex": 0, "decision": { "kind": "heal", "newRootPath": four } });
    let (_, asked) = call(port, "POST", &url, &pick);
    assert_eq!(asked["pause"]["kind"], "path_collision", "{asked}");
    let (_, done) = call(port, "POST", &url, &answer);
    assert_eq!(done["log"][0]["action"], "updated", "{done}");
    assert_eq!(done["log"][0]["workspaceId"], *fourth, "{done}");
    assert!(four.join(".claude/settings.json").exists());
    assert!(!gone.exists());
    assert_eq!(row(&first)["name"], "First");
    let changed = row(&second);
    assert_eq!(changed["name"], "Backup");
    assert_eq!(changed["rootPath"], *two.to_str().unwrap());
    assert!(two.join(".claude/settings.json").exists());
    assert!(!one.join(".claude").exists());
    assert_eq!(changed["commitPrefix"], "ABC");
    assert_eq!(
        changed["defaults"],
        json!({ "maxTurns": 7, "model": "sonnet" })
    );
}

/// Cancel at any question leaves every file as it was, and what was asked is
/// done in one go once all of it is answered (GF698).
#[test]
fn a_cancelled_import_changes_no_file() {
    let world = World::new();
    let root = world.root.path().canonicalize().unwrap();
    let folder = |name: &str| {
        let dir = root.join(name);
        fs::create_dir(&dir).unwrap();
        dir
    };
    let (mine, free, other) = (folder("mine"), folder("free"), folder("other"));
    put(
        &mine.join(".claude/settings.json"),
        "{ \"model\": \"mine\" }",
    );
    let config = world.home.join(".claude");
    put(&config.join("settings.json"), "{\"verbose\": true}");
    put(&config.join("keybindings.json"), "{\"bindings\": []}");
    let server = Server::spawn(&world, &[]);
    let port = server.port;
    let body = json!({ "name": "Mine", "rootPath": mine });
    assert_eq!(call(port, "POST", "/api/workspaces", &body).0, 201);

    let ws = |id: &str, path: &Path| {
        json!({ "meta": { "id": id, "name": id, "rootPath": path },
            "projectSettings": { "model": "backup" }, "localSettings": { "b": 2 } })
    };
    let bundle = json!({
        "version": 1,
        "system": {
            "userSettings": { "verbose": false },
            "customizeSettings": { "autoFixPrompt": "backup" },
            "updaterSettings": { "intervalMinutes": 77 },
            "keybindings": { "bindings": [{ "context": "Chat" }] },
        },
        "customizations": [{
            "meta": { "id": "cust_0123456789ab", "name": "C" },
            "publishedFiles": [{ "path": "a.txt", "content": "x" }],
        }],
        "workspaces": [
            ws("w0", &free),
            ws("w1", &root.join("gone")),
            ws("w2", &mine),
            // The folder "w1" gets: that makes it a question.
            ws("w3", &other),
        ],
    });
    // Every file, but the import's own and the server's logs.
    fn files(dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for e in fs::read_dir(dir).unwrap() {
            let path = e.unwrap().path();
            let name = path.to_string_lossy().into_owned();
            if name.contains("/imports") || name.contains("/logs") {
                continue;
            }
            if path.is_dir() {
                out.insert(format!("{name}/"), Vec::new());
                files(&path, out);
            } else {
                out.insert(name, fs::read(&path).unwrap_or_default());
            }
        }
    }
    let snapshot = || {
        let mut all = BTreeMap::new();
        for dir in [&config, &mine, &free, &other] {
            files(dir, &mut all);
        }
        all
    };
    let start = || call(port, "POST", "/api/settings/import", &bundle).1;
    let answers = [
        json!({ "kind": "heal", "newRootPath": other }),
        json!({ "kind": "overwrite" }),
        json!({ "kind": "rename", "newName": "Again" }),
    ];
    let asks = ["missing_root", "path_collision", "path_collision"];
    let was = snapshot();
    for cancel_at in 0..answers.len() {
        let mut next = start();
        let id = next["importId"].as_str().unwrap().to_owned();
        for (i, answer) in answers[..cancel_at].iter().enumerate() {
            let body = json!({ "wsIndex": i + 1, "decision": answer });
            let url = format!("/api/settings/import/{id}/resolve");
            next = call(port, "POST", &url, &body).1;
        }
        assert_eq!(next["pause"]["kind"], asks[cancel_at], "{next}");
        assert_eq!(next["pause"]["wsIndex"], cancel_at + 1, "{next}");
        assert_eq!(next["nothingWritten"], true, "{next}");
        assert_eq!((&next["processed"], &next["total"]), (&json!(0), &json!(4)));
        let url = format!("/api/settings/import/{id}");
        assert_eq!(call(port, "GET", &url, &Value::Null).1, next);
        assert_eq!(call(port, "DELETE", &url, &Value::Null).0, 200);
        assert_eq!(call(port, "GET", &url, &Value::Null).0, 404);
        let now = snapshot();
        let names = |all: &BTreeMap<String, Vec<u8>>| all.keys().cloned().collect::<Vec<_>>();
        assert_eq!(names(&now), names(&was), "cancelled at {cancel_at}");
        assert!(now == was, "cancelled at {cancel_at}");
    }

    let mut next = start();
    let id = next["importId"].as_str().unwrap().to_owned();
    for (i, answer) in answers.iter().enumerate() {
        assert_eq!(next["state"], "paused", "{next}");
        let body = json!({ "wsIndex": i + 1, "decision": answer });
        let url = format!("/api/settings/import/{id}/resolve");
        next = call(port, "POST", &url, &body).1;
    }
    let did: Vec<&str> = (next["log"].as_array().unwrap().iter())
        .filter(|e| e["action"] != "settings")
        .map(|e| e["action"].as_str().unwrap())
        .collect();
    assert_eq!(did, ["created", "healed", "updated", "renamed"], "{next}");
    let now = snapshot();
    for path in [
        config.join("settings.json"),
        config.join("keybindings.json"),
        mine.join(".claude/settings.json"),
    ] {
        let path = path.to_str().unwrap();
        assert!(now[path] != was[path], "{path}");
    }
    assert!(now.keys().any(|k| k.ends_with("/src/a.txt")));
    assert!(other.join(".claude/settings.json").exists());

    // What can't be merged is said before anybody is asked anything.
    put(&config.join("keybindings.json"), "{ not json");
    let was = snapshot();
    let refused = start();
    assert_eq!(refused["state"], "error", "{refused}");
    assert!(snapshot() == was);
}

/// GF512, and GF1015's refusal.
#[test]
fn a_worktree_has_its_workspaces_caps() {
    let world = World::new();
    let root = world.root.path().canonicalize().unwrap();
    let main = root.join("main");
    fs::create_dir(&main).unwrap();
    let inside = main.join(".claude/worktrees/one");
    let git = |args: &[&str]| {
        let mut c = std::process::Command::new("git");
        for (k, _) in std::env::vars().filter(|(k, _)| k.starts_with("GIT_")) {
            c.env_remove(k);
        }
        let ids = ["-c", "user.name=t", "-c", "user.email=t@t"];
        let ran = c.args(ids).args(args).current_dir(&main).output().unwrap();
        assert!(ran.status.success(), "{ran:?}");
    };
    git(&["init", "-q"]);
    git(&["commit", "-q", "--allow-empty", "-m", "x"]);
    let outside = root.join("two");
    for dir in [&inside, &outside] {
        git(&["worktree", "add", "-q", dir.to_str().unwrap()]);
    }
    let server = Server::spawn(&world, &[]);
    let port = server.port;
    let ws = json!({ "name": "p", "rootPath": main });
    assert!(call(port, "POST", "/api/workspaces", &ws).0 < 300);
    let limits = |dir: &Path| format!("/api/limits?cwd={}", dir.display());
    let caps = json!({ "sessionUsd": 5 });
    assert_eq!(call(port, "PUT", &limits(&main), &caps).0, 200);
    for dir in [&inside, &outside] {
        let got = call(port, "GET", &limits(dir), &Value::Null);
        assert_eq!(got.1["limits"], caps, "{dir:?}: {got:?}");
    }
    // A fork of a fork, and a workspace that is a folder of the repository.
    let (first, second) = (root.join("fork-1"), root.join("fork-2"));
    let index = json!({ "version": 1, "forks": {
        "a": { "cwd": second, "sourceCwd": first },
        "b": { "cwd": first, "sourceCwd": root.join("repo") },
        "c": { "cwd": root.join("loop"), "sourceCwd": root.join("loop-2") },
        "d": { "cwd": root.join("loop-2"), "sourceCwd": root.join("loop") },
    } });
    put(
        &world
            .home
            .join(".claude/.claudius/fork-worktrees/index.json"),
        &index.to_string(),
    );
    let app = root.join("repo/app");
    fs::create_dir_all(&app).unwrap();
    let ws = json!({ "name": "app", "rootPath": app });
    assert!(call(port, "POST", "/api/workspaces", &ws).0 < 300);
    let home = world.home.to_str().unwrap();
    claudius_core::paths::set_home_override(world.home.clone());
    let caps_of = |dir: &str| {
        let dir = root.join(dir).display().to_string();
        claudius_core::limits_store::caps_folder(home, &dir)
    };
    assert_eq!(caps_of("fork-1"), app.display().to_string());
    assert_eq!(caps_of("fork-2"), app.display().to_string());
    let below = |dir: &str| root.join(dir).display().to_string();
    assert_eq!(caps_of("elsewhere"), below("elsewhere"));
    assert_eq!(caps_of("loop"), below("loop"));

    // The server's own folder isn't one of its worktrees.
    let got = call(port, "GET", "/api/limits", &Value::Null);
    assert_eq!(got.1["limits"], json!({}));

    let price = |rows: Value| {
        let body = json!({ "scope": "user", "patch": { "set": { "modelPricing": { "overrides": rows } } } });
        call(port, "PUT", "/api/settings/full", &body)
    };
    says(&price(json!({ "": { "input": 1 } })), 400, "no model name");
    assert_eq!(price(json!({ "": {}, "opus": {} })).0, 200);
    let saved = read(&world.home.join(".claude/settings.json"));
    assert!(!saved.contains("\"\""), "{saved}");
}
