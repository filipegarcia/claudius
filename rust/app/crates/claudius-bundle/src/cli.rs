//! CLI argument parsing and entry point for `claudius-bundle`.

use std::ffi::OsString;
use std::path::PathBuf;

use anyhow::{Context, bail};

use crate::bundle::{BundleConfig, assemble};
use crate::plist::{
    DEFAULT_APP_NAME, DEFAULT_BUNDLE_ID, DEFAULT_CATEGORY, DEFAULT_COPYRIGHT,
    DEFAULT_MIN_SYSTEM_VERSION, read_package_metadata,
};

pub const USAGE: &str = "\
Usage: claudius-bundle --app-bin <PATH> --out-dir <DIR> (--version <VER> | --package-json <PATH>) [OPTIONS]

Required:
  --app-bin <PATH>             Built claudius-app executable
  --out-dir <DIR>              Directory where <Name>.app will be written
  --version <VER>              CFBundleShortVersionString (or use --package-json)

Optional:
  --package-json <PATH>        Read version (and author for copyright) from package.json
  --release-counter <N>        Appended to version for CFBundleVersion (<ver>.<N>)
  --claude-bin <PATH>          Target-arch SDK claude binary (-> Contents/Helpers/claude)
  --icon <PATH>                App icon .icns (-> Contents/Resources/<name>)
  --license <PATH>             License / notice file (-> Contents/Resources/, repeatable)
  --resource <PATH>            Extra resource file (-> Contents/Resources/, repeatable)
  --name <NAME>                App / bundle display name (default: \"Claudius Native\")
  --executable-name <NAME>     Contents/MacOS/<NAME> (default: same as --name)
  --bundle-id <ID>             CFBundleIdentifier (default: \"network.claudius.native\")
  --category <UTI>             LSApplicationCategoryType
  --min-system-version <VER>   LSMinimumSystemVersion (default: \"12.0\")
  --copyright <TEXT>           NSHumanReadableCopyright
  --overwrite, -f              Replace an existing <Name>.app
  --help, -h                   Print this help message
";

/// Parsed CLI command.
#[derive(Clone, Debug)]
pub enum CliAction {
    Help,
    Assemble(Box<BundleConfig>),
}

fn next_value(args: &mut impl Iterator<Item = OsString>, flag: &str) -> anyhow::Result<OsString> {
    args.next()
        .ok_or_else(|| anyhow::anyhow!("missing value for {flag}"))
}

fn next_string(args: &mut impl Iterator<Item = OsString>, flag: &str) -> anyhow::Result<String> {
    let raw = next_value(args, flag)?;
    raw.into_string()
        .map_err(|_| anyhow::anyhow!("non-UTF-8 value for {flag}"))
}

/// Parses CLI arguments (starting with argv[0], as `std::env::args_os()`).
pub fn parse_args<I, S>(args: I) -> anyhow::Result<CliAction>
where
    I: IntoIterator<Item = S>,
    S: Into<OsString>,
{
    let mut iter = args.into_iter().map(Into::into);
    let _program = iter.next();

    let mut app_bin: Option<PathBuf> = None;
    let mut out_dir: Option<PathBuf> = None;
    let mut claude_bin: Option<PathBuf> = None;
    let mut icon: Option<PathBuf> = None;
    let mut licenses: Vec<PathBuf> = Vec::new();
    let mut extra_resources: Vec<PathBuf> = Vec::new();
    let mut package_json: Option<PathBuf> = None;
    let mut version: Option<String> = None;
    let mut release_counter: Option<String> = None;
    let mut app_name = DEFAULT_APP_NAME.to_owned();
    let mut executable_name: Option<String> = None;
    let mut bundle_id = DEFAULT_BUNDLE_ID.to_owned();
    let mut category = DEFAULT_CATEGORY.to_owned();
    let mut min_system_version = DEFAULT_MIN_SYSTEM_VERSION.to_owned();
    let mut copyright: Option<String> = None;
    let mut overwrite = false;

    while let Some(arg) = iter.next() {
        let flag = arg
            .to_str()
            .ok_or_else(|| anyhow::anyhow!("non-UTF-8 argument: {arg:?}"))?;
        match flag {
            "-h" | "--help" => return Ok(CliAction::Help),
            "-f" | "--overwrite" => overwrite = true,
            "--app-bin" => app_bin = Some(PathBuf::from(next_value(&mut iter, flag)?)),
            "--out-dir" => out_dir = Some(PathBuf::from(next_value(&mut iter, flag)?)),
            "--claude-bin" => claude_bin = Some(PathBuf::from(next_value(&mut iter, flag)?)),
            "--icon" => icon = Some(PathBuf::from(next_value(&mut iter, flag)?)),
            "--license" => licenses.push(PathBuf::from(next_value(&mut iter, flag)?)),
            "--resource" => extra_resources.push(PathBuf::from(next_value(&mut iter, flag)?)),
            "--package-json" => package_json = Some(PathBuf::from(next_value(&mut iter, flag)?)),
            "--version" => version = Some(next_string(&mut iter, flag)?),
            "--release-counter" => release_counter = Some(next_string(&mut iter, flag)?),
            "--name" => app_name = next_string(&mut iter, flag)?,
            "--executable-name" => executable_name = Some(next_string(&mut iter, flag)?),
            "--bundle-id" => bundle_id = next_string(&mut iter, flag)?,
            "--category" => category = next_string(&mut iter, flag)?,
            "--min-system-version" => min_system_version = next_string(&mut iter, flag)?,
            "--copyright" => copyright = Some(next_string(&mut iter, flag)?),
            other => bail!("unknown argument: {other}\n\n{USAGE}"),
        }
    }

    let pkg = match &package_json {
        Some(path) => Some(read_package_metadata(path)?),
        None => None,
    };

    let version = version
        .or_else(|| pkg.as_ref().map(|m| m.version.clone()))
        .ok_or_else(|| anyhow::anyhow!("--version or --package-json is required\n\n{USAGE}"))?;

    let copyright = copyright.unwrap_or_else(|| {
        pkg.as_ref()
            .and_then(|m| m.author.as_deref())
            .map(|author| format!("Copyright (c) {author}"))
            .unwrap_or_else(|| DEFAULT_COPYRIGHT.to_owned())
    });

    let app_bin = app_bin.context("--app-bin is required")?;
    let out_dir = out_dir.context("--out-dir is required")?;

    let mut cfg = BundleConfig::new(out_dir, app_bin, version);
    cfg.app_name = app_name;
    cfg.executable_name = executable_name;
    cfg.bundle_id = bundle_id;
    cfg.release_counter = release_counter;
    cfg.claude_bin = claude_bin;
    cfg.icon = icon;
    cfg.licenses = licenses;
    cfg.extra_resources = extra_resources;
    cfg.category = category;
    cfg.min_system_version = min_system_version;
    cfg.copyright = copyright;
    cfg.overwrite = overwrite;

    Ok(CliAction::Assemble(Box::new(cfg)))
}

/// Executes the CLI with the given argv.
pub fn run<I, S>(args: I) -> anyhow::Result<()>
where
    I: IntoIterator<Item = S>,
    S: Into<OsString>,
{
    match parse_args(args)? {
        CliAction::Help => {
            print!("{USAGE}");
            Ok(())
        }
        CliAction::Assemble(cfg) => {
            let out = assemble(&cfg)?;
            println!("{}", out.bundle_dir.display());
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn help_flag_returns_help_action() {
        assert!(matches!(
            parse_args(["claudius-bundle", "--help"]).unwrap(),
            CliAction::Help
        ));
        assert!(matches!(
            parse_args(["claudius-bundle", "-h"]).unwrap(),
            CliAction::Help
        ));
    }

    #[test]
    fn missing_required_flags_fail() {
        assert!(parse_args(["claudius-bundle"]).is_err());
        assert!(parse_args(["claudius-bundle", "--app-bin", "/tmp/bin"]).is_err());
        assert!(
            parse_args([
                "claudius-bundle",
                "--app-bin",
                "/tmp/bin",
                "--out-dir",
                "/tmp/out"
            ])
            .is_err()
        );
    }

    #[test]
    fn unknown_flag_fails() {
        assert!(parse_args(["claudius-bundle", "--nope"]).is_err());
    }

    #[test]
    fn parses_all_flags() {
        let action = parse_args([
            "claudius-bundle",
            "--app-bin",
            "/tmp/claudius-app",
            "--out-dir",
            "/tmp/dist",
            "--version",
            "0.3.327",
            "--release-counter",
            "5",
            "--claude-bin",
            "/tmp/claude",
            "--icon",
            "/tmp/icon.icns",
            "--license",
            "/tmp/LICENSE",
            "--license",
            "/tmp/NOTICE",
            "--resource",
            "/tmp/release-notes.json",
            "--name",
            "Claudius",
            "--executable-name",
            "claudius-app",
            "--bundle-id",
            "network.claudius.desktop",
            "--min-system-version",
            "13.0",
            "--category",
            "public.app-category.utilities",
            "--copyright",
            "Copyright (c) Test",
            "--overwrite",
        ])
        .unwrap();

        let CliAction::Assemble(cfg) = action else {
            panic!("expected Assemble");
        };
        assert_eq!(cfg.app_bin, PathBuf::from("/tmp/claudius-app"));
        assert_eq!(cfg.out_dir, PathBuf::from("/tmp/dist"));
        assert_eq!(cfg.version, "0.3.327");
        assert_eq!(cfg.release_counter.as_deref(), Some("5"));
        assert_eq!(cfg.claude_bin, Some(PathBuf::from("/tmp/claude")));
        assert_eq!(cfg.icon, Some(PathBuf::from("/tmp/icon.icns")));
        assert_eq!(
            cfg.licenses,
            vec![PathBuf::from("/tmp/LICENSE"), PathBuf::from("/tmp/NOTICE")]
        );
        assert_eq!(
            cfg.extra_resources,
            vec![PathBuf::from("/tmp/release-notes.json")]
        );
        assert_eq!(cfg.app_name, "Claudius");
        assert_eq!(cfg.executable_name.as_deref(), Some("claudius-app"));
        assert_eq!(cfg.bundle_id, "network.claudius.desktop");
        assert_eq!(cfg.min_system_version, "13.0");
        assert_eq!(cfg.category, "public.app-category.utilities");
        assert_eq!(cfg.copyright, "Copyright (c) Test");
        assert!(cfg.overwrite);
    }
}
