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
//! `regReads` (how often the SDK queried the hives in that one call: it
//! reads again at once after an unanswered first read) must match the first
//! read's queries, doubled when `OsPolicyState` starts a re-read at once.
//!
//! `sequences` replay 0.3.327's OS-policy re-read: per step, the case's
//! changes are staged, and `OsPolicyState` runs on the step's clock (`at`)
//! with the real readers (`read_registry` on the fake, `read_mdm_tier`).
//! What the SDK's call returned, `regReads`, the re-read state and the
//! reading in force after each step must match. The SDK's call waits for a
//! re-read it starts while at most one read in a row went unanswered (all
//! the fake's answers come within its 1 s), so the replay shows the new
//! reading then, and the old one otherwise.

use std::path::{Path, PathBuf};

use claudius_agent::js;
use claudius_core::managed_settings::{self, ManagedModelPolicy, OsPolicy, OsPolicyState, RegRead};
use serde_json::{Map, Value, json};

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
/// It logs each call (as the recorder's does), and a `<hive>.once/` folder
/// answers one call only.
#[cfg(unix)]
const FAKE_REG: &str = r#"#!/bin/sh
d="$(dirname "$0")"
line="$(printf '%s\037' "$@")"; printf '%s\n' "$line" >> "$d/calls"
case "$2" in HKLM*) f=hklm;; *) f=hkcu;; esac
s="$d/$f"
if [ -d "$d/$f.once" ] && mv "$d/$f.once" "$d/$f.used.$$"; then s="$d/$f.used.$$/$f"; fi
[ -f "$s.out" ] && cat "$s.out"
[ -f "$s.err" ] && cat "$s.err" >&2
[ -f "$s.sleep" ] && exec sleep "$(cat "$s.sleep")"
[ -f "$s.signal" ] && kill -"$(cat "$s.signal")" $$
if [ -f "$s.code" ]; then exit "$(cat "$s.code")"; else exit 1; fi
"#;

/// Write `reg query` answers into `dir` the way the recorder did: per hive,
/// `out` padded with `pad` spaces and `code` always, `err`, `sleep`,
/// `signal` when given.
fn stage_registry(dir: &Path, registry: &Value) {
    for (hive, spec) in registry.as_object().unwrap() {
        let pad = spec["pad"].as_u64().unwrap_or(0) as usize;
        let out = format!("{}{}", spec["out"].as_str().unwrap_or(""), " ".repeat(pad));
        std::fs::write(dir.join(format!("{hive}.out")), out).unwrap();
        let code = spec["code"].as_i64().unwrap_or(0);
        std::fs::write(dir.join(format!("{hive}.code")), code.to_string()).unwrap();
        for key in ["err", "sleep", "signal"] {
            let text = match &spec[key] {
                Value::Null => continue,
                Value::String(s) => s.clone(),
                v => v.to_string(),
            };
            std::fs::write(dir.join(format!("{hive}.{key}")), text).unwrap();
        }
    }
}

/// `<reg>/reg.exe`, linked to the fake.
#[cfg(unix)]
fn link_fake(reg: &Path, fake: &Path) -> PathBuf {
    let exe = reg.join("reg.exe");
    std::os::unix::fs::symlink(fake, &exe).unwrap();
    exe
}

/// How many `reg query` calls the fake under `reg` logged.
fn reg_calls(reg: &Path) -> usize {
    std::fs::read_to_string(reg.join("calls"))
        .map(|log| log.lines().count())
        .unwrap_or(0)
}

/// Stage a case's `registry` answers under `<tmp>/reg` and run
/// `read_registry` on them, through the linked fake or, with `regMissing`,
/// a `reg.exe` that isn't there.
#[cfg(unix)]
fn read_case_registry(case: &Value, tmp: &Path, fake: &Path) -> (RegRead, RegRead) {
    let reg = tmp.join("reg");
    std::fs::create_dir(&reg).unwrap();
    stage_registry(&reg, &case["registry"]);
    let exe = if case["regMissing"] == true {
        reg.join("missing").join("reg.exe")
    } else {
        link_fake(&reg, fake)
    };
    managed_settings::read_registry(&managed_settings::RegTool {
        exe: exe.to_str().unwrap().into(),
        root: None,
    })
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
    // An unanswered first read is read again at once.
    let twice = cases.iter().filter(|c| c["regReads"] == 2).count();
    assert!(twice >= 30, "fixture lost the read-again cases ({twice})");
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
        // `regReads`: the first read's queries, and as many again when that
        // reading leaves a re-read due at once.
        let reg_reads = case.get("regReads").map(|_| {
            let first = reg_calls(&tmp.path().join("reg")) / 2;
            let mut state = OsPolicyState::loaded(os.clone(), 0, detected == Some(true));
            json!(first * (1 + usize::from(state.begin(0).is_some())))
        });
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
            (
                "regReads",
                reg_reads.unwrap_or(Value::Null),
                &case["regReads"],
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

/// The three managed keys of a settings map, or null when it holds none
/// (the recorder's `projectKeys`).
fn project_keys(settings: Option<&Map<String, Value>>) -> Value {
    let out: Map<String, Value> = managed_settings::MANAGED_KEYS
        .iter()
        .filter_map(|k| Some(((*k).to_owned(), settings?.get(*k)?.clone())))
        .collect();
    if out.is_empty() {
        Value::Null
    } else {
        Value::Object(out)
    }
}

/// One sequence's folders: the managed dir, the Windows folder, the plist
/// root and the fake's folder.
struct SequenceDirs {
    tmp: tempfile::TempDir,
    exe: PathBuf,
}

impl SequenceDirs {
    fn path(&self, name: &str) -> PathBuf {
        self.tmp.path().join(name)
    }

    fn plists(&self, user: &str) -> [PathBuf; 2] {
        let plist = "com.anthropic.claudecode.plist";
        [
            self.path("mdm").join(user).join(plist),
            self.path("mdm").join(plist),
        ]
    }

    /// Make the plists removable again.
    fn unlock(&self, user: &str) {
        #[cfg(unix)]
        for path in self.plists(user) {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644));
        }
        #[cfg(not(unix))]
        let _ = user;
    }

    /// Stage a step's changes the way the recorder did; returns the
    /// `reg.exe` to query.
    fn stage(&self, step: &Value, user: &str) -> PathBuf {
        let reg = self.path("reg");
        if step.get("registry").is_some() {
            for hive in ["hklm", "hkcu"] {
                for key in ["out", "code", "err", "sleep", "signal"] {
                    let _ = std::fs::remove_file(reg.join(format!("{hive}.{key}")));
                }
            }
            stage_registry(&reg, &step["registry"]);
        }
        for (hive, spec) in step["once"].as_object().into_iter().flatten() {
            let once = reg.join(format!("{hive}.once"));
            std::fs::create_dir(&once).unwrap();
            stage_registry(&once, &json!({ hive: spec }));
        }
        if let Some(plists) = step["plists"].as_object() {
            self.unlock(user);
            let [user_plist, device_plist] = self.plists(user);
            for path in [&user_plist, &device_plist] {
                let _ = std::fs::remove_file(path);
            }
            for (role, spec) in plists {
                let path = if role == "user" {
                    &user_plist
                } else {
                    &device_plist
                };
                if let Some(b64) = spec["base64"].as_str() {
                    std::fs::write(path, base64_decode(b64)).unwrap();
                } else {
                    std::fs::write(path, spec["xml"].as_str().unwrap()).unwrap();
                }
                #[cfg(unix)]
                if let Some(mode) = spec["mode"].as_u64() {
                    use std::os::unix::fs::PermissionsExt;
                    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode as u32))
                        .unwrap();
                }
            }
        }
        for (key, dir) in [("managedDir", "managed"), ("win", "win")] {
            if step.get(key).is_some() {
                std::fs::remove_dir_all(self.path(dir)).unwrap();
                stage_tree(&self.path(dir), &step[key]);
            }
        }
        if step["regMissing"] == true {
            reg.join("missing").join("reg.exe")
        } else {
            self.exe.clone()
        }
    }
}

/// 0.3.327's OS-policy re-read, step by step against the SDK's records.
#[cfg(unix)]
#[test]
fn os_policy_rereads_match_the_sdk() {
    let sequences = fixture_field("sequences");
    let sequences = sequences.as_array().unwrap();
    assert!(sequences.len() >= 20, "fixture lost sequences");
    let steps = |pred: &dyn Fn(&Value) -> bool| {
        sequences
            .iter()
            .flat_map(|s| s["steps"].as_array().unwrap())
            .filter(|s| pred(s))
            .count()
    };
    // Every way a step can end: taken, pending, not taken, in a burst.
    assert!(
        steps(&|s| s["state"]["lossSeen"] != "") >= 5,
        "no pending losses"
    );
    assert!(
        steps(&|s| s["state"]["unansweredReadsInARow"] == 5) >= 3,
        "no long bursts"
    );
    assert!(
        steps(&|s| s["inForce"]["wslInherits"] == true) >= 5,
        "no WSL steps"
    );
    assert!(
        steps(&|s| s["managed"] != s["inForce"]["mdm"] && s["inForce"]["hkcu"].is_null()) >= 5,
        "no unseen re-reads"
    );
    let user = managed_settings::current_username().unwrap_or_else(|| "user".into());
    let root = unsafe { libc::geteuid() } == 0;
    let fake_dir = tempfile::tempdir().unwrap();
    let fake = {
        use std::os::unix::fs::PermissionsExt;
        let fake = fake_dir.path().join("reg.sh");
        std::fs::write(&fake, FAKE_REG).unwrap();
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        fake
    };
    let mut failures = Vec::new();
    let mut ran = 0;
    for seq in sequences {
        let name = seq["name"].as_str().unwrap();
        let steps = seq["steps"].as_array().unwrap();
        let plists = steps.iter().any(|s| s.get("plists").is_some());
        let chmods = steps
            .iter()
            .flat_map(|s| s["plists"].as_object().into_iter().flatten())
            .any(|(_, p)| p.get("mode").is_some());
        if (plists && !cfg!(target_os = "macos")) || (chmods && root) {
            continue;
        }
        let registry = steps.iter().any(|s| {
            s.get("registry").is_some() || s.get("once").is_some() || s.get("regMissing").is_some()
        });
        let wsl = seq.get("linux").is_some_and(case_detects_wsl);
        assert_eq!(
            wsl,
            seq.get("linux").is_some(),
            "{name}: the sequences' Linux is WSL"
        );
        let tmp = tempfile::tempdir().unwrap();
        for dir in ["managed", "win", "reg"] {
            std::fs::create_dir(tmp.path().join(dir)).unwrap();
        }
        std::fs::create_dir_all(tmp.path().join("mdm").join(&user)).unwrap();
        let exe = link_fake(&tmp.path().join("reg"), &fake);
        let dirs = SequenceDirs { tmp, exe };
        let (managed, win, mdm) = (dirs.path("managed"), dirs.path("win"), dirs.path("mdm"));
        let windows_dir = wsl.then_some(win.as_path());
        let mut state: Option<OsPolicyState> = None;
        for (i, step) in steps.iter().enumerate() {
            let exe = dirs.stage(step, &user);
            let read = || {
                if registry {
                    let (hklm, hkcu) =
                        managed_settings::read_registry(&managed_settings::RegTool {
                            exe: exe.to_str().unwrap().into(),
                            root: None,
                        });
                    managed_settings::registry_policy(&hklm, &hkcu, &managed, windows_dir)
                } else {
                    OsPolicy::plist(managed_settings::read_mdm_tier(&mdm, Some(&user)))
                }
            };
            let at = step["at"].as_i64().unwrap();
            let calls = reg_calls(&dirs.path("reg"));
            let state = state.get_or_insert_with(|| OsPolicyState::loaded(read(), at, wsl));
            let started = state.begin(at);
            let earlier = state.in_force();
            if let Some(started) = started {
                state.finish(started, Some(read()), at);
            }
            let shown = match started {
                Some(started) if started.unanswered <= 1 => state.in_force(),
                _ => earlier,
            };
            let file = managed_settings::file_tier(&shown, &managed, windows_dir);
            let resolved = managed_settings::resolve(&shown, &file);
            let in_force = state.in_force();
            let mut got = json!({
                "managed": project_keys(resolved.as_ref().map(|m| &m.settings)),
                "origin": resolved.as_ref().map_or(Value::Null, |m| json!(m.origin)),
                "machinePolicy": {"didNotLoad": did_not_load_json(&managed_settings::machine_policy(&shown, &file))},
                "state": {
                    "unansweredReadsInARow": state.unanswered(),
                    "answered": state.answered_once(),
                    "lastReadAt": state.last_read_at(),
                    "lossSeen": state.loss_seen(),
                },
                "inForce": {
                    "mdm": project_keys(in_force.mdm.settings()),
                    "hkcu": project_keys(in_force.hkcu.as_ref()),
                    "wslInherits": in_force.wsl_inherits,
                },
            });
            if registry {
                got["regReads"] = json!((reg_calls(&dirs.path("reg")) - calls) / 2);
            }
            for (key, got) in got.as_object().unwrap() {
                if js::stringify(got) != js::stringify(&step[key]) {
                    failures.push(format!(
                        "{name} step {i} (at {at}) {key}:\n    got  {}\n    want {}",
                        js::stringify(got),
                        js::stringify(&step[key])
                    ));
                }
            }
        }
        dirs.unlock(&user);
        ran += 1;
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    let expected = if cfg!(target_os = "macos") {
        sequences.len() - usize::from(root)
    } else {
        15
    };
    assert!(
        ran >= expected,
        "ran {ran} of {} sequences",
        sequences.len()
    );
}
