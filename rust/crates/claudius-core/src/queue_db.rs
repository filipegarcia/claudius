//! Server-side message queue (`queued_messages`) — port of
//! `lib/server/queued-messages-db.ts`.

use rusqlite::{OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::db::{Mode, open_db};
use crate::sql_text::{get, js_args};
use crate::{js_params, now_ms};

/// `{data, mediaType, ordinal?}` — an inline image attached to a prompt.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageInput {
    pub data: String,
    pub media_type: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "ser_js_num"
    )]
    pub ordinal: Option<f64>,
}

fn ser_js_num<S: serde::Serializer>(v: &Option<f64>, s: S) -> Result<S::Ok, S::Error> {
    match v {
        Some(f) => crate::js_num(*f).serialize(s),
        None => s.serialize_none(),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct QueuedRow {
    /// `uuid` and `text` as `toRow` hands them over: the TEXT read back, or,
    /// in the row [`enqueue_tail`] returns, the values the sender passed (a
    /// number `uuid` of `7` is stored as `"7.0"`; S29a). A uuid stored as
    /// NULL (a posted `[null]`) reads `null`.
    pub uuid: Value,
    pub session_id: String,
    pub position: i64,
    pub text: Value,
    /// `JSON.parse(images_json)` when that is an array, its elements as
    /// stored (whatever the sender put in them).
    pub images: Option<Vec<Value>>,
    pub slash: bool,
    pub from_suggestion: bool,
    pub from_goal: bool,
    pub created_at_ms: i64,
    /// `heldByStop` (migration 026, CC 2.1.316): still queued when the user
    /// hit Stop on a working turn. A replaced Session's `start()` drain
    /// leaves a held head in place; see [`hold_all`] / [`release_holds`].
    pub held_by_stop: bool,
    /// The large pastes in the text, which the CLI is told apart from the
    /// user's own words. A queued row has them in the session's state bag
    /// ([`pastes_of`]), not in its own (GF681).
    pub inline_pastes: Vec<String>,
}

impl QueuedRow {
    /// `toQueueMeta` — the SSE-safe view (no image payloads).
    pub fn meta(&self) -> Value {
        let mut m = serde_json::Map::new();
        m.insert("uuid".into(), self.uuid.clone());
        m.insert("text".into(), self.text.clone());
        if self.slash {
            m.insert("slash".into(), json!(true));
        }
        if self.from_suggestion {
            m.insert("fromSuggestion".into(), json!(true));
        }
        if self.from_goal {
            m.insert("fromGoal".into(), json!(true));
        }
        if self.images.as_ref().is_some_and(|i| !i.is_empty()) {
            m.insert("hasImages".into(), json!(true));
        }
        if self.held_by_stop {
            m.insert("heldByStop".into(), json!(true));
        }
        m.insert("createdAtMs".into(), json!(self.created_at_ms));
        Value::Object(m)
    }
}

const COLS: &str = "uuid, session_id, position, text, images_json, slash, from_suggestion, from_goal, created_at_ms, held_by_stop";

fn to_row(r: &Row) -> rusqlite::Result<QueuedRow> {
    let images_json: Option<String> = get(r, 4)?;
    Ok(QueuedRow {
        uuid: get::<Option<String>, _>(r, 0)?.map_or(Value::Null, Value::String),
        session_id: get(r, 1)?,
        position: r.get(2)?,
        text: Value::String(get(r, 3)?),
        images: images_json.as_deref().and_then(parse_images),
        slash: r.get::<_, i64>(5)? == 1,
        from_suggestion: r.get::<_, i64>(6)? == 1,
        from_goal: r.get::<_, i64>(7)? == 1,
        created_at_ms: r.get(8)?,
        held_by_stop: r.get::<_, i64>(9)? == 1,
        inline_pastes: vec![],
    })
}

/// The state bag's key: `{<uuid>: [<paste>, ...]}`.
const PASTES_KEY: &str = "queuedPastes";

/// Keeps the pastes of `rows` for as long as they're queued, and lets go of
/// those of rows that no longer are. Best effort.
pub fn keep_pastes<'a>(
    cwd: &str,
    session_id: &str,
    rows: impl IntoIterator<Item = (&'a Value, &'a [String])>,
) {
    let state = crate::sessions_db::get_session_state(cwd, session_id);
    let old = state.get(PASTES_KEY).and_then(Value::as_object);
    let mut all = old.cloned().unwrap_or_default();
    if !all.is_empty() {
        let Ok(queue) = read_queue(cwd, session_id) else {
            return;
        };
        all.retain(|uuid, _| queue.iter().any(|r| r.uuid == *uuid));
    }
    for (uuid, pastes) in rows {
        if let Some(uuid) = uuid.as_str().filter(|_| !pastes.is_empty()) {
            all.insert(uuid.to_owned(), json!(pastes));
        }
    }
    if old.map_or(all.is_empty(), |old| *old == all) {
        return;
    }
    let patch = serde_json::Map::from_iter([(PASTES_KEY.to_owned(), Value::Object(all))]);
    if let Err(e) = crate::sessions_db::merge_session_state(cwd, session_id, patch) {
        tracing::warn!(target: crate::log::API, id = %session_id, "[queue] keep pastes: {e}");
    }
}

/// The pastes of a queued row that its text, which can have been edited,
/// still has.
pub fn pastes_of(cwd: &str, row: &QueuedRow) -> Vec<String> {
    let state = crate::sessions_db::get_session_state(cwd, &row.session_id);
    let own = row
        .uuid
        .as_str()
        .and_then(|u| state.get(PASTES_KEY)?.get(u));
    let text = row.text.as_str().unwrap_or_default();
    let own = own.and_then(Value::as_array).into_iter().flatten();
    own.filter_map(Value::as_str)
        .filter(|p| text.contains(p))
        .map(str::to_owned)
        .collect()
}

/// `toRow`'s images: `if (r.images_json)`, then `JSON.parse`, kept when it
/// is an array.
fn parse_images(images_json: &str) -> Option<Vec<Value>> {
    if images_json.is_empty() {
        return None;
    }
    match claudius_agent::js::json_parse(images_json) {
        Ok(Value::Array(a)) => Some(a),
        _ => None,
    }
}

/// `input.images && input.images.length > 0 ? JSON.stringify(input.images)
/// : null`, on the value the sender posted.
fn raw_images_json(images: Option<&Value>) -> Option<String> {
    use claudius_agent::js;
    let v = images?;
    let length_positive = match v {
        Value::Array(a) => !a.is_empty(),
        Value::String(s) => !s.is_empty(),
        // `obj.length > 0`: the comparison converts the property to a number.
        Value::Object(o) => match o.get("length") {
            None | Some(Value::Null) => false,
            Some(Value::Number(n)) => n.as_f64().is_some_and(|n| n > 0.0),
            Some(Value::Bool(b)) => *b,
            Some(l) => js::to_number(&js::to_string(Some(l))) > 0.0,
        },
        // A primitive's `length` is `undefined` (and `false`, `0`, `null` are falsy).
        _ => false,
    };
    length_positive.then(|| js::stringify(v))
}

fn images_json(images: Option<&[ImageInput]>) -> Option<String> {
    images
        .filter(|i| !i.is_empty())
        .and_then(|i| serde_json::to_string(i).ok())
}

pub fn list_queue(cwd: &str, session_id: &str) -> Vec<QueuedRow> {
    read_queue(cwd, session_id).unwrap_or_default()
}

/// [`list_queue`] that tells a failed query from an empty queue, as
/// `listQueue` does (it answers `[]` only for a database that won't open).
pub fn read_queue(cwd: &str, session_id: &str) -> anyhow::Result<Vec<QueuedRow>> {
    let Ok(db) = open_db(cwd, Mode::ReadWrite) else {
        return Ok(vec![]);
    };
    Ok(db.with(|c| {
        let mut st = c.prepare(&format!(
            "SELECT {COLS} FROM queued_messages WHERE session_id = ? ORDER BY position ASC"
        ))?;
        let rows = st.query_map(js_params![session_id], to_row)?;
        rows.collect()
    })?)
}

#[derive(Default)]
pub struct NewQueued<'a> {
    pub session_id: &'a str,
    /// `input.uuid` and `input.text` as the caller passed them, of any JS
    /// type: bound as better-sqlite3 binds them ([`js_args`]), and kept as
    /// they are in the returned row (S29a). A `null` text is `""`.
    pub uuid: Value,
    pub text: Value,
    /// The images as posted (`JSON.stringify`ed as they are).
    pub images: Option<&'a Value>,
    pub slash: bool,
    pub from_suggestion: bool,
    pub from_goal: bool,
}

pub fn enqueue_tail(cwd: &str, input: NewQueued) -> anyhow::Result<QueuedRow> {
    let db = open_db(cwd, Mode::ReadWrite)?;
    let ij = raw_images_json(input.images);
    // `input.text ?? ""`
    let text = match input.text {
        Value::Null => json!(""),
        t => t,
    };
    Ok(db.with_mut(|c| {
        let tx = c.transaction()?;
        let position: i64 = tx.query_row(
            "SELECT COALESCE(MAX(position) + 1, 0) FROM queued_messages WHERE session_id = ?",
            js_params![input.session_id],
            |r| r.get(0),
        )?;
        let created = now_ms();
        // `.run(...)` of the JS values: every number a REAL.
        let args = [
            input.uuid.clone(),
            json!(input.session_id),
            json!(position),
            text.clone(),
            ij.clone().map_or(Value::Null, Value::String),
            json!(input.slash as i64),
            json!(input.from_suggestion as i64),
            json!(input.from_goal as i64),
            json!(created),
        ];
        {
            let mut st = tx.prepare(
                "INSERT INTO queued_messages (uuid, session_id, position, text, images_json, slash, from_suggestion, from_goal, created_at_ms)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
            )?;
            st.execute(js_args(&st, &args)?)?;
        }
        tx.commit()?;
        Ok(QueuedRow {
            uuid: input.uuid,
            session_id: input.session_id.to_owned(),
            position,
            text,
            images: ij.as_deref().and_then(parse_images),
            slash: input.slash,
            from_suggestion: input.from_suggestion,
            from_goal: input.from_goal,
            created_at_ms: created,
            held_by_stop: false,
            inline_pastes: vec![],
        })
    })?)
}

fn pop_where(
    cwd: &str,
    session_id: &str,
    uuid: Option<&Value>,
    unless_held: bool,
) -> anyhow::Result<Option<QueuedRow>> {
    let db = open_db(cwd, Mode::ReadWrite)?;
    Ok(db.with_mut(|c| {
        let tx = c.transaction()?;
        let row = match uuid {
            None => tx
                .query_row(
                    &format!("SELECT {COLS} FROM queued_messages WHERE session_id = ? ORDER BY position ASC LIMIT 1"),
                    js_params![session_id],
                    to_row,
                )
                .optional()?,
            Some(u) => {
                // `.get(sessionId, uuid)` with the JS value (S29a).
                let mut st = tx.prepare(&format!(
                    "SELECT {COLS} FROM queued_messages WHERE session_id = ? AND uuid = ?"
                ))?;
                st.query_row(js_args(&st, &[json!(session_id), u.clone()])?, to_row)
                    .optional()?
            }
        };
        // `opts.unlessHeld`: a held head stays, checked inside the
        // transaction so it's the row that would have been popped.
        let row = row.filter(|r| !(unless_held && r.held_by_stop));
        if let Some(r) = &row {
            tx.execute("DELETE FROM queued_messages WHERE uuid = ?", [r.uuid.as_str()])?;
        }
        tx.commit()?;
        Ok(row)
    })?)
}

/// `popHead(cwd, sessionId, opts)`. `unless_held` is `opts.unlessHeld`
/// (CC 2.1.316, the replaced-Session `start()` drain): `None`, with the
/// queue left intact, when the head is held by a Stop.
pub fn pop_head(
    cwd: &str,
    session_id: &str,
    unless_held: bool,
) -> anyhow::Result<Option<QueuedRow>> {
    pop_where(cwd, session_id, None, unless_held)
}

/// Undo a pop: `row` as it was, at its old position. Rust only: there a
/// session can end between the pop and the send (GF78).
pub fn put_back(cwd: &str, row: &QueuedRow) -> anyhow::Result<()> {
    let db = open_db(cwd, Mode::ReadWrite)?;
    let images = row.images.clone().map(Value::Array);
    Ok(db.with(|c| {
        c.execute(
            &format!("INSERT INTO queued_messages ({COLS}) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"),
            rusqlite::params![
                row.uuid.as_str(),
                row.session_id,
                row.position,
                row.text.as_str(),
                raw_images_json(images.as_ref()),
                row.slash,
                row.from_suggestion,
                row.from_goal,
                row.created_at_ms,
                row.held_by_stop,
            ],
        )
        .map(|_| ())
    })?)
}

/// Put `rows` before the queue's first, in their order. One that is queued
/// already stays where it is. Rust only (GF673).
pub fn put_first(cwd: &str, rows: &[QueuedRow]) -> anyhow::Result<()> {
    let Some(first) = rows.first() else {
        return Ok(());
    };
    let pastes = rows.iter().map(|r| (&r.uuid, &r.inline_pastes[..]));
    keep_pastes(cwd, &first.session_id, pastes);
    let db = open_db(cwd, Mode::ReadWrite)?;
    Ok(db.with_mut(|c| {
        let tx = c.transaction()?;
        let min: i64 = tx.query_row(
            "SELECT COALESCE(MIN(position), 0) FROM queued_messages WHERE session_id = ?",
            js_params![first.session_id],
            |r| r.get(0),
        )?;
        for (row, position) in rows.iter().zip(min - rows.len() as i64..) {
            let images = row.images.clone().map(Value::Array);
            let args = [
                row.uuid.clone(),
                json!(row.session_id),
                json!(position),
                row.text.clone(),
                raw_images_json(images.as_ref()).map_or(Value::Null, Value::String),
                json!(row.slash as i64),
                json!(row.from_suggestion as i64),
                json!(row.from_goal as i64),
                json!(row.created_at_ms),
                json!(row.held_by_stop as i64),
            ];
            let mut st = tx.prepare(&format!(
                "INSERT OR IGNORE INTO queued_messages ({COLS}) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"
            ))?;
            st.execute(js_args(&st, &args)?)?;
        }
        tx.commit()
    })?)
}

/// `popByUuid`: `uuid` is the JS value (a queue snapshot's, as the sender
/// posted it), bound as better-sqlite3 binds it.
pub fn pop_by_uuid(cwd: &str, session_id: &str, uuid: &Value) -> anyhow::Result<Option<QueuedRow>> {
    pop_where(cwd, session_id, Some(uuid), false)
}

/// `holdAll` (CC 2.1.316): marks every row still queued for the session as
/// held by a Stop. The number of rows marked.
pub fn hold_all(cwd: &str, session_id: &str) -> anyhow::Result<usize> {
    let db = open_db(cwd, Mode::ReadWrite)?;
    Ok(db.with(|c| {
        c.execute(
            "UPDATE queued_messages SET held_by_stop = 1 WHERE session_id = ?",
            js_params![session_id],
        )
    })?)
}

/// `releaseHolds`: clears every Stop hold for the session, so the queue
/// drains as it would in-process. The number of rows released.
pub fn release_holds(cwd: &str, session_id: &str) -> anyhow::Result<usize> {
    let db = open_db(cwd, Mode::ReadWrite)?;
    Ok(db.with(|c| {
        c.execute(
            "UPDATE queued_messages SET held_by_stop = 0 WHERE session_id = ? AND held_by_stop = 1",
            js_params![session_id],
        )
    })?)
}

pub fn remove_by_uuid(cwd: &str, session_id: &str, uuid: &str) -> anyhow::Result<bool> {
    let db = open_db(cwd, Mode::ReadWrite)?;
    Ok(db.with(|c| {
        c.execute(
            "DELETE FROM queued_messages WHERE session_id = ? AND uuid = ?",
            js_params![session_id, uuid],
        )
    })? > 0)
}

/// `updateByUuid`, which nothing calls: kept for the recorded run of this
/// module (`tests/sqlite_text_golden.rs`). `images`: `None` = leave, `Some(None)`/`Some(empty)` = clear.
pub fn update_by_uuid(
    cwd: &str,
    session_id: &str,
    uuid: &str,
    text: Option<&str>,
    images: Option<Option<&[ImageInput]>>,
) -> anyhow::Result<bool> {
    if text.is_none() && images.is_none() {
        return Ok(false);
    }
    let db = open_db(cwd, Mode::ReadWrite)?;
    let n = db.with(|c| match (text, images) {
        (Some(t), Some(i)) => c.execute(
            "UPDATE queued_messages SET text = ?, images_json = ? WHERE session_id = ? AND uuid = ?",
            js_params![t, images_json(i), session_id, uuid],
        ),
        (Some(t), None) => {
            c.execute("UPDATE queued_messages SET text = ? WHERE session_id = ? AND uuid = ?", js_params![t, session_id, uuid])
        }
        (None, Some(i)) => c.execute(
            "UPDATE queued_messages SET images_json = ? WHERE session_id = ? AND uuid = ?",
            js_params![images_json(i), session_id, uuid],
        ),
        (None, None) => Ok(0),
    })?;
    Ok(n > 0)
}

pub fn move_by_uuid(cwd: &str, session_id: &str, uuid: &str, up: bool) -> anyhow::Result<bool> {
    let db = open_db(cwd, Mode::ReadWrite)?;
    Ok(db.with_mut(|c| {
        let tx = c.transaction()?;
        let me: Option<(String, i64)> = tx
            .query_row(
                "SELECT uuid, position FROM queued_messages WHERE session_id = ? AND uuid = ?",
                js_params![session_id, uuid],
                |r| Ok((get(r, 0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((me_uuid, me_pos)) = me else { return Ok(false) };
        let sql = if up {
            "SELECT uuid, position FROM queued_messages WHERE session_id = ? AND position < ? ORDER BY position DESC LIMIT 1"
        } else {
            "SELECT uuid, position FROM queued_messages WHERE session_id = ? AND position > ? ORDER BY position ASC LIMIT 1"
        };
        let nb: Option<(String, i64)> =
            tx.query_row(sql, js_params![session_id, me_pos], |r| Ok((get(r, 0)?, r.get(1)?))).optional()?;
        let Some((nb_uuid, nb_pos)) = nb else { return Ok(false) };
        tx.execute("UPDATE queued_messages SET position = -1 WHERE uuid = ?", [&me_uuid])?;
        tx.execute("UPDATE queued_messages SET position = ? WHERE uuid = ?", params![me_pos, nb_uuid])?;
        tx.execute("UPDATE queued_messages SET position = ? WHERE uuid = ?", params![nb_pos, me_uuid])?;
        tx.commit()?;
        Ok(true)
    })?)
}

/// `clearAll`, which nothing calls: see [`update_by_uuid`].
pub fn clear_all(cwd: &str, session_id: &str) -> anyhow::Result<()> {
    let db = open_db(cwd, Mode::ReadWrite)?;
    db.with(|c| {
        c.execute(
            "DELETE FROM queued_messages WHERE session_id = ?",
            js_params![session_id],
        )
    })?;
    Ok(())
}
