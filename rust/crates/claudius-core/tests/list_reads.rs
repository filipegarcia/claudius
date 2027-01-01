//! GP38: a list of the chats opens only the transcripts that changed since
//! the last one. Debug builds only: a release build doesn't count its reads.
#![cfg(all(unix, debug_assertions))]

use std::path::{Path, PathBuf};
use std::time::Instant;

use claudius_core::sessions_list::ListEnv;
use claudius_core::{js_string, paths, read_meter, sessions_store};
use serde_json::{Value, json};

const CHATS: usize = 300;

fn id(i: usize) -> String {
    format!("00000000-0000-4000-8000-{i:012}")
}

fn user(text: &str, at: &str) -> String {
    let line = json!({"parentUuid": null, "type": "user", "uuid": "u", "cwd": "/w",
        "timestamp": at, "message": {"role": "user", "content": text}});
    format!("{line}\n")
}

struct World {
    env: ListEnv,
    files: Vec<PathBuf>,
}

impl World {
    fn list(&self) -> Value {
        let at = Instant::now();
        let out = sessions_store::list_with(&self.env, None, None, None);
        eprintln!("listed {} in {:?}", out.len(), at.elapsed());
        serde_json::to_value(out).unwrap()
    }

    /// The chats whose transcript was opened since the last call.
    fn opened(&self) -> Vec<usize> {
        (0..self.files.len())
            .filter(|i| read_meter::take(&self.files[*i]).heads > 0)
            .collect()
    }

    fn summary(&self, i: usize) -> Option<String> {
        let all = self.list();
        let it = all.as_array().unwrap().iter();
        let found = it.clone().find(|s| s["sessionId"] == id(i).as_str())?;
        Some(found["summary"].as_str().unwrap().to_owned())
    }
}

fn mtime(p: &Path) -> std::time::SystemTime {
    std::fs::metadata(p).unwrap().modified().unwrap()
}

fn set_mtime(p: &Path, t: std::time::SystemTime) {
    let f = std::fs::File::options().write(true).open(p).unwrap();
    f.set_modified(t).unwrap();
}

#[test]
fn a_second_list_opens_only_what_changed() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    assert!(paths::set_home_override(root.clone()));
    assert!(paths::set_config_dir_override(root.join(".claude")));
    let env = ListEnv::from_process();
    let dir = root.join(".claude/projects/-w");
    std::fs::create_dir_all(&dir).unwrap();
    let pad = "y".repeat(2000);
    let files: Vec<PathBuf> = (0..CHATS)
        .map(|i| {
            let file = dir.join(format!("{}.jsonl", id(i)));
            let mut text = user(&format!("chat {i}"), "2030-01-01T00:00:00.000Z");
            for _ in 0..80 {
                text += &user(&pad, "2030-01-01T00:00:01.000Z");
            }
            std::fs::write(&file, text).unwrap();
            read_meter::watch(&file);
            file
        })
        .collect();
    let w = World { env, files };
    let first = w.list();
    assert_eq!(w.opened().len(), 200);
    let again = w.list();
    assert_eq!(
        js_string::stringify(&again),
        js_string::stringify(&first),
        "the same list"
    );
    assert_eq!(w.opened(), Vec::<usize>::new());

    // An append.
    let newest = CHATS - 1;
    let mut f = std::fs::File::options()
        .append(true)
        .open(&w.files[newest])
        .unwrap();
    let title = json!({"type": "custom-title", "customTitle": "Named", "sessionId": id(newest)});
    std::io::Write::write_all(&mut f, format!("{title}\n").as_bytes()).unwrap();
    assert_eq!(w.summary(newest).as_deref(), Some("Named"));
    assert_eq!(w.opened(), [newest]);

    // The same size, and the time put back.
    let file = &w.files[newest - 1];
    let t = mtime(file);
    let text = std::fs::read_to_string(file).unwrap();
    std::fs::write(file, text.replace("chat 298", "chat 777")).unwrap();
    set_mtime(file, t);
    assert_eq!(w.summary(newest - 1).as_deref(), Some("chat 777"));
    assert_eq!(w.opened(), [newest - 1]);

    // Another file in its place, of the same size and time.
    let file = &w.files[newest - 2];
    let t = mtime(file);
    let text = std::fs::read_to_string(file).unwrap();
    let other = dir.join("other");
    std::fs::write(&other, text.replace("chat 297", "chat 555")).unwrap();
    set_mtime(&other, t);
    std::fs::rename(&other, file).unwrap();
    assert_eq!(w.summary(newest - 2).as_deref(), Some("chat 555"));
    assert_eq!(w.opened(), [newest - 2]);

    // A link isn't followed, whatever it leads to.
    let file = &w.files[newest - 2];
    std::fs::rename(file, &other).unwrap();
    std::os::unix::fs::symlink(&other, file).unwrap();
    assert_eq!(w.summary(newest - 2), None);
    std::fs::remove_file(file).unwrap();
    std::fs::rename(&other, file).unwrap();

    // What lies beside the transcripts is read every time.
    let named = newest - 3;
    assert_eq!(w.summary(named).as_deref(), Some("chat 296"));
    w.opened();
    let beside = dir.join(id(named));
    std::fs::create_dir_all(&beside).unwrap();
    let title = json!({"type": "custom-title", "customTitle": "Beside", "sessionId": id(named)});
    std::fs::write(beside.join("custom-title.json"), title.to_string()).unwrap();
    assert_eq!(w.summary(named).as_deref(), Some("Beside"));
    assert_eq!(w.opened(), Vec::<usize>::new());
    for (at, archived) in [("2031", true), ("2029", false), ("2032", true)] {
        let mark = json!({"archived": true, "at": format!("{at}-01-01T00:00:00.000Z")});
        std::fs::write(beside.join("archived.json"), mark.to_string()).unwrap();
        let all = w.list();
        let mut it = all.as_array().unwrap().iter();
        let it = it.find(|s| s["sessionId"] == id(named).as_str()).unwrap();
        assert_eq!(it["archived"], archived, "{at}");
    }
    // Once for its last prompt, kept from then on.
    assert_eq!(read_meter::take(&w.files[named]).heads, 1);
}
