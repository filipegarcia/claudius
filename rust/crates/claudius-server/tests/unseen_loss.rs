//! What Claude Code or SQLite leaves out without a word, said by Doctor
//! (GF652, GF1086).
#![cfg(unix)]

mod common;

use common::{Server, World, http};
use serde_json::{Value, json};

fn get(port: u16, path: &str) -> Value {
    let (status, text) = http(port, "GET", path, "");
    assert_eq!(status, 200, "{text}");
    serde_json::from_str(&text).unwrap()
}

#[test]
fn doctor_names_damage_and_files_that_are_not_loaded() {
    let world = World::new();
    let server = Server::spawn(&world, &[]);
    let project = &world.project;
    let body = json!({"name": "P", "rootPath": project}).to_string();
    let (status, made) = http(server.port, "POST", "/api/workspaces", &body);
    assert!(status < 300, "{made}");
    let checks = || {
        let report = get(server.port, "/api/doctor");
        let checks = report["checks"].as_array().unwrap().iter();
        checks
            .filter(|c| {
                let id = c["id"].as_str().unwrap();
                id.starts_with("workspace-db:") || id.starts_with("outside-files:")
            })
            .map(|c| c["detail"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    let outside = world.root.path().join("shared");
    let rules = project.join(".claude/rules");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::create_dir_all(&rules).unwrap();
    std::fs::write(outside.join("plain.md"), "# a\n").unwrap();
    std::fs::write(outside.join("scoped.md"), "---\npaths: src/**\n---\n# a\n").unwrap();
    std::fs::write(project.join("inside.md"), "# a\n").unwrap();
    std::fs::write(project.join("CLAUDE.md"), "@inside.md\n").unwrap();
    std::os::unix::fs::symlink(project.join("inside.md"), rules.join("linked.md")).unwrap();
    assert_eq!(checks(), [""; 0]);

    for name in ["plain.md", "scoped.md"] {
        std::os::unix::fs::symlink(outside.join(name), rules.join(name)).unwrap();
    }
    std::fs::write(
        project.join("CLAUDE.md"),
        "@inside.md\n@../shared/plain.md\n",
    )
    .unwrap();
    let all = checks();
    assert_eq!(all.len(), 1, "{all:?}");
    for name in ["rules/plain.md", "rules/scoped.md", "@../shared/plain.md"] {
        assert!(all[0].contains(name), "{all:?}");
    }
    assert!(
        !all[0].contains("linked.md") && !all[0].contains("inside.md"),
        "{all:?}"
    );

    let query = format!("scope=project&cwd={}", project.display());
    let listed = get(server.port, &format!("/api/memory/rules?{query}"));
    for rule in listed["files"].as_array().unwrap() {
        let inside = rule["name"] == "linked.md";
        assert_eq!(rule.get("notLoaded").is_none(), inside, "{rule}");
    }

    let db = world.home.join(".claude/projects");
    let db = db.join(claudius_core::paths::encode_project_dir(
        project.to_str().unwrap(),
    ));
    std::fs::create_dir_all(&db).unwrap();
    std::fs::write(db.join(".claudius.db"), "no database at all ".repeat(60)).unwrap();
    let all = checks();
    assert_eq!(all.len(), 2, "{all:?}");
    assert!(all[0].contains(".claudius.db is damaged"), "{all:?}");

    // Opening a chat makes room for a new one, and that is said.
    server.create_session(&world);
    assert_eq!(checks().len(), 1);
    let told = get(server.port, "/api/notifications").to_string();
    assert!(told.contains("saved state was damaged"), "{told}");
}
