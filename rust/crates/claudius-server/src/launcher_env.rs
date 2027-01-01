//! What a launcher gives this process alone. Not TS (GF359).
//!
//! `claudiusd` and the desktop app start the server with
//! `NODE_ENV=production`, and `PORT=8080 make up` leaves `PORT` in its
//! environment. Everything the server starts would inherit them: in Claude's
//! tools, a hook or a `!` command, `npm install` skips the dev dependencies
//! then, and a dev server wants Claudius's own port. So [`leave`] takes them
//! out of the environment before anything starts; the server reads its own
//! copy here. What the user sets for Claude, in the `env` of a settings file
//! or a workspace, is not in this environment and stays.

use std::ffi::OsString;
use std::sync::OnceLock;

static NODE_ENV: OnceLock<Option<String>> = OnceLock::new();

/// The `NODE_ENV` this process was started with.
pub fn node_env() -> Option<String> {
    match NODE_ENV.get() {
        Some(v) => v.clone(),
        None => std::env::var("NODE_ENV").ok(),
    }
}

/// The variables of `env` that are this server's own, given its arguments.
fn own(args: &[OsString], env: impl Fn(&str) -> Option<String>) -> Vec<&'static str> {
    let arg = |names: [&str; 2]| {
        let at = args.iter().rposition(|a| names.iter().any(|n| a == n))?;
        args.get(at + 1)?.to_str().map(str::to_owned)
    };
    let port = arg(["--port", "-p"]).or_else(|| env("CLAUDIUS_RS_PORT"));
    let host = arg(["--host", ""]).or_else(|| env("CLAUDIUS_RS_HOST"));
    let mut out = Vec::new();
    if env("NODE_ENV").as_deref() == Some("production") {
        out.push("NODE_ENV");
    }
    if port.is_some() && env("PORT") == port {
        out.push("PORT");
    }
    if host.is_some() && env("HOST") == host {
        out.push("HOST");
    }
    out
}

/// Takes this server's own variables out of the environment.
///
/// # Safety
/// As [`std::env::remove_var`]: no other thread may run yet.
pub unsafe fn leave() {
    let _ = NODE_ENV.set(std::env::var("NODE_ENV").ok());
    let args: Vec<OsString> = std::env::args_os().collect();
    for key in own(&args, |k| std::env::var(k).ok()) {
        // SAFETY: the caller's.
        unsafe { std::env::remove_var(key) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_servers_own_values_go() {
        let args = |a: &[&str]| a.iter().map(OsString::from).collect::<Vec<_>>();
        let env = |vars: &'static [(&'static str, &'static str)]| {
            move |k: &str| {
                let found = vars.iter().find(|(name, _)| *name == k);
                found.map(|(_, v)| (*v).to_owned())
            }
        };
        let started = args(&["claudius", "--host", "0.0.0.0", "--port", "8080"]);
        let vars = &[
            ("NODE_ENV", "production"),
            ("PORT", "8080"),
            ("HOST", "0.0.0.0"),
        ];
        assert_eq!(own(&started, env(vars)), ["NODE_ENV", "PORT", "HOST"]);
        let users = &[("NODE_ENV", "test"), ("PORT", "4000"), ("HOST", "::1")];
        assert!(own(&started, env(users)).is_empty());
        assert!(own(&args(&["claudius"]), env(&[("PORT", "8080")])).is_empty());
    }
}
