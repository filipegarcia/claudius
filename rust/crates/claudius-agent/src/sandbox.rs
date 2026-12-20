//! The SDK's sandbox merge (0.3.299 `CZ()` + `bZ()`, 0.3.312 `i6()` + `s6()`,
//! 0.3.352 `eR()` + `ese()`).
//!
//! `query({sandbox})` doesn't send the sandbox as a flag. It folds it into
//! the `--settings` JSON: the existing `settings.sandbox` is deep-merged with
//! the option, a few keys are pruned so the option's intent survives the
//! merge, and an enabled sandbox defaults to `failIfUnavailable: true`.
//! Since 0.3.352 settings that don't parse are an error, an option that
//! turns the filesystem sandbox on also drops an inherited `default:
//! "allow"`, and the option's `denyRead` prunes the inherited `allowRead`
//! entries it covers (with Node's `path.posix` and `os.homedir()`).
//!
//! **Not ported:** for a `network.deniedDomains` that is neither an array, a
//! string nor an object with a numeric `length`, JS would coerce its
//! `.length` with `>`. Such values count as empty here; the CLI's own schema
//! rejects them anyway. A settings string with a lone-surrogate escape reads
//! it as U+FFFD (`js::json_parse`), where the SDK writes it back as `\udXXX`.
//! The `allowRead` pruning uses `path.posix`, as the SDK does off Windows.

use indexmap::IndexMap;
use serde_json::{Map, Value};

use crate::error::AgentError;
use crate::js;
use crate::node_path;

/// Paths whose arrays are unioned (deduped) instead of replaced (`idt`).
const UNION_PATHS: [&str; 9] = [
    "filesystem.denyRead",
    "filesystem.denyWrite",
    "network.deniedDomains",
    "network.askRead",
    "network.askWrite",
    "network.denyRead",
    "network.denyWrite",
    "credentials.files",
    "credentials.envVars",
];

/// Paths whose objects are replaced wholesale instead of merged (`adt`).
const REPLACE_PATHS: [&str; 2] = ["ripgrep", "network.tlsTerminate"];

/// Keys the merge never copies (`ldt`, prototype-pollution guard).
const SKIPPED_KEYS: [&str; 3] = ["__proto__", "constructor", "prototype"];

/// Keys dropped from the merged network block when the option restricts
/// domains without setting them: the proxy ports (`udt`) and, since
/// 0.3.352, `trustGitOverSsh`.
const NETWORK_PRUNED: [&str; 3] = ["httpProxyPort", "socksProxyPort", "trustGitOverSsh"];

/// The SDK's error when `settings` is a file path and `sandbox` is set.
pub const SETTINGS_PATH_CONFLICT: &str = "Cannot use both a settings file path and the sandbox option. Include the sandbox configuration in your settings file instead.";

/// The SDK's error when the `settings` JSON doesn't parse (0.3.352; it was
/// read as `{}` before).
pub const SETTINGS_INVALID_JSON: &str = "Invalid JSON provided to the settings option.";

/// `bZ(base, over, path)`: a copy of `base` (if it's an object) with
/// `over`'s entries merged in. Objects merge recursively; arrays at
/// [`UNION_PATHS`] are unioned; everything else, including objects at
/// [`REPLACE_PATHS`], replaces. New keys are appended and existing keys keep
/// their position, like JS property assignment.
pub fn deep_merge(base: Option<&Value>, over: &Value, path: &str) -> Map<String, Value> {
    let mut merged = match base {
        Some(Value::Object(m)) => m.clone(),
        _ => Map::new(),
    };
    for (key, value) in js::entries(over) {
        if SKIPPED_KEYS.contains(&key.as_str()) {
            continue;
        }
        let key_path = if path.is_empty() {
            key.clone()
        } else {
            format!("{path}.{key}")
        };
        let next = match (merged.get(&key), &value) {
            (Some(Value::Array(a)), Value::Array(b))
                if UNION_PATHS.contains(&key_path.as_str()) =>
            {
                Value::Array(js::dedupe(a.iter().chain(b).cloned().collect()))
            }
            (Some(a @ Value::Object(_)), Value::Object(_))
                if !REPLACE_PATHS.contains(&key_path.as_str()) =>
            {
                Value::Object(deep_merge(Some(a), &value, &key_path))
            }
            _ => value,
        };
        merged.insert(key, next);
    }
    merged
}

/// `(v?.length ?? 0) > 0` for the value shapes that have a `length`.
fn has_positive_length(v: Option<&Value>) -> bool {
    match v {
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Object(m)) => m
            .get("length")
            .and_then(Value::as_f64)
            .is_some_and(|n| n > 0.0),
        _ => false,
    }
}

/// `CZ(args, sandbox)`. `args` is the SDK's `{...extraArgs, settings?}` flag
/// map (a `None` value is a bare flag). With a truthy `sandbox`, its
/// `settings` entry becomes the merged JSON, at the key's existing position
/// or appended.
///
/// Errors like the SDK when `settings` is a file path (anything that isn't
/// `{…}` after trimming) or isn't JSON once trimmed. Relative paths resolve
/// against the process cwd and `~` is the home dir, as `process.cwd()` and
/// `os.homedir()` are for the SDK; [`merge_into_args_with`] takes both.
pub fn merge_into_args(
    args: &mut IndexMap<String, Option<String>>,
    sandbox: &Value,
) -> Result<(), AgentError> {
    let cwd = std::env::current_dir()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| "/".into());
    let home = std::env::home_dir()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    merge_into_args_with(args, sandbox, &cwd, &home)
}

/// [`merge_into_args`] with the cwd (absolute) and home dir the `allowRead`
/// pruning resolves against.
pub fn merge_into_args_with(
    args: &mut IndexMap<String, Option<String>>,
    sandbox: &Value,
    cwd: &str,
    home: &str,
) -> Result<(), AgentError> {
    if !js::truthy(sandbox) {
        return Ok(());
    }
    let settings = args
        .get("settings")
        .cloned()
        .flatten()
        .filter(|s| !s.is_empty());
    let mut base = Map::new();
    if let Some(raw) = &settings {
        let t = js::trim(raw);
        if !(t.starts_with('{') && t.ends_with('}')) {
            return Err(AgentError::InvalidOptions(SETTINGS_PATH_CONFLICT.into()));
        }
        match js::json_parse(t) {
            Ok(Value::Object(m)) => base = m,
            // Braced JSON is always an object.
            Ok(_) => {}
            Err(_) => return Err(AgentError::InvalidOptions(SETTINGS_INVALID_JSON.into())),
        }
    }

    let opt = Some(sandbox);
    let mut merged = deep_merge(base.get("sandbox"), sandbox, "");

    // An option that configures the filesystem sandbox (or credentials, or
    // denies by default) re-enables it unless it says otherwise, and drops
    // an inherited `default: "allow"` unless it allows by default itself.
    let fs_option = js::prop(opt, "filesystem");
    let credentials = js::prop(opt, "credentials");
    let configures_fs = fs_option.is_some()
        || js::prop(credentials, "preset").and_then(Value::as_str) == Some("standard")
        || js::prop(opt, "default").and_then(Value::as_str) == Some("deny")
        || matches!(js::prop(credentials, "files"), Some(Value::Array(f)) if !f.is_empty());
    if configures_fs
        && js::prop(fs_option, "disabled").is_none()
        && let Some(Value::Object(fs)) = merged.get_mut("filesystem")
        && fs.get("disabled") == Some(&Value::Bool(true))
    {
        fs.shift_remove("disabled");
    }
    // `t.filesystem?.default ?? t.default`
    let fs_default = js::prop(fs_option, "default")
        .filter(|v| !v.is_null())
        .or_else(|| js::prop(opt, "default"));
    if configures_fs && fs_default.and_then(Value::as_str) != Some("allow") {
        if merged.get("default").and_then(Value::as_str) == Some("allow")
            && js::prop(opt, "default").is_none()
        {
            merged.shift_remove("default");
        }
        if let Some(Value::Object(fs)) = merged.get_mut("filesystem")
            && fs.get("default").and_then(Value::as_str) == Some("allow")
        {
            fs.shift_remove("default");
        }
    }

    // The option's `denyRead` prunes the inherited `allowRead` entries it
    // covers, unless the option sets `allowRead` itself.
    if let Some(Value::Array(deny)) = js::prop(fs_option, "denyRead")
        && js::prop(fs_option, "allowRead").is_none()
        && let Some(Value::Object(fs)) = merged.get_mut("filesystem")
        && let Some(Value::Array(allow)) = fs.get_mut("allowRead")
    {
        let denied: Vec<String> = deny
            .iter()
            .filter_map(Value::as_str)
            .flat_map(|d| path_forms(d, home))
            .collect();
        allow.retain(|entry| {
            let Value::String(entry) = entry else {
                return true;
            };
            path_forms(entry, home).iter().all(|h| {
                let base = glob_free_prefix(h);
                !denied.iter().any(|d| {
                    !node_path::is_absolute(h)
                        || within(base, d, cwd)
                        || (base != h && within(d, base, cwd))
                })
            })
        });
    }

    // An option that restricts domains drops inherited proxy ports (and
    // `trustGitOverSsh`) it doesn't set itself.
    let net_option = js::prop(opt, "network");
    let restricts = js::prop(net_option, "allowedDomains").is_some()
        || has_positive_length(js::prop(net_option, "deniedDomains"))
        || matches!(net_option, Some(Value::Object(m))
            if m.keys().any(|k| k.ends_with("Read") || k.ends_with("Write")))
        || js::prop(net_option, "strictAllowlist") == Some(&Value::Bool(true));
    if restricts && let Some(Value::Object(net)) = merged.get_mut("network") {
        for key in NETWORK_PRUNED {
            if js::prop(net_option, key).is_none() {
                net.shift_remove(key);
            }
        }
    }

    if js::prop(opt, "enabled") == Some(&Value::Bool(true))
        && !merged.contains_key("failIfUnavailable")
    {
        merged.insert("failIfUnavailable".into(), Value::Bool(true));
    }

    base.insert("sandbox".into(), Value::Object(merged));
    args.insert("settings".into(), Some(js::stringify(&Value::Object(base))));
    Ok(())
}

/// `Xoe(p)`: the two forms of a `denyRead` / `allowRead` entry the pruning
/// compares, from its JS `trim()` and `trimStart()`: a leading `~` (alone or
/// before `/` or `\`) is the home dir, a trailing `/**` or `\**` is `/`,
/// then `path.normalize` and `toLowerCase()`.
fn path_forms(p: &str, home: &str) -> [String; 2] {
    [js::trim(p), p.trim_start_matches(js::is_whitespace)].map(|t| {
        let t = match t.strip_prefix('~') {
            Some(rest) if rest.is_empty() || rest.starts_with(['/', '\\']) => {
                format!("{home}{rest}")
            }
            _ => t.to_owned(),
        };
        let t = match t.strip_suffix("**") {
            Some(rest) if rest.ends_with(['/', '\\']) => format!("{}/", &rest[..rest.len() - 1]),
            _ => t,
        };
        node_path::normalize(&t).to_lowercase()
    })
}

/// `p.replace(/[^\\/]*[*?[].*$/s, "")`: `p` up to the segment that holds
/// its first glob character (`*`, `?` or `[`); all of `p` without one.
fn glob_free_prefix(p: &str) -> &str {
    let Some(glob) = p.find(['*', '?', '[']) else {
        return p;
    };
    let start = p[..glob].rfind(['/', '\\']).map_or(0, |i| i + 1);
    &p[..start]
}

/// `Joe(p, dir)`: `p` is `dir` or inside it, by `path.relative(dir, p)`
/// (resolving both against `cwd`) not leaving `dir` and not absolute.
fn within(p: &str, dir: &str, cwd: &str) -> bool {
    let rel = node_path::relative(
        &node_path::resolve(&[cwd, dir]),
        &node_path::resolve(&[cwd, p]),
    );
    rel != ".." && !rel.starts_with("../") && !node_path::is_absolute(&rel)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_forms_expand_cut_and_fold() {
        // node 22: `[p.trim(), p.trimStart()]` through `~`, `/**`,
        // `path.normalize` and `toLowerCase()`.
        assert_eq!(
            path_forms("~/Proj/**", "/Users/G"),
            ["/users/g/proj/", "/users/g/proj/"]
        );
        assert_eq!(path_forms(" ~ ", "/h"), ["/h", "~ "]);
        assert_eq!(path_forms("~x/y", "/h"), ["~x/y", "~x/y"]);
        assert_eq!(path_forms("~\\a\\**", "/h"), ["/h\\a/", "/h\\a/"]);
        assert_eq!(path_forms("/a/./b/../C ", "/h"), ["/a/c", "/a/c "]);
        assert_eq!(path_forms("/**", "/h"), ["/", "/"]);
        assert_eq!(
            path_forms("/\u{130}/\u{3a3}\u{391}\u{3a3}", "/h")[0],
            "/i\u{307}/\u{3c3}\u{3b1}\u{3c2}"
        );
    }

    #[test]
    fn glob_free_prefix_cuts_the_first_globbed_segment() {
        assert_eq!(glob_free_prefix("/a/b"), "/a/b");
        assert_eq!(glob_free_prefix("/a/b*/c"), "/a/");
        assert_eq!(glob_free_prefix("/a/x?y/[z]"), "/a/");
        assert_eq!(glob_free_prefix("/a\\b[c]"), "/a\\");
        assert_eq!(glob_free_prefix("*.txt"), "");
        assert_eq!(glob_free_prefix("/*"), "/");
    }

    #[test]
    fn within_resolves_against_the_cwd() {
        assert!(within("/a/b", "/a", "/cwd"));
        assert!(within("/a", "/a", "/cwd"));
        assert!(within("/a/", "/a", "/cwd"));
        assert!(!within("/ab", "/a", "/cwd"));
        assert!(!within("/a", "/a/b", "/cwd"));
        assert!(within("/cwd/x/y", "x", "/cwd"));
        assert!(within("x/y", "/cwd", "/cwd"));
        assert!(!within("/x", "..x", "/cwd"));
        assert!(within("/a/..x", "/a", "/cwd"));
        assert!(within("/anything", "/", "/cwd"));
    }

    #[test]
    fn unparseable_settings_are_an_error() {
        let mut args = IndexMap::from([("settings".to_owned(), Some("{bad}".to_owned()))]);
        let err = merge_into_args_with(&mut args, &serde_json::json!({"enabled": true}), "/", "/h")
            .unwrap_err();
        assert_eq!(err.to_string(), SETTINGS_INVALID_JSON);
    }
}
