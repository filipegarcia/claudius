//! Replays `tests/fixtures/self_update_golden.json`, recorded from the real
//! TS (electron/ipc/{release-counter,self-replace-mac,updater}.ts) by
//! `rust/scripts/self-update-golden.mjs`. Every row must match exactly; the
//! swap scripts byte for byte.

use claudius_self_update::{
    PendingUpdate, ReleaseFile, RereleaseCheck, SwapCheck, SwapScript, UpdaterStatus,
    app_bundle_from_exec_path, build_label, classify_updater_error, detect_post_quit_swap_failure,
    detect_same_version_rerelease, is_benign_no_feed_error, is_missing_release_manifest,
    is_transient_network_error, js_number, parse_release_tag, pick_mac_zip, release_asset_url,
    release_label, sha512_base64, updater_arming,
};
use serde_json::{Value, json};

fn fixture() -> Value {
    let text = include_str!("fixtures/self_update_golden.json");
    serde_json::from_str(text).expect("the fixture parses")
}

fn rows<'a>(f: &'a Value, key: &str) -> &'a [Value] {
    let rows = f[key].as_array().expect(key);
    assert!(!rows.is_empty(), "{key} has rows");
    rows
}

fn opt_str(v: &Value) -> Option<&str> {
    v.as_str()
}

fn opt_f64(v: &Value) -> Option<f64> {
    v.as_f64()
}

fn str_of(v: &Value) -> &str {
    v.as_str().expect("a string")
}

#[test]
fn parse_release_tag_matches_the_ts() {
    let f = fixture();
    for row in rows(&f, "parseReleaseTag") {
        let got = opt_str(&row["tag"]).and_then(parse_release_tag).map(|p| {
            json!({
                "version": p.version,
                "release": p.release.map(js_number),
            })
        });
        assert_eq!(
            got.unwrap_or(Value::Null),
            row["parsed"],
            "tag {:?}",
            row["tag"]
        );
    }
}

#[test]
fn build_label_matches_the_ts() {
    let f = fixture();
    for row in rows(&f, "buildLabel") {
        let got = build_label(str_of(&row["version"]), opt_f64(&row["release"]));
        assert_eq!(got, str_of(&row["label"]), "{row}");
    }
}

#[test]
fn release_label_matches_the_ts() {
    let f = fixture();
    for row in rows(&f, "releaseLabel") {
        let got = release_label(str_of(&row["version"]), opt_str(&row["tag"]));
        assert_eq!(got, str_of(&row["label"]), "{row}");
    }
}

#[test]
fn same_version_rerelease_matches_the_ts() {
    let f = fixture();
    for row in rows(&f, "detectSameVersionRerelease") {
        let i = &row["input"];
        let installed = i["installed"]
            .as_object()
            .map(|o| (str_of(&o["tag"]), str_of(&o["version"])));
        let got = detect_same_version_rerelease(&RereleaseCheck {
            current_version: str_of(&i["currentVersion"]),
            current_release: opt_f64(&i["currentRelease"]),
            latest_version: opt_str(&i["latestVersion"]),
            latest_tag: opt_str(&i["latestTag"]),
            installed,
        })
        .map(|r| {
            json!({
                "tag": r.tag,
                "version": r.version,
                "release": js_number(r.release),
                "label": r.label,
            })
        });
        assert_eq!(got.unwrap_or(Value::Null), row["result"], "{i}");
    }
}

#[test]
fn pick_mac_zip_matches_the_ts() {
    let f = fixture();
    for row in rows(&f, "pickMacZip") {
        let files: Vec<ReleaseFile> = serde_json::from_value(row["files"].clone()).unwrap();
        for (arch, want) in row["picked"].as_object().unwrap() {
            let got = pick_mac_zip(&files, arch).map(|p| {
                files
                    .iter()
                    .position(|f| std::ptr::eq(f, p))
                    .expect("a file of the list")
            });
            // Deliberate difference (GF403): the TS takes the first zip when
            // none is for `arch`.
            let named = |i: u64| {
                let url = &files[i as usize].url;
                url.contains(&format!("-{arch}.")) || url.contains(&format!("_{arch}."))
            };
            let want = want.as_u64().filter(|i| named(*i));
            assert_eq!(got.map(|i| i as u64), want, "{arch} {files:?}");
            // The Rust target arch names pick the same zip.
            let rust_arch = match arch.as_str() {
                "arm64" => Some("aarch64"),
                "x64" => Some("x86_64"),
                "ia32" => Some("x86"),
                _ => None,
            };
            if let Some(rust_arch) = rust_arch {
                let again = pick_mac_zip(&files, rust_arch).map(|p| p as *const ReleaseFile);
                assert_eq!(
                    again,
                    pick_mac_zip(&files, arch).map(|p| p as *const ReleaseFile),
                    "{rust_arch} picks as {arch}"
                );
            }
        }
    }
}

#[test]
fn release_asset_url_matches_the_ts() {
    let f = fixture();
    for row in rows(&f, "releaseAssetUrl") {
        let got = release_asset_url(
            str_of(&row["owner"]),
            str_of(&row["repo"]),
            str_of(&row["versionOrTag"]),
            str_of(&row["filename"]),
        );
        assert_eq!(got.as_deref(), Some(str_of(&row["url"])), "{row}");
    }
}

#[test]
fn app_bundle_from_exec_path_matches_the_ts() {
    let f = fixture();
    for row in rows(&f, "appBundleFromExecPath") {
        let got = app_bundle_from_exec_path(str_of(&row["execPath"]));
        assert_eq!(got, opt_str(&row["bundle"]), "{row}");
    }
}

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

#[test]
fn sha512_base64_matches_node() {
    let f = fixture();
    for row in rows(&f, "sha512Base64") {
        let got = sha512_base64(&unhex(str_of(&row["hex"])));
        assert_eq!(got, str_of(&row["digest"]), "{}", row["hex"]);
    }
}

#[test]
fn swap_script_is_the_ts_byte_for_byte() {
    let f = fixture();
    for row in rows(&f, "buildSwapScript") {
        let script = SwapScript::new(
            row["pid"].as_u64().unwrap() as u32,
            str_of(&row["newApp"]),
            str_of(&row["targetApp"]),
            str_of(&row["logPath"]),
        )
        .build();
        // Deliberate difference (GF402): the line of the copy.
        let but_the_copy = |s: &str| {
            let (copy, rest): (Vec<_>, Vec<_>) = s
                .split('\n')
                .partition(|l| l.contains("/usr/bin/ditto \"$NEW\""));
            assert_eq!(copy.len(), 1, "{row}");
            rest.join("\n")
        };
        assert_eq!(
            but_the_copy(&script),
            but_the_copy(str_of(&row["script"])),
            "{row}"
        );
    }
}

#[test]
fn classifiers_match_the_ts() {
    let f = fixture();
    for row in rows(&f, "classify") {
        let msg = str_of(&row["message"]);
        assert_eq!(
            Value::Bool(is_missing_release_manifest(msg)),
            row["isMissingReleaseManifest"],
            "isMissingReleaseManifest({msg:?})"
        );
        assert_eq!(
            Value::Bool(is_transient_network_error(msg)),
            row["isTransientNetworkError"],
            "isTransientNetworkError({msg:?})"
        );
        assert_eq!(
            Value::Bool(is_benign_no_feed_error(msg)),
            row["isBenignNoFeedError"],
            "isBenignNoFeedError({msg:?})"
        );
        let by_platform = row["classifyUpdaterError"].as_object().unwrap();
        assert_eq!(by_platform.len(), 3);
        for (platform, want) in by_platform {
            let got = classify_updater_error(msg, platform);
            // `JSON.stringify` order: compare the text, not the maps.
            assert_eq!(
                got.to_json(),
                serde_json::to_string(want).unwrap(),
                "classifyUpdaterError({msg:?}) on {platform}"
            );
            let back: UpdaterStatus = serde_json::from_value(want.clone()).unwrap();
            assert_eq!(back, got);
        }
    }
}

#[test]
fn updater_arming_matches_the_ts() {
    let f = fixture();
    for row in rows(&f, "updaterArming") {
        let a = updater_arming(
            row["isPackaged"].as_bool().unwrap(),
            row["hasConfig"].as_bool().unwrap(),
        );
        assert_eq!(
            json!({ "arm": a.arm, "useFallbackFeed": a.use_fallback_feed }),
            row["arming"],
            "{row}"
        );
    }
}

#[test]
fn post_quit_swap_check_matches_the_ts() {
    let f = fixture();
    for row in rows(&f, "detectPostQuitSwapFailure") {
        let i = &row["input"];
        let pending: Option<PendingUpdate> = if i["pending"].is_null() {
            None
        } else {
            Some(serde_json::from_value(i["pending"].clone()).unwrap())
        };
        let mut consumed = false;
        let got = detect_post_quit_swap_failure(
            &SwapCheck {
                platform: str_of(&i["platform"]),
                current_version: str_of(&i["currentVersion"]),
                current_release: opt_f64(&i["currentRelease"]),
                current_bundle_ino: opt_f64(&i["currentBundleIno"]),
                now: i["now"].as_f64().unwrap(),
            },
            || {
                consumed = true;
                pending
            },
        );
        assert_eq!(Value::Bool(consumed), row["consumed"], "consumed: {i}");
        let got = got.map(|s| s.to_json()).unwrap_or_else(|| "null".into());
        assert_eq!(got, serde_json::to_string(&row["result"]).unwrap(), "{i}");
    }
}
