//! A fake CLI turn written one step at a time (U05y1a, U05y1b). The CLI
//! holds after each step on a gate (`$wait_file`) that the test opens once
//! a read has shown the step, so every step is a snapshot read of its own,
//! however slow the reads are. Used by `live_transcript_appends.rs` and
//! `live_transcript_hints.rs`, `#[path]`-included next to their `world`
//! (`support/world.rs`).

use std::path::{Path, PathBuf};
use std::time::Duration;

use claudius_app::chat::ChatSnapshot;
use claudius_client::state::ChatState;
use serde_json::{Value, json};
use tokio::sync::watch;

use crate::world::World;

/// A step of the turn: what the CLI writes, then the state that shows it,
/// which the test reads before it opens the step's gate.
pub struct Step {
    pub what: String,
    pub emit: Vec<Value>,
    pub shown: Box<dyn Fn(&ChatState) -> bool>,
}

pub fn step(what: &str, emit: Vec<Value>, shown: impl Fn(&ChatState) -> bool + 'static) -> Step {
    Step {
        what: what.into(),
        emit,
        shown: Box::new(shown),
    }
}

/// The gate the CLI holds on after step `k` of the turn.
pub fn gate(gates: &Path, k: usize) -> PathBuf {
    gates.join(format!("step-{k}"))
}

/// The fake CLI's script for `steps`: each step's lines, then a hold on its
/// gate (none after the last step), then the turn's `result`.
pub fn gated_script(gates: &Path, steps: &[Step], result: &str) -> String {
    let mut script = Vec::new();
    for (k, st) in steps.iter().enumerate() {
        script.extend(st.emit.iter().cloned());
        if k + 1 < steps.len() {
            let gate = gate(gates, k).display().to_string();
            script.push(json!({ "$wait_file": gate }));
        }
    }
    format!("script:{}", json!({"steps": script, "result": result}))
}

/// Waits for a snapshot `changes` hasn't seen, half a second at most.
pub fn next_snapshot(w: &World, changes: &mut watch::Receiver<ChatSnapshot>) {
    let _ = w.backend.handle().block_on(async {
        tokio::time::timeout(Duration::from_millis(500), changes.changed()).await
    });
}
