//! The settings file routes: ports of `app/api/settings/route.ts` (GET),
//! `settings/full` (GET, PUT), `settings/permissions` (GET, POST),
//! `settings/auto-mode` (GET, POST, DELETE), `settings/additional-dirs`
//! (POST) and `settings/skill-overrides` (GET, POST), over
//! [`claudius_core::settings`].
//!
//! * `GET /api/settings?cwd=&scope=`: one scope's settings value as
//!   `JSON.parse` reads it (`{scope, settings}`; any JSON value, `{}` for a
//!   missing file), or all three (`{scopes: [{scope, settings}]}`). A
//!   `scope` that isn't `user` / `project` / `local` is a 400, checked after
//!   the cwd.
//! * `GET /api/settings/full?cwd=`: `{cwd, scopes: [{scope, path,
//!   settings}]}`. `PUT {scope, cwd?, patch}` (CC 2.1.323) applies `patch`
//!   (`{set?, unset?}`, else the 400 `invalid patch`) to a fresh read of the
//!   scope's file ([`settings_patch::apply_settings_patch`]: the top-level
//!   keys set, except `__proto__` / `constructor` / `prototype`, then the
//!   `unset` ones deleted), so a hand edit made since the page loaded is
//!   kept, entry by entry in a grouped setting; an entry changed on both
//!   sides is a 409 (GF984, [`save_guard::merge_settings`]; the TS replaces the
//!   group). Without a `patch`, `PUT {scope, cwd?, settings}` writes
//!   `settings` (any object or array) over the file as it is.
//! * `GET /api/settings/permissions?cwd=`: each scope's `permissions ?? {}`.
//!   `POST {scope, cwd?, ruleDelta}` (CC 2.1.323; `{kind, add?, remove?}`,
//!   else the 400 `invalid ruleDelta`) changes one rule list against a
//!   fresh read ([`settings::update_permission_rule_list`]); without one,
//!   `POST {scope, cwd?, patch}` spreads `patch` over the scope's
//!   `permissions`. Either answers the whole new value.
//! * `/api/settings/auto-mode`: the user scope's `autoMode` (GET), `patch`
//!   spread over it (POST; with the values the sender started from in the
//!   optional `base`, its lists are merged: GF220), or the key dropped
//!   (DELETE, `cwd` in the query).
//! * `POST /api/settings/additional-dirs {scope, cwd?, add?, remove?}`:
//!   `permissions.additionalDirectories` as a JS `Set` (SameValueZero, the
//!   file's entries first), `add`ed then `remove`d; the key goes when the
//!   list empties, and `permissions` when every value left in it is `null`.
//!   A network path in `add` (a UNC share or a `/net/<host>` automount,
//!   after JS `trim`) is refused with a 400 before the cwd is looked at.
//! * `/api/settings/skill-overrides`: the project scope's `skillOverrides`
//!   (GET), or one name set to one of the four values (POST; `"on"` deletes
//!   it, and an emptied map is dropped).
//!
//! A cwd that `resolveTrustedCwd` doesn't know is the 400 `unknown cwd` (a
//! non-string `cwd` is no input: the server's cwd). Bodies are a bare `await
//! req.json()` (an empty or malformed body is Next's empty 500), read with
//! ±Infinity kept apart from `null` and lone surrogates kept
//! ([`db_agents::json_parse_js`]), as are the files. A throw is the empty
//! 500, logged as `[api/settings/…] <name>: <message>`: a file that doesn't load, an fs error, or V8's `TypeError`
//! (reading a key off a `null` file, a non-string in `add`). The exception
//! is a permissions save (a `patch` or a `ruleDelta`) or an `/add-dir`
//! save (CC 2.1.326): from the file's read to its write, a failure is
//! `{error}` naming the settings file
//! ([`settings::settings_save_failure`]), 422 when the file doesn't load and
//! 500 otherwise (with the errno's hint, or `couldn't update` for a
//! `TypeError`, a non-iterable `remove` included), and nothing is logged.
//! No live session is told: the CLI reads these files at its next start. The
//! exception is `crossSessionInbound`, which Claudius itself hands to each CLI
//! ([`claudius_core::cross_session`], GF689).

use axum::Router;
use axum::body::Bytes;
use axum::extract::{RawQuery, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use claudius_agent::js;
use claudius_core::permission_rule_lint::{
    PermissionRuleKind, permission_rule_refusal_message, validate_permission_rule,
};
use claudius_core::settings::{self, Scope, UpdateError};
use claudius_core::{
    cross_session, db_agents, js_string, log, model_pricing_override, project_grants, save_guard,
    settings_check, settings_patch, trusted_cwd,
};
use serde_json::{Map, Value, json};

use crate::AppState;
use crate::body::{JsonBody, thrown};
use crate::session_transcript::search_param;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/settings", get(get_settings))
        .route("/api/settings/full", get(get_full).put(put_full))
        .route(
            "/api/settings/permissions",
            get(get_permissions).post(post_permissions),
        )
        .route(
            "/api/settings/auto-mode",
            get(get_auto_mode)
                .post(post_auto_mode)
                .delete(delete_auto_mode),
        )
        .route("/api/settings/additional-dirs", post(post_additional_dirs))
        .route(
            "/api/settings/skill-overrides",
            get(get_skill_overrides).post(post_skill_override),
        )
}

const SCOPES: [(Scope, &str); 3] = [
    (Scope::User, "user"),
    (Scope::Project, "project"),
    (Scope::Local, "local"),
];

/// `NextResponse.json(body, {status})`.
fn json_text(status: StatusCode, body: &Value) -> Response {
    (
        status,
        [(header::CONTENT_TYPE, "application/json")],
        js_string::stringify(body),
    )
        .into_response()
}

fn ok(body: &Value) -> Response {
    json_text(StatusCode::OK, body)
}

fn bad_request(msg: &str) -> Response {
    json_text(StatusCode::BAD_REQUEST, &json!({ "error": msg }))
}

/// A throw the TS handler doesn't catch: Next's empty 500.
fn failed(route: &str, name: &str, message: &dyn std::fmt::Display) -> Response {
    tracing::error!(target: log::API, "[api/{route}] {name}: {message}");
    thrown()
}

fn update_failed(route: &str, e: &UpdateError) -> Response {
    failed(route, e.name(), e)
}

/// The `catch` around a permissions / `/add-dir` save (CC 2.1.326):
/// `settingsSaveFailure(body.scope, cwd, err)` as `{error}` with its status
/// (422 for a file that doesn't load, else 500), nothing logged. Only
/// `pathFor` refusing the cwd escapes it, as Next's empty 500.
fn save_failed(route: &str, scope: Scope, cwd: &str, e: &UpdateError) -> Response {
    match settings::settings_save_failure(scope, cwd, e) {
        Ok(f) => json_text(
            StatusCode::from_u16(f.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
            &json!({ "error": f.error }),
        ),
        Err(thrown) => failed(route, thrown.name(), &thrown),
    }
}

/// `await req.json()`, uncaught.
fn body(route: &str, bytes: &[u8]) -> Result<Value, Box<Response>> {
    db_agents::json_parse_js(&JsonBody::text(bytes))
        .map_err(|m| Box::new(failed(route, "SyntaxError", &m)))
}

/// `body.key` when `typeof` it is `"string"`.
fn text<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(db_agents::as_str)
}

/// `!body?.scope || !SCOPES.includes(body.scope)` failing.
fn scope_of(v: &Value) -> Option<Scope> {
    text(v, "scope").and_then(Scope::parse)
}

/// `typeof v === "object" && v !== null`.
fn is_object(v: Option<&Value>) -> bool {
    matches!(v, Some(Value::Object(_) | Value::Array(_)))
}

/// `resolveTrustedCwd(input)`: a non-string input is no input.
async fn trusted(input: Option<&str>) -> Option<String> {
    trusted_cwd::trust(input).await
}

fn unknown_cwd() -> Response {
    bad_request("unknown cwd")
}

/// `GET /api/settings`.
async fn get_settings(RawQuery(query): RawQuery) -> Response {
    const ROUTE: &str = "settings";
    let q = query.as_deref();
    let Some(cwd) = trusted(search_param(q, "cwd").as_deref()).await else {
        return unknown_cwd();
    };
    if let Some(name) = search_param(q, "scope").filter(|s| !s.is_empty()) {
        let Some(scope) = Scope::parse(&name) else {
            return bad_request("invalid scope");
        };
        return match settings::read_settings_twin(scope, &cwd) {
            Ok(v) => ok(&json!({ "scope": name, "settings": settings::plain(&v) })),
            Err(e) => failed(ROUTE, e.name(), &e),
        };
    }
    let mut all = Vec::new();
    for (scope, name) in SCOPES {
        match settings::read_settings_twin(scope, &cwd) {
            Ok(v) => all.push(json!({ "scope": name, "settings": settings::plain(&v) })),
            Err(e) => return failed(ROUTE, e.name(), &e),
        }
    }
    ok(&json!({ "scopes": all }))
}

/// `GET /api/settings/full`.
async fn get_full(RawQuery(query): RawQuery) -> Response {
    let Some(cwd) = trusted(search_param(query.as_deref(), "cwd").as_deref()).await else {
        return unknown_cwd();
    };
    let mut out = Vec::new();
    for (scope, name) in SCOPES {
        match settings::read_settings_twin(scope, &cwd) {
            Ok(v) => {
                let path = settings::path_for(scope, &cwd)
                    .to_string_lossy()
                    .into_owned();
                save_guard::settings_opened(&path, &v);
                out.push(json!({
                    "scope": name,
                    "path": path,
                    "settings": settings::plain(&v),
                }));
            }
            Err(e) => return failed("settings/full", e.name(), &e),
        }
    }
    ok(&json!({ "cwd": cwd, "scopes": out }))
}

/// Why Claude Code wouldn't read the file after this save, when the save is
/// what causes it ([`settings_check::introduced`]).
fn unread(current: &Value, next: &Value) -> Option<String> {
    let none = Map::new();
    let found = settings_check::introduced(current.as_object().unwrap_or(&none), next.as_object()?);
    settings_check::refusal(&found)
}

/// `PUT /api/settings/full`.
async fn put_full(State(app): State<AppState>, bytes: Bytes) -> Response {
    const ROUTE: &str = "settings/full";
    let b = match body(ROUTE, &bytes) {
        Ok(b) => b,
        Err(r) => return *r,
    };
    let Some(scope) = scope_of(&b) else {
        return bad_request("invalid scope");
    };
    // `body.patch !== undefined ? parseSettingsPatch(body.patch) : null`
    let patch = match b.get("patch") {
        None => None,
        Some(raw) => match settings_patch::parse_settings_patch(raw) {
            Some(mut p) => {
                // GF1015: the TS saves them, and they price every model.
                let pricing = p.set.get_mut("modelPricing");
                if let Some(Err(why)) = pricing.map(model_pricing_override::drop_unnamed_rows) {
                    return bad_request(why);
                }
                Some(p)
            }
            None => return bad_request("invalid patch"),
        },
    };
    if patch.is_none() && !is_object(b.get("settings")) {
        return bad_request("settings required");
    }
    let Some(cwd) = trusted(text(&b, "cwd")).await else {
        return unknown_cwd();
    };
    let inbound = cross_session::saved();
    // CC 2.1.327 — a save that didn't reach disk (the file doesn't load, or
    // can't be written) returns a message naming the file instead of a bare 500.
    let written = match patch {
        // CC 2.1.323 + CC 2.1.330: merged into a fresh read under the file's lock.
        Some(patch) => {
            let path = settings::path_for(scope, &cwd)
                .to_string_lossy()
                .into_owned();
            let merged = settings::with_settings_lock(scope, &cwd, || {
                let current = settings::read_settings_twin(scope, &cwd)?;
                let next = match save_guard::merge_settings(&path, &current, &patch) {
                    Ok(next) => settings::plain(&Value::Object(next)),
                    Err(refused) => return Ok(Err(Box::new(crate::body::refused(&refused)))),
                };
                if let Some(why) = unread(&settings::plain(&current), &next) {
                    return Ok(Err(Box::new(bad_request(&why))));
                }
                project_grants::write(scope, &cwd, &next).map(Ok)
            });
            match merged {
                Ok(Err(refused)) => return *refused,
                Ok(Ok(())) => Ok(()),
                Err(e) => Err(e),
            }
        }
        None => {
            let next = settings::plain(&b["settings"]);
            let current = settings::read_settings_twin(scope, &cwd).unwrap_or_default();
            if let Some(why) = unread(&settings::plain(&current), &next) {
                return bad_request(&why);
            }
            project_grants::write(scope, &cwd, &next)
        }
    };
    cross_session::tell_chats(&app.mgr, inbound);
    match written {
        Ok(()) => ok(&json!({ "ok": true })),
        Err(e) => save_failed(ROUTE, scope, &cwd, &UpdateError::Settings(e)),
    }
}

/// `GET /api/settings/permissions`.
async fn get_permissions(RawQuery(query): RawQuery) -> Response {
    const ROUTE: &str = "settings/permissions";
    let Some(cwd) = trusted(search_param(query.as_deref(), "cwd").as_deref()).await else {
        return unknown_cwd();
    };
    let mut out = Map::new();
    for (scope, name) in SCOPES {
        let s = match settings::read_settings_twin(scope, &cwd) {
            Ok(s) => s,
            Err(e) => return failed(ROUTE, e.name(), &e),
        };
        match settings::get_twin(&s, "permissions") {
            Ok(p) => out.insert(name.into(), settings::plain(&settings::or_empty(p))),
            Err(e) => return update_failed(ROUTE, &e),
        };
    }
    if let Some(note) = claudius_core::managed_settings::resolve_not_read_note() {
        out.insert("managedNotRead".into(), Value::String(note));
    }
    ok(&Value::Object(out))
}

/// `POST /api/settings/permissions`.
async fn post_permissions(bytes: Bytes) -> Response {
    const ROUTE: &str = "settings/permissions";
    let b = match body(ROUTE, &bytes) {
        Ok(b) => b,
        Err(r) => return *r,
    };
    let Some(scope) = scope_of(&b) else {
        return bad_request("invalid scope");
    };
    let delta = match b.get("ruleDelta") {
        None => None,
        Some(raw) => match rule_delta(raw) {
            Some(d) => Some(d),
            None => return bad_request("invalid ruleDelta"),
        },
    };
    let mut adding: Vec<(PermissionRuleKind, String)> = Vec::new();
    if let Some(d) = &delta {
        let kind = PermissionRuleKind::parse(d.kind).expect("validated rule kind");
        for r in &d.add {
            adding.push((kind, r.clone()));
        }
    } else {
        if !is_object(b.get("patch")) {
            return bad_request("patch required");
        }
        let patch = &b["patch"];
        for k in RULE_KINDS {
            let field = patch.as_object().and_then(|m| m.get(k));
            let Some(rules) = string_list(field) else {
                return bad_request("invalid patch");
            };
            let kind = PermissionRuleKind::parse(k).expect("validated rule kind");
            for r in rules {
                adding.push((kind, r));
            }
        }
    }
    // CC 2.1.332 — refuse any rule the engine would skip at the next start
    // (removals stay allowed so a bad rule already in the file can be deleted).
    for (kind, rule) in &adding {
        if let Some(reason) =
            permission_rule_refusal_message(&validate_permission_rule(rule, *kind))
        {
            return bad_request(&format!(
                "\"{rule}\" would be skipped at the next start: {reason}"
            ));
        }
    }
    let Some(cwd) = trusted(text(&b, "cwd")).await else {
        return unknown_cwd();
    };
    // A list adds no setting by name.
    if delta.is_none() && b["patch"].is_object() {
        let next = json!({ "permissions": settings::plain(&b["patch"]) });
        let current = settings::read_settings_twin(scope, &cwd).unwrap_or_default();
        if let Some(why) = unread(&settings::plain(&current), &next) {
            return bad_request(&why);
        }
    }
    // CC 2.1.326: a rule must never look saved when the file wasn't
    // written.
    let saved = match &delta {
        Some(d) => settings::update_permission_rule_list(scope, &cwd, d.kind, &d.add, &d.remove),
        None => settings::update_permissions(scope, &cwd, &b["patch"]),
    };
    match saved {
        Ok(next) => ok(&json!({ "ok": true, "settings": settings::plain(&next) })),
        Err(e) => save_failed(ROUTE, scope, &cwd, &e),
    }
}

/// The rule lists a `ruleDelta` may name.
const RULE_KINDS: [&str; 3] = ["allow", "ask", "deny"];

/// A `ruleDelta` (CC 2.1.323): rules added to and removed from one list.
struct RuleDelta {
    kind: &'static str,
    add: Vec<String>,
    remove: Vec<String>,
}

/// `isStringList(v)`: absent, or an array of strings (`undefined` is no
/// rule; `null` is refused).
fn string_list(v: Option<&Value>) -> Option<Vec<String>> {
    match v {
        None => Some(Vec::new()),
        Some(Value::Array(items)) => items
            .iter()
            .map(|x| db_agents::as_str(x).map(str::to_owned))
            .collect(),
        Some(_) => None,
    }
}

/// `body.ruleDelta` when the route's check passes: an object (an array has
/// no `kind`) whose `kind` is one of [`RULE_KINDS`] and whose `add` and
/// `remove` are string lists.
fn rule_delta(v: &Value) -> Option<RuleDelta> {
    let Value::Object(d) = v else {
        return None;
    };
    let kind = d.get("kind").and_then(db_agents::as_str)?;
    let kind = RULE_KINDS.into_iter().find(|k| *k == kind)?;
    Some(RuleDelta {
        kind,
        add: string_list(d.get("add"))?,
        remove: string_list(d.get("remove"))?,
    })
}

/// The user scope's `autoMode ?? {}`, for GET.
async fn get_auto_mode(RawQuery(query): RawQuery) -> Response {
    const ROUTE: &str = "settings/auto-mode";
    let Some(cwd) = trusted(search_param(query.as_deref(), "cwd").as_deref()).await else {
        return unknown_cwd();
    };
    let s = match settings::read_settings_twin(Scope::User, &cwd) {
        Ok(s) => s,
        Err(e) => return failed(ROUTE, e.name(), &e),
    };
    match settings::get_twin(&s, "autoMode") {
        Ok(a) => ok(&json!({ "autoMode": settings::plain(&settings::or_empty(a)) })),
        Err(e) => update_failed(ROUTE, &e),
    }
}

/// `POST /api/settings/auto-mode`.
async fn post_auto_mode(bytes: Bytes) -> Response {
    const ROUTE: &str = "settings/auto-mode";
    let b = match body(ROUTE, &bytes) {
        Ok(b) => b,
        Err(r) => return *r,
    };
    if !is_object(b.get("patch")) {
        return bad_request("patch required");
    }
    let Some(cwd) = trusted(text(&b, "cwd")).await else {
        return unknown_cwd();
    };
    // CC 2.1.327 — name ~/.claude/settings.json when the change couldn't be saved.
    match settings::update_auto_mode(&cwd, &b["patch"], b.get("base")) {
        Ok(next) => ok(&json!({
            "ok": true,
            "autoMode": settings::plain(&settings::or_empty(next.get("autoMode"))),
        })),
        Err(e) => save_failed(ROUTE, Scope::User, &cwd, &e),
    }
}

/// `DELETE /api/settings/auto-mode`.
async fn delete_auto_mode(RawQuery(query): RawQuery) -> Response {
    let Some(cwd) = trusted(search_param(query.as_deref(), "cwd").as_deref()).await else {
        return unknown_cwd();
    };
    match settings::reset_auto_mode(&cwd) {
        Ok(_) => ok(&json!({ "ok": true, "autoMode": {} })),
        Err(e) => save_failed("settings/auto-mode", Scope::User, &cwd, &e),
    }
}

/// `isNetworkPath(raw)`: `/^\\\\[^\\]+\\/` or `/^\/net\/[^/]+(\/|$)/` on
/// the JS-trimmed text.
fn is_network_path(raw: &str) -> bool {
    let p = js::trim(raw);
    let unc = p
        .strip_prefix("\\\\")
        .and_then(|rest| rest.find('\\'))
        .is_some_and(|run| run > 0);
    let automount = p
        .strip_prefix("/net/")
        .is_some_and(|rest| !rest.is_empty() && !rest.starts_with('/'));
    unc || automount
}

/// Set membership (SameValueZero) between twins: numbers by value, every
/// object or array distinct.
fn same_value_zero(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Object(_) | Value::Array(_), _) | (_, Value::Object(_) | Value::Array(_)) => false,
        _ => a == b,
    }
}

/// V8's `TypeError` for `for (… of v)` over a value that isn't iterable.
fn not_iterable(v: &Value) -> String {
    let what = match v {
        Value::Bool(b) => format!("boolean {b}"),
        // A string here is an Infinity sentinel (other strings iterate); a
        // number's `String()` never throws.
        Value::Number(_) | Value::String(_) => {
            format!("number {}", db_agents::js_string(v).unwrap_or_default())
        }
        _ => "object".to_owned(),
    };
    format!("{what} is not iterable (cannot read property Symbol(Symbol.iterator))")
}

/// `POST /api/settings/additional-dirs`.
async fn post_additional_dirs(bytes: Bytes) -> Response {
    const ROUTE: &str = "settings/additional-dirs";
    let type_error = |m: &str| failed(ROUTE, "TypeError", &m);
    let b = match body(ROUTE, &bytes) {
        Ok(b) => b,
        Err(r) => return *r,
    };
    let Some(scope) = scope_of(&b) else {
        return bad_request("invalid scope");
    };
    // `(body.add ?? []).filter(isNetworkPath)`
    let add: &[Value] = match b.get("add") {
        None | Some(Value::Null) => &[],
        Some(Value::Array(items)) => items,
        Some(_) => return type_error("(body.add ?? []).filter is not a function"),
    };
    let mut rejected = Vec::new();
    for a in add {
        match a {
            Value::Null => return type_error(&settings::null_property_error("trim")),
            a => match db_agents::as_str(a) {
                Some(s) if is_network_path(s) => rejected.push(s),
                Some(_) => {}
                None => return type_error("raw.trim is not a function"),
            },
        }
    }
    if !rejected.is_empty() {
        return bad_request(&format!(
            "Network paths aren't allowed as additional directories: {}. On Windows, use a mapped drive letter instead.",
            rejected.join(", ")
        ));
    }
    // What `/add-dir` sends in a chat that isn't running: it has no folder to
    // name, and the first workspace isn't the one meant (GF389).
    if scope == Scope::Project && b.get("cwd") == Some(&Value::Null) {
        return bad_request(
            "This chat isn't running, so no folder was added. Send a message first, then try again.",
        );
    }
    let Some(cwd) = trusted(text(&b, "cwd")).await else {
        return unknown_cwd();
    };
    // CC 2.1.326: a folder must never look added when the file wasn't
    // written.
    match save_additional_dirs(scope, &cwd, &b, add) {
        Ok(dirs) => ok(&json!({
            "ok": true,
            "additionalDirectories": settings::plain(&Value::Array(dirs)),
        })),
        Err(e) => save_failed(ROUTE, scope, &cwd, &e),
    }
}

/// `saveAdditionalDirs(body, cwd)`: the merged list, written. Everything it
/// throws goes to the route's `catch`, the `TypeError`s included.
fn save_additional_dirs(
    scope: Scope,
    cwd: &str,
    b: &Value,
    add: &[Value],
) -> Result<Vec<Value>, UpdateError> {
    settings::with_settings_lock(scope, cwd, || {
        let current = settings::read_settings_twin(scope, cwd)?;
        let permissions = settings::get_twin(&current, "permissions")?;
        // `new Set(Array.isArray(settings.permissions?.additionalDirectories) ? … : [])`
        let mut dirs = match permissions.and_then(|p| p.get("additionalDirectories")) {
            Some(Value::Array(items)) => js::dedupe(items.clone()),
            _ => Vec::new(),
        };
        for a in add {
            if !dirs.iter().any(|d| same_value_zero(d, a)) {
                dirs.push(a.clone());
            }
        }
        // `for (const r of body.remove ?? [])`: a string by code point.
        let remove: Vec<Value> = match b.get("remove") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(items)) => items.clone(),
            Some(v @ Value::String(s)) if db_agents::as_str(v).is_some() => {
                s.chars().map(|c| Value::String(c.into())).collect()
            }
            Some(v) => return Err(UpdateError::Type(not_iterable(v))),
        };
        for r in &remove {
            if let Some(i) = dirs.iter().position(|d| same_value_zero(d, r)) {
                dirs.remove(i);
            }
        }
        let mut perms = settings::spread_or_empty(permissions);
        if dirs.is_empty() {
            // `additionalDirectories: undefined`, which JSON.stringify leaves out.
            perms.shift_remove("additionalDirectories");
        } else {
            perms.insert("additionalDirectories".into(), Value::Array(dirs.clone()));
        }
        let drop_permissions = perms.values().all(Value::is_null);
        let mut next = settings::spread_twin(&current);
        next.insert("permissions".into(), Value::Object(perms));
        if drop_permissions {
            next.shift_remove("permissions");
        }
        project_grants::write(scope, cwd, &settings::plain(&Value::Object(next)))?;
        if scope == Scope::Project {
            let kept: Vec<Value> = add.iter().filter(|a| dirs.contains(a)).cloned().collect();
            project_grants::note_folders(cwd, &kept);
        }
        Ok(dirs)
    })
}

/// The project scope's `skillOverrides ?? {}`, for GET.
async fn get_skill_overrides(RawQuery(query): RawQuery) -> Response {
    const ROUTE: &str = "settings/skill-overrides";
    let Some(cwd) = trusted(search_param(query.as_deref(), "cwd").as_deref()).await else {
        return unknown_cwd();
    };
    let s = match settings::read_settings_twin(Scope::Project, &cwd) {
        Ok(s) => s,
        Err(e) => return failed(ROUTE, e.name(), &e),
    };
    match settings::get_twin(&s, "skillOverrides") {
        Ok(o) => ok(&json!({ "skillOverrides": settings::plain(&settings::or_empty(o)) })),
        Err(e) => update_failed(ROUTE, &e),
    }
}

/// `POST /api/settings/skill-overrides`.
async fn post_skill_override(bytes: Bytes) -> Response {
    const ROUTE: &str = "settings/skill-overrides";
    let b = match body(ROUTE, &bytes) {
        Ok(b) => b,
        Err(r) => return *r,
    };
    let Some(name) = text(&b, "name").filter(|n| !n.is_empty()) else {
        return bad_request("name required");
    };
    let value = b.get("value");
    if !settings::is_skill_override_value(value) {
        return bad_request("invalid value");
    }
    let Some(cwd) = trusted(text(&b, "cwd")).await else {
        return unknown_cwd();
    };
    let value = value.and_then(Value::as_str).unwrap_or_default();
    // CC 2.1.327 — name the file when the toggle couldn't be saved.
    match settings::update_skill_override(&cwd, name, value) {
        Ok(next) => ok(&json!({
            "ok": true,
            "skillOverrides": settings::plain(&settings::or_empty(next.get("skillOverrides"))),
        })),
        Err(e) => save_failed(ROUTE, Scope::Project, &cwd, &e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn network_paths_match_the_ts_regexes() {
        for p in [
            r"\\server\share",
            r"\\s\",
            " \\\\s\\x ",
            "\u{feff}\\\\a\\b",
            "/net/host",
            "/net/host/x",
            "/net/h\n",
            "\t/net/h ",
            "\u{a0}/net/h",
            "/net/\u{1f600}",
        ] {
            assert!(is_network_path(p), "{p:?}");
        }
        for p in [
            r"\\server",
            r"\\\x",
            r"\server\share",
            "//server/share",
            "/net/",
            "/net//x",
            "/net",
            "/NET/h",
            "//net/h",
            "/network/h",
            "net/h",
            "\u{85}/net/h",
            "",
        ] {
            assert!(!is_network_path(p), "{p:?}");
        }
    }

    #[test]
    fn set_membership_is_same_value_zero() {
        assert!(same_value_zero(&json!(0), &json!(-0.0)));
        assert!(same_value_zero(&json!(1), &json!(1.0)));
        assert!(!same_value_zero(&json!(1), &json!("1")));
        assert!(same_value_zero(&json!(null), &json!(null)));
        assert!(same_value_zero(&json!("a"), &json!("a")));
        assert!(!same_value_zero(&json!({}), &json!({})));
        assert!(!same_value_zero(&json!([]), &json!([])));
        assert!(!same_value_zero(&json!("a"), &json!(["a"])));
    }

    #[test]
    fn not_iterable_reads_like_v8() {
        let tail = " is not iterable (cannot read property Symbol(Symbol.iterator))";
        let inf = db_agents::json_parse("-1e400").unwrap();
        for (v, what) in [
            (json!(5), "number 5"),
            (json!(-0.0), "number 0"),
            (json!(1e21), "number 1e+21"),
            (inf, "number -Infinity"),
            (json!(true), "boolean true"),
            (json!(false), "boolean false"),
            (json!({}), "object"),
        ] {
            assert_eq!(not_iterable(&v), format!("{what}{tail}"));
        }
    }
}
