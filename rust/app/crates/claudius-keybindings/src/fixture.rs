//! [`FixtureKeybindingsData`]: the page's data from memory, for the tests
//! and the screenshots. It keeps the file (or none) and every call; the
//! read and the write can be made to fail, and their answers held back (to
//! see "loading…" and "Saving…"). A write takes what the route takes (an
//! object or an array, else `400`).

use std::sync::{Arc, Mutex};

use futures::channel::oneshot;
use futures::future::{BoxFuture, FutureExt as _};
use serde_json::{Value, json};

use crate::data::{KeybindingsData, Reply};
use crate::types::Loaded;

/// The demo file's path.
pub const DEMO_PATH: &str = "/Users/demo/.claude/keybindings.json";

/// A request the page made.
#[derive(Clone, Debug, PartialEq)]
pub enum Call {
    Read,
    Write { data: Value },
}

/// The answers that can be held back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gate {
    Read,
    Write,
}

struct State {
    file: Option<Value>,
    read_error: Option<String>,
    write_reply: Option<Reply>,
    held: Vec<(Gate, oneshot::Sender<()>)>,
    holding: Vec<Gate>,
    calls: Vec<Call>,
}

/// See the module docs. Clones share their state.
#[derive(Clone)]
pub struct FixtureKeybindingsData {
    state: Arc<Mutex<State>>,
}

impl Default for FixtureKeybindingsData {
    fn default() -> Self {
        Self::empty()
    }
}

/// The demo file: two contexts, a chord, a default taken away, two keys with
/// a space next to their `+` (the warning), and a top-level key the page
/// passes through.
pub fn demo_file() -> Value {
    json!({
        "version": 1,
        "bindings": [
            {"context": "Chat", "bindings": {
                "ctrl+s": "chat:submit",
                "ctrl+k ctrl+c": "command:clear",
                "ctrl+ m": "chat:modelPicker"
            }},
            {"context": "Global", "bindings": {
                "ctrl+t": null,
                "ctrl + x ctrl+e": "app:toggleTranscript"
            }}
        ]
    })
}

/// A file the web page wrote: a flat list, one with a chord, one with a
/// `when`, one with `args`.
pub fn flat_file() -> Value {
    json!({
        "version": 1,
        "bindings": [
            {"key": "ctrl+s", "command": "submit"},
            {"chord": "ctrl+k", "key": "ctrl+c", "command": "/clear"},
            {"key": "escape", "command": "interrupt", "when": "input.focused"},
            {"key": "ctrl+ m", "command": "/model", "args": {"model": "opus"}},
            {"chord": "ctrl + x", "key": "ctrl+e", "command": "/export"}
        ]
    })
}

impl FixtureKeybindingsData {
    /// No file yet.
    pub fn empty() -> Self {
        FixtureKeybindingsData {
            state: Arc::new(Mutex::new(State {
                file: None,
                read_error: None,
                write_reply: None,
                held: Vec::new(),
                holding: Vec::new(),
                calls: Vec::new(),
            })),
        }
    }

    /// The demo file ([`demo_file`]).
    pub fn demo() -> Self {
        Self::with_file(demo_file())
    }

    /// A file holding `data`.
    pub fn with_file(data: Value) -> Self {
        let f = Self::empty();
        f.set_file(Some(data));
        f
    }

    fn with<T>(&self, f: impl FnOnce(&mut State) -> T) -> T {
        f(&mut self.state.lock().unwrap())
    }

    /// The file (`None`: there is none).
    pub fn set_file(&self, data: Option<Value>) {
        self.with(|s| s.file = data);
    }

    /// The file as the fixture holds it now.
    pub fn file(&self) -> Option<Value> {
        self.with(|s| s.file.clone())
    }

    /// Makes the read answer this error (`None`: answer again).
    pub fn fail_read(&self, e: Option<&str>) {
        self.with(|s| s.read_error = e.map(str::to_owned));
    }

    /// Makes every write answer this (`None`: as the route does).
    pub fn set_write_reply(&self, reply: Option<Reply>) {
        self.with(|s| s.write_reply = reply);
    }

    /// Holds that kind of answer back until
    /// [`FixtureKeybindingsData::release`].
    pub fn hold(&self, gate: Gate) {
        self.with(|s| s.holding.push(gate));
    }

    /// Lets the held answers of that kind through, and stops holding them.
    pub fn release(&self, gate: Gate) {
        let senders = self.with(|s| {
            s.holding.retain(|g| *g != gate);
            let (go, keep): (Vec<_>, Vec<_>) = s.held.drain(..).partition(|(g, _)| *g == gate);
            s.held = keep;
            go
        });
        for (_, tx) in senders {
            let _ = tx.send(());
        }
    }

    /// Every request so far.
    pub fn calls(&self) -> Vec<Call> {
        self.with(|s| s.calls.clone())
    }

    pub fn clear_calls(&self) {
        self.with(|s| s.calls.clear());
    }

    fn gate(&self, gate: Gate) -> Option<oneshot::Receiver<()>> {
        self.with(|s| {
            s.holding.contains(&gate).then(|| {
                let (tx, rx) = oneshot::channel();
                s.held.push((gate, tx));
                rx
            })
        })
    }
}

impl KeybindingsData for FixtureKeybindingsData {
    fn read(&self) -> BoxFuture<'static, Result<Loaded, String>> {
        let gate = self.gate(Gate::Read);
        let me = self.clone();
        self.with(|s| s.calls.push(Call::Read));
        async move {
            if let Some(rx) = gate {
                let _ = rx.await;
            }
            me.with(|s| {
                if let Some(e) = &s.read_error {
                    return Err(e.clone());
                }
                Ok(Loaded {
                    path: DEMO_PATH.into(),
                    exists: s.file.is_some(),
                    data: s.file.clone().unwrap_or_else(|| json!({})),
                })
            })
        }
        .boxed()
    }

    fn write(&self, data: &Value) -> BoxFuture<'static, Reply> {
        let gate = self.gate(Gate::Write);
        let me = self.clone();
        let data = data.clone();
        self.with(|s| s.calls.push(Call::Write { data: data.clone() }));
        async move {
            if let Some(rx) = gate {
                let _ = rx.await;
            }
            me.with(|s| {
                if let Some(r) = &s.write_reply {
                    return r.clone();
                }
                // The route: `data` must be an object (or an array).
                if !(data.is_object() || data.is_array()) {
                    return Reply::Failed("data required".into());
                }
                s.file = Some(data);
                Reply::Ok
            })
        }
        .boxed()
    }
}
