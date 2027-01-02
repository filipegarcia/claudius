//! A workspace's chats still being moved when the server stops (GF1112): the
//! exit waits for the move and for the new folder to be saved. One that takes
//! longer than the exit waits is completed by the next start (GF725).
#![cfg(all(unix, debug_assertions))]

mod common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use claudius_core::db::{self, Mode};
use claudius_core::paths;
use common::{Server, World, http, wait_until};
use serde_json::{Value, json};

const LONG: Duration = Duration::from_secs(60);
const A: &str = "aaaaaaaa-0000-4000-8000-000000000001";
const B: &str = "bbbbbbbb-0000-4000-8000-000000000002";
/// A chat of another project whose path has the same folder name.
const OTHER: &str = "cccccccc-0000-4000-8000-000000000003";

struct Move {
    world: World,
    hang: PathBuf,
    from: PathBuf,
    to: PathBuf,
}

impl Move {
    fn new(world: World, name: &str) -> Move {
        let from = world.project.join(format!("{name}-app"));
        let to = world.project.join(format!("{name}new"));
        std::fs::create_dir_all(&from).unwrap();
        std::fs::create_dir_all(&to).unwrap();
        let hang = world.root.path().join("hang");
        Move {
            world,
            hang,
            from,
            to,
        }
    }

    /// Where the chats of `root` are.
    fn chats(&self, root: &Path) -> PathBuf {
        let name = paths::encode_project_dir(root.to_str().unwrap());
        self.world.home.join(".claude/projects").join(name)
    }

    fn transcript(&self, id: &str, cwd: &Path) {
        let dir = self.chats(cwd);
        std::fs::create_dir_all(&dir).unwrap();
        let line = json!({"type": "user", "uuid": "u", "sessionId": id, "cwd": cwd,
            "message": {"role": "user", "content": "hi"}});
        std::fs::write(dir.join(format!("{id}.jsonl")), format!("{line}\n")).unwrap();
    }

    fn server(&self) -> Server {
        let env = [("CLAUDIUS_TEST_HANG", self.hang.to_str().unwrap())];
        Server::spawn(&self.world, &env)
    }

    /// Hold the move at `id`'s transcript.
    fn hold(&self, id: &str) {
        let at = self.chats(&self.from).join(format!("{id}.jsonl"));
        std::fs::write(&self.hang, format!("{}\n", at.display())).unwrap();
    }

    fn held(&self) -> bool {
        self.hang.with_extension("asked").exists()
    }

    fn release(&self) {
        let _ = std::fs::remove_file(&self.hang);
        let _ = std::fs::remove_file(self.hang.with_extension("asked"));
    }

    fn workspace(&self, server: &Server) -> String {
        let body = json!({"name": "w", "rootPath": self.from}).to_string();
        let (st, body) = http(server.port, "POST", "/api/workspaces", &body);
        assert!(st < 300, "{st} {body}");
        let v: Value = serde_json::from_str(&body).unwrap();
        let ws = v.get("workspace").unwrap_or(&v);
        ws["id"].as_str().unwrap_or_else(|| panic!("{body}")).into()
    }

    fn root_of(&self, server: &Server, id: &str) -> Value {
        let (st, body) = http(server.port, "GET", "/api/workspaces", "");
        assert_eq!(st, 200, "{body}");
        let v: Value = serde_json::from_str(&body).unwrap();
        let all = v["workspaces"].as_array().unwrap();
        all.iter().find(|w| w["id"] == id).unwrap()["rootPath"].clone()
    }

    fn start(&self, server: &Server, id: &str) -> std::thread::JoinHandle<()> {
        let (port, url) = (server.port, format!("/api/workspaces/{id}/move-sessions"));
        let body = json!({"to": self.to}).to_string();
        std::thread::spawn(move || {
            // The answer is lost with the server.
            let _ = std::panic::catch_unwind(|| http(port, "POST", &url, &body));
        })
    }

    fn assert_moved(&self, id: &str) {
        let at = self.chats(&self.to).join(format!("{id}.jsonl"));
        let text = std::fs::read_to_string(&at).unwrap_or_else(|e| panic!("{id}: {e}"));
        assert_eq!(text.matches("\"relocated\"").count(), 1, "{text}");
    }
}

#[test]
fn the_exit_waits_for_a_move_and_the_new_folder_is_saved() {
    let m = Move::new(World::new(), "one");
    m.transcript(A, &m.from);
    m.transcript(B, &m.from);
    let server = m.server();
    let ws = m.workspace(&server);
    m.hold(B);
    let asked = m.start(&server, &ws);
    wait_until("the move", LONG, || m.held());
    let hang = m.hang.clone();
    // Well before the exit gives up on it.
    let goes_on = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(2));
        std::fs::remove_file(hang).unwrap();
    });
    let (status, log, _) = server.stop(LONG);
    assert!(status.success(), "{status}: {log}");
    goes_on.join().unwrap();
    asked.join().unwrap();
    m.release();
    m.assert_moved(A);
    m.assert_moved(B);
    assert_eq!(m.root_of(&m.server(), &ws), json!(m.to));
}

#[test]
fn a_move_that_was_cut_off_is_completed_by_the_next_start() {
    let mut world = World::new();
    assert!(paths::set_home_override(world.home.clone()));
    // Alone in its folder, and beside another project's chats, where only
    // this one's rows may go along.
    // Or killed (GA121), before the first chat moved and between the two.
    for (name, shared, kill_at) in [
        ("two", true, None),
        ("three", false, None),
        ("four", false, Some(A)),
        ("five", false, Some(B)),
    ] {
        let m = Move::new(world, name);
        let sibling = m.from.with_file_name(
            m.from
                .file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .replace('-', "_"),
        );
        m.transcript(A, &m.from);
        m.transcript(B, &m.from);
        let side = m.chats(&m.from).join(A);
        std::fs::create_dir(&side).unwrap();
        std::fs::write(side.join("note"), "kept").unwrap();
        let mut rows = vec![(A, &m.from), (B, &m.from)];
        if shared {
            std::fs::create_dir_all(&sibling).unwrap();
            m.transcript(OTHER, &sibling);
            rows.push((OTHER, &sibling));
        }
        let from = m.from.to_str().unwrap();
        let chats = db::open_db(from, Mode::ReadWrite).unwrap();
        for (id, cwd) in rows {
            chats
                .with(|c| {
                    c.execute(
                        "INSERT INTO sessions (id, cwd, title, created_at, updated_at, last_seen_at)
                         VALUES (?, ?, 'named', 1, 1, 1)",
                        [id, cwd.to_str().unwrap()],
                    )
                })
                .unwrap();
        }
        drop(chats);
        db::close_db(from);

        let server = m.server();
        let ws = m.workspace(&server);
        let held = kill_at.unwrap_or(B);
        m.hold(held);
        let asked = m.start(&server, &ws);
        wait_until("the move", LONG, || m.held());
        if kill_at.is_some() {
            let mut server = server;
            server.child.kill().unwrap();
            server.child.wait().unwrap();
        } else {
            let (status, log, _) = server.stop(LONG);
            assert!(status.success(), "{status}: {log}");
        }
        asked.join().unwrap();
        m.release();
        // Cut off before this one.
        if held == A {
            assert!(m.chats(&m.from).join(format!("{A}.jsonl")).exists());
        } else {
            m.assert_moved(A);
        }
        assert!(m.chats(&m.from).join(format!("{B}.jsonl")).exists());

        let server = m.server();
        wait_until("the move's end", LONG, || {
            m.root_of(&server, &ws) == json!(m.to)
        });
        let notes = m.world.home.join(".claude/.claudius/workspace-moves");
        wait_until("its note to go", LONG, || {
            std::fs::read_dir(&notes).unwrap().next().is_none()
        });
        drop(server);
        m.assert_moved(A);
        m.assert_moved(B);
        let note = m.chats(&m.to).join(A).join("note");
        assert_eq!(std::fs::read_to_string(note).unwrap(), "kept");
        let titles = |root: &Path| -> Vec<String> {
            let root = root.to_str().unwrap();
            let db = db::open_db(root, Mode::ReadWrite).unwrap();
            let ids = db.with(|c| {
                let mut st = c.prepare("SELECT id FROM sessions WHERE cwd = ? ORDER BY id")?;
                st.query_map([root], |r| r.get(0))?.collect()
            });
            db::close_db(root);
            ids.unwrap()
        };
        assert_eq!(titles(&m.to), [A, B]);
        if shared {
            assert_eq!(titles(&sibling), [OTHER]);
            assert!(m.chats(&sibling).join(format!("{OTHER}.jsonl")).exists());
        }
        world = m.world;
    }
}
