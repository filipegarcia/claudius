//! Replays `tests/fixtures/managed_settings_golden.json`, recorded from the
//! real SDK's `resolveSettings()` by `rust/scripts/managed-settings-golden.mjs`.
//! Each case's managed dir and plist root are rebuilt in a temp dir and
//! resolved with `managed_settings::{read_mdm_tier | registry_policy,
//! file_tier, resolve, machine_policy}`. Registry cases run
//! `managed_settings::read_registry` on the same fake `reg.exe` the recorder
//! gave the SDK's win32 branch (stdout, stderr, exit code, a signal, or a
//! sleep past the 5 s timeout; or no `reg.exe` at all), so they replay on
//! Unix only. Linux cases (`linux`) ran the SDK on emulated Linux:
//! `detect_wsl` must reach the SDK's own answer (`wsl`) from the case's env
//! and `/proc/version`, and then the WSL chain replays with the Windows
//! managed folder (`win`) the SDK read through `/mnt/c`, or, off WSL, no OS
//! policy at all. The three managed keys, `policyOrigin`, the model policy,
//! the pricing and `machinePolicy.didNotLoad` must match the SDK. Values are
//! compared through `js::stringify`, so number forms and integer-key order
//! count too. The plist cases run on macOS only (the SDK reads plists only
//! there, with `/usr/bin/plutil`). Cases with a `remote` cache aren't staged
//! at all: the SDK ignores that cache, and their expected results show it.
//! `regReads` (how often the SDK queried the hives: it reads again at once
//! after an unanswered HKLM read) belongs to the unported OS-policy re-read
//! and isn't replayed.

use std::path::Path;

use claudius_agent::js;
use claudius_core::managed_settings::{self, ManagedModelPolicy, OsPolicy, RegRead};
use serde_json::{Value, json};

fn fixture() -> Vec<Value> {
    let raw = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/managed_settings_golden.json"),
    )
    .unwrap();
    let v: Value = serde_json::from_str(&raw).unwrap();
    v["cases"].as_array().unwrap().clone()
}

fn fixture_field(key: &str) -> Value {
    let raw = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/managed_settings_golden.json"),
    )
    .unwrap();
    serde_json::from_str::<Value>(&raw).unwrap()[key].clone()
}

/// `detect_wsl` on a linux case's env and `/proc/version` (`procVersion`
/// text; absent, or `{dir: true}`, reads as nothing).
fn case_detects_wsl(linux: &Value) -> bool {
    let env = |k: &str| linux["env"][k].as_str().map(std::ffi::OsStr::new);
    managed_settings::detect_wsl(
        true,
        env("WSL_DISTRO_NAME"),
        env("CLAUDE_CODE_ENTRYPOINT"),
        || linux["procVersion"].as_str().map(str::to_owned),
    )
}

/// The bytes of a file spec: raw text, `{base64}`, or `{text, padTo}`
/// (padded with spaces to `padTo` bytes).
fn file_bytes(spec: &Value) -> Vec<u8> {
    if let Some(text) = spec.as_str() {
        return text.as_bytes().to_vec();
    }
    if let Some(b64) = spec["base64"].as_str() {
        return base64_decode(b64);
    }
    let text = spec["text"].as_str().unwrap();
    let pad = spec["padTo"].as_u64().unwrap() as usize - text.len();
    format!("{text}{}", " ".repeat(pad)).into_bytes()
}

/// The recorder's fake `reg.exe`, written once: each case links it into its
/// own folder (`$0`'s), next to that case's per-hive answers. A link, not a
/// fresh script per case, so no exec ever races a write (`ETXTBSY`).
#[cfg(unix)]
const FAKE_REG: &str = r#"#!/bin/sh
d="$(dirname "$0")"
case "$2" in HKLM*) f=hklm;; *) f=hkcu;; esac
[ -f "$d/$f.out" ] && cat "$d/$f.out"
[ -f "$d/$f.err" ] && cat "$d/$f.err" >&2
[ -f "$d/$f.sleep" ] && exec sleep "$(cat "$d/$f.sleep")"
[ -f "$d/$f.signal" ] && kill -"$(cat "$d/$f.signal")" $$
if [ -f "$d/$f.code" ]; then exit "$(cat "$d/$f.code")"; else exit 1; fi
"#;

/// Stage a case's `registry` answers under `<tmp>/reg` the way the recorder
/// did (`out` padded with `pad` spaces and `code` always, `err`, `sleep`,
/// `signal` when given) and run `read_registry` on them, through the linked
/// fake or, with `regMissing`, a `reg.exe` that isn't there.
#[cfg(unix)]
fn read_case_registry(case: &Value, tmp: &Path, fake: &Path) -> (RegRead, RegRead) {
    let reg = tmp.join("reg");
    std::fs::create_dir(&reg).unwrap();
    for (hive, spec) in case["registry"].as_object().unwrap() {
        let pad = spec["pad"].as_u64().unwrap_or(0) as usize;
        let out = format!("{}{}", spec["out"].as_str().unwrap_or(""), " ".repeat(pad));
        std::fs::write(reg.join(format!("{hive}.out")), out).unwrap();
        let code = spec["code"].as_i64().unwrap_or(0);
        std::fs::write(reg.join(format!("{hive}.code")), code.to_string()).unwrap();
        for key in ["err", "sleep", "signal"] {
            let text = match &spec[key] {
                Value::Null => continue,
                Value::String(s) => s.clone(),
                v => v.to_string(),
            };
            std::fs::write(reg.join(format!("{hive}.{key}")), text).unwrap();
        }
    }
    let exe = if case["regMissing"] == true {
        reg.join("missing").join("reg.exe")
    } else {
        let exe = reg.join("reg.exe");
        std::os::unix::fs::symlink(fake, &exe).unwrap();
        exe
    };
    managed_settings::read_registry(exe.to_str().unwrap())
}

/// `machinePolicy.didNotLoad` as the SDK reports it: `false` or the kinds.
fn did_not_load_json(kinds: &[&str]) -> Value {
    if kinds.is_empty() {
        json!(false)
    } else {
        json!(kinds)
    }
}

/// Rebuild the case's plists under `<tmp>/mdm` (`user` in `<user>/`, `device`
/// at the root) and its managed dir under `<tmp>/managed`: `dirs`, then
/// `files` (raw text), then `symlinks`, the same order the recorder used.
fn stage(case: &Value, user: &str) -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let mdm = tmp.path().join("mdm");
    let plist = "com.anthropic.claudecode.plist";
    std::fs::create_dir_all(mdm.join(user)).unwrap();
    for (role, spec) in case["plists"].as_object().into_iter().flatten() {
        let path = match role.as_str() {
            "user" => mdm.join(user).join(plist),
            _ => mdm.join(plist),
        };
        if spec["dir"] == true {
            std::fs::create_dir(&path).unwrap();
        } else if let Some(b64) = spec["base64"].as_str() {
            std::fs::write(&path, base64_decode(b64)).unwrap();
        } else {
            std::fs::write(&path, spec["xml"].as_str().unwrap()).unwrap();
        }
        #[cfg(unix)]
        if let Some(mode) = spec["mode"].as_u64() {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode as u32)).unwrap();
        }
    }
    stage_tree(&tmp.path().join("managed"), case);
    stage_tree(&tmp.path().join("win"), &case["win"]);
    tmp
}

/// Rebuild one managed folder from a tree spec: `dirs`, then `files`, then
/// `symlinks`, the order the recorder used.
fn stage_tree(root: &Path, case: &Value) {
    std::fs::create_dir(root).unwrap();
    for d in case["dirs"].as_array().into_iter().flatten() {
        std::fs::create_dir_all(root.join(d.as_str().unwrap())).unwrap();
    }
    for (rel, spec) in case["files"].as_object().into_iter().flatten() {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, file_bytes(spec)).unwrap();
    }
    for (rel, target) in case["symlinks"].as_object().into_iter().flatten() {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(target.as_str().unwrap(), path).unwrap();
        #[cfg(not(unix))]
        let _ = (path, target);
    }
}

/// Undo a chmod so the temp dir can be removed.
fn unstage(tmp: &tempfile::TempDir, user: &str) {
    #[cfg(unix)]
    for dir in [tmp.path().join("mdm").join(user), tmp.path().join("mdm")] {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join("com.anthropic.claudecode.plist");
        if path.is_file() {
            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644));
        }
    }
    #[cfg(not(unix))]
    let _ = (tmp, user);
}

/// Standard base64 (the fixture's binary plists).
fn base64_decode(s: &str) -> Vec<u8> {
    let val = |c: u8| match c {
        b'A'..=b'Z' => c - b'A',
        b'a'..=b'z' => c - b'a' + 26,
        b'0'..=b'9' => c - b'0' + 52,
        b'+' => 62,
        b'/' => 63,
        _ => panic!("bad base64 byte {c}"),
    };
    let bytes: Vec<u8> = s.bytes().filter(|&c| c != b'=').collect();
    let mut out = Vec::with_capacity(bytes.len() * 3 / 4);
    for chunk in bytes.chunks(4) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, &c)| n | (u32::from(val(c)) << (18 - 6 * i)));
        out.extend_from_slice(&n.to_be_bytes()[1..chunk.len()]);
    }
    out
}

fn policy_json(p: &ManagedModelPolicy) -> Value {
    json!({"deniedModels": p.denied_models, "availableModelsMatch": p.available_models_match})
}

#[test]
fn managed_source_matches_the_sdk() {
    let cases = fixture();
    assert!(cases.len() >= 100, "fixture lost cases");
    // A seeded remote-settings.json is ignored by the SDK host (A05c); the
    // Rust resolver has no remote tier, so these cases pin that it shouldn't.
    let remote = cases.iter().filter(|c| c.get("remote").is_some()).count();
    assert!(remote >= 5, "fixture lost the remote-cache cases");
    let wsl = cases.iter().filter(|c| c["wsl"] == true).count();
    assert!(wsl >= 50, "fixture lost the WSL cases");
    let off_wsl = cases.iter().filter(|c| c["wsl"] == false).count();
    assert!(off_wsl >= 8, "fixture lost the not-WSL Linux cases");
    let cowork = cases
        .iter()
        .filter(|c| c["linux"]["env"]["CLAUDE_CODE_ENTRYPOINT"].is_string())
        .count();
    assert!(cowork >= 8, "fixture lost the entrypoint cases");
    // `machinePolicy`: every kind, and each way a read goes unanswered.
    let kinds = |kind: &str| {
        cases
            .iter()
            .filter(|c| {
                c["machinePolicy"]["didNotLoad"]
                    .as_array()
                    .is_some_and(|k| k.contains(&json!(kind)))
            })
            .count()
    };
    assert!(
        kinds("profile") >= 5 && kinds("registry") >= 20 && kinds("file") >= 15,
        "fixture lost machinePolicy cases"
    );
    for (key, value) in [
        ("code", json!(2)),
        ("signal", json!("KILL")),
        ("sleep", json!(6)),
    ] {
        assert!(
            cases.iter().any(|c| c["registry"]["hklm"][key] == value),
            "fixture lost the unanswered HKLM {key} case"
        );
    }
    // Any name works for staging; it only has to match what the reader gets.
    let user = managed_settings::current_username().unwrap_or_else(|| "user".into());
    #[cfg(unix)]
    let fake_dir = tempfile::tempdir().unwrap();
    #[cfg(unix)]
    let fake = {
        use std::os::unix::fs::PermissionsExt;
        let fake = fake_dir.path().join("reg.sh");
        std::fs::write(&fake, FAKE_REG).unwrap();
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        fake
    };
    #[cfg(unix)]
    let root = unsafe { libc::geteuid() } == 0;
    #[cfg(not(unix))]
    let root = false;
    let mut failures = Vec::new();
    let mut ran = 0;
    for case in &cases {
        let name = case["name"].as_str().unwrap();
        let has_plists = case.get("plists").is_some();
        // Root can read a chmod 000 plist, unlike the recording user.
        let chmods = case["plists"]
            .as_object()
            .is_some_and(|p| p.values().any(|v| v.get("mode").is_some()));
        if (!cfg!(unix) && (case.get("symlinks").is_some() || case.get("registry").is_some()))
            || (has_plists && !cfg!(target_os = "macos"))
            || (chmods && root)
        {
            continue;
        }
        let tmp = stage(case, &user);
        let managed_dir = tmp.path().join("managed");
        // Linux cases: the recorder ran the SDK on emulated Linux, with `xn`
        // (the Windows managed folder under `/mnt/c`) at `<tmp>/win`.
        let win = tmp.path().join("win");
        let linux = case.get("linux");
        let detected = linux.map(case_detects_wsl);
        if let Some(d) = detected
            && json!(d) != case["wsl"]
        {
            failures.push(format!("{name} wsl: got {d}, want {}", case["wsl"]));
        }
        let windows_dir = (detected == Some(true)).then_some(win.as_path());
        let os = match case.get("registry") {
            // Off WSL, Linux reads no OS policy (`lv()`).
            Some(_) if detected == Some(false) => OsPolicy::default(),
            #[cfg(unix)]
            Some(_) => {
                let (hklm, hkcu) = read_case_registry(case, tmp.path(), &fake);
                managed_settings::registry_policy(&hklm, &hkcu, &managed_dir, windows_dir)
            }
            #[cfg(not(unix))]
            Some(_) => unreachable!("registry cases are skipped off Unix"),
            None => OsPolicy::plist(managed_settings::read_mdm_tier(
                &tmp.path().join("mdm"),
                Some(&user),
            )),
        };
        let file = managed_settings::file_tier(&os, &managed_dir, windows_dir);
        let resolved = managed_settings::resolve(&os, &file);
        let machine = did_not_load_json(&managed_settings::machine_policy(&os, &file));
        unstage(&tmp, &user);
        ran += 1;
        let got = resolved
            .as_ref()
            .map(|m| m.settings.clone())
            .filter(|s| !s.is_empty());
        let got_json = got.clone().map_or(Value::Null, Value::Object);
        // The SDK reports an origin whenever the managed source has any key,
        // so this also pins whether there's a managed source at all when
        // none of the three keys is in it (e.g. HKCU holding only keys an
        // admin source must set).
        let got_origin = resolved.as_ref().map_or(Value::Null, |m| json!(m.origin));
        let want_origin = &case["origin"];
        let checks = [
            ("managed", got_json, &case["managed"]),
            ("origin", got_origin, want_origin),
            (
                "policy",
                policy_json(&managed_settings::model_policy_from(got.as_ref())),
                &case["policy"],
            ),
            (
                "pricing",
                managed_settings::model_pricing_from(got.as_ref()).unwrap_or(Value::Null),
                &case["pricing"],
            ),
            (
                "machinePolicy",
                machine,
                &case["machinePolicy"]["didNotLoad"],
            ),
        ];
        for (what, got, want) in checks {
            if js::stringify(&got) != js::stringify(want) {
                failures.push(format!(
                    "{name} {what}:\n    got  {}\n    want {}",
                    js::stringify(&got),
                    js::stringify(want)
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    let expected = if cfg!(target_os = "macos") {
        cases.len() - usize::from(root)
    } else {
        100
    };
    assert!(ran >= expected, "ran {ran} of {} cases", cases.len());
}

/// The SDK queried both hives with exactly `reg_query_args`.
#[test]
fn reg_query_argv_matches_the_sdk() {
    let want = json!([
        managed_settings::reg_query_args(managed_settings::HKCU_POLICY_KEY),
        managed_settings::reg_query_args(managed_settings::HKLM_POLICY_KEY),
    ]);
    assert_eq!(fixture_field("regCalls"), want);
}

/// The SDK's win32 `SYSTEMROOT` check (0.3.327 `yY`) over the recorder's
/// values (`null` is unset).
#[test]
fn system_root_matches_the_sdk() {
    let table = fixture_field("systemRoot");
    let rows = table.as_array().unwrap();
    assert!(rows.len() >= 20, "fixture lost the SYSTEMROOT values");
    for row in rows {
        let got = managed_settings::windows_system_root(row[0].as_str());
        assert_eq!(got, row[1].as_str().unwrap(), "SYSTEMROOT {}", row[0]);
    }
}

/// The cowork cloud entrypoints are the SDK's list (`d_`).
#[test]
fn cowork_entrypoints_match_the_sdk() {
    assert_eq!(
        fixture_field("coworkEntrypoints"),
        json!(managed_settings::COWORK_CLOUD_ENTRYPOINTS)
    );
}
