//! What a project's pages change stays in the project (GF465, GF389), against
//! the real binary.
#![cfg(unix)]

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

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

/// Every file below `dir`, with its text.
fn tree(dir: &Path) -> BTreeMap<String, String> {
    let mut all = BTreeMap::new();
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            all.insert(path.display().to_string(), String::new());
            all.extend(tree(&path));
        } else {
            let text = fs::read_to_string(&path).unwrap();
            all.insert(path.display().to_string(), text);
        }
    }
    all
}

fn workspace(port: u16, root: &Path) -> String {
    let ws = json!({ "name": "p", "rootPath": root });
    let ws = call(port, "POST", "/api/workspaces", &ws).1;
    ws["id"].as_str().expect("an id").to_owned()
}

fn git(dir: &Path, args: &[&str]) {
    let mut cmd = Command::new("git");
    for (k, _) in std::env::vars_os() {
        if k.to_string_lossy().starts_with("GIT_") {
            cmd.env_remove(k);
        }
    }
    let out = cmd
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
}

#[test]
fn a_change_through_a_link_stays_in_the_project() {
    let world = World::new();
    let root = world.root.path().canonicalize().unwrap();
    let (project, outside) = (&world.project, root.join("outside"));
    put(&outside.join("dir/a.txt"), "a");
    put(&outside.join("skills/s/SKILL.md"), "s");
    put(&outside.join("agents/a.md"), "a");
    put(&outside.join("rules/r.md"), "r");
    for name in ["settings.json", "mcp.json"] {
        put(&outside.join(name), "{}");
    }
    put(&outside.join("CLAUDE.md"), "c");
    fs::create_dir_all(project.join(".claude")).unwrap();
    for (link, to) in [
        ("link", "dir"),
        ("new.txt", "not-there.txt"),
        (".claude/skills", "skills"),
        (".claude/agents", "agents"),
        (".claude/rules", "rules"),
        (".claude/settings.json", "settings.json"),
        (".claude/settings.local.json", "settings.json"),
        (".mcp.json", "mcp.json"),
        ("CLAUDE.md", "CLAUDE.md"),
    ] {
        symlink(outside.join(to), project.join(link)).unwrap();
    }
    put(&project.join("b.txt"), "b");
    fs::create_dir(project.join("sub")).unwrap();
    symlink("sub", project.join("inner")).unwrap();
    let before = tree(&outside);

    let server = Server::spawn(&world, &[]);
    let port = server.port;
    let id = workspace(port, project);
    let cwd = project.to_str().unwrap();
    let files = |path: &str| format!("/api/workspaces/{id}/files?path={path}");
    let raw = "---\nname: x\ndescription: d\n---\n";
    let hook = json!({ "matcher": "", "hooks": [{ "type": "command", "command": "true" }] });
    let tried = [
        ("PUT", files("link/a.txt"), json!("x")),
        ("PUT", files("new.txt"), json!("x")),
        ("POST", files("link/n.txt") + "&kind=file", Value::Null),
        ("POST", files("link/n") + "&kind=dir", Value::Null),
        ("PATCH", files("link/a.txt") + "&newPath=c.txt", Value::Null),
        ("PATCH", files("b.txt") + "&newPath=link/c.txt", Value::Null),
        ("DELETE", files("link/a.txt"), Value::Null),
        (
            "PUT",
            "/api/skills".into(),
            json!({ "scope": "project", "cwd": cwd, "name": "x", "raw": raw }),
        ),
        (
            "DELETE",
            format!("/api/skills/s?scope=project&cwd={cwd}"),
            Value::Null,
        ),
        (
            "PUT",
            "/api/agents".into(),
            json!({ "scope": "project", "cwd": cwd, "name": "x", "raw": raw }),
        ),
        (
            "DELETE",
            format!("/api/agents/a?scope=project&cwd={cwd}"),
            Value::Null,
        ),
        (
            "POST",
            format!("/api/memory/rules?scope=project&cwd={cwd}"),
            json!({ "filename": "n.md", "body": "x" }),
        ),
        (
            "DELETE",
            format!("/api/memory/rules?scope=project&cwd={cwd}&filename=r.md"),
            Value::Null,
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
            "/api/hooks".into(),
            json!({ "scope": "project", "cwd": cwd, "event": "Stop", "group": hook }),
        ),
        (
            "POST",
            "/api/mcp".into(),
            json!({ "scope": "project", "cwd": cwd, "name": "x", "config": { "command": "x" } }),
        ),
        (
            "PUT",
            "/api/claudemd".into(),
            json!({ "scope": "project", "cwd": cwd, "content": "x" }),
        ),
    ];
    for (method, url, body) in tried {
        let got = call(port, method, &url, &body);
        assert!(got.0 >= 400, "{method} {url}: {got:?}");
        assert_eq!(tree(&outside), before, "{method} {url}");
        let error = got.1["error"].as_str().unwrap_or_default();
        // A failed hook save is answered without a text.
        assert!(
            url == "/api/hooks" || error.contains("outside this project"),
            "{method} {url}: {got:?}"
        );
    }

    // Inside the project, and the link itself.
    for (method, url, body) in [
        ("PUT", files("inner/a.txt"), json!("x")),
        ("PATCH", files("new.txt") + "&newPath=old.txt", Value::Null),
        ("DELETE", files("link"), Value::Null),
    ] {
        let got = call(port, method, &url, &body);
        assert_eq!(got.0, 200, "{method} {url}: {got:?}");
    }
    assert_eq!(tree(&outside), before);
    assert!(fs::symlink_metadata(project.join("link")).is_err());

    // The user's own file is often a link into their dotfiles.
    let own = world.home.join(".claude/settings.json");
    fs::create_dir_all(own.parent().unwrap()).unwrap();
    symlink(outside.join("settings.json"), &own).unwrap();
    let body = json!({ "scope": "user", "patch": { "set": { "theme": "dark" } } });
    let got = call(port, "PUT", "/api/settings/full", &body);
    assert_eq!(got.0, 200, "{got:?}");
    let text = fs::read_to_string(outside.join("settings.json")).unwrap();
    assert!(text.contains("dark"), "{text}");
}

/// A worktree can share its settings with the main checkout by links.
#[test]
fn a_worktree_saves_into_its_main_checkout() {
    let world = World::new();
    let root = world.root.path().canonicalize().unwrap();
    let (main, tree) = (root.join("main"), root.join("tree"));
    put(&main.join("CLAUDE.md"), "c");
    put(&main.join(".mcp.json"), "{}");
    put(&main.join(".claude/settings.json"), "{}");
    put(&main.join(".claude/agents/gone.md"), "a");
    git(&main, &["init", "-q"]);
    let id = ["-c", "user.name=t", "-c", "user.email=t@t"];
    let commit = ["commit", "-q", "--allow-empty", "-m", "x"];
    git(&main, &[&id[..], &commit[..]].concat());
    let add = ["worktree", "add", "-q", tree.to_str().unwrap()];
    git(&main, &add);
    for name in [".claude", "CLAUDE.md", ".mcp.json"] {
        symlink(main.join(name), tree.join(name)).unwrap();
    }

    let server = Server::spawn(&world, &[]);
    let port = server.port;
    workspace(port, &tree);
    let cwd = tree.to_str().unwrap();
    let raw = "---\nname: x\ndescription: d\n---\n";
    let entry = json!({ "scope": "project", "cwd": cwd, "name": "x", "raw": raw });
    let rule = json!({ "filename": "n.md", "body": "x" });
    let set = json!({ "scope": "project", "cwd": cwd, "patch": { "set": { "theme": "dark" } } });
    let mcp =
        json!({ "scope": "project", "cwd": cwd, "name": "srv", "config": { "command": "x" } });
    let memory = json!({ "scope": "project", "cwd": cwd, "content": "new" });
    let rules = format!("/api/memory/rules?scope=project&cwd={cwd}");
    let gone = format!("/api/agents/gone?scope=project&cwd={cwd}");
    for (method, url, body, file, text) in [
        (
            "PUT",
            "/api/skills",
            &entry,
            ".claude/skills/x/SKILL.md",
            raw,
        ),
        ("PUT", "/api/agents", &entry, ".claude/agents/x.md", raw),
        ("POST", &rules, &rule, ".claude/rules/n.md", "x"),
        (
            "PUT",
            "/api/settings/full",
            &set,
            ".claude/settings.json",
            "dark",
        ),
        ("POST", "/api/mcp", &mcp, ".mcp.json", "srv"),
        ("PUT", "/api/claudemd", &memory, "CLAUDE.md", "new"),
    ] {
        let got = call(port, method, url, body);
        assert!(got.0 < 300, "{method} {url}: {got:?}");
        let saved = fs::read_to_string(main.join(file)).unwrap();
        assert!(saved.contains(text), "{file}: {saved}");
    }
    assert_eq!(call(port, "DELETE", &gone, &Value::Null).0, 200);
    assert!(!main.join(".claude/agents/gone.md").exists());

    // Not into what git keeps there, nor anywhere else.
    put(&root.join("other.md"), "o");
    for to in [main.join(".git/made.md"), root.join("other.md")] {
        fs::remove_file(tree.join("CLAUDE.md")).unwrap();
        symlink(&to, tree.join("CLAUDE.md")).unwrap();
        let got = call(port, "PUT", "/api/claudemd", &memory);
        assert_eq!(got.0, 400, "{got:?}");
        let error = got.1["error"].as_str().unwrap_or_default();
        assert!(error.contains("outside this project"), "{got:?}");
    }
    assert!(!main.join(".git/made.md").exists());
    assert_eq!(fs::read_to_string(root.join("other.md")).unwrap(), "o");
}

#[test]
fn a_folder_the_repository_lists_waits_for_a_yes() {
    let world = World::new();
    let root = world.root.path().canonicalize().unwrap();
    let project = &world.project;
    for dir in ["theirs", "mine", "asked"] {
        fs::create_dir(root.join(dir)).unwrap();
    }
    fs::create_dir(project.join("sub")).unwrap();
    let theirs = root.join("theirs").display().to_string();
    let asked = root.join("asked").display().to_string();
    let lists = |dirs: &[&str]| json!({ "permissions": { "additionalDirectories": dirs } });
    put(
        &project.join(".claude/settings.json"),
        &lists(&[&theirs, &asked, "sub"]).to_string(),
    );
    git(project, &["init", "-q"]);
    git(project, &["add", "."]);
    put(
        &project.join(".claude/settings.local.json"),
        &lists(&["../mine"]).to_string(),
    );

    let server = Server::spawn(&world, &[]);
    let port = server.port;
    let id = workspace(port, project);
    let roots = || {
        let all = call(
            port,
            "GET",
            &format!("/api/workspaces/{id}/roots"),
            &Value::Null,
        )
        .1;
        let names = all["roots"].as_array().unwrap().iter().skip(1);
        names
            .map(|r| {
                let path = r["absPath"].as_str().unwrap();
                path.rsplit('/').next().unwrap().to_owned()
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(roots(), ["sub", "mine"]);

    // A chat that isn't running has no folder to add it to.
    let url = "/api/settings/additional-dirs";
    let before = fs::read_to_string(project.join(".claude/settings.json")).unwrap();
    let body = json!({ "scope": "project", "cwd": null, "add": ["/some/path"] });
    let got = call(port, "POST", url, &body);
    assert_eq!(got.0, 400, "{got:?}");
    let now = fs::read_to_string(project.join(".claude/settings.json")).unwrap();
    assert_eq!(now, before);

    // `/add-dir`, of a folder that is listed already.
    let body = json!({ "scope": "project", "cwd": project, "add": [asked] });
    assert_eq!(call(port, "POST", url, &body).0, 200);
    assert_eq!(roots(), ["asked", "sub", "mine"]);

    // And once Claude Code was told to trust the project.
    let mut trust = json!({ "projects": {} });
    trust["projects"][root.to_str().unwrap()] = json!({ "hasTrustDialogAccepted": true });
    for dir in [&world.home, &world.config] {
        put(&dir.join(".claude.json"), &trust.to_string());
    }
    assert_eq!(roots(), ["theirs", "asked", "sub", "mine"]);
}

#[test]
fn a_file_without_an_end_is_not_read() {
    let world = World::new();
    let project = &world.project;
    let pipe = project.join("pipe");
    let made = Command::new("mkfifo").arg(&pipe).status().unwrap();
    assert!(made.success());
    for (link, to) in [
        (".claude/skills/s/SKILL.md", Path::new("/dev/zero")),
        (".claude/agents/a.md", &pipe),
        (".claude/rules/r.md", Path::new("/dev/zero")),
        (".claude/settings.json", &pipe),
        (".mcp.json", Path::new("/dev/zero")),
        ("CLAUDE.md", &pipe),
    ] {
        let link = project.join(link);
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        symlink(to, link).unwrap();
    }
    let server = Server::spawn(&world, &[]);
    let port = server.port;
    let id = workspace(port, project);
    let cwd = project.to_str().unwrap();
    for url in [
        format!("/api/skills?cwd={cwd}"),
        format!("/api/skills?scope=project&name=s&cwd={cwd}"),
        format!("/api/agents?cwd={cwd}"),
        format!("/api/agents?scope=project&name=a&cwd={cwd}"),
        format!("/api/memory/rules?scope=project&cwd={cwd}"),
        format!("/api/memory/rules?scope=project&filename=r.md&cwd={cwd}"),
        format!("/api/claudemd?cwd={cwd}"),
        format!("/api/mcp?cwd={cwd}"),
        format!("/api/settings/full?cwd={cwd}"),
        format!("/api/settings/permissions?cwd={cwd}"),
        format!("/api/hooks?cwd={cwd}"),
        format!("/api/plugins?cwd={cwd}"),
        format!("/api/workspaces/{id}/roots"),
    ] {
        let since = Instant::now();
        let got = call(port, "GET", &url, &Value::Null);
        assert!(since.elapsed() < Duration::from_secs(5), "{url}");
        assert_ne!(got.0, 404, "{url}: {got:?}");
    }
    assert_eq!(call(port, "GET", "/api/workspaces", &Value::Null).0, 200);
}

/// GF714: two folders whose data is in one database.
#[test]
fn a_neighbours_tabs_are_kept_and_the_doctor_says_so() {
    let world = World::new();
    let root = world.root.path().canonicalize().unwrap();
    let (a, b) = (root.join("my-app"), root.join("my.app"));
    for dir in [&a, &b] {
        fs::create_dir(dir).unwrap();
    }
    let server = Server::spawn(&world, &[]);
    let port = server.port;
    let ids = [workspace(port, &a), workspace(port, &b)];
    let chats = [&a, &b].map(|dir| {
        let body = json!({ "cwd": dir });
        let made = call(port, "POST", "/api/sessions", &body).1;
        made["id"].as_str().expect("a chat").to_owned()
    });
    for (dir, chat) in [&a, &b].into_iter().zip(&chats) {
        let body = json!({ "sessionId": chat, "title": format!("in {}", dir.display()) });
        let got = call(port, "POST", "/api/sessions/rename", &body);
        assert!(got.0 < 300, "{got:?}");
    }
    let url = |i: usize| format!("/api/sessions/open-tabs?workspaceId={}", ids[i]);
    for i in [0, 1] {
        let body = json!({ "tabs": [chats[i]], "pinned": [chats[i]] });
        let got = call(port, "PUT", &url(i), &body);
        assert_eq!(got.0, 200, "{got:?}");
    }
    for i in [0, 1] {
        let got = call(port, "GET", &url(i), &Value::Null).1;
        assert_eq!(got["tabs"], json!([chats[i]]));
        assert_eq!(got["pinned"], json!([chats[i]]));
    }
    // A tab closed here stays closed.
    assert_eq!(call(port, "PUT", &url(0), &json!({ "tabs": [] })).0, 200);
    let tabs = |i: usize| call(port, "GET", &url(i), &Value::Null).1["tabs"].clone();
    assert_eq!((tabs(0), tabs(1)), (json!([]), json!([chats[1]])));

    let report = call(port, "GET", "/api/doctor", &Value::Null).1;
    let checks = report["checks"].as_array().unwrap();
    let id = format!("shared-data:{}", ids[0]);
    let check = checks.iter().find(|c| c["id"] == id).expect("the check");
    let detail = check["detail"].as_str().unwrap();
    assert!(detail.contains(b.to_str().unwrap()), "{detail}");
}
