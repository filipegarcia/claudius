use std::fs;
use std::path::Path;
use std::process::Command;

use claudius_bundle::{
    BundleConfig, ClaudeSigningPolicy, ENV_APPLE_DEVELOPER_ID, ENV_CSC_NAME, HelperTarget,
    SignConfig, SigningIdentity, assemble, build_sign_plan, entitlements_cli_plist,
    entitlements_native_plist, write_entitlements_plists,
};
use tempfile::TempDir;

#[cfg(target_os = "macos")]
fn assert_plutil_lint(plist_path: &Path) {
    let out = Command::new("/usr/bin/plutil")
        .arg("-lint")
        .arg(plist_path)
        .output()
        .expect("run plutil -lint");
    assert!(
        out.status.success(),
        "plutil -lint failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

#[cfg(target_os = "macos")]
fn parse_plist_via_plutil(plist_path: &Path) -> serde_json::Value {
    let out = Command::new("/usr/bin/plutil")
        .args(["-convert", "json", "-o", "-"])
        .arg(plist_path)
        .output()
        .expect("run plutil -convert json");
    assert!(
        out.status.success(),
        "plutil -convert json failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("parse plutil JSON output")
}

#[test]
fn golden_adhoc_keep_upstream_claude_signature() {
    let mut cfg = SignConfig::new(
        "/dist/Claudius Native.app",
        SigningIdentity::AdHoc,
        "/build/entitlements.native.plist",
    );
    cfg.claude_helper = Some("/dist/Claudius Native.app/Contents/Helpers/claude".into());
    cfg.claude_policy = ClaudeSigningPolicy::KeepUpstream;

    let plan = build_sign_plan(&cfg).expect("build ad-hoc plan");

    assert_eq!(
        plan.all_argv_lossy(),
        vec![vec![
            "codesign",
            "--force",
            "--sign",
            "-",
            "--entitlements",
            "/build/entitlements.native.plist",
            "/dist/Claudius Native.app",
        ]]
    );

    assert_eq!(
        plan.verify_command.argv_lossy(),
        vec![
            "codesign",
            "--verify",
            "--deep",
            "--strict",
            "--verbose=2",
            "/dist/Claudius Native.app",
        ]
    );
}

#[test]
fn golden_adhoc_resign_claude_inside_out() {
    let mut cfg = SignConfig::new(
        "/dist/Claudius Native.app",
        SigningIdentity::AdHoc,
        "/build/entitlements.native.plist",
    );
    cfg.cli_entitlements = Some("/build/entitlements.cli.plist".into());
    cfg.claude_helper = Some("/dist/Claudius Native.app/Contents/Helpers/claude".into());
    cfg.claude_policy = ClaudeSigningPolicy::Resign;

    let plan = build_sign_plan(&cfg).expect("build ad-hoc resign plan");

    assert_eq!(
        plan.all_argv_lossy(),
        vec![
            vec![
                "codesign",
                "--force",
                "--sign",
                "-",
                "--entitlements",
                "/build/entitlements.cli.plist",
                "/dist/Claudius Native.app/Contents/Helpers/claude",
            ],
            vec![
                "codesign",
                "--force",
                "--sign",
                "-",
                "--entitlements",
                "/build/entitlements.native.plist",
                "/dist/Claudius Native.app",
            ],
        ]
    );
}

#[test]
fn golden_developer_id_keep_upstream_claude_signature() {
    let identity = SigningIdentity::DeveloperId(
        "Developer ID Application: Claudius Network (TEAM1234)".into(),
    );
    let mut cfg = SignConfig::new(
        "/dist/Claudius Native.app",
        identity,
        "/build/entitlements.native.plist",
    );
    cfg.claude_helper = Some("/dist/Claudius Native.app/Contents/Helpers/claude".into());
    cfg.claude_policy = ClaudeSigningPolicy::KeepUpstream;

    let plan = build_sign_plan(&cfg).expect("build developer id plan");

    assert_eq!(
        plan.all_argv_lossy(),
        vec![vec![
            "codesign",
            "--force",
            "--sign",
            "Developer ID Application: Claudius Network (TEAM1234)",
            "--options",
            "runtime",
            "--timestamp",
            "--entitlements",
            "/build/entitlements.native.plist",
            "/dist/Claudius Native.app",
        ]]
    );
}

#[test]
fn golden_developer_id_resign_claude_inside_out() {
    let identity = SigningIdentity::DeveloperId(
        "Developer ID Application: Claudius Network (TEAM1234)".into(),
    );
    let mut cfg = SignConfig::new(
        "/dist/Claudius Native.app",
        identity,
        "/build/entitlements.native.plist",
    );
    cfg.cli_entitlements = Some("/build/entitlements.cli.plist".into());
    cfg.claude_helper = Some("/dist/Claudius Native.app/Contents/Helpers/claude".into());
    cfg.claude_policy = ClaudeSigningPolicy::Resign;

    let plan = build_sign_plan(&cfg).expect("build developer id resign plan");

    assert_eq!(
        plan.all_argv_lossy(),
        vec![
            vec![
                "codesign",
                "--force",
                "--sign",
                "Developer ID Application: Claudius Network (TEAM1234)",
                "--options",
                "runtime",
                "--timestamp",
                "--entitlements",
                "/build/entitlements.cli.plist",
                "/dist/Claudius Native.app/Contents/Helpers/claude",
            ],
            vec![
                "codesign",
                "--force",
                "--sign",
                "Developer ID Application: Claudius Network (TEAM1234)",
                "--options",
                "runtime",
                "--timestamp",
                "--entitlements",
                "/build/entitlements.native.plist",
                "/dist/Claudius Native.app",
            ],
        ]
    );
}

#[test]
fn inside_out_orders_deepest_helpers_first_and_app_last() {
    let mut cfg = SignConfig::new(
        "/dist/Claudius Native.app",
        SigningIdentity::AdHoc,
        "/build/entitlements.native.plist",
    );
    cfg.cli_entitlements = Some("/build/entitlements.cli.plist".into());
    cfg.claude_helper = Some("/dist/Claudius Native.app/Contents/Helpers/claude".into());
    cfg.claude_policy = ClaudeSigningPolicy::Resign;
    cfg.extra_helpers = vec![
        HelperTarget::new(
            "/dist/Claudius Native.app/Contents/Helpers/zeta",
            None,
            "helper:zeta",
        ),
        HelperTarget::new(
            "/dist/Claudius Native.app/Contents/Helpers/nested/deep-helper",
            None,
            "helper:deep",
        ),
        HelperTarget::new(
            "/dist/Claudius Native.app/Contents/Helpers/alpha",
            None,
            "helper:alpha",
        ),
    ];

    let plan = build_sign_plan(&cfg).expect("build nested plan");
    let targets: Vec<String> = plan
        .commands
        .iter()
        .map(|c| c.target.to_string_lossy().into_owned())
        .collect();

    assert_eq!(
        targets,
        vec![
            "/dist/Claudius Native.app/Contents/Helpers/nested/deep-helper",
            "/dist/Claudius Native.app/Contents/Helpers/alpha",
            "/dist/Claudius Native.app/Contents/Helpers/claude",
            "/dist/Claudius Native.app/Contents/Helpers/zeta",
            "/dist/Claudius Native.app",
        ]
    );
    // Signing never passes --deep; only verify does.
    for cmd in &plan.commands {
        assert!(
            !cmd.args_lossy().iter().any(|a| a == "--deep"),
            "signing command must not pass --deep: {:?}",
            cmd.argv_lossy()
        );
    }
}

#[test]
fn validation_rejects_missing_cli_entitlements_and_duplicate_targets() {
    // Resign claude without cli_entitlements fails.
    let mut cfg = SignConfig::new(
        "/dist/Claudius Native.app",
        SigningIdentity::AdHoc,
        "/build/entitlements.native.plist",
    );
    cfg.claude_helper = Some("/dist/Claudius Native.app/Contents/Helpers/claude".into());
    cfg.claude_policy = ClaudeSigningPolicy::Resign;
    let err = build_sign_plan(&cfg).unwrap_err();
    assert!(
        err.to_string().contains("cli_entitlements"),
        "unexpected error: {err:#}"
    );

    // Duplicate helper fails.
    let mut cfg = SignConfig::new(
        "/dist/Claudius Native.app",
        SigningIdentity::AdHoc,
        "/build/entitlements.native.plist",
    );
    cfg.extra_helpers.push(HelperTarget::new(
        "/dist/Claudius Native.app/Contents/Helpers/foo",
        None,
        "helper:foo-1",
    ));
    cfg.extra_helpers.push(HelperTarget::new(
        "/dist/Claudius Native.app/Contents/Helpers/foo",
        None,
        "helper:foo-2",
    ));
    let err = build_sign_plan(&cfg).unwrap_err();
    assert!(
        err.to_string().contains("duplicate signing target"),
        "unexpected error: {err:#}"
    );

    // Empty bundle_dir fails.
    let bad = SignConfig::new(
        "",
        SigningIdentity::AdHoc,
        "/build/entitlements.native.plist",
    );
    assert!(build_sign_plan(&bad).is_err());

    // Empty native_entitlements fails.
    let bad = SignConfig::new("/dist/App.app", SigningIdentity::AdHoc, "");
    assert!(build_sign_plan(&bad).is_err());
}

#[test]
fn entitlements_plists_are_valid_xml_and_have_exact_keys() {
    let tmp = TempDir::new().unwrap();
    let (native_path, cli_path) =
        write_entitlements_plists(tmp.path()).expect("write entitlements plists");

    assert_eq!(
        fs::read_to_string(&native_path).unwrap(),
        entitlements_native_plist()
    );
    assert_eq!(
        fs::read_to_string(&cli_path).unwrap(),
        entitlements_cli_plist()
    );

    #[cfg(target_os = "macos")]
    {
        assert_plutil_lint(&native_path);
        assert_plutil_lint(&cli_path);

        let native_json = parse_plist_via_plutil(&native_path);
        assert_eq!(
            native_json,
            serde_json::json!({
                "com.apple.security.device.audio-input": true
            })
        );

        let cli_json = parse_plist_via_plutil(&cli_path);
        assert_eq!(
            cli_json,
            serde_json::json!({
                "com.apple.security.cs.allow-jit": true,
                "com.apple.security.cs.allow-unsigned-executable-memory": true
            })
        );
    }
}

#[cfg_attr(windows, ignore = "macOS tool arguments, with Unix paths")]
#[test]
fn from_bundle_output_and_discover_helpers_build_expected_plan() {
    let tmp = TempDir::new().unwrap();
    let inputs = tmp.path().join("inputs");
    let out_dir = tmp.path().join("dist");
    let ent_dir = tmp.path().join("entitlements");
    fs::create_dir_all(&inputs).unwrap();

    let app_bin = inputs.join("claudius-app");
    let claude_bin = inputs.join("claude");
    fs::write(&app_bin, b"#!/bin/sh\necho app\n").unwrap();
    fs::write(&claude_bin, b"#!/bin/sh\necho claude\n").unwrap();

    let mut bundle_cfg = BundleConfig::new(&out_dir, &app_bin, "0.3.327");
    bundle_cfg.claude_bin = Some(claude_bin);
    let out = assemble(&bundle_cfg).expect("assemble bundle");

    let (native_ent, cli_ent) = write_entitlements_plists(&ent_dir).unwrap();

    // 1. From BundleOutput directly (Resign mode)
    let mut sign_cfg = SignConfig::from_bundle_output(&out, SigningIdentity::AdHoc, &native_ent);
    sign_cfg.cli_entitlements = Some(cli_ent.clone());
    sign_cfg.claude_policy = ClaudeSigningPolicy::Resign;
    let plan_from_output = build_sign_plan(&sign_cfg).unwrap();
    assert_eq!(plan_from_output.commands.len(), 2);
    assert_eq!(plan_from_output.commands[0].label, "helper:claude");
    assert_eq!(plan_from_output.commands[1].label, "app");

    // 2. Discovered from disk produces the identical plan
    let mut discovered_cfg = SignConfig::new(&out.bundle_dir, SigningIdentity::AdHoc, &native_ent);
    discovered_cfg.cli_entitlements = Some(cli_ent);
    discovered_cfg.claude_policy = ClaudeSigningPolicy::Resign;
    discovered_cfg.discover_helpers().unwrap();
    let plan_discovered = build_sign_plan(&discovered_cfg).unwrap();
    assert_eq!(plan_discovered, plan_from_output);
}

#[test]
fn cli_sign_dry_run_and_entitlements_subcommand_do_not_invoke_codesign() {
    let bin = env!("CARGO_BIN_EXE_claudius-bundle");
    let tmp = TempDir::new().unwrap();
    let ent_dir = tmp.path().join("ent");

    // `entitlements native` outputs exact template
    let out = Command::new(bin)
        .args(["entitlements", "native"])
        .output()
        .expect("run entitlements native");
    assert!(out.status.success());
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        entitlements_native_plist()
    );

    // `sign --dry-run --verify` prints commands without executing codesign
    let out = Command::new(bin)
        .env_remove(ENV_APPLE_DEVELOPER_ID)
        .env_remove(ENV_CSC_NAME)
        .args([
            "sign",
            "/nonexistent/Claudius Native.app",
            "--write-entitlements-dir",
            ent_dir.to_str().unwrap(),
            "--dry-run",
            "--verify",
        ])
        .output()
        .expect("run sign --dry-run");
    assert!(
        out.status.success(),
        "sign --dry-run failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8(out.stdout).unwrap();
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(
        lines.len(),
        2,
        "expected sign + verify lines, got: {stdout}"
    );
    assert!(lines[0].starts_with("codesign --force --sign - --entitlements "));
    assert!(lines[0].ends_with("'/nonexistent/Claudius Native.app'"));
    assert_eq!(
        lines[1],
        "codesign --verify --deep --strict --verbose=2 '/nonexistent/Claudius Native.app'"
    );

    // Developer ID from APPLE_DEVELOPER_ID env
    let out = Command::new(bin)
        .env(
            ENV_APPLE_DEVELOPER_ID,
            "Developer ID Application: Claudius Network (TEAM1234)",
        )
        .env_remove(ENV_CSC_NAME)
        .args([
            "sign",
            "/nonexistent/Claudius Native.app",
            "--native-entitlements",
            "/build/entitlements.native.plist",
            "--dry-run",
        ])
        .output()
        .expect("run sign --dry-run dev id");
    assert!(out.status.success());
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert_eq!(
        stdout.trim(),
        "codesign --force --sign 'Developer ID Application: Claudius Network (TEAM1234)' --options runtime --timestamp --entitlements /build/entitlements.native.plist '/nonexistent/Claudius Native.app'"
    );
}
