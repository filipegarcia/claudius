//! The managed (policy) settings source, as far as Claudius reads it: SDK
//! 0.3.327 `resolveSettings()`'s `managed` source, consumed by
//! `lib/server/managed-model-policy.ts` (`deniedModels`,
//! `availableModelsMatch`) and `lib/server/model-pricing-override.ts`
//! (`modelPricing`), and its `machinePolicy.didNotLoad` ([`machine_policy`]).
//! Minified names are 0.3.312's (`M9` → `iv` → `Bc`) unless marked 0.3.327;
//! for these tiers 0.3.327 changed only what's marked.
//!
//! **Tiers ported:**
//! - The managed-settings **file tier** (A05a, `Bp`):
//!   `<managed dir>/managed-settings.json`, then `managed-settings.d/*.json`
//!   (files or symlinks, not dot-files, sorted), merged in order (lodash
//!   `mergeWith` + `Hr`).
//! - The macOS **MDM tier** (A05b, `lv` + `uv`): the per-user, then the
//!   device managed-preferences plist, converted by `/usr/bin/plutil`. Only
//!   plists up to the first readable one count, so an empty or garbage
//!   per-user plist hides the device plist. The plists are the OS policy,
//!   re-read now and then (see below); the files are re-read on every call.
//! - The Windows **registry** (A05d, `uv`'s win32 branch): `reg query` of
//!   `HKLM\SOFTWARE\Policies\ClaudeCode` and `HKCU\…` value `Settings`
//!   (`REG_SZ` or `REG_EXPAND_SZ`), with the `reg.exe` in the Windows folder
//!   as the system resolves it ([`windows_reg_tool`]), else under `SYSTEMROOT`
//!   when that's a drive path (0.3.327 `yY`, [`windows_system_root`]), else
//!   `C:\Windows`. HKLM is the MDM tier (`policyOrigin`
//!   `"hklm"`) when its document has policy content. If it overflows or
//!   doesn't parse, the registry stops there. HKCU, being user-writable, is
//!   the last resort: it loses the admin-only keys (`Oy` + `V4e`) and the
//!   composition keys, isn't loaded at all when the file tier binds
//!   (`r9e`), and is used only when no tier has policy content (`ki`).
//! - **WSL** (A05e, `$p()`: Linux with `WSL_DISTRO_NAME`, unless
//!   `CLAUDE_CODE_ENTRYPOINT` is a cowork cloud one, or a Microsoft/WSL
//!   `/proc/version`): the same registry through `/mnt/c/.../reg.exe`, plus
//!   the Windows managed folder `/mnt/c/Program Files/ClaudeCode`. None of it
//!   counts until an admin source arms `wslInheritsWindowsSettings` (HKLM's
//!   value, else any document in that folder; an unreadable value arms it
//!   fail-closed with nothing in it). Armed, the Windows folder replaces
//!   `/etc/claude-code` as the file tier whenever it or the MDM tier binds,
//!   and HKCU must arm the flag itself. Unarmed, a Windows source that
//!   failed to load still shuts `/etc/claude-code` out (`$4`).
//!
//! Files (managed-settings and HKCU-suppression reads alike) go through the
//! SDK's reader (`kje`): regular files only, up to 2 MiB, UTF-16LE after an
//! `FF FE` BOM, else lossy UTF-8, CRLF folded to LF.
//!
//! **Tier selection** (`Bc` + `by` + `Q4`): each tier is ranked: authored
//! content 2, only fail-closed substitutes 1, only void values (`{}`) 0. The
//! MDM tier wins on a tie. With `managedSourcesBehavior: "first-wins"` (the
//! default) the winner is the managed source alone, except that a losing MDM
//! tier's fail-closed values still bind beside it (most restrictive wins:
//! `availableModelsMatch: "exact"`). With `"merge"` (declared by the first
//! tier that is primary or declares it) the lower tiers deep-merge under the
//! winner: arrays union with the higher tier's entries first.
//!
//! **What's modelled.** Per document, the three consumer keys are validated
//! the way the CLI's policy-tolerant schema leaves them, and
//! `managedSourcesBehavior` must be `"first-wins"` or `"merge"`. Every other
//! key is kept raw (a non-null value counts as authored content), because
//! only its presence feeds the tier ranks. Full key validation is the CLI's
//! job, and this port has no Rust-side schema. So a document whose other
//! keys the CLI would drop or substitute can rank higher here (PORT_PLAN
//! gap). Behaviour is pinned against the real SDK by
//! `tests/managed_settings_golden.rs`.
//!
//! **Never read, as in the SDK host:**
//! - The server-managed **remote** tier (A05c). `nv` → `o4` → `r4` reads
//!   `<config dir>/remote-settings.json` only when `Ro().eligible === true`.
//!   Only the CLI records eligibility; the SDK library never does
//!   (`recordEligibility` and `replaceSessionCache` have no callers). The
//!   other way in, the `serverManagedSettings` option, isn't passed by
//!   Claudius.
//! - The `parentManaged` (`managedSettings` option) and `flag` tiers, because
//!   Claudius calls `resolveSettings({ cwd })` with neither.
//!
//! **Not modelled: a cowork cloud host.** With `CLAUDE_CODE_ENTRYPOINT`
//! `remote_cowork` / `remote_cowork_trigger` in the host's own env, the SDK
//! asks the organization (`h_()`). A managed document the process can write
//! (`ev()`: by owner, mode, `access(W_OK)` and a walk of its folders) is then
//! "held" (`Xx`): it may only restrict (`XZ`), so `modelPricing` goes and
//! `availableModelsMatch: "prefix"` is dropped, and tier selection weighs it
//! as held content. The registry read can also be withheld (`uv`'s
//! `whereAsked` and `heldDocuments`), though not on a real WSL host, where
//! the registry tool under `/mnt/c` is never held. Only the WSL check's part
//! (`WSL_DISTRO_NAME` doesn't count) is ported; Claudius doesn't run as a
//! cowork cloud session. The recorder's control pair pins the gate.
//!
//! On plain Linux the OS policy is empty and only `/etc/claude-code` is read.
//!
//! **The OS-policy re-read** (0.3.327 `S7` + `E7`, [`OsPolicyState`]). The
//! plists or the registry (the OS policy, [`OsPolicy`]) are read on the first
//! call, and each later call may start a re-read: 30 min after the last one,
//! at once after an unanswered read (then every 60 s while 2 to 4 reads in a
//! row went unanswered), every 30 s while a loss is pending. A new reading
//! replaces the one in force only if the hives answered and it loaded
//! cleanly (`Ynt`), or, off WSL, nothing is in force; one that loses policy
//! must be seen twice in a row (`Znt`). [`OsPolicySource`] runs the re-read
//! on a thread of its own, one at a time, so a call never waits on `plutil`
//! or `reg.exe` past the first reading. The SDK's call waits up to 1 s for a
//! re-read it starts while at most one read in a row went unanswered, so it
//! can see the new reading one call sooner.

use std::ffi::OsStr;
use std::io::Read;
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value, json};

use crate::js_string;

/// The keys this module validates and returns.
pub const MANAGED_KEYS: [&str; 3] = ["availableModelsMatch", "deniedModels", "modelPricing"];

/// `Ai`: keys that steer how tiers compose but aren't policy content.
const COMPOSITION_KEYS: [&str; 2] = ["managedSourcesBehavior", "wslInheritsWindowsSettings"];

/// `tBe()`: the platform's managed-settings directory. The SDK's override
/// hook (`nBe`) is compiled out in this build, so there's no env override.
pub fn managed_dir() -> PathBuf {
    if cfg!(target_os = "macos") {
        PathBuf::from("/Library/Application Support/ClaudeCode")
    } else if cfg!(windows) {
        PathBuf::from(r"C:\Program Files\ClaudeCode")
    } else {
        PathBuf::from("/etc/claude-code")
    }
}

/// The root of `O4()`'s plist paths.
pub const MANAGED_PREFERENCES_DIR: &str = "/Library/Managed Preferences";

/// `O4()`: `<root>/<user>/com.anthropic.claudecode.plist` (when the user name
/// is known), then `<root>/com.anthropic.claudecode.plist`.
pub fn mdm_plist_paths(root: &Path, user: Option<&str>) -> Vec<PathBuf> {
    const PLIST: &str = "com.anthropic.claudecode.plist";
    let mut paths = Vec::new();
    if let Some(user) = user.filter(|u| !u.is_empty()) {
        paths.push(root.join(user).join(PLIST));
    }
    paths.push(root.join(PLIST));
    paths
}

/// `os.userInfo().username`: the passwd entry of the effective uid.
pub fn current_username() -> Option<String> {
    #[cfg(unix)]
    {
        let mut pwd: libc::passwd = unsafe { std::mem::zeroed() };
        let mut buf = vec![0 as libc::c_char; 16 * 1024];
        let mut result: *mut libc::passwd = std::ptr::null_mut();
        // SAFETY: getpwuid_r writes into `pwd` and `buf`, which outlive the
        // call. `result` is either null or points at `pwd`.
        let rc = unsafe {
            libc::getpwuid_r(
                libc::geteuid(),
                &mut pwd,
                buf.as_mut_ptr(),
                buf.len(),
                &mut result,
            )
        };
        if rc != 0 || result.is_null() || pwd.pw_name.is_null() {
            return None;
        }
        // SAFETY: on success pw_name is a NUL-terminated string inside `buf`.
        let name = unsafe { std::ffi::CStr::from_ptr(pwd.pw_name) };
        Some(name.to_string_lossy().into_owned())
    }
    #[cfg(not(unix))]
    {
        std::env::var("USERNAME").ok()
    }
}

/// `q().min(lo).max(hi)` / `.gt(0).lte(10)` on a JSON value.
fn number_in(v: &Value, ok: impl Fn(f64) -> bool) -> Option<Value> {
    v.as_f64().filter(|n| ok(*n)).map(|_| v.clone())
}

/// `sx`: an override row needs all four rates, each in 0..=10000. Extra keys
/// are stripped and the schema's key order is used.
fn pricing_row(v: &Value) -> Option<Value> {
    let row = v.as_object()?;
    let mut out = Map::new();
    for k in ["input", "output", "cacheRead", "cacheWrite"] {
        let n = number_in(row.get(k)?, |n| (0.0..=10_000.0).contains(&n))?;
        out.insert(k.into(), n);
    }
    Some(Value::Object(out))
}

/// One document's value for a consumer key, as the CLI's lenient validator
/// leaves it (`None` = the key is dropped):
/// - `deniedModels` (`string[]`): an array keeps its strings; anything else
///   is dropped.
/// - `availableModelsMatch` (`"prefix" | "exact"`): `null` is dropped, and
///   any other invalid value fails closed to `"exact"` (a substitute).
/// - `modelPricing` (`{multiplier?, overrides?}`): a non-object is dropped.
///   Otherwise each field is kept only if valid (`0 < multiplier <= 10`;
///   `overrides` an object of valid rows, with invalid rows dropped).
fn validate(key: &str, v: &Value) -> Option<Value> {
    match key {
        "deniedModels" => v
            .as_array()
            .map(|a| Value::Array(a.iter().filter(|m| m.is_string()).cloned().collect())),
        "availableModelsMatch" => match v {
            Value::Null => None,
            Value::String(s) if s == "prefix" || s == "exact" => Some(v.clone()),
            _ => Some(json!("exact")),
        },
        "modelPricing" => {
            let p = v.as_object()?;
            let mut out = Map::new();
            if let Some(m) = p
                .get("multiplier")
                .and_then(|m| number_in(m, |n| n > 0.0 && n <= 10.0))
            {
                out.insert("multiplier".into(), m);
            }
            if let Some(Value::Object(rows)) = p.get("overrides") {
                let kept: Map<String, Value> = rows
                    .iter()
                    .filter_map(|(model, row)| pricing_row(row).map(|r| (model.clone(), r)))
                    .collect();
                out.insert("overrides".into(), Value::Object(kept));
            }
            Some(Value::Object(out))
        }
        _ => None,
    }
}

/// `Mp`: a plain object whose values are all void (`{}`, `{"a": {}}`).
fn is_void(v: &Value) -> bool {
    v.as_object().is_some_and(|o| o.values().all(is_void))
}

/// `Kc`: any key besides the composition keys.
fn has_content(settings: &Map<String, Value>) -> bool {
    settings
        .keys()
        .any(|k| !COMPOSITION_KEYS.contains(&k.as_str()))
}

/// `Gc`: any non-composition key with a non-void value.
fn has_non_void_content(settings: &Map<String, Value>) -> bool {
    settings
        .iter()
        .any(|(k, v)| !COMPOSITION_KEYS.contains(&k.as_str()) && !is_void(v))
}

/// One parsed managed document (`IZe` / `Ay`), as tier selection needs it.
#[derive(Debug, Clone)]
struct Doc {
    /// Validated consumer keys, `managedSourcesBehavior` if valid, and every
    /// other key's non-null raw value, in document order.
    settings: Map<String, Value>,
    /// Its only non-void content is fail-closed substitutes (`onlySubstitutes`).
    only_substitutes: bool,
    /// `b9`: any non-null raw value outside the composition keys, or content.
    has_policy_content: bool,
}

fn validate_document(raw: &Map<String, Value>) -> Doc {
    let mut settings = Map::new();
    let mut substituted = false;
    for (k, v) in raw {
        match k.as_str() {
            "deniedModels" | "availableModelsMatch" | "modelPricing" => {
                if let Some(valid) = validate(k, v) {
                    substituted |= k == "availableModelsMatch" && valid != *v;
                    settings.insert(k.clone(), valid);
                }
            }
            "managedSourcesBehavior" => {
                if v == "first-wins" || v == "merge" {
                    settings.insert(k.clone(), v.clone());
                }
            }
            "wslInheritsWindowsSettings" => {}
            _ => {
                if !v.is_null() {
                    settings.insert(k.clone(), v.clone());
                }
            }
        }
    }
    let only_substitutes = substituted
        && settings
            .iter()
            .filter(|(k, v)| !COMPOSITION_KEYS.contains(&k.as_str()) && !is_void(v))
            .all(|(k, _)| k == "availableModelsMatch");
    let has_policy_content = raw
        .iter()
        .any(|(k, v)| !v.is_null() && !COMPOSITION_KEYS.contains(&k.as_str()))
        || has_content(&settings);
    Doc {
        settings,
        only_substitutes,
        has_policy_content,
    }
}

/// lodash `mergeWith(dest, src, customizer)` for one value. Both arrays →
/// union (`zt`): `Hr` puts the destination's entries first, `Zx`/`T9` (tier
/// merge) the source's. Both objects → recursive merge. Otherwise `src`
/// replaces (the returned value).
pub(crate) fn merge_value(dest: Option<&mut Value>, src: Value, src_first: bool) -> Option<Value> {
    match (dest, src) {
        (Some(Value::Array(a)), Value::Array(b)) => {
            let joined = if src_first {
                b.into_iter().chain(a.iter().cloned()).collect()
            } else {
                a.iter().cloned().chain(b).collect()
            };
            *a = claudius_agent::js::dedupe(joined);
            None
        }
        (Some(Value::Object(a)), Value::Object(b)) => {
            merge_map(a, b, src_first);
            None
        }
        (_, src) => Some(src),
    }
}

fn merge_map(dest: &mut Map<String, Value>, src: Map<String, Value>, src_first: bool) {
    for (k, v) in src {
        if let Some(replacement) = merge_value(dest.get_mut(&k), v, src_first) {
            dest.insert(k, replacement);
        }
    }
}

/// A managed tier as `Bc` sees it.
#[derive(Debug, Clone, Default)]
pub struct Tier {
    /// The tier's settings, `None` when absent.
    settings: Option<Map<String, Value>>,
    /// Present, but its only non-void content is fail-closed substitutes.
    only_substitutes: bool,
    /// `zc`: some document in it has policy content, even if none of it
    /// survived validation. With no admin tier this shuts HKCU out (`ki`).
    policy_content: bool,
    /// `loadState: "didNotLoad"`: a document in it couldn't be read or
    /// parsed.
    did_not_load: bool,
    /// Some document in it couldn't be read (an `errorClass: "unreadable"`
    /// record), though the tier may have loaded from a later one: an
    /// unreadable per-user plist before a readable device plist.
    unread: bool,
    /// Some plist in it went unread with no errno (0.3.327: an `unreadable`
    /// record without `errno`): `plutil` timed out, was killed, couldn't
    /// run, overflowed or couldn't convert it. A reading with one counts as
    /// unanswered (`replace`). HKLM's overflow record has no errno either,
    /// but its read never counts as answered anyway.
    no_answer: bool,
    /// Its document is the per-user plist's (`plist` is "per-user managed
    /// preferences"): losing that is a loss of policy (`Znt`).
    per_user: bool,
    /// It loaded, but with a fatal record: WSL's unreadable
    /// `wslInheritsWindowsSettings` while the Windows folder doesn't bind
    /// (`F8`). Such a reading doesn't replace the one in force (`Ynt`).
    fatal_record: bool,
}

impl Tier {
    /// A source that failed to load: it binds with nothing in it.
    fn failed() -> Self {
        Self {
            did_not_load: true,
            ..Self::default()
        }
    }

    /// The tier's settings, `None` when absent.
    pub fn settings(&self) -> Option<&Map<String, Value>> {
        self.settings.as_ref()
    }

    /// `Ta`: the tier binds (has policy content or failed to load), which
    /// shuts out the user-writable sources beneath it.
    pub fn binds(&self) -> bool {
        self.policy_content || self.did_not_load
    }

    /// `Ynt`'s clean load: not `didNotLoad`, and no record but warnings (an
    /// unreadable document, one that doesn't parse, `F8`). Validation of the
    /// other keys, whose records may be fatal too, isn't modelled.
    fn loaded_cleanly(&self) -> bool {
        !self.did_not_load && !self.unread && !self.fatal_record
    }

    /// `E_`: the tier has authored (non-substitute, non-void) content.
    fn authored(&self) -> bool {
        self.settings.as_ref().is_some_and(has_non_void_content) && !self.only_substitutes
    }

    /// `Cy(settings)`: the settings, if they hold any content.
    fn content(&self) -> Option<&Map<String, Value>> {
        self.settings.as_ref().filter(|s| has_content(s))
    }

    fn behavior(&self) -> Option<&str> {
        self.settings
            .as_ref()?
            .get("managedSourcesBehavior")?
            .as_str()
    }
}

/// `qx`: -1 absent, 2 authored, 1 only substitutes, 0 only void values.
fn rank(tier: &Tier) -> i8 {
    match tier.content() {
        None => -1,
        Some(_) if tier.authored() => 2,
        Some(s) if has_non_void_content(s) => 1,
        Some(_) => 0,
    }
}

/// `Bp`: the managed-settings file tier under `dir` (normally
/// [`managed_dir`]).
pub fn read_file_tier(dir: &Path) -> Tier {
    let mut docs = vec![dir.join("managed-settings.json")];
    let drop_in = dir.join("managed-settings.d");
    let mut did_not_load = false;
    match std::fs::read_dir(&drop_in) {
        // A missing or non-directory drop-in folder is fine (`dv`).
        Err(e) => did_not_load = !is_missing(&e),
        Ok(rd) => {
            let mut names: Vec<String> = rd
                .filter_map(Result::ok)
                .filter(|e| e.file_type().is_ok_and(|t| t.is_file() || t.is_symlink()))
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| n.ends_with(".json") && !n.starts_with('.'))
                .collect();
            // JS `Array.prototype.sort`: UTF-16 code unit order.
            names.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
            docs.extend(names.into_iter().map(|n| drop_in.join(n)));
        }
    }
    let mut merged = Map::new();
    let (mut found, mut authored, mut policy_content) = (false, false, false);
    for path in docs {
        let text = match read_managed_file(&path) {
            Ok(text) => text,
            // `jZe`: only ENOENT reads as absent (ENOTDIR doesn't).
            Err(e) => {
                did_not_load |= e.raw_os_error() != Some(libc_enoent());
                continue;
            }
        };
        // `Ay`: blank text loads as `{}`.
        if claudius_agent::js::trim(&text).is_empty() {
            continue;
        }
        let Some(raw) = parse_document(&text) else {
            did_not_load = true;
            continue;
        };
        // `Wx`: an empty document doesn't count.
        let doc = validate_document(&raw);
        policy_content |= doc.has_policy_content;
        if doc.settings.is_empty() {
            continue;
        }
        authored |= has_non_void_content(&doc.settings) && !doc.only_substitutes;
        merge_map(&mut merged, doc.settings, false);
        found = true;
    }
    let settings = (found && has_content(&merged)).then_some(merged);
    let only_substitutes = settings
        .as_ref()
        .is_some_and(|s| !authored && has_non_void_content(s));
    Tier {
        settings,
        only_substitutes,
        policy_content,
        did_not_load,
        ..Tier::default()
    }
}

/// The SDK's cap on a managed file (`Wp`, `gi(path, Wp)`).
pub const MANAGED_FILE_MAX_BYTES: u64 = 2 * 1024 * 1024;

/// `gi(path, Wp)` / `kje`: read a managed file the way the SDK does. It must
/// be a regular file (after symlinks) of at most 2 MiB. An `FF FE` BOM means
/// UTF-16LE (an odd trailing byte is dropped), anything else is lossy UTF-8.
/// CRLF becomes LF. A lone surrogate in UTF-16 text decodes to U+FFFD here,
/// where JS keeps it.
fn read_managed_file(path: &Path) -> std::io::Result<String> {
    let too_big = || std::io::Error::other("File exceeds maxBytes limit");
    let meta = std::fs::metadata(path)?;
    if !meta.is_file() {
        return Err(std::io::Error::other("not a regular file"));
    }
    if meta.len() > MANAGED_FILE_MAX_BYTES {
        return Err(too_big());
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(MANAGED_FILE_MAX_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MANAGED_FILE_MAX_BYTES {
        return Err(too_big());
    }
    let text = if bytes.starts_with(&[0xFF, 0xFE]) {
        let units: Vec<u16> = bytes
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(&bytes).into_owned()
    };
    Ok(text.replace("\r\n", "\n"))
}

/// `pv(dir)`, which `r9e` asks before reading HKCU: does the file tier under
/// `dir` bind (`Ta(Bp(dir))`)? A document with policy content, one that
/// doesn't parse, or one that can't be read for any reason but ENOENT
/// (`at`) binds. A missing or non-directory drop-in folder doesn't (`dv`).
pub fn file_tier_blocks_hkcu(dir: &Path) -> bool {
    read_file_tier(dir).binds()
}

/// How an `execFile` run ended (`av` + `F9`; 0.3.327 `uk` + `ZVe`).
enum Run {
    Ok(String),
    /// Exited with a non-zero code, with its stderr.
    Exited(i32, String),
    /// Output over the buffer limit (`ERR_CHILD_PROCESS_STDIO_MAXBUFFER`).
    Overflow,
    /// Couldn't spawn. `true` when the system was only busy (0.3.327 `xY`:
    /// `EAGAIN`, `EMFILE`, `ENFILE`, `ENOMEM`).
    NoSpawn(bool),
    /// Timed out or killed by a signal.
    NotFinished,
}

/// 0.3.327 `xY`: spawn errors that only mean the system was busy.
fn busy_spawn_error(e: &std::io::Error) -> bool {
    #[cfg(unix)]
    {
        matches!(
            e.raw_os_error(),
            Some(libc::EAGAIN | libc::EMFILE | libc::ENFILE | libc::ENOMEM)
        )
    }
    #[cfg(not(unix))]
    {
        // Windows: ERROR_NOT_ENOUGH_MEMORY, ERROR_OUTOFMEMORY,
        // ERROR_TOO_MANY_OPEN_FILES, which libuv maps to ENOMEM / EMFILE.
        matches!(e.raw_os_error(), Some(8 | 14 | 4))
    }
}

/// `execFile(program, args, {timeout: 5000, maxBuffer})`.
fn run(program: &str, args: &[&OsStr], max_buffer: usize) -> Run {
    let mut cmd = Command::new(program);
    crate::host_env::keep_server_env(&mut cmd);
    run_command(cmd, args, max_buffer)
}

fn run_command(mut cmd: Command, args: &[&OsStr], max_buffer: usize) -> Run {
    let mut child = match cmd
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        Err(e) => return Run::NoSpawn(busy_spawn_error(&e)),
    };
    // Read up to the limit, then drain the rest so the child can exit.
    let drain = |pipe: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut pipe) = pipe {
                let _ = (&mut pipe)
                    .take(max_buffer as u64 + 1)
                    .read_to_end(&mut buf);
                let _ = std::io::copy(&mut pipe, &mut std::io::sink());
            }
            buf
        })
    };
    let out = drain(
        child
            .stdout
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    );
    let err = drain(
        child
            .stderr
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    );
    let deadline = Instant::now() + Duration::from_millis(5000);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    let stdout = out.join().unwrap_or_default();
    let stderr = err.join().unwrap_or_default();
    match status {
        Some(_) if stdout.len() > max_buffer || stderr.len() > max_buffer => Run::Overflow,
        Some(s) if s.success() => Run::Ok(String::from_utf8_lossy(&stdout).into_owned()),
        Some(s) => match s.code() {
            Some(code) => Run::Exited(code, String::from_utf8_lossy(&stderr).into_owned()),
            None => Run::NotFinished,
        },
        None => Run::NotFinished,
    }
}

const PLUTIL: &str = "/usr/bin/plutil";
const PLUTIL_MAX_BUFFER: usize = 2 * 1024 * 1024;
/// Node's default `maxBuffer`, used by the lint run.
const NODE_MAX_BUFFER: usize = 1024 * 1024;

fn is_missing(e: &std::io::Error) -> bool {
    matches!(e.raw_os_error(), Some(code) if code == libc_enoent() || code == libc_enotdir())
}

fn libc_enoent() -> i32 {
    #[cfg(unix)]
    {
        libc::ENOENT
    }
    #[cfg(not(unix))]
    {
        2
    }
}

fn libc_enotdir() -> i32 {
    #[cfg(unix)]
    {
        libc::ENOTDIR
    }
    #[cfg(not(unix))]
    {
        20
    }
}

/// `accessSync(path, R_OK)`.
fn access_readable(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let c = std::ffi::CString::new(path.as_os_str().as_bytes())
            .map_err(|_| std::io::Error::from_raw_os_error(libc::ENOENT))?;
        // SAFETY: `c` is a valid NUL-terminated path for the duration of the call.
        if unsafe { libc::access(c.as_ptr(), libc::R_OK) } == 0 {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error())
        }
    }
    #[cfg(not(unix))]
    {
        std::fs::File::open(path).map(|_| ())
    }
}

/// `B4e`: open the file and read one byte.
fn probe_read(path: &Path) -> std::io::Result<()> {
    let mut f = std::fs::File::open(path)?;
    let mut byte = [0u8; 1];
    f.read(&mut byte).map(|_| ())
}

/// One plist as `lv()` (0.3.327 `Yy`) reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
enum PlistRead {
    /// Missing (ENOENT, ENOTDIR): skipped.
    Missing,
    /// Unreadable. `errno` when the failure carries one (`unreadErrno`: the
    /// `access` check or the one-byte probe failed), not when `plutil` did.
    Unread { errno: bool },
    /// Readable: `plutil`'s JSON, or `""` when it can neither convert nor
    /// lint it.
    Read(String),
}

/// `lv()` for one plist.
fn read_plist(path: &Path) -> PlistRead {
    let unread = |errno| PlistRead::Unread { errno };
    if let Err(e) = access_readable(path) {
        return if is_missing(&e) {
            PlistRead::Missing
        } else {
            unread(true)
        };
    }
    let p = path.as_os_str();
    match run(
        PLUTIL,
        &[
            "-convert".as_ref(),
            "json".as_ref(),
            "-o".as_ref(),
            "-".as_ref(),
            "--".as_ref(),
            p,
        ],
        PLUTIL_MAX_BUFFER,
    ) {
        Run::Ok(json) => return PlistRead::Read(json),
        Run::NotFinished | Run::NoSpawn(_) | Run::Overflow => return unread(false),
        Run::Exited(..) => {}
    }
    match run(
        PLUTIL,
        &["-lint".as_ref(), "-s".as_ref(), "--".as_ref(), p],
        NODE_MAX_BUFFER,
    ) {
        // A valid plist plutil can't convert (a date or data value), or an
        // unfinished lint: unreadable.
        Run::Ok(_) | Run::NotFinished | Run::NoSpawn(_) | Run::Overflow => unread(false),
        Run::Exited(..) => match probe_read(path) {
            Err(e) if is_missing(&e) => PlistRead::Missing,
            Err(_) => unread(true),
            Ok(()) => PlistRead::Read(String::new()),
        },
    }
}

/// The key of a profile that may hold its settings (`Ks`): the name of the
/// registry's value.
const PLIST_SETTINGS: &str = REG_VALUE_NAME;

/// The settings a profile's `Settings` keeps to itself (`Xh`).
const NESTED_ONLY: [&str; 2] = ["cleanupPeriodDays", "desktopSessionCleanupPeriodDays"];

/// `e_(.., {isPlist: true})` (SDK 0.3.358): a profile's document with what
/// its `Settings` holds (an object, or the JSON text of one) under its own
/// keys, and which of [`NESTED_ONLY`] came from there alone. Any other
/// `Settings` stays as it is.
fn unwrap_plist(mut doc: Map<String, Value>) -> (Map<String, Value>, Vec<&'static str>) {
    let nested = match doc.get(PLIST_SETTINGS) {
        Some(Value::Object(o)) => Some(o.clone()),
        Some(Value::String(s)) => parse_document(s),
        _ => None,
    };
    let Some(mut merged) = nested else {
        return (doc, Vec::new());
    };
    doc.shift_remove(PLIST_SETTINGS);
    let only_there = |k: &&str| !doc.contains_key(*k);
    let nested_only = NESTED_ONLY.into_iter().filter(only_there).collect();
    merged.extend(doc);
    (merged, nested_only)
}

/// Move `keys` back under `Settings`, once validated.
fn nest_again(settings: &mut Map<String, Value>, keys: &[&str]) {
    let nested: Map<String, Value> = keys
        .iter()
        .filter_map(|k| settings.shift_remove_entry(*k))
        .collect();
    if !nested.is_empty() {
        settings.insert(PLIST_SETTINGS.into(), Value::Object(nested));
    }
}

/// The macOS MDM tier read from `root` (normally
/// [`MANAGED_PREFERENCES_DIR`]): `lv()` keeps the plists up to the first
/// readable one, and `uv` takes that one if it has policy content (the
/// unreadable ones before it carry none). Other platforms have no plist
/// tier.
///
/// For `machinePolicy` (0.3.327 `ob`): an unreadable plist before it marks
/// the tier `unread`. With no policy content taken, the tier didn't load if
/// any plist was unreadable or the readable one isn't a JSON object (`Pm`).
/// For the re-read: a plist `plutil` couldn't read marks it `no_answer`, and
/// policy content from the per-user plist marks it `per_user`.
pub fn read_mdm_tier(root: &Path, user: Option<&str>) -> Tier {
    if !cfg!(target_os = "macos") {
        return Tier::default();
    }
    let user_known = user.is_some_and(|u| !u.is_empty());
    let (mut unread, mut no_answer) = (false, false);
    let mut readable = None;
    for (i, path) in mdm_plist_paths(root, user).iter().enumerate() {
        match read_plist(path) {
            PlistRead::Missing => {}
            PlistRead::Unread { errno } => {
                unread = true;
                no_answer |= !errno;
            }
            PlistRead::Read(json) => {
                readable = Some((json, user_known && i == 0));
                break;
            }
        }
    }
    let per_user = readable.as_ref().is_some_and(|(_, per_user)| *per_user);
    let raw = readable
        .as_ref()
        .map(|(json, _)| parse_document(json).map(unwrap_plist));
    let unparsed = matches!(raw, Some(None));
    let Some(doc) = raw
        .flatten()
        .map(|(raw, nested)| {
            let mut doc = validate_document(&raw);
            nest_again(&mut doc.settings, &nested);
            doc
        })
        .filter(|d| d.has_policy_content)
    else {
        return Tier {
            did_not_load: unread || unparsed,
            unread,
            no_answer,
            ..Tier::default()
        };
    };
    // `tv`: empty settings are no settings.
    Tier {
        settings: (!doc.settings.is_empty()).then_some(doc.settings),
        only_substitutes: doc.only_substitutes,
        policy_content: true,
        unread,
        no_answer,
        per_user,
        ..Tier::default()
    }
}

/// One `reg query` result (`av` in `$9`; 0.3.327 `uk` in `vY`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegRead {
    /// Exit 0, with its stdout.
    Ok(String),
    /// Output over the 2 MiB buffer.
    Overflow,
    /// No answer, of the kind 0.3.327 reports as policy that didn't load
    /// (`qy`): an exit code other than 1, a timeout, a signal, or a spawn
    /// failure because the system was busy.
    Unanswered,
    /// Exit 1 with `reg.exe`'s "unable to find the specified registry key or
    /// value" ([`REG_NOT_FOUND`]): there's no such key or value, an answer.
    NotFound,
    /// Exit 1 with any other text, as `reg.exe` in another language writes:
    /// no answer, but no sign of a value it missed either (GF165).
    Exited1,
    /// A spawn failure such as a missing `reg.exe`.
    Failed,
}

/// `AY`: the stderr text that makes `reg.exe`'s exit 1 an answer.
pub const REG_NOT_FOUND: &str = "unable to find the specified registry key or value";

/// 0.3.327 `qy`: a read that didn't answer is unread unless it exited 1 or
/// failed to spawn for a reason other than a busy system. Exit 1 counts
/// with or without [`REG_NOT_FOUND`]; the message only marks the read
/// answered (`OY`).
fn reg_read_of(run: Run) -> RegRead {
    match run {
        Run::Ok(stdout) => RegRead::Ok(stdout),
        Run::Overflow => RegRead::Overflow,
        Run::Exited(1, stderr) if stderr.contains(REG_NOT_FOUND) => RegRead::NotFound,
        Run::Exited(1, _) => RegRead::Exited1,
        Run::NoSpawn(false) => RegRead::Failed,
        Run::Exited(..) | Run::NoSpawn(true) | Run::NotFinished => RegRead::Unanswered,
    }
}

/// How one `reg query` ended, as 0.3.327's `readOutcomes` keeps it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RegOutcome {
    /// `answered` (`OY`): exit 0, or exit 1 with [`REG_NOT_FOUND`].
    pub answered: bool,
    /// `qy`: the read may have missed a value ([`RegRead::Unanswered`]).
    pub unread: bool,
    /// `status === "exited" && exitCode === 1` (`Hoe` in 0.3.352).
    pub exited_1: bool,
}

impl RegRead {
    /// The read's [`RegOutcome`].
    pub fn outcome(&self) -> RegOutcome {
        RegOutcome {
            answered: matches!(self, Self::Ok(_) | Self::NotFound),
            unread: *self == Self::Unanswered,
            exited_1: matches!(self, Self::NotFound | Self::Exited1),
        }
    }
}

/// The policy keys `$9` queries (`hy` / `_y`) and the value name (`Fp`).
pub const HKLM_POLICY_KEY: &str = r"HKLM\SOFTWARE\Policies\ClaudeCode";
pub const HKCU_POLICY_KEY: &str = r"HKCU\SOFTWARE\Policies\ClaudeCode";
pub const REG_VALUE_NAME: &str = "Settings";
/// `yy`: the `maxBuffer` for both queries.
pub const REG_MAX_BUFFER: usize = 2 * 1024 * 1024;

/// The argv `$9` passes to `reg.exe` for one key.
pub fn reg_query_args(key: &str) -> [&str; 4] {
    ["query", key, "/v", REG_VALUE_NAME]
}

/// `xy(stdout)`: the `Settings` value's data from `reg query` output. It
/// matches `/^[ \t]+Settings[ \t]+REG_(?:EXPAND_)?SZ[ \t]+([\s\S]*)/im`.
/// The first line (JS line terminators: LF, CR, U+2028, U+2029) that starts
/// with spaces/tabs, the value name and type (ASCII case-insensitive), then
/// spaces/tabs, captures **the rest of the output**, end-trimmed. An empty
/// capture is `None`.
pub fn reg_value(stdout: &str) -> Option<String> {
    fn blanks(s: &str) -> Option<&str> {
        let rest = s.trim_start_matches([' ', '\t']);
        (rest.len() < s.len()).then_some(rest)
    }
    fn word<'a>(s: &'a str, w: &str) -> Option<&'a str> {
        s.get(..w.len())
            .filter(|head| head.eq_ignore_ascii_case(w))
            .map(|_| &s[w.len()..])
    }
    let starts = std::iter::once(0).chain(
        stdout
            .char_indices()
            .filter(|(_, c)| matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}'))
            .map(|(i, c)| i + c.len_utf8()),
    );
    for start in starts {
        let line = &stdout[start..];
        let Some(rest) = blanks(line)
            .and_then(|r| word(r, REG_VALUE_NAME))
            .and_then(blanks)
            .and_then(|r| word(r, "REG_"))
        else {
            continue;
        };
        let rest = word(rest, "EXPAND_").unwrap_or(rest);
        let Some(data) = word(rest, "SZ").and_then(blanks) else {
            continue;
        };
        let data = data
            .trim_end_matches(|c: char| (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}');
        return (!data.is_empty()).then(|| data.to_owned());
    }
    None
}

/// `Yp(value, …, {userWritable: true})` for HKCU: keys only honored from
/// admin-controlled sources are dropped (`Oy`: `managedMcpServers`,
/// `isolation`, `attributionProjectPolicy` (new in 0.3.312),
/// `lockedEffortLevel` (0.3.358); `V4e`: `prependPlugins`,
/// `appendPlugins`), and `enabledPlugins` keeps only
/// entries that disable a non-built-in plugin.
fn strip_user_writable(raw: &mut Map<String, Value>) {
    for key in [
        "managedMcpServers",
        "isolation",
        "attributionProjectPolicy",
        "lockedEffortLevel",
        "prependPlugins",
        "appendPlugins",
    ] {
        raw.shift_remove(key);
    }
    // Touched only when an entry goes: an empty `{}` stays as authored.
    if let Some(Value::Object(plugins)) = raw.get_mut("enabledPlugins") {
        let before = plugins.len();
        plugins.retain(|name, v| !name.ends_with("@builtin") && *v == Value::Bool(false));
        if plugins.len() < before && plugins.is_empty() {
            raw.shift_remove("enabledPlugins");
        }
    }
}

/// One reading of the OS policy sources (`uv`; 0.3.327 `ob` over `Yy`'s
/// reads), the unit [`OsPolicyState`] keeps in force or replaces.
#[derive(Debug, Clone, Default)]
pub struct OsPolicy {
    /// The MDM tier: the macOS plist, or the Windows HKLM value.
    pub mdm: Tier,
    /// What `policyOrigin` calls the MDM tier (`Ra()`): `"plist"` or `"hklm"`.
    pub mdm_origin: &'static str,
    /// HKCU's settings (Windows), the last-resort source. `None` when it
    /// wasn't read or was shut out at load time.
    pub hkcu: Option<Map<String, Value>>,
    /// WSL inherits the Windows policy (`wslInherits`): an admin source armed
    /// `wslInheritsWindowsSettings`, or holds a value for it that can't be
    /// read (fail closed).
    pub wsl_inherits: bool,
    /// How HKLM's and HKCU's reads ended (0.3.327 `readOutcomes`): `None`
    /// where no registry is asked (macOS, plain Linux).
    pub hklm_read: Option<RegOutcome>,
    pub hkcu_read: Option<RegOutcome>,
}

impl OsPolicy {
    /// The macOS MDM tier.
    pub fn plist(mdm: Tier) -> Self {
        Self {
            mdm,
            mdm_origin: "plist",
            ..Self::default()
        }
    }

    /// HKCU's settings hold something (`Object.keys(hkcu.settings)`).
    fn hkcu_has_settings(&self) -> bool {
        self.hkcu.as_ref().is_some_and(|h| !h.is_empty())
    }

    /// The MDM tier's or HKCU's settings hold something.
    fn has_settings(&self) -> bool {
        self.mdm.settings.as_ref().is_some_and(|s| !s.is_empty()) || self.hkcu_has_settings()
    }
}

/// `px`: what a document says about `wslInheritsWindowsSettings`. `true`
/// and `"true"` arm, `false`, `"false"`, `null` and no value don't, and
/// anything else can't be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WslFlag {
    Disarmed,
    Armed,
    Unreadable,
}

fn wsl_flag(raw: &Map<String, Value>) -> WslFlag {
    match raw.get("wslInheritsWindowsSettings") {
        None | Some(Value::Null) => WslFlag::Disarmed,
        Some(Value::Bool(true)) => WslFlag::Armed,
        Some(Value::Bool(false)) => WslFlag::Disarmed,
        Some(Value::String(s)) if s == "true" => WslFlag::Armed,
        Some(Value::String(s)) if s == "false" => WslFlag::Disarmed,
        Some(_) => WslFlag::Unreadable,
    }
}

/// `o9e`: the flag in the Windows managed-settings folder (seen from WSL),
/// and whether a document there failed to load. Any armed document arms it;
/// otherwise any unreadable flag makes it unreadable. Missing files and a
/// missing or non-directory drop-in folder are skipped silently (`dv`).
fn windows_flag(dir: &Path) -> (WslFlag, bool) {
    let mut failed = false;
    let mut read = |path: &Path| match read_managed_file(path) {
        Err(e) => {
            failed |= !is_missing(&e);
            WslFlag::Disarmed
        }
        Ok(text) if claudius_agent::js::trim(&text).is_empty() => WslFlag::Disarmed,
        Ok(text) => parse_document(&text).map_or_else(
            || {
                failed = true;
                WslFlag::Disarmed
            },
            |raw| wsl_flag(&raw),
        ),
    };
    let mut flag = read(&dir.join("managed-settings.json"));
    if flag == WslFlag::Armed {
        return (flag, failed);
    }
    let drop_in = dir.join("managed-settings.d");
    let entries = match std::fs::read_dir(&drop_in) {
        Ok(rd) => rd,
        Err(e) => {
            failed |= !is_missing(&e);
            return (flag, failed);
        }
    };
    for entry in entries.filter_map(Result::ok) {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !entry
            .file_type()
            .is_ok_and(|t| t.is_file() || t.is_symlink())
            || !name.ends_with(".json")
            || name.starts_with('.')
        {
            continue;
        }
        match read(&drop_in.join(&name)) {
            WslFlag::Armed => return (WslFlag::Armed, failed),
            WslFlag::Unreadable => flag = WslFlag::Unreadable,
            WslFlag::Disarmed => {}
        }
    }
    (flag, failed)
}

/// `uv` from the two `reg query` results: the Windows branch, or the WSL
/// one when `windows_dir` (the Windows managed folder under `/mnt/c`) is
/// given.
/// - Under WSL nothing Windows-side counts unless an admin source arms
///   `wslInheritsWindowsSettings` (HKLM's value first, then the documents in
///   `windows_dir`). Unarmed, a Windows source that failed to load still
///   binds (with nothing in it), which shuts out `/etc/claude-code`.
/// - HKLM that has policy content, or failed to load (unparseable value,
///   output over 2 MiB), is the MDM tier, and HKCU isn't read.
/// - An unreadable flag binds with nothing in it.
/// - Otherwise HKCU is read, unless the file tier in `file_dir` (or, when
///   inheriting, in `windows_dir`) already binds (`r9e`), minus the
///   admin-only and composition keys. Under WSL HKCU must also arm the flag
///   itself.
pub fn registry_policy(
    hklm: &RegRead,
    hkcu: &RegRead,
    file_dir: &Path,
    windows_dir: Option<&Path>,
) -> OsPolicy {
    let mut out = OsPolicy {
        mdm_origin: "hklm",
        hklm_read: Some(hklm.outcome()),
        hkcu_read: Some(hkcu.outcome()),
        ..OsPolicy::default()
    };
    // `a` (HKLM's document) and `l` (its flag).
    let mut flag = WslFlag::Disarmed;
    let hklm_tier = match hklm {
        RegRead::Ok(stdout) => Some(
            match parse_document(&reg_value(stdout).unwrap_or_default()) {
                Some(raw) => {
                    flag = wsl_flag(&raw);
                    let doc = validate_document(&raw);
                    Tier {
                        settings: (!doc.settings.is_empty()).then_some(doc.settings),
                        only_substitutes: doc.only_substitutes,
                        policy_content: doc.has_policy_content,
                        ..Tier::default()
                    }
                }
                None => Tier::failed(),
            },
        ),
        RegRead::Overflow => Some(Tier::failed()),
        RegRead::Unanswered | RegRead::NotFound | RegRead::Exited1 | RegRead::Failed => None,
    };
    let mut unreadable = false;
    if let Some(windows) = windows_dir {
        let mut failed = hklm_tier.as_ref().is_some_and(|t| t.did_not_load);
        let mut armed = flag;
        if armed != WslFlag::Armed {
            let (walked, walk_failed) = windows_flag(windows);
            if walked == WslFlag::Armed || armed == WslFlag::Disarmed {
                armed = walked;
            }
            if armed == WslFlag::Disarmed {
                failed |= walk_failed;
            }
        }
        if armed == WslFlag::Disarmed {
            out.mdm.did_not_load = failed;
            return out;
        }
        out.wsl_inherits = true;
        unreadable = armed == WslFlag::Unreadable;
    }
    if let Some(tier) = hklm_tier.filter(Tier::binds) {
        out.mdm = tier;
        return out;
    }
    if let Some(windows) = windows_dir.filter(|_| unreadable) {
        // `F8` stays a fatal record unless the Windows folder binds (`QP`).
        out.mdm.policy_content = true;
        out.mdm.fatal_record = !file_tier_blocks_hkcu(windows);
        return out;
    }
    let RegRead::Ok(stdout) = hkcu else {
        return out;
    };
    let windows_binds = out.wsl_inherits && windows_dir.is_some_and(file_tier_blocks_hkcu);
    if windows_binds || file_tier_blocks_hkcu(file_dir) {
        return out;
    }
    let Some(mut raw) = parse_document(&reg_value(stdout).unwrap_or_default()) else {
        return out;
    };
    if windows_dir.is_some() && wsl_flag(&raw) != WslFlag::Armed {
        return out;
    }
    strip_user_writable(&mut raw);
    let mut settings = validate_document(&raw).settings;
    for key in COMPOSITION_KEYS {
        settings.shift_remove(key);
    }
    out.hkcu = Some(settings);
    out
}

/// `$4`: the managed-settings file tier. Outside WSL (`windows_dir` is
/// `None`) it's [`read_file_tier`] of `managed`. Under WSL:
/// - inheriting, the Windows folder's tier stands in when it or the MDM tier
///   binds, and `managed` (`/etc/claude-code`) is read only when neither
///   does;
/// - not inheriting, a binding MDM tier (a Windows source that failed to
///   load) leaves no file tier at all.
pub fn file_tier(os: &OsPolicy, managed: &Path, windows_dir: Option<&Path>) -> Tier {
    if let Some(windows) = windows_dir {
        if os.wsl_inherits {
            let tier = read_file_tier(windows);
            if tier.binds() || os.mdm.binds() {
                return tier;
            }
        } else if os.mdm.binds() {
            return Tier::default();
        }
    }
    read_file_tier(managed)
}

/// `$9(reg)`: query both keys with `reg`, as (HKLM, HKCU). The SDK runs both
/// at once; here they run one after the other.
pub fn read_registry(reg: &RegTool) -> (RegRead, RegRead) {
    let query = |key: &str| {
        let argv = reg_query_args(key);
        let args: Vec<&OsStr> = argv.iter().map(OsStr::new).collect();
        let read = match &reg.root {
            Some(root) => {
                let mut cmd = Command::new(&reg.exe);
                cmd.current_dir(format!(r"{root}\System32"))
                    .env_clear()
                    .env("SystemRoot", root)
                    .env("windir", root);
                run_command(cmd, &args, REG_MAX_BUFFER)
            }
            None => run(&reg.exe, &args, REG_MAX_BUFFER),
        };
        reg_read_of(read)
    };
    (query(HKLM_POLICY_KEY), query(HKCU_POLICY_KEY))
}

/// The `reg.exe` to query, and how it starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegTool {
    pub exe: String,
    /// The Windows folder as the system names it: `reg.exe` then starts in
    /// its `System32`, with `SystemRoot` and `windir` as its whole
    /// environment. `None`: in this process's folder and environment.
    pub root: Option<String>,
}

/// The name Windows itself has for its folder (0.3.358 `goe`).
const WINDOWS_ROOT: &str = r"\\?\GLOBALROOT\SystemRoot";

/// 0.3.358: `reg.exe` in the Windows folder. `real` is the path
/// [`WINDOWS_ROOT`] resolves to; without a drive path there,
/// [`windows_system_root`] of `SYSTEMROOT`.
pub fn windows_reg_tool(real: Option<&str>, system_root: Option<&str>) -> RegTool {
    let real = real.map(|p| p.strip_prefix(r"\\?\").unwrap_or(p));
    let root = real.filter(|p| is_drive_path(p));
    let folder = root.unwrap_or_else(|| windows_system_root(system_root));
    RegTool {
        exe: format!(r"{folder}\System32\reg.exe"),
        root: root.map(str::to_owned),
    }
}

/// 0.3.327 `yY`: the Windows folder by `SYSTEMROOT`.
/// `SYSTEMROOT` counts only as a drive path (`/^[A-Za-z]:[\\/](?![\\/])/`:
/// a letter, a colon, then one slash or backslash not doubled), else it's
/// `C:\Windows`. 0.3.312 took any non-empty value.
pub fn windows_system_root(value: Option<&str>) -> &str {
    value.filter(|v| is_drive_path(v)).unwrap_or(r"C:\Windows")
}

fn is_drive_path(v: &str) -> bool {
    let b = v.as_bytes();
    b.len() >= 3
        && b[0].is_ascii_alphabetic()
        && b[1] == b':'
        && matches!(b[2], b'\\' | b'/')
        && !matches!(b.get(3), Some(b'\\' | b'/'))
}

/// `reg.exe` as WSL sees it (`Ti`).
pub const WSL_REG_EXE: &str = "/mnt/c/Windows/System32/reg.exe";

/// The Windows managed-settings folder as WSL sees it (`xn`).
pub const WSL_WINDOWS_MANAGED_DIR: &str = "/mnt/c/Program Files/ClaudeCode";

/// `d_`: the `CLAUDE_CODE_ENTRYPOINT` values of a cowork cloud session.
pub const COWORK_CLOUD_ENTRYPOINTS: [&str; 2] = ["remote_cowork", "remote_cowork_trigger"];

/// `$p()`: Linux with a non-empty `WSL_DISTRO_NAME`, unless `entrypoint`
/// (the host's `CLAUDE_CODE_ENTRYPOINT`) is exactly a cowork cloud one
/// (`Kx()`), or a `/proc/version` that mentions Microsoft or WSL (in any
/// case). `WSL_INTEROP` doesn't count here.
pub fn detect_wsl(
    linux: bool,
    distro: Option<&OsStr>,
    entrypoint: Option<&OsStr>,
    proc_version: impl FnOnce() -> Option<String>,
) -> bool {
    if !linux {
        return false;
    }
    let cowork_cloud = entrypoint
        .and_then(OsStr::to_str)
        .is_some_and(|e| COWORK_CLOUD_ENTRYPOINTS.contains(&e));
    if distro.is_some_and(|d| !d.is_empty()) && !cowork_cloud {
        return true;
    }
    proc_version().is_some_and(|v| {
        let v = v.to_lowercase();
        v.contains("microsoft") || v.contains("wsl")
    })
}

/// The Windows managed folder when running under WSL, else `None`.
fn wsl_windows_dir() -> Option<&'static Path> {
    static WSL: OnceLock<bool> = OnceLock::new();
    let wsl = *WSL.get_or_init(|| {
        detect_wsl(
            cfg!(target_os = "linux"),
            std::env::var_os("WSL_DISTRO_NAME").as_deref(),
            std::env::var_os("CLAUDE_CODE_ENTRYPOINT").as_deref(),
            || {
                std::fs::read("/proc/version")
                    .ok()
                    .map(|b| String::from_utf8_lossy(&b).into_owned())
            },
        )
    });
    wsl.then(|| Path::new(WSL_WINDOWS_MANAGED_DIR))
}

/// One reading of the real OS policy (0.3.327 `Yy` + `ob`): the plists on
/// macOS, the registry on Windows, the Windows registry through `/mnt/c`
/// under WSL, nothing on plain Linux.
fn read_os_policy() -> OsPolicy {
    if cfg!(target_os = "macos") {
        OsPolicy::plist(read_mdm_tier(
            Path::new(MANAGED_PREFERENCES_DIR),
            current_username().as_deref(),
        ))
    } else if cfg!(windows) {
        let real = std::fs::canonicalize(WINDOWS_ROOT).ok();
        let env = std::env::var("SYSTEMROOT").ok();
        let (hklm, hkcu) = read_registry(&windows_reg_tool(
            real.as_deref().and_then(Path::to_str),
            env.as_deref(),
        ));
        registry_policy(&hklm, &hkcu, &managed_dir(), None)
    } else if let Some(windows) = wsl_windows_dir() {
        let (hklm, hkcu) = read_registry(&RegTool {
            exe: WSL_REG_EXE.into(),
            root: None,
        });
        registry_policy(&hklm, &hkcu, &managed_dir(), Some(windows))
    } else {
        OsPolicy::default()
    }
}

/// `Wnt` (0.3.352 `Rct`): the steady re-read interval (30 min).
pub const REREAD_EVERY_MS: i64 = 30 * 60 * 1000;
/// `Oct` (0.3.352): steady re-read interval when both HKLM and HKCU exited 1
/// off WSL on both the reading in force and the last read (6 h).
pub const REREAD_ABSENT_MS: i64 = 6 * 60 * 60 * 1000;
/// `CY`: the interval while 2 to 4 reads in a row went unanswered (60 s).
pub const REREAD_UNANSWERED_MS: i64 = 60 * 1000;
/// `qnt`: the interval while a loss is pending (30 s).
pub const REREAD_LOSS_MS: i64 = 30 * 1000;

/// A re-read [`OsPolicyState::begin`] started: hand it back to
/// [`OsPolicyState::finish`] with the reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reread {
    /// `unansweredReadsInARow` when it started. The SDK's call waits (up to
    /// 1 s) for the reading when this is at most 1.
    pub unanswered: u32,
}

/// 0.3.327's OS-policy state (`S7`) and its re-read (`E7`), on a clock in
/// milliseconds (`Date.now()`). Pure: [`OsPolicySource`] runs it.
/// - `begin`: a call starts a re-read when none is running and the interval
///   since the last read ended is over (or the clock went back): 30 s while
///   a loss is pending, else 0 after one unanswered read in a row, 60 s
///   after 2 to 4, and 30 min otherwise.
/// - `finish`: a reading that may be taken ([`Self::acceptable`]) replaces
///   the one in force unless it loses policy ([`losses`]). A loss is taken
///   when the last re-read saw the same loss; else it becomes pending,
///   except within 1 to 4 unanswered reads in a row, where it counts as
///   unanswered. A reading not taken (or no reading: the re-read failed)
///   counts as unanswered too. Every re-read ends with the pending loss
///   cleared or set, and the clock noted.
/// - `replace`: the reading in force counts as answered when HKLM answered
///   (or wasn't asked) and no document went unread without an errno; that
///   resets the count, else it grows.
#[derive(Debug, Clone)]
pub struct OsPolicyState {
    in_force: Arc<OsPolicy>,
    /// `unansweredReadsInARow`.
    unanswered: u32,
    /// `lastAnswered !== null`: some answered reading was in force.
    answered_once: bool,
    /// `sdkReread.lastReadAt`.
    last_read_at: i64,
    /// `sdkReread.lossSeen`: the pending loss, `""` when none.
    loss_seen: String,
    /// `sdkReread.inFlight !== undefined`.
    in_flight: bool,
    /// `ru()`: under WSL, a reading that didn't load cleanly isn't taken
    /// even when nothing is in force.
    wsl: bool,
    /// `Hoe(sdkReread.lastOutcomes)` (0.3.352).
    last_outcomes_absent: bool,
}

impl OsPolicyState {
    /// `Hoe(outcomes)` (0.3.352): both HKLM and HKCU exited 1, and not on WSL.
    fn both_exited_1(reading: &OsPolicy, wsl: bool) -> bool {
        !wsl && reading.hklm_read.is_some_and(|o| o.exited_1)
            && reading.hkcu_read.is_some_and(|o| o.exited_1)
    }

    /// The first reading (`startLoad`), made at `now`.
    pub fn loaded(reading: OsPolicy, now: i64, wsl: bool) -> Self {
        let mut state = Self {
            in_force: Arc::default(),
            unanswered: 0,
            answered_once: false,
            last_read_at: 0,
            loss_seen: String::new(),
            in_flight: false,
            wsl,
            last_outcomes_absent: false,
        };
        state.replace(reading, now);
        state
    }

    /// The reading in force.
    pub fn in_force(&self) -> Arc<OsPolicy> {
        Arc::clone(&self.in_force)
    }

    pub fn unanswered(&self) -> u32 {
        self.unanswered
    }

    pub fn answered_once(&self) -> bool {
        self.answered_once
    }

    pub fn last_read_at(&self) -> i64 {
        self.last_read_at
    }

    pub fn loss_seen(&self) -> &str {
        &self.loss_seen
    }

    pub fn in_flight(&self) -> bool {
        self.in_flight
    }

    /// Within 1 to 4 unanswered reads in a row (`r` in `E7`).
    fn in_burst(unanswered: u32) -> bool {
        (1..=4).contains(&unanswered)
    }

    /// How long after the last read the next may start.
    fn interval(&self) -> i64 {
        if !self.loss_seen.is_empty() {
            REREAD_LOSS_MS
        } else if !Self::in_burst(self.unanswered) {
            if self.last_outcomes_absent && Self::both_exited_1(&self.in_force, self.wsl) {
                REREAD_ABSENT_MS
            } else {
                REREAD_EVERY_MS
            }
        } else if self.unanswered == 1 {
            0
        } else {
            REREAD_UNANSWERED_MS
        }
    }

    /// `E7`'s check on a call at `now`: start a re-read if it's due.
    pub fn begin(&mut self, now: i64) -> Option<Reread> {
        if self.in_flight {
            return None;
        }
        let since = now.saturating_sub(self.last_read_at);
        if (0..self.interval()).contains(&since) {
            return None;
        }
        self.in_flight = true;
        Some(Reread {
            unanswered: self.unanswered,
        })
    }

    /// The end of a re-read, at `now`: `reading` is `None` when it failed.
    pub fn finish(&mut self, started: Reread, reading: Option<OsPolicy>, now: i64) {
        self.last_outcomes_absent = reading
            .as_ref()
            .is_some_and(|r| Self::both_exited_1(r, self.wsl));
        let mut pending = String::new();
        let settled = match reading {
            Some(reading) if self.acceptable(&reading) => {
                let loss = losses(&reading, &self.in_force);
                if loss.is_empty() || loss == self.loss_seen {
                    self.replace(reading, now);
                    true
                } else if !Self::in_burst(started.unanswered) {
                    pending = loss;
                    true
                } else {
                    false
                }
            }
            _ => false,
        };
        if !settled {
            self.unanswered = self.unanswered.saturating_add(1);
        }
        self.loss_seen = pending;
        self.last_read_at = now;
        self.in_flight = false;
    }

    /// `Ynt`: may `new` replace the reading in force? HKLM must have answered
    /// (or, while no answered reading was ever in force, not gone unread),
    /// and HKCU too unless it can't matter (the new MDM tier binds, or HKCU
    /// holds nothing in force). Then the new MDM tier must have loaded
    /// cleanly, unless (off WSL) nothing is in force: no binding MDM tier and
    /// no settings.
    fn acceptable(&self, new: &OsPolicy) -> bool {
        let in_force = &self.in_force;
        let hklm = new
            .hklm_read
            .is_none_or(|o| o.answered || (!self.answered_once && !o.unread));
        let hkcu = new.hkcu_read.is_none_or(|o| o.answered)
            || new.mdm.binds()
            || !in_force.hkcu_has_settings();
        let nothing_in_force = !self.wsl && !in_force.mdm.binds() && !in_force.has_settings();
        hklm && hkcu && (nothing_in_force || new.mdm.loaded_cleanly())
    }

    /// `replace`: put `reading` in force at `now`.
    fn replace(&mut self, reading: OsPolicy, now: i64) {
        let answered = reading.hklm_read.is_none_or(|o| o.answered) && !reading.mdm.no_answer;
        self.last_outcomes_absent = Self::both_exited_1(&reading, self.wsl);
        self.in_force = Arc::new(reading);
        self.loss_seen.clear();
        self.last_read_at = now;
        if answered {
            self.unanswered = 0;
            self.answered_once = true;
        } else {
            self.unanswered = self.unanswered.saturating_add(1);
        }
    }
}

/// `Znt`: what `new` loses against the reading in force, comma-joined (`""`
/// when nothing): "all policy" when its MDM tier doesn't bind while the one
/// in force did, or while settings were in force and it has none; "the
/// per-user plist" when the per-user plist was in force and isn't now;
/// "WSL's inheriting" when WSL inherited and doesn't now.
fn losses(new: &OsPolicy, in_force: &OsPolicy) -> String {
    let all = !new.mdm.binds()
        && (in_force.mdm.binds() || (in_force.has_settings() && !new.has_settings()));
    [
        (all, "all policy"),
        (
            in_force.mdm.per_user && !new.mdm.per_user,
            "the per-user plist",
        ),
        (
            in_force.wsl_inherits && !new.wsl_inherits,
            "WSL's inheriting",
        ),
    ]
    .into_iter()
    .filter_map(|(lost, what)| lost.then_some(what))
    .collect::<Vec<_>>()
    .join(",")
}

/// A job for the re-read's own thread.
pub type Job = Box<dyn FnOnce() + Send>;

/// The OS policy for a process: the first reading on creation, then
/// [`OsPolicyState`]'s re-reads, each run as a [`Job`] handed to `spawn`
/// (one at a time). [`Self::current`] costs a lock and an `Arc` clone and
/// never waits on a reading; a re-read it starts is seen from the next call
/// on.
pub struct OsPolicySource {
    state: Mutex<OsPolicyState>,
    read: Box<dyn Fn() -> OsPolicy + Send + Sync>,
    clock: Box<dyn Fn() -> i64 + Send + Sync>,
    spawn: Box<dyn Fn(Job) -> std::io::Result<()> + Send + Sync>,
}

impl OsPolicySource {
    /// Make the first reading with `read` now, on `clock` (ms). `wsl` is
    /// `ru()`.
    pub fn new(
        read: impl Fn() -> OsPolicy + Send + Sync + 'static,
        clock: impl Fn() -> i64 + Send + Sync + 'static,
        wsl: bool,
        spawn: impl Fn(Job) -> std::io::Result<()> + Send + Sync + 'static,
    ) -> Arc<Self> {
        let first = read();
        let state = OsPolicyState::loaded(first, clock(), wsl);
        Arc::new(Self {
            state: Mutex::new(state),
            read: Box::new(read),
            clock: Box::new(clock),
            spawn: Box::new(spawn),
        })
    }

    fn lock(&self) -> MutexGuard<'_, OsPolicyState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A copy of the state (for tests and diagnostics).
    pub fn state(&self) -> OsPolicyState {
        self.lock().clone()
    }

    /// The reading in force, after starting a re-read if one is due (`E7`).
    pub fn current(self: &Arc<Self>) -> Arc<OsPolicy> {
        let now = (self.clock)();
        let (policy, started) = {
            let mut state = self.lock();
            (state.in_force(), state.begin(now))
        };
        if let Some(started) = started {
            let source = Arc::clone(self);
            let job: Job = Box::new(move || {
                // A reader that panics is a re-read that failed.
                let reading = std::panic::catch_unwind(AssertUnwindSafe(|| (source.read)())).ok();
                let now = (source.clock)();
                source.lock().finish(started, reading, now);
            });
            if (self.spawn)(job).is_err() {
                let now = (self.clock)();
                self.lock().finish(started, None, now);
            }
        }
        policy
    }
}

/// `Date.now()`.
fn wall_clock_ms() -> i64 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(d) => i64::try_from(d.as_millis()).unwrap_or(i64::MAX),
        Err(e) => -i64::try_from(e.duration().as_millis()).unwrap_or(i64::MAX),
    }
}

/// Run a re-read on a thread of its own.
fn spawn_thread(job: Job) -> std::io::Result<()> {
    std::thread::Builder::new()
        .name("managed-os-policy".into())
        .spawn(job)
        .map(drop)
}

/// The real OS policy in force ([`OsPolicySource`] over [`read_os_policy`]):
/// read on the first call, re-read as 0.3.327 does.
fn os_policy() -> Arc<OsPolicy> {
    static SOURCE: OnceLock<Arc<OsPolicySource>> = OnceLock::new();
    SOURCE
        .get_or_init(|| {
            OsPolicySource::new(
                read_os_policy,
                wall_clock_ms,
                wsl_windows_dir().is_some(),
                spawn_thread,
            )
        })
        .current()
}

/// The resolved managed source, projected to [`MANAGED_KEYS`].
#[derive(Debug, Clone, PartialEq)]
pub struct ManagedSource {
    /// The consumer keys present in the managed source, in [`MANAGED_KEYS`]
    /// order.
    pub settings: Map<String, Value>,
    /// `policyOrigin`: `"plist"` / `"hklm"` when the MDM tier is the managed
    /// tier, `"file"`, or `"hkcu"` when HKCU stands in for a missing admin
    /// tier.
    pub origin: &'static str,
}

/// The consumer keys of one tier.
#[cfg(test)]
fn project(settings: &Map<String, Value>) -> Map<String, Value> {
    project_keys(settings, &MANAGED_KEYS)
}

/// Project `settings` to the requested keys, in order.
fn project_keys(settings: &Map<String, Value>, keys: &[&str]) -> Map<String, Value> {
    keys.iter()
        .filter_map(|k| settings.get(*k).map(|v| ((*k).to_owned(), v.clone())))
        .collect()
}

/// `Q4` for the one restrictive consumer key: `"exact"` from any tier binds.
/// Otherwise a value only lower tiers supplied is removed.
fn bind_restrictive(admin: &mut Map<String, Value>, tiers: &[Map<String, Value>]) {
    const KEY: &str = "availableModelsMatch";
    if tiers.iter().any(|t| t.get(KEY) == Some(&json!("exact"))) {
        admin.insert(KEY.into(), json!("exact"));
    } else if !tiers[0].contains_key(KEY) {
        admin.shift_remove(KEY);
    }
}

/// `iv`: the admin tier from `Bc` + `by` over the MDM and file tiers, keeping
/// all validated/raw keys (not projected to [`MANAGED_KEYS`]). Used by
/// consumers that read keys outside `MANAGED_KEYS` (e.g.
/// `allowManagedPermissionRulesOnly`, `spinnerVerbs`).
pub fn resolve_raw(os: &OsPolicy, file: &Tier) -> Option<Map<String, Value>> {
    if let Some((admin, _)) = resolve_tiers_opt_keys(&os.mdm, os.mdm_origin, file, None) {
        return Some(admin);
    }
    if os.mdm.policy_content || file.policy_content {
        return None;
    }
    os.hkcu.as_ref().filter(|h| !h.is_empty()).cloned()
}

/// `iv`: the admin tier from `Bc` + `by` over the MDM and file tiers. With
/// no admin tier, HKCU stands in, unless some tier had policy content that
/// didn't survive (`ki`: the admin is then `{}`, an empty source).
pub fn resolve(os: &OsPolicy, file: &Tier) -> Option<ManagedSource> {
    resolve_with_keys(os, file, &MANAGED_KEYS)
}

/// [`resolve`] projected to an explicit key list (e.g. `["enabledPlugins"]`).
fn resolve_with_keys(os: &OsPolicy, file: &Tier, keys: &[&str]) -> Option<ManagedSource> {
    if let Some((settings, origin)) =
        resolve_tiers_opt_keys(&os.mdm, os.mdm_origin, file, Some(keys))
    {
        return Some(ManagedSource { settings, origin });
    }
    if os.mdm.policy_content || file.policy_content {
        return None;
    }
    let hkcu = os.hkcu.as_ref().filter(|h| !h.is_empty())?;
    Some(ManagedSource {
        settings: project_keys(hkcu, keys),
        origin: "hkcu",
    })
}

/// `Bc` + `by` over the MDM and file tiers: `None` when neither has content.
fn resolve_tiers_opt_keys(
    mdm: &Tier,
    mdm_origin: &'static str,
    file: &Tier,
    keys: Option<&[&str]>,
) -> Option<(Map<String, Value>, &'static str)> {
    let mdm_content = mdm.content();
    let file_content = file.content();
    let mdm_primary = mdm_content.is_some() && rank(mdm) >= rank(file);
    // `me`: the first tier that is primary or declares a behavior.
    let behavior = [(mdm, mdm_primary), (file, file_content.is_some())]
        .into_iter()
        .find(|(t, primary)| t.settings.is_some() && (t.behavior().is_some() || *primary))
        .and_then(|(t, _)| t.behavior());
    // A losing MDM tier binds beside the winner (`Q`).
    let loser = mdm_content.filter(|_| !mdm_primary);
    let tiers: Vec<Map<String, Value>> = [mdm_content.filter(|_| mdm_primary), file_content, loser]
        .into_iter()
        .flatten()
        .map(|s| match keys {
            Some(k) => project_keys(s, k),
            None => s.clone(),
        })
        .collect();
    let primary = tiers.first()?;
    let merge = behavior == Some("merge") && tiers.len() >= 2;
    let losers = usize::from(loser.is_some());
    let bind_avail = keys.is_none_or(|k| k.contains(&"availableModelsMatch"));
    let mut admin = primary.clone();
    if merge {
        let mut merged = Map::new();
        for lower in tiers[1..].iter().rev() {
            merge_map(&mut merged, lower.clone(), true);
        }
        merge_map(&mut merged, primary.clone(), true);
        admin = merged;
        if bind_avail {
            bind_restrictive(&mut admin, &tiers);
        }
    } else if losers > 0 && bind_avail {
        let bound: Vec<Map<String, Value>> = std::iter::once(primary.clone())
            .chain(tiers[tiers.len() - losers..].iter().cloned())
            .collect();
        bind_restrictive(&mut admin, &bound);
    }
    let settings = match keys {
        Some(k) => project_keys(&admin, k),
        None => admin,
    };
    Some((settings, if mdm_primary { mdm_origin } else { "file" }))
}

/// `UZe`/`Ay` text → document. A leading BOM is stripped. Text that isn't a
/// JSON object (including blank text, comments, or trailing commas) gives
/// `None`. All that `JSON.parse` reads is read: lone-surrogate escapes (as
/// U+FFFD), and out-of-range literals (`1e400`), ±Infinity there and
/// ±`f64::MAX` here, which every check treats alike: it isn't a string, and
/// it's outside every range. Nesting too deep to keep
/// ([`claudius_agent::js::MAX_READ_DEPTH`]) counts as unreadable: a policy
/// isn't taken in part.
fn parse_document(text: &str) -> Option<Map<String, Value>> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let read = js_string::read(&clamp_overflowing_numbers(text)).ok()?;
    if read.cut {
        return None;
    }
    match js_string::lossy_value(&read.value) {
        Value::Object(doc) => Some(doc),
        _ => None,
    }
}

/// Rewrite number literals outside strings that overflow `f64` to
/// ±`f64::MAX`. Other text is left as is.
fn clamp_overflowing_numbers(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.char_indices().peekable();
    let (mut in_string, mut escaped) = (false, false);
    while let Some((i, c)) = chars.next() {
        if in_string {
            out.push(c);
            match (escaped, c) {
                (true, _) => escaped = false,
                (false, '\\') => escaped = true,
                (false, '"') => in_string = false,
                _ => {}
            }
            continue;
        }
        if c == '-' || c.is_ascii_digit() {
            let mut end = i + c.len_utf8();
            while let Some(&(j, d)) = chars.peek() {
                if !(d.is_ascii_digit() || matches!(d, '.' | 'e' | 'E' | '+' | '-')) {
                    break;
                }
                end = j + d.len_utf8();
                chars.next();
            }
            let literal = &text[i..end];
            match literal.parse::<f64>() {
                Ok(n) if n.is_infinite() => out.push_str(&format!("{:e}", f64::MAX.copysign(n))),
                _ => out.push_str(literal),
            }
            continue;
        }
        in_string = c == '"';
        out.push(c);
    }
    out
}

/// The managed source Claudius sees: the real OS policy in force over the
/// file tier in [`managed_dir`].
fn resolve_managed() -> Option<ManagedSource> {
    let os = os_policy();
    resolve(&os, &file_tier(&os, &managed_dir(), wsl_windows_dir()))
}

/// The full (unprojected) managed settings map for the real OS policy in force
/// and the file tier in [`managed_dir`].
pub fn resolve_managed_raw() -> Option<Map<String, Value>> {
    let os = os_policy();
    resolve_raw(&os, &file_tier(&os, &managed_dir(), wsl_windows_dir()))
}

/// 0.3.327 `resolveSettings().machinePolicy.didNotLoad` (`O7`): the kinds of
/// machine-policy source that may exist but didn't load, in this order.
/// Empty is the SDK's `false`, which proves nothing either way.
/// - `"profile"` / `"registry"`: the MDM tier didn't load, or a document in
///   it was unreadable (`r7`). It's `"registry"` where the registry was asked
///   (Windows, WSL), else `"profile"` (macOS). Under WSL that includes a
///   Windows-folder document that didn't load while nothing armed
///   inheriting. Failing that, `"registry"` when HKLM's read went
///   unanswered (`qy`).
/// - `"file"`: the file tier ([`file_tier`]) didn't load (`o7`).
pub fn machine_policy(os: &OsPolicy, file: &Tier) -> Vec<&'static str> {
    let mut out = Vec::new();
    if os.mdm.did_not_load || os.mdm.unread {
        out.push(if os.hklm_read.is_some() {
            "registry"
        } else {
            "profile"
        });
    } else if os.hklm_read.is_some_and(|o| o.unread) {
        out.push("registry");
    }
    if file.did_not_load {
        out.push("file");
    }
    out
}

/// [`machine_policy`] for the real OS policy in force (as for the managed
/// source) and the file tier in [`managed_dir`]: what
/// `resolveManagedModelPolicy`'s `didNotLoad` reads (R14j).
pub fn resolve_machine_policy(_cwd: &str) -> Vec<&'static str> {
    let os = os_policy();
    machine_policy(&os, &file_tier(&os, &managed_dir(), wsl_windows_dir()))
}

/// What a page says when a source of the managed settings
/// ([`machine_policy`]'s kinds) couldn't be read.
pub fn not_read_note(kinds: &[&str]) -> Option<String> {
    if kinds.is_empty() {
        return None;
    }
    let what: Vec<&str> = kinds
        .iter()
        .map(|kind| match *kind {
            "profile" => "the configuration profile",
            "registry" => "the registry policy",
            _ => "the managed settings file",
        })
        .collect();
    Some(format!(
        "Your organization's managed settings couldn't be read in full ({}). What they allow, \
         block or decide may be missing here.",
        what.join(", ")
    ))
}

/// [`not_read_note`] for this computer.
pub fn resolve_not_read_note() -> Option<String> {
    not_read_note(&resolve_machine_policy(""))
}

/// `ManagedModelPolicy` (managed-model-policy.ts).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManagedModelPolicy {
    pub denied_models: Option<Vec<String>>,
    /// `"prefix"` (default) or `"exact"`.
    pub available_models_match: &'static str,
    /// `didNotLoad` (SDK 0.3.323 `machinePolicy.didNotLoad`, R14j): the
    /// [`machine_policy`] kinds; empty is the TS `false`. When it isn't,
    /// `denied_models` may miss a list the organization set.
    pub did_not_load: Vec<&'static str>,
}

impl ManagedModelPolicy {
    /// The `console.warn` `resolveManagedModelPolicy` logs when a machine
    /// policy source didn't load.
    pub fn did_not_load_warning(&self) -> Option<String> {
        (!self.did_not_load.is_empty()).then(|| {
            format!(
                "[managed-model-policy] machine policy source(s) did not load ({}); managed deniedModels may be incomplete",
                self.did_not_load.join(", ")
            )
        })
    }
}

/// `resolveManagedModelPolicy` over a resolved managed source, with an empty
/// `did_not_load` ([`model_policy`] fills it).
pub fn model_policy_from(managed: Option<&Map<String, Value>>) -> ManagedModelPolicy {
    let denied_models = managed
        .and_then(|m| m.get("deniedModels"))
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|m| m.as_str().map(str::to_owned))
                .collect()
        });
    let exact = managed.and_then(|m| m.get("availableModelsMatch")) == Some(&json!("exact"));
    ManagedModelPolicy {
        denied_models,
        available_models_match: if exact { "exact" } else { "prefix" },
        did_not_load: Vec::new(),
    }
}

/// `resolveManagedModelPolicy` over the OS policy and the file tier: the
/// policy of the resolved source, and [`machine_policy`] as `didNotLoad`,
/// from one reading as the SDK's one `resolveSettings()` call gives.
pub fn model_policy(os: &OsPolicy, file: &Tier) -> ManagedModelPolicy {
    ManagedModelPolicy {
        did_not_load: machine_policy(os, file),
        ..model_policy_from(resolve(os, file).as_ref().map(|m| &m.settings))
    }
}

/// `resolveManagedModelPolicy(cwd)`: [`model_policy`] for the real OS policy
/// in force and the file tier in [`managed_dir`], with the `didNotLoad`
/// warning logged. The managed tiers don't depend on `cwd`; it's kept for
/// signature parity.
pub fn resolve_managed_model_policy(_cwd: &str) -> ManagedModelPolicy {
    let os = os_policy();
    let policy = model_policy(&os, &file_tier(&os, &managed_dir(), wsl_windows_dir()));
    if let Some(warning) = policy.did_not_load_warning() {
        tracing::warn!(target: crate::log::API, "{warning}");
    }
    policy
}

/// `resolveManagedModelPricing` over a resolved managed source. A present
/// `modelPricing` is returned even when it's `{}`, like the TS truthiness
/// check.
pub fn model_pricing_from(managed: Option<&Map<String, Value>>) -> Option<Value> {
    managed?.get("modelPricing").cloned()
}

/// `resolveManagedModelPricing(cwd)`.
pub fn resolve_managed_model_pricing(_cwd: &str) -> Option<Value> {
    model_pricing_from(resolve_managed().as_ref().map(|m| &m.settings))
}

/// Resolved `enabledPlugins` from the managed source plus
/// `machinePolicy.didNotLoad`, from one reading of the OS policy and file tier.
pub fn managed_enabled_plugins(os: &OsPolicy, file: &Tier) -> (Option<Value>, Vec<&'static str>) {
    let did_not_load = machine_policy(os, file);
    let enabled_plugins = resolve_with_keys(os, file, &["enabledPlugins"])
        .and_then(|m| m.settings.get("enabledPlugins").cloned());
    (enabled_plugins, did_not_load)
}

/// `resolveSettings({ cwd })` for `plugins::resolve_managed_plugin_decisions`:
/// returns the managed source's `enabledPlugins` value and
/// `machinePolicy.didNotLoad`.
pub fn resolve_managed_enabled_plugins(_cwd: &str) -> (Option<Value>, Vec<&'static str>) {
    let os = os_policy();
    managed_enabled_plugins(&os, &file_tier(&os, &managed_dir(), wsl_windows_dir()))
}

/// `isModelDeniedByManaged` (lib/shared/denied-models.ts).
pub fn is_model_denied_by_managed(
    value: &str,
    denied: Option<&[String]>,
    match_mode: &str,
) -> bool {
    let Some(denied) = denied.filter(|d| !d.is_empty()) else {
        return false;
    };
    let v = value.to_lowercase();
    denied.iter().any(|raw| {
        let d = claudius_agent::js::trim(raw).to_lowercase();
        if d.is_empty() {
            return false;
        }
        if v == d {
            return true;
        }
        // A bare family alias ("opus") denies that family's ids and alias.
        if d.bytes().all(|b| b.is_ascii_lowercase())
            && (v.contains(&format!("-{d}-"))
                || v.ends_with(&format!("-{d}"))
                || v.starts_with(&format!("{d}-")))
        {
            return true;
        }
        // Prefix mode: a model-id entry also denies ids that extend it.
        match_mode == "prefix" && v.starts_with(&format!("{d}-"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn denied(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    /// Cases from tests/unit for `isModelDeniedByManaged`.
    #[test]
    fn denied_model_matching() {
        let d = denied(&["opus", " claude-sonnet-5 ", ""]);
        assert!(is_model_denied_by_managed("opus", Some(&d), "prefix"));
        assert!(is_model_denied_by_managed(
            "claude-opus-5-5",
            Some(&d),
            "prefix"
        ));
        assert!(is_model_denied_by_managed(
            "Claude-Sonnet-5",
            Some(&d),
            "exact"
        ));
        assert!(is_model_denied_by_managed(
            "claude-sonnet-5-1",
            Some(&d),
            "prefix"
        ));
        assert!(!is_model_denied_by_managed(
            "claude-sonnet-5-1",
            Some(&d),
            "exact"
        ));
        assert!(!is_model_denied_by_managed("fable", Some(&d), "prefix"));
        assert!(!is_model_denied_by_managed("fable", None, "prefix"));
        assert!(!is_model_denied_by_managed("fable", Some(&[]), "prefix"));
        let fam = denied(&["fable"]);
        assert!(is_model_denied_by_managed("fable", Some(&fam), "exact"));
        assert!(is_model_denied_by_managed(
            "claude-fable-5",
            Some(&fam),
            "exact"
        ));
        assert!(!is_model_denied_by_managed(
            "claude-fables-5",
            Some(&fam),
            "exact"
        ));
    }

    #[test]
    fn policy_and_pricing_from_source() {
        assert_eq!(
            model_policy_from(None),
            ManagedModelPolicy {
                denied_models: None,
                available_models_match: "prefix",
                did_not_load: vec![]
            }
        );
        let m: Map<String, Value> = serde_json::from_value(
            json!({"deniedModels": ["a"], "availableModelsMatch": "exact", "modelPricing": {}}),
        )
        .unwrap();
        assert_eq!(
            model_policy_from(Some(&m)),
            ManagedModelPolicy {
                denied_models: Some(vec!["a".into()]),
                available_models_match: "exact",
                did_not_load: vec![]
            }
        );
        assert_eq!(model_pricing_from(Some(&m)), Some(json!({})));
        assert_eq!(model_pricing_from(None), None);
    }

    #[test]
    fn overflowing_literals_read_as_out_of_range_numbers() {
        assert_eq!(
            clamp_overflowing_numbers(
                r#"{"a":1e400,"b":-1E999,"c":"1e400","d":[1.5e3,"\"9e999"]}"#
            ),
            r#"{"a":1.7976931348623157e308,"b":-1.7976931348623157e308,"c":"1e400","d":[1.5e3,"\"9e999"]}"#
        );
        let doc = parse_document("\u{feff}{\"x\":1e400}").unwrap();
        assert!(doc["x"].as_f64().unwrap() > 1e300);
        assert!(parse_document("{\"x\":1e400,}").is_none());
        assert!(parse_document("").is_none());
        assert!(parse_document("[1]").is_none());
    }

    /// GF166: what `JSON.parse` reads.
    #[test]
    fn documents_read_as_the_sdk_reads_them() {
        let deep = |n: usize| {
            let (open, close) = ("[".repeat(n), "]".repeat(n));
            parse_document(&format!(r#"{{"x":{open}{close},"deniedModels":["a"]}}"#))
        };
        assert_eq!(deep(200).unwrap()["deniedModels"], json!(["a"]));
        assert!(deep(5000).is_none());
        let doc = parse_document(r#"{"x":"a\ud800","\udc00":1,"n":-1e400}"#).unwrap();
        assert_eq!(doc["x"], "a\u{fffd}");
        assert_eq!(doc["\u{fffd}"], 1);
        assert!(doc["n"].as_f64().unwrap() < -1e300);
    }

    /// GF166: a profile's `Settings`.
    #[test]
    fn a_profiles_settings_key() {
        let read = |doc: Value| {
            let (raw, nested) = unwrap_plist(serde_json::from_value(doc).unwrap());
            let mut doc = validate_document(&raw);
            nest_again(&mut doc.settings, &nested);
            (
                Value::Object(doc.settings).to_string(),
                doc.has_policy_content,
            )
        };
        let is = |v: Value| (v.to_string(), true);
        let inner = json!({"deniedModels": ["in"], "cleanupPeriodDays": 5});
        for inner in [inner.clone(), json!(inner.to_string())] {
            assert_eq!(
                read(json!({"Settings": inner, "model": "x"})),
                is(
                    json!({"deniedModels": ["in"], "model": "x", "Settings": {"cleanupPeriodDays": 5}})
                )
            );
            // A key of the profile's own wins whole.
            assert_eq!(
                read(json!({"cleanupPeriodDays": 9, "Settings": inner, "deniedModels": ["own"]})),
                is(json!({"deniedModels": ["own"], "cleanupPeriodDays": 9}))
            );
        }
        for other in [json!("not json"), json!("[1]"), json!(["a"]), json!(5)] {
            let doc = json!({"Settings": other, "cleanupPeriodDays": 9});
            assert_eq!(read(doc.clone()), is(doc));
        }
        assert_eq!(read(json!({"Settings": {}})), ("{}".into(), false));
    }

    fn tier(v: Value, only_substitutes: bool) -> Tier {
        Tier {
            settings: Some(serde_json::from_value(v).unwrap()),
            only_substitutes,
            policy_content: true,
            ..Tier::default()
        }
    }

    /// The ranks and the MDM-wins-ties rule, without plists.
    #[test]
    fn tier_ranks_and_ties() {
        assert_eq!(rank(&Tier::default()), -1);
        assert_eq!(
            rank(&tier(json!({"managedSourcesBehavior": "merge"}), false)),
            -1
        );
        assert_eq!(
            rank(&tier(json!({"modelPricing": {"overrides": {}}}), false)),
            0
        );
        assert_eq!(
            rank(&tier(json!({"availableModelsMatch": "exact"}), true)),
            1
        );
        assert_eq!(rank(&tier(json!({"deniedModels": []}), false)), 2);
        let void = tier(json!({"modelPricing": {}}), false);
        let r = resolve(&OsPolicy::plist(void.clone()), &void.clone()).unwrap();
        assert_eq!(
            (r.origin, r.settings),
            ("plist", project(void.settings.as_ref().unwrap()))
        );
        assert_eq!(resolve(&OsPolicy::default(), &Tier::default()), None);
    }

    /// `xy` on captured `reg query` output shapes.
    #[test]
    fn reg_value_parsing() {
        let out = |line: &str| {
            format!("\r\nHKEY_LOCAL_MACHINE\\SOFTWARE\\Policies\\ClaudeCode\r\n{line}\r\n\r\n")
        };
        assert_eq!(
            reg_value(&out(r#"    Settings    REG_SZ    {"deniedModels":["x"]}"#)).as_deref(),
            Some(r#"{"deniedModels":["x"]}"#)
        );
        assert_eq!(
            reg_value(&out("\tsettings\treg_expand_sz\t{} ")).as_deref(),
            Some("{}")
        );
        // The capture runs to the end of the output.
        assert_eq!(
            reg_value("  Settings  REG_SZ  {\n  \"a\": 1\n}\n\n").as_deref(),
            Some("{\n  \"a\": 1\n}")
        );
        for miss in [
            "Settings    REG_SZ    {}",           // no leading blank
            "    Settings    REG_DWORD    0x1",   // wrong type
            "    Settings    REG_MULTI_SZ    {}", // wrong type
            "    SettingsX    REG_SZ    {}",      // longer name
            "    Settings    REG_SZ    ",         // empty data
            "    ſettings    REG_SZ    {}",       // no Unicode case folding
        ] {
            assert_eq!(reg_value(&out(miss)), None, "{miss:?}");
        }
        assert_eq!(
            reg_query_args(HKLM_POLICY_KEY),
            [
                "query",
                r"HKLM\SOFTWARE\Policies\ClaudeCode",
                "/v",
                "Settings"
            ]
        );
    }

    /// `$p()`: Linux only; a non-empty `WSL_DISTRO_NAME` is enough unless
    /// the entrypoint is a cowork cloud one, else `/proc/version` must
    /// mention Microsoft or WSL in any case.
    #[test]
    fn wsl_detection() {
        let distro = |s: &str| Some(OsStr::new(s).to_owned());
        let never = || -> Option<String> { panic!("/proc/version read") };
        assert!(!detect_wsl(false, distro("Ubuntu").as_deref(), None, never));
        assert!(detect_wsl(true, distro("Ubuntu").as_deref(), None, never));
        for other in ["sdk-ts", "Remote_Cowork", "remote_cowork ", ""] {
            let e = OsStr::new(other);
            assert!(
                detect_wsl(true, distro("Ubuntu").as_deref(), Some(e), never),
                "{other:?}"
            );
        }
        let plain = || Some("Linux version 6.1.0-18-amd64 (debian)".to_owned());
        let wsl2 = || Some("Linux version 5.15.153.1-microsoft-standard-WSL2".to_owned());
        for cowork in COWORK_CLOUD_ENTRYPOINTS {
            let e = Some(OsStr::new(cowork));
            assert!(
                !detect_wsl(true, distro("Ubuntu").as_deref(), e, plain),
                "{cowork}"
            );
            assert!(
                !detect_wsl(true, distro("Ubuntu").as_deref(), e, || None),
                "{cowork}"
            );
            assert!(
                detect_wsl(true, distro("Ubuntu").as_deref(), e, wsl2),
                "{cowork}"
            );
            assert!(detect_wsl(true, None, e, wsl2), "{cowork}");
        }
        let proc = |v: &'static str| move || Some(v.to_owned());
        for (version, want) in [
            (
                "Linux version 5.15.153.1-microsoft-standard-WSL2 (root@x)",
                true,
            ),
            (
                "Linux version 4.4.0-19041-Microsoft (Microsoft@Microsoft.com)",
                true,
            ),
            ("Linux version 6.6.0-WSL (gcc)", true),
            (
                "Linux version 6.1.0-18-amd64 (debian-kernel@lists.debian.org)",
                false,
            ),
        ] {
            assert_eq!(
                detect_wsl(true, distro("").as_deref(), None, proc(version)),
                want,
                "{version}"
            );
            assert_eq!(
                detect_wsl(true, None, None, proc(version)),
                want,
                "{version}"
            );
        }
        assert!(!detect_wsl(true, None, None, || None));
    }

    #[test]
    fn hkcu_drops_user_writable_keys() {
        let strip = |v: Value| {
            let mut m = v.as_object().unwrap().clone();
            strip_user_writable(&mut m);
            Value::Object(m)
        };
        assert_eq!(
            strip(json!({
                "managedMcpServers": {}, "isolation": 1, "prependPlugins": [], "appendPlugins": [],
                "attributionProjectPolicy": {"commit": "x"}, "lockedEffortLevel": "high",
                "enabledPlugins": {"a@m": false, "b@m": true, "c@builtin": false}, "deniedModels": ["x"]
            })),
            json!({"enabledPlugins": {"a@m": false}, "deniedModels": ["x"]})
        );
        assert_eq!(strip(json!({"enabledPlugins": {"b@m": true}})), json!({}));
        // `Yp` rewrites the map only when an entry goes.
        assert_eq!(
            strip(json!({"enabledPlugins": {}})),
            json!({"enabledPlugins": {}})
        );
        assert_eq!(
            strip(json!({"enabledPlugins": []})),
            json!({"enabledPlugins": []})
        );
    }

    /// An MDM tier with policy content shuts HKCU out even when none of its
    /// settings survive validation (`ki` in `iv`, and `uv`'s early return).
    #[test]
    fn policy_content_without_settings_shuts_out_hkcu() {
        let hkcu: Map<String, Value> = json!({"deniedModels": ["x"]}).as_object().unwrap().clone();
        let bare = Tier {
            policy_content: true,
            ..Tier::default()
        };
        let os = |mdm: Tier| OsPolicy {
            mdm,
            mdm_origin: "hklm",
            hkcu: Some(hkcu.clone()),
            ..OsPolicy::default()
        };
        assert!(resolve(&os(bare.clone()), &Tier::default()).is_none());
        assert!(resolve(&os(Tier::default()), &bare).is_none());
        let open = resolve(&os(Tier::default()), &Tier::default()).unwrap();
        assert_eq!(
            (open.origin, Value::Object(open.settings)),
            ("hkcu", json!({"deniedModels": ["x"]}))
        );
        // HKLM with policy content but no valid key: HKCU isn't even kept.
        let dir = tempfile::tempdir().unwrap();
        let hklm = RegRead::Ok(format!(
            "\r\n    Settings    REG_SZ    {}\r\n",
            r#"{"deniedModels":7}"#
        ));
        let hkcu_out = RegRead::Ok(format!(
            "\r\n    Settings    REG_SZ    {}\r\n",
            r#"{"deniedModels":["x"]}"#
        ));
        let policy = registry_policy(&hklm, &hkcu_out, dir.path(), None);
        assert!(
            policy.mdm.policy_content && policy.hkcu.is_none(),
            "{policy:?}"
        );
        assert!(resolve(&policy, &Tier::default()).is_none());
        // With no HKLM, HKCU loads stripped of what only an admin may set and
        // of the composition keys (the projection can't see either).
        let doc = json!({
            "isolation": {}, "managedMcpServers": {}, "appendPlugins": ["p"],
            "managedSourcesBehavior": "merge", "enabledPlugins": {"a@m": true, "b@m": false},
            "deniedModels": ["x"]
        });
        let hkcu_out = RegRead::Ok(format!("\r\n    Settings    REG_SZ    {doc}\r\n"));
        let policy = registry_policy(&RegRead::Failed, &hkcu_out, dir.path(), None);
        assert_eq!(
            policy.hkcu.map(Value::Object),
            Some(json!({"enabledPlugins": {"b@m": false}, "deniedModels": ["x"]}))
        );
    }

    /// 0.3.327 `qy` over how a `reg query` ended: exit 1 and a spawn
    /// failure (unless the system was busy) aren't unread; any other exit,
    /// a timeout or a signal is. Exit 1 with reg.exe's "unable to find"
    /// message is an answer (`OY`).
    #[test]
    fn reg_read_classification() {
        let exited = |code, stderr: &str| Run::Exited(code, stderr.into());
        let not_found =
            "ERROR: The system was unable to find the specified registry key or value.\r\n";
        assert_eq!(reg_read_of(Run::Ok("x".into())), RegRead::Ok("x".into()));
        assert_eq!(reg_read_of(Run::Overflow), RegRead::Overflow);
        assert_eq!(reg_read_of(exited(1, not_found)), RegRead::NotFound);
        assert_eq!(reg_read_of(exited(1, "")), RegRead::Exited1);
        let german = "FEHLER: Der angegebene Registrierungsschl\u{fc}ssel wurde nicht gefunden.";
        assert_eq!(reg_read_of(exited(1, german)), RegRead::Exited1);
        assert_eq!(reg_read_of(Run::NoSpawn(false)), RegRead::Failed);
        for run in [
            exited(2, not_found),
            exited(-1, ""),
            Run::NoSpawn(true),
            Run::NotFinished,
        ] {
            assert_eq!(reg_read_of(run), RegRead::Unanswered);
        }
        let outcome = |answered, unread, exited_1| RegOutcome {
            answered,
            unread,
            exited_1,
        };
        for (read, want) in [
            (RegRead::Ok(String::new()), outcome(true, false, false)),
            (RegRead::NotFound, outcome(true, false, true)),
            (RegRead::Overflow, outcome(false, false, false)),
            (RegRead::Exited1, outcome(false, false, true)),
            (RegRead::Failed, outcome(false, false, false)),
            (RegRead::Unanswered, outcome(false, true, false)),
        ] {
            assert_eq!(read.outcome(), want, "{read:?}");
        }
        #[cfg(unix)]
        {
            let err = std::io::Error::from_raw_os_error;
            for busy in [libc::EAGAIN, libc::EMFILE, libc::ENFILE, libc::ENOMEM] {
                assert!(busy_spawn_error(&err(busy)), "{busy}");
            }
            for other in [libc::ENOENT, libc::EACCES, libc::ENOEXEC, libc::E2BIG] {
                assert!(!busy_spawn_error(&err(other)), "{other}");
            }
            assert!(!busy_spawn_error(&std::io::Error::other("x")));
        }
        // An unread HKLM is an OS policy fact even when nothing else changed.
        let dir = tempfile::tempdir().unwrap();
        for (hklm, unread) in [
            (RegRead::Unanswered, true),
            (RegRead::Failed, false),
            (RegRead::Exited1, false),
            (RegRead::NotFound, false),
            (RegRead::Overflow, false),
        ] {
            let policy = registry_policy(&hklm, &RegRead::NotFound, dir.path(), None);
            assert_eq!(policy.hklm_read, Some(hklm.outcome()), "{hklm:?}");
            assert_eq!(policy.hklm_read.map(|o| o.unread), Some(unread));
            assert_eq!(policy.hkcu_read, Some(RegRead::NotFound.outcome()));
            assert!(policy.hkcu.is_none() && !policy.mdm.policy_content);
        }
    }

    /// `machinePolicy.didNotLoad` (0.3.327 `O7`) from the tiers.
    #[test]
    fn machine_policy_kinds() {
        let os = |mdm: Tier, unread: Option<bool>| OsPolicy {
            mdm,
            hklm_read: unread.map(|unread| RegOutcome {
                answered: false,
                unread,
                exited_1: false,
            }),
            ..OsPolicy::default()
        };
        let failed = Tier::failed();
        let unread = Tier {
            unread: true,
            ..tier(json!({"deniedModels": ["d"]}), false)
        };
        let fine = Tier::default();
        let cases: [(OsPolicy, &Tier, &[&str]); 11] = [
            (os(fine.clone(), None), &fine, &[]),
            (os(fine.clone(), Some(false)), &fine, &[]),
            (os(fine.clone(), Some(true)), &fine, &["registry"]),
            (os(failed.clone(), None), &fine, &["profile"]),
            (os(unread.clone(), None), &fine, &["profile"]),
            (os(failed.clone(), Some(false)), &fine, &["registry"]),
            (os(unread.clone(), Some(false)), &fine, &["registry"]),
            // Unread and unanswered: one entry.
            (os(failed.clone(), Some(true)), &fine, &["registry"]),
            (os(fine.clone(), None), &failed, &["file"]),
            (os(fine.clone(), Some(true)), &failed, &["registry", "file"]),
            (os(unread.clone(), None), &failed, &["profile", "file"]),
        ];
        for (os, file, want) in cases {
            assert_eq!(machine_policy(&os, file), want, "{os:?} / {file:?}");
        }
    }

    const OK: RegOutcome = RegOutcome {
        answered: true,
        unread: false,
        exited_1: false,
    };
    /// 0.3.358's choice of `reg.exe`, its folder and its environment.
    #[test]
    fn the_registry_tool_is_in_the_folder_windows_names() {
        let tool = |exe: &str, root: Option<&str>| RegTool {
            exe: exe.into(),
            root: root.map(Into::into),
        };
        let d = tool(r"D:\Windows\System32\reg.exe", Some(r"D:\Windows"));
        assert_eq!(windows_reg_tool(Some(r"\\?\D:\Windows"), Some(r"E:\x")), d);
        assert_eq!(windows_reg_tool(Some(r"D:\Windows"), None), d);
        for real in [None, Some(r"\\?\UNC\host\share"), Some("")] {
            assert_eq!(
                windows_reg_tool(real, Some(r"E:\Win")),
                tool(r"E:\Win\System32\reg.exe", None)
            );
            assert_eq!(
                windows_reg_tool(real, Some("relative")),
                tool(r"C:\Windows\System32\reg.exe", None)
            );
        }
    }

    /// Exit 1 without the message, or a missing `reg.exe`.
    const FAILED: RegOutcome = RegOutcome {
        answered: false,
        unread: false,
        exited_1: false,
    };
    /// A timeout, a signal, an exit code other than 1.
    const UNREAD: RegOutcome = RegOutcome {
        answered: false,
        unread: true,
        exited_1: false,
    };

    /// A registry reading: HKLM denies `hklm` (when given), HKCU holds
    /// `hkcu` (when given).
    fn reg(hklm: Option<&str>, hkcu: Option<&str>, reads: (RegOutcome, RegOutcome)) -> OsPolicy {
        OsPolicy {
            mdm: hklm.map_or_else(Tier::default, |d| tier(json!({"deniedModels": [d]}), false)),
            mdm_origin: "hklm",
            hkcu: hkcu.map(|d| json!({"deniedModels": [d]}).as_object().unwrap().clone()),
            hklm_read: Some(reads.0),
            hkcu_read: Some(reads.1),
            ..OsPolicy::default()
        }
    }

    /// What the reading denies: its MDM tier's entry, else HKCU's.
    fn tag(os: &OsPolicy) -> Option<String> {
        let first = |m: &Map<String, Value>| m["deniedModels"][0].as_str().map(str::to_owned);
        os.mdm
            .settings
            .as_ref()
            .and_then(first)
            .or_else(|| os.hkcu.as_ref().and_then(first))
    }

    /// Start a re-read at `now` (it must be due) and finish it with `next`.
    fn reread(st: &mut OsPolicyState, now: i64, next: Option<OsPolicy>) {
        let started = st.begin(now).expect("a re-read is due");
        assert!(st.in_flight() && st.begin(now + REREAD_EVERY_MS).is_none());
        st.finish(started, next, now);
        assert!(!st.in_flight());
    }

    /// `E7`'s intervals: 30 min steady, at once after one unanswered read,
    /// 60 s after 2 to 4, 30 min after more, 30 s while a loss is pending;
    /// a clock that went back re-reads at once.
    #[test]
    fn reread_intervals() {
        let h = || reg(Some("h"), None, (OK, OK));
        let mut st = OsPolicyState::loaded(h(), 1000, false);
        assert_eq!(
            (st.unanswered(), st.answered_once(), st.last_read_at()),
            (0, true, 1000)
        );
        assert!(st.begin(1000 + REREAD_EVERY_MS - 1).is_none());
        assert!(st.begin(999).is_some(), "the clock went back");
        st.finish(Reread { unanswered: 0 }, Some(h()), 2000);
        assert_eq!(st.last_read_at(), 2000);
        reread(&mut st, 2000 + REREAD_EVERY_MS, Some(h()));
        let t = st.last_read_at();
        // Unanswered: at once, then 60 s three times, then 30 min.
        let unread = || reg(None, None, (UNREAD, OK));
        reread(&mut st, t + REREAD_EVERY_MS, Some(unread()));
        let t = st.last_read_at();
        assert_eq!(st.unanswered(), 1);
        reread(&mut st, t, Some(unread()));
        for n in 2..=4 {
            assert_eq!(st.unanswered(), n);
            let t = st.last_read_at();
            assert!(st.begin(t + REREAD_UNANSWERED_MS - 1).is_none(), "{n}");
            reread(&mut st, t + REREAD_UNANSWERED_MS, Some(unread()));
        }
        assert_eq!(st.unanswered(), 5);
        let t = st.last_read_at();
        assert!(st.begin(t + REREAD_UNANSWERED_MS).is_none());
        assert!(st.begin(t + REREAD_EVERY_MS - 1).is_none());
        reread(&mut st, t + REREAD_EVERY_MS, Some(unread()));
        assert_eq!(st.unanswered(), 6, "past the burst every 30 min");
        let t = st.last_read_at();
        reread(&mut st, t + REREAD_EVERY_MS, Some(h()));
        assert_eq!(st.unanswered(), 0);
        // A pending loss: 30 s.
        let t = st.last_read_at();
        let none = || reg(None, None, (OK, OK));
        reread(&mut st, t + REREAD_EVERY_MS, Some(none()));
        assert_eq!(st.loss_seen(), "all policy");
        let t = st.last_read_at();
        assert!(st.begin(t + REREAD_LOSS_MS - 1).is_none());
        reread(&mut st, t + REREAD_LOSS_MS, Some(none()));
        assert_eq!((st.loss_seen(), tag(&st.in_force())), ("", None));
    }

    /// `Ynt`: HKLM must answer (before any answered reading, a read that
    /// only failed will do), HKCU too unless it can't matter, and the MDM
    /// tier must load cleanly unless nothing is in force (off WSL).
    #[test]
    fn rereads_take_only_answered_clean_readings() {
        let mut st = OsPolicyState::loaded(reg(None, Some("u"), (FAILED, OK)), 0, false);
        assert_eq!((st.unanswered(), st.answered_once()), (1, false));
        // Never answered: a failed HKLM read is taken, still unanswered.
        reread(&mut st, 0, Some(reg(None, Some("u2"), (FAILED, OK))));
        assert_eq!(
            (tag(&st.in_force()), st.unanswered()),
            (Some("u2".into()), 2)
        );
        // An unread one isn't.
        reread(
            &mut st,
            REREAD_UNANSWERED_MS,
            Some(reg(None, Some("u3"), (UNREAD, OK))),
        );
        assert_eq!(
            (tag(&st.in_force()), st.unanswered()),
            (Some("u2".into()), 3)
        );
        reread(
            &mut st,
            2 * REREAD_UNANSWERED_MS,
            Some(reg(None, Some("u4"), (OK, OK))),
        );
        assert_eq!(
            (tag(&st.in_force()), st.unanswered(), st.answered_once()),
            (Some("u4".into()), 0, true)
        );
        // Once answered, a failed HKLM read isn't taken.
        let t = st.last_read_at() + REREAD_EVERY_MS;
        reread(&mut st, t, Some(reg(None, Some("u5"), (FAILED, OK))));
        assert_eq!(
            (tag(&st.in_force()), st.unanswered()),
            (Some("u4".into()), 1)
        );
        // HKCU unanswered while HKCU holds settings in force: not taken.
        reread(&mut st, t, Some(reg(None, Some("u5"), (OK, UNREAD))));
        assert_eq!(
            (tag(&st.in_force()), st.unanswered()),
            (Some("u4".into()), 2)
        );
        // ... unless the new MDM tier binds.
        reread(
            &mut st,
            t + REREAD_UNANSWERED_MS,
            Some(reg(Some("h"), None, (OK, UNREAD))),
        );
        assert_eq!(
            (tag(&st.in_force()), st.unanswered()),
            (Some("h".into()), 0)
        );
        // A reading that didn't load cleanly isn't taken over policy...
        let t = st.last_read_at() + REREAD_EVERY_MS;
        let failed = |fatal_record| OsPolicy {
            mdm: Tier {
                fatal_record,
                did_not_load: !fatal_record,
                policy_content: fatal_record,
                ..Tier::default()
            },
            ..reg(None, None, (OK, OK))
        };
        for (i, bad) in [failed(false), failed(true)].into_iter().enumerate() {
            let mut st = st.clone();
            reread(&mut st, t, Some(bad));
            assert_eq!(
                (tag(&st.in_force()), st.unanswered()),
                (Some("h".into()), 1),
                "{i}"
            );
        }
        let unread_doc = OsPolicy {
            mdm: Tier {
                unread: true,
                ..tier(json!({"deniedModels": ["p"]}), false)
            },
            ..OsPolicy::default()
        };
        let mut plist = st.clone();
        reread(&mut plist, t, Some(unread_doc.clone()));
        assert_eq!(tag(&plist.in_force()), Some("h".into()));
        // ... but is over nothing, off WSL only.
        for wsl in [false, true] {
            let mut st = OsPolicyState::loaded(reg(None, None, (OK, OK)), 0, wsl);
            reread(&mut st, REREAD_EVERY_MS, Some(failed(false)));
            assert_eq!(st.in_force().mdm.did_not_load, !wsl, "wsl {wsl}");
            assert_eq!(st.unanswered(), u32::from(wsl), "wsl {wsl}");
        }
        // Something is in force when its MDM tier binds, or HKCU holds
        // settings: then a reading that didn't load cleanly isn't taken.
        let in_force = [
            OsPolicy {
                mdm: Tier::failed(),
                ..reg(None, None, (OK, OK))
            },
            reg(None, Some("u"), (OK, OK)),
        ];
        for (i, in_force) in in_force.into_iter().enumerate() {
            let mut st = OsPolicyState::loaded(in_force, 0, false);
            reread(&mut st, REREAD_EVERY_MS, Some(failed(false)));
            assert_eq!(st.unanswered(), 1, "{i}");
        }
        // A re-read that failed counts as unanswered.
        let mut st = OsPolicyState::loaded(reg(Some("h"), None, (OK, OK)), 0, false);
        reread(&mut st, REREAD_EVERY_MS, None);
        assert_eq!(
            (tag(&st.in_force()), st.unanswered()),
            (Some("h".into()), 1)
        );
    }

    /// GF165: a `reg.exe` that says "not found" in another language: five
    /// reads, as for any that gave no answer, then one every six hours.
    #[test]
    fn a_registry_without_policy_is_read_every_six_hours_in_any_language() {
        for (read, often) in [
            (RegRead::NotFound, 0),
            (RegRead::Exited1, 4),
            (RegRead::Failed, 4),
        ] {
            let none = || OsPolicy {
                hklm_read: Some(read.outcome()),
                hkcu_read: Some(read.outcome()),
                ..OsPolicy::default()
            };
            let mut st = OsPolicyState::loaded(none(), 0, false);
            for _ in 0..often {
                let now = st.last_read_at() + REREAD_UNANSWERED_MS;
                reread(&mut st, now, Some(none()));
            }
            let rest = if read == RegRead::Failed {
                REREAD_EVERY_MS
            } else {
                REREAD_ABSENT_MS
            };
            let at = st.last_read_at();
            assert!(st.begin(at + rest - 1).is_none(), "{read:?}");
            assert!(st.begin(at + rest).is_some(), "{read:?}");
        }
    }

    /// `replace`: a reading in force is answered when HKLM answered (or
    /// wasn't asked) and no document went unread without an errno.
    #[test]
    fn readings_in_force_count_as_answered() {
        let plist = |no_answer| {
            OsPolicy::plist(Tier {
                no_answer,
                unread: no_answer,
                ..Tier::default()
            })
        };
        assert_eq!(
            OsPolicyState::loaded(plist(false), 0, false).unanswered(),
            0
        );
        assert_eq!(OsPolicyState::loaded(plist(true), 0, false).unanswered(), 1);
        assert_eq!(
            OsPolicyState::loaded(OsPolicy::default(), 0, false).unanswered(),
            0
        );
        for (hklm, want) in [(OK, 0), (FAILED, 1), (UNREAD, 1)] {
            let st = OsPolicyState::loaded(reg(None, None, (hklm, FAILED)), 0, false);
            assert_eq!(st.unanswered(), want, "{hklm:?}");
            assert_eq!(st.answered_once(), want == 0);
        }
    }

    /// `Znt`'s losses, and a loss taken only when seen twice in a row (and
    /// never inside an unanswered burst).
    #[test]
    fn losses_must_be_seen_twice() {
        let user = |per_user| {
            OsPolicy::plist(Tier {
                per_user,
                ..tier(json!({"deniedModels": ["p"]}), false)
            })
        };
        let wsl = |wsl_inherits| OsPolicy {
            wsl_inherits,
            ..reg(None, None, (OK, OK))
        };
        let none = reg(None, None, (OK, OK));
        let h = reg(Some("h"), None, (OK, OK));
        let u = reg(None, Some("u"), (OK, OK));
        let failed = OsPolicy {
            mdm: Tier::failed(),
            ..reg(None, None, (OK, OK))
        };
        for (new, in_force, want) in [
            (&none, &h, "all policy"),
            (&none, &u, "all policy"),
            (&none, &failed, "all policy"),
            (&u, &h, "all policy"),
            (&failed, &h, ""),
            (&h, &u, ""),
            (&u, &u, ""),
            (&none, &none, ""),
            (&user(false), &user(true), "the per-user plist"),
            (&user(true), &user(false), ""),
            (&wsl(false), &wsl(true), "WSL's inheriting"),
            (&wsl(true), &wsl(false), ""),
        ] {
            assert_eq!(losses(new, in_force), want, "{new:?} / {in_force:?}");
        }
        let both = OsPolicy {
            wsl_inherits: false,
            ..none.clone()
        };
        let armed_h = OsPolicy {
            wsl_inherits: true,
            ..h.clone()
        };
        assert_eq!(losses(&both, &armed_h), "all policy,WSL's inheriting");
        let mut st = OsPolicyState::loaded(armed_h, 0, true);
        reread(&mut st, REREAD_EVERY_MS, Some(both.clone()));
        assert_eq!(
            (st.loss_seen(), st.unanswered()),
            ("all policy,WSL's inheriting", 0)
        );
        // Another loss replaces the pending one.
        let t = st.last_read_at() + REREAD_LOSS_MS;
        reread(&mut st, t, Some(wsl(true)));
        assert_eq!(
            (st.loss_seen(), tag(&st.in_force())),
            ("all policy", Some("h".into()))
        );
        reread(&mut st, t + REREAD_LOSS_MS, Some(wsl(true)));
        assert_eq!((st.loss_seen(), tag(&st.in_force())), ("", None));
        // Inside an unanswered burst a loss isn't even pending.
        let mut st = OsPolicyState::loaded(reg(Some("h"), None, (UNREAD, OK)), 0, false);
        assert_eq!(st.unanswered(), 1);
        reread(&mut st, 0, Some(none.clone()));
        assert_eq!(
            (st.loss_seen(), st.unanswered(), tag(&st.in_force())),
            ("", 2, Some("h".into()))
        );
        // A pending loss ends with a reading that isn't taken.
        let mut st = OsPolicyState::loaded(h.clone(), 0, false);
        reread(&mut st, REREAD_EVERY_MS, Some(none.clone()));
        assert_eq!(st.loss_seen(), "all policy");
        reread(
            &mut st,
            REREAD_EVERY_MS + REREAD_LOSS_MS,
            Some(reg(None, None, (UNREAD, OK))),
        );
        assert_eq!((st.loss_seen(), st.unanswered()), ("", 1));
        assert!(st.begin(st.last_read_at()).is_some(), "re-read at once");
    }

    /// The source never runs a reading on the calling thread: a due re-read
    /// is handed to `spawn`, one at a time, and seen from the next call on.
    #[test]
    fn source_rereads_off_the_calling_thread() {
        use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
        let clock = Arc::new(AtomicI64::new(0));
        let reads = Arc::new(AtomicUsize::new(0));
        let jobs: Arc<Mutex<Vec<Job>>> = Arc::default();
        let refuse = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let source = OsPolicySource::new(
            {
                let reads = Arc::clone(&reads);
                move || {
                    let n = reads.fetch_add(1, Ordering::SeqCst);
                    assert_ne!(n, 3, "a reader that panics");
                    reg(Some(&format!("h{n}")), None, (OK, OK))
                }
            },
            {
                let clock = Arc::clone(&clock);
                move || clock.load(Ordering::SeqCst)
            },
            false,
            {
                let jobs = Arc::clone(&jobs);
                let refuse = Arc::clone(&refuse);
                move |job| {
                    if refuse.load(Ordering::SeqCst) {
                        return Err(std::io::Error::other("no thread"));
                    }
                    jobs.lock().unwrap().push(job);
                    Ok(())
                }
            },
        );
        let take = || std::mem::take(&mut *jobs.lock().unwrap());
        assert_eq!(tag(&source.current()), Some("h0".into()));
        assert_eq!((reads.load(Ordering::SeqCst), take().len()), (1, 0));
        clock.store(REREAD_EVERY_MS, Ordering::SeqCst);
        assert_eq!(tag(&source.current()), Some("h0".into()));
        assert_eq!(tag(&source.current()), Some("h0".into()));
        let pending = take();
        assert_eq!((pending.len(), reads.load(Ordering::SeqCst)), (1, 1));
        assert!(source.state().in_flight());
        pending.into_iter().for_each(|job| job());
        assert_eq!(tag(&source.current()), Some("h1".into()));
        assert!(!source.state().in_flight() && take().is_empty());
        // No thread to run it on: the re-read failed.
        refuse.store(true, Ordering::SeqCst);
        clock.store(2 * REREAD_EVERY_MS, Ordering::SeqCst);
        assert_eq!(tag(&source.current()), Some("h1".into()));
        assert_eq!(
            (source.state().unanswered(), reads.load(Ordering::SeqCst)),
            (1, 2)
        );
        refuse.store(false, Ordering::SeqCst);
        source.current();
        take().into_iter().for_each(|job| job());
        assert_eq!(
            (tag(&source.current()), source.state().unanswered()),
            (Some("h2".into()), 0)
        );
        // A reader that panics: failed too.
        clock.store(3 * REREAD_EVERY_MS, Ordering::SeqCst);
        source.current();
        take().into_iter().for_each(|job| job());
        let state = source.state();
        assert_eq!(
            (
                tag(&state.in_force()),
                state.unanswered(),
                state.in_flight()
            ),
            (Some("h2".into()), 1, false)
        );
    }

    /// With real threads: a call returns while the re-read it started is
    /// still blocked in its reader.
    #[test]
    fn source_calls_dont_wait_for_a_reread() {
        use std::sync::atomic::{AtomicI64, Ordering};
        let clock = Arc::new(AtomicI64::new(0));
        let (release, gate) = std::sync::mpsc::channel::<()>();
        let gate = Mutex::new(Some(gate));
        let first = std::sync::atomic::AtomicBool::new(true);
        let source = OsPolicySource::new(
            move || {
                if !first.swap(false, Ordering::SeqCst) {
                    let gate = gate.lock().unwrap().take().unwrap();
                    gate.recv().unwrap();
                    return reg(Some("new"), None, (OK, OK));
                }
                reg(Some("old"), None, (OK, OK))
            },
            {
                let clock = Arc::clone(&clock);
                move || clock.load(Ordering::SeqCst)
            },
            false,
            spawn_thread,
        );
        clock.store(REREAD_EVERY_MS, Ordering::SeqCst);
        assert_eq!(tag(&source.current()), Some("old".into()));
        assert!(source.state().in_flight());
        assert_eq!(tag(&source.current()), Some("old".into()));
        release.send(()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(30);
        while source.state().in_flight() {
            assert!(Instant::now() < deadline, "the re-read never finished");
            std::thread::yield_now();
        }
        assert_eq!(tag(&source.current()), Some("new".into()));
    }

    #[test]
    fn a_source_that_didnt_load_is_named() {
        assert_eq!(not_read_note(&[]), None);
        let note = not_read_note(&["profile", "file"]).unwrap();
        assert!(
            note.contains("(the configuration profile, the managed settings file)"),
            "{note}"
        );
    }
}
