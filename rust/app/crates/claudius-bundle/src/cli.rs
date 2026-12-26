//! CLI argument parsing and entry point for `claudius-bundle`.

use std::ffi::OsString;
use std::fs;
use std::path::PathBuf;

use anyhow::{Context, bail};

use crate::archive::{ArchiveConfig, DEFAULT_ARCHIVE_PREFIX, MacArch, build_ditto_command};
use crate::bundle::{BundleConfig, assemble};
use crate::manifest::UpdateManifest;
use crate::plist::{
    DEFAULT_APP_NAME, DEFAULT_BUNDLE_ID, DEFAULT_CATEGORY, DEFAULT_COPYRIGHT,
    DEFAULT_MIN_SYSTEM_VERSION, read_package_metadata,
};
use crate::sign::{
    ClaudeSigningPolicy, EntitlementsKind, HelperTarget, SignConfig, SigningIdentity,
    build_sign_plan, write_entitlements_plists,
};
use crate::update_signature::{
    SIGNING_KEY_ENV, public_key_base64, sign_update, signing_key_from_env,
};

pub const USAGE: &str = "\
Usage: claudius-bundle --app-bin <PATH> --out-dir <DIR> (--version <VER> | --package-json <PATH>) [OPTIONS]
       claudius-bundle sign <BUNDLE.app> [SIGN OPTIONS]
       claudius-bundle entitlements (native | cli) [--out <PATH>]
       claudius-bundle archive <BUNDLE.app> --out-dir <DIR> (--version <VER> | --package-json <PATH>) [ARCHIVE OPTIONS]
       claudius-bundle manifest <ARCHIVE.zip> (--version <VER> | --package-json <PATH>) [--out <PATH>] [MANIFEST OPTIONS]
       claudius-bundle sign-update <ARCHIVE.zip> --manifest <PATH> [--url <FILENAME>] [--key-env <NAME>]
       claudius-bundle update-public-key [--key-env <NAME>]

Assemble required:
  --app-bin <PATH>             Built claudius-app executable
  --out-dir <DIR>              Directory where <Name>.app will be written
  --version <VER>              CFBundleShortVersionString (or use --package-json)

Assemble optional:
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

Sign options (subcommand `sign <BUNDLE.app>`):
  --identity <ID>              Signing identity (\"-\" for ad-hoc, or Developer ID;
                               defaults to $APPLE_DEVELOPER_ID, then $CSC_NAME, else \"-\")
  --native-entitlements <PATH> Path to entitlements.native.plist
  --cli-entitlements <PATH>    Path to entitlements.cli.plist (needed with --resign-claude)
  --write-entitlements-dir <D> Write built-in entitlements plists into <D> and use them
  --resign-claude              Re-sign Contents/Helpers/claude with cli entitlements
  --keep-claude-signature      Keep Anthropic's upstream signature on claude (default)
  --claude-helper <PATH>       Explicit path to claude helper (default: discover in bundle)
  --helper <PATH>              Additional nested helper binary to sign first (repeatable)
  --verify                     Run `codesign --verify --deep --strict --verbose=2` after signing
  --dry-run                    Print planned codesign commands without executing them

Archive options (subcommand `archive <BUNDLE.app>`):
  --out-dir <DIR>              Directory where Claudius-Native-<ver>-mac-<arch>.zip is written
  --version <VER>              Release version (or use --package-json)
  --package-json <PATH>        Read version from package.json
  --arch <ARCH>                Target arch: arm64 or x64 (default: host arch)
  --prefix <NAME>              Archive filename prefix (default: \"Claudius-Native\")
  --manifest <PATH>            Also write single-arch YAML manifest to <PATH>
  --release-date <ISO8601>     Manifest releaseDate (default: current UTC time)
  --overwrite, -f              Replace an existing zip archive
  --dry-run                    Print planned ditto command without executing it

Manifest options (subcommand `manifest <ARCHIVE.zip>`):
  --version <VER>              Release version (or use --package-json)
  --package-json <PATH>        Read version from package.json
  --out <PATH>                 Write YAML manifest to <PATH> (default: stdout)
  --url <FILENAME>             Override asset url/path field (default: basename of archive)
  --release-date <ISO8601>     Manifest releaseDate (default: current UTC time)

Update signature (subcommand `sign-update <ARCHIVE.zip>`, U19g):
  --manifest <PATH>            Single-arch manifest written by `archive --manifest` or
                               `manifest --out`; its entry for the zip gets `signature`
  --url <FILENAME>             The entry's url (default: basename of archive)
  --key-env <NAME>             Variable holding the base64 PKCS#8 Ed25519 private key
                               (default: CLAUDIUS_UPDATE_SIGNING_KEY)

Public key (subcommand `update-public-key`): prints the base64 public key of the
signing key (--key-env as above), the value to build claudius-app with as
CLAUDIUS_UPDATE_PUBKEY.

General:
  --help, -h                   Print this help message
";

/// Parsed configuration for `claudius-bundle sign`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignCliConfig {
    pub bundle_dir: PathBuf,
    pub identity: SigningIdentity,
    pub native_entitlements: Option<PathBuf>,
    pub cli_entitlements: Option<PathBuf>,
    pub write_entitlements_dir: Option<PathBuf>,
    pub claude_policy: ClaudeSigningPolicy,
    pub claude_helper: Option<PathBuf>,
    pub extra_helpers: Vec<PathBuf>,
    pub verify: bool,
    pub dry_run: bool,
}

/// Parsed configuration for `claudius-bundle archive`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArchiveCliConfig {
    pub archive: ArchiveConfig,
    pub manifest_out: Option<PathBuf>,
    pub release_date: Option<String>,
    pub dry_run: bool,
}

/// Parsed configuration for `claudius-bundle manifest`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManifestCliConfig {
    pub archive_path: PathBuf,
    pub version: String,
    pub url: Option<String>,
    pub release_date: Option<String>,
    pub out: Option<PathBuf>,
}

/// Parsed configuration for `claudius-bundle sign-update` (U19g).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignUpdateCliConfig {
    pub archive_path: PathBuf,
    pub manifest: PathBuf,
    pub url: Option<String>,
    pub key_env: String,
}

/// Parsed CLI command.
#[derive(Clone, Debug)]
pub enum CliAction {
    Help,
    Assemble(Box<BundleConfig>),
    Sign(Box<SignCliConfig>),
    Entitlements {
        kind: EntitlementsKind,
        out: Option<PathBuf>,
    },
    Archive(Box<ArchiveCliConfig>),
    Manifest(Box<ManifestCliConfig>),
    SignUpdate(Box<SignUpdateCliConfig>),
    UpdatePublicKey {
        key_env: String,
    },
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
    parse_args_with_env(args, |k| std::env::var(k).ok())
}

/// Parses CLI arguments with an injectable environment lookup (for deterministic
/// unit tests).
pub fn parse_args_with_env<I, S, F>(args: I, env_get: F) -> anyhow::Result<CliAction>
where
    I: IntoIterator<Item = S>,
    S: Into<OsString>,
    F: Fn(&str) -> Option<String>,
{
    let mut iter = args.into_iter().map(Into::into).peekable();
    let _program = iter.next();

    if let Some(first) = iter.peek().and_then(|s| s.to_str()) {
        match first {
            "sign" => {
                iter.next();
                return parse_sign_args(&mut iter, env_get);
            }
            "entitlements" => {
                iter.next();
                return parse_entitlements_args(&mut iter);
            }
            "archive" => {
                iter.next();
                return parse_archive_args(&mut iter);
            }
            "manifest" => {
                iter.next();
                return parse_manifest_args(&mut iter);
            }
            "sign-update" => {
                iter.next();
                return parse_sign_update_args(&mut iter);
            }
            "update-public-key" => {
                iter.next();
                return parse_update_public_key_args(&mut iter);
            }
            _ => {}
        }
    }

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

fn parse_sign_args<F>(
    iter: &mut impl Iterator<Item = OsString>,
    env_get: F,
) -> anyhow::Result<CliAction>
where
    F: Fn(&str) -> Option<String>,
{
    let mut bundle_dir: Option<PathBuf> = None;
    let mut explicit_identity: Option<String> = None;
    let mut native_entitlements: Option<PathBuf> = None;
    let mut cli_entitlements: Option<PathBuf> = None;
    let mut write_entitlements_dir: Option<PathBuf> = None;
    let mut claude_policy = ClaudeSigningPolicy::KeepUpstream;
    let mut claude_helper: Option<PathBuf> = None;
    let mut extra_helpers: Vec<PathBuf> = Vec::new();
    let mut verify = false;
    let mut dry_run = false;

    while let Some(arg) = iter.next() {
        let Some(flag) = arg.to_str() else {
            if bundle_dir.is_none() {
                bundle_dir = Some(PathBuf::from(arg));
                continue;
            }
            bail!("non-UTF-8 argument: {arg:?}");
        };
        match flag {
            "-h" | "--help" => return Ok(CliAction::Help),
            "--identity" => explicit_identity = Some(next_string(iter, flag)?),
            "--native-entitlements" => {
                native_entitlements = Some(PathBuf::from(next_value(iter, flag)?))
            }
            "--cli-entitlements" => cli_entitlements = Some(PathBuf::from(next_value(iter, flag)?)),
            "--write-entitlements-dir" => {
                write_entitlements_dir = Some(PathBuf::from(next_value(iter, flag)?))
            }
            "--resign-claude" => claude_policy = ClaudeSigningPolicy::Resign,
            "--keep-claude-signature" => claude_policy = ClaudeSigningPolicy::KeepUpstream,
            "--claude-helper" => claude_helper = Some(PathBuf::from(next_value(iter, flag)?)),
            "--helper" => extra_helpers.push(PathBuf::from(next_value(iter, flag)?)),
            "--verify" => verify = true,
            "--dry-run" => dry_run = true,
            other if other.starts_with('-') => {
                bail!("unknown sign argument: {other}\n\n{USAGE}")
            }
            _ => {
                if bundle_dir.is_some() {
                    bail!("unexpected extra positional argument for sign: {flag}\n\n{USAGE}");
                }
                bundle_dir = Some(PathBuf::from(arg));
            }
        }
    }

    let bundle_dir = bundle_dir
        .ok_or_else(|| anyhow::anyhow!("sign requires a <BUNDLE.app> path\n\n{USAGE}"))?;
    let identity = SigningIdentity::resolve_with_env(explicit_identity.as_deref(), env_get)?;

    if native_entitlements.is_none() && write_entitlements_dir.is_none() {
        bail!(
            "sign requires --native-entitlements <PATH> or --write-entitlements-dir <DIR>\n\n{USAGE}"
        );
    }

    Ok(CliAction::Sign(Box::new(SignCliConfig {
        bundle_dir,
        identity,
        native_entitlements,
        cli_entitlements,
        write_entitlements_dir,
        claude_policy,
        claude_helper,
        extra_helpers,
        verify,
        dry_run,
    })))
}

fn parse_entitlements_args(iter: &mut impl Iterator<Item = OsString>) -> anyhow::Result<CliAction> {
    let mut kind: Option<EntitlementsKind> = None;
    let mut out: Option<PathBuf> = None;

    while let Some(arg) = iter.next() {
        let flag = arg
            .to_str()
            .ok_or_else(|| anyhow::anyhow!("non-UTF-8 argument: {arg:?}"))?;
        match flag {
            "-h" | "--help" => return Ok(CliAction::Help),
            "native" | "--native" => kind = Some(EntitlementsKind::Native),
            "cli" | "--cli" => kind = Some(EntitlementsKind::Cli),
            "--out" => out = Some(PathBuf::from(next_value(iter, flag)?)),
            other => bail!("unknown entitlements argument: {other}\n\n{USAGE}"),
        }
    }

    let kind =
        kind.ok_or_else(|| anyhow::anyhow!("entitlements requires `native` or `cli`\n\n{USAGE}"))?;
    Ok(CliAction::Entitlements { kind, out })
}

fn parse_archive_args(iter: &mut impl Iterator<Item = OsString>) -> anyhow::Result<CliAction> {
    let mut bundle_dir: Option<PathBuf> = None;
    let mut out_dir: Option<PathBuf> = None;
    let mut version: Option<String> = None;
    let mut package_json: Option<PathBuf> = None;
    let mut arch: Option<MacArch> = None;
    let mut prefix = DEFAULT_ARCHIVE_PREFIX.to_owned();
    let mut manifest_out: Option<PathBuf> = None;
    let mut release_date: Option<String> = None;
    let mut overwrite = false;
    let mut dry_run = false;

    while let Some(arg) = iter.next() {
        let Some(flag) = arg.to_str() else {
            if bundle_dir.is_none() {
                bundle_dir = Some(PathBuf::from(arg));
                continue;
            }
            bail!("non-UTF-8 argument: {arg:?}");
        };
        match flag {
            "-h" | "--help" => return Ok(CliAction::Help),
            "-f" | "--overwrite" => overwrite = true,
            "--dry-run" => dry_run = true,
            "--out-dir" => out_dir = Some(PathBuf::from(next_value(iter, flag)?)),
            "--version" => version = Some(next_string(iter, flag)?),
            "--package-json" => package_json = Some(PathBuf::from(next_value(iter, flag)?)),
            "--arch" => arch = Some(MacArch::parse(&next_string(iter, flag)?)?),
            "--prefix" => prefix = next_string(iter, flag)?,
            "--manifest" => manifest_out = Some(PathBuf::from(next_value(iter, flag)?)),
            "--release-date" => release_date = Some(next_string(iter, flag)?),
            other if other.starts_with('-') => {
                bail!("unknown archive argument: {other}\n\n{USAGE}")
            }
            _ => {
                if bundle_dir.is_some() {
                    bail!("unexpected extra positional argument for archive: {flag}\n\n{USAGE}");
                }
                bundle_dir = Some(PathBuf::from(arg));
            }
        }
    }

    let bundle_dir = bundle_dir
        .ok_or_else(|| anyhow::anyhow!("archive requires a <BUNDLE.app> path\n\n{USAGE}"))?;
    let out_dir = out_dir.context("archive requires --out-dir <DIR>")?;
    let version = resolve_version(version, package_json.as_deref())?;
    let arch = match arch {
        Some(a) => a,
        None => MacArch::host()?,
    };

    let mut archive = ArchiveConfig::new(bundle_dir, out_dir, version, arch);
    archive.prefix = prefix;
    archive.overwrite = overwrite;

    Ok(CliAction::Archive(Box::new(ArchiveCliConfig {
        archive,
        manifest_out,
        release_date,
        dry_run,
    })))
}

fn parse_manifest_args(iter: &mut impl Iterator<Item = OsString>) -> anyhow::Result<CliAction> {
    let mut archive_path: Option<PathBuf> = None;
    let mut version: Option<String> = None;
    let mut package_json: Option<PathBuf> = None;
    let mut url: Option<String> = None;
    let mut release_date: Option<String> = None;
    let mut out: Option<PathBuf> = None;

    while let Some(arg) = iter.next() {
        let Some(flag) = arg.to_str() else {
            if archive_path.is_none() {
                archive_path = Some(PathBuf::from(arg));
                continue;
            }
            bail!("non-UTF-8 argument: {arg:?}");
        };
        match flag {
            "-h" | "--help" => return Ok(CliAction::Help),
            "--version" => version = Some(next_string(iter, flag)?),
            "--package-json" => package_json = Some(PathBuf::from(next_value(iter, flag)?)),
            "--url" => url = Some(next_string(iter, flag)?),
            "--release-date" => release_date = Some(next_string(iter, flag)?),
            "--out" => out = Some(PathBuf::from(next_value(iter, flag)?)),
            other if other.starts_with('-') => {
                bail!("unknown manifest argument: {other}\n\n{USAGE}")
            }
            _ => {
                if archive_path.is_some() {
                    bail!("unexpected extra positional argument for manifest: {flag}\n\n{USAGE}");
                }
                archive_path = Some(PathBuf::from(arg));
            }
        }
    }

    let archive_path = archive_path
        .ok_or_else(|| anyhow::anyhow!("manifest requires an <ARCHIVE.zip> path\n\n{USAGE}"))?;
    let version = resolve_version(version, package_json.as_deref())?;

    Ok(CliAction::Manifest(Box::new(ManifestCliConfig {
        archive_path,
        version,
        url,
        release_date,
        out,
    })))
}

fn parse_sign_update_args(iter: &mut impl Iterator<Item = OsString>) -> anyhow::Result<CliAction> {
    let mut archive_path: Option<PathBuf> = None;
    let mut manifest: Option<PathBuf> = None;
    let mut url: Option<String> = None;
    let mut key_env = SIGNING_KEY_ENV.to_owned();

    while let Some(arg) = iter.next() {
        let Some(flag) = arg.to_str() else {
            if archive_path.is_none() {
                archive_path = Some(PathBuf::from(arg));
                continue;
            }
            bail!("non-UTF-8 argument: {arg:?}");
        };
        match flag {
            "-h" | "--help" => return Ok(CliAction::Help),
            "--manifest" => manifest = Some(PathBuf::from(next_value(iter, flag)?)),
            "--url" => url = Some(next_string(iter, flag)?),
            "--key-env" => key_env = next_string(iter, flag)?,
            other if other.starts_with('-') => {
                bail!("unknown sign-update argument: {other}\n\n{USAGE}")
            }
            _ => {
                if archive_path.is_some() {
                    bail!(
                        "unexpected extra positional argument for sign-update: {flag}\n\n{USAGE}"
                    );
                }
                archive_path = Some(PathBuf::from(arg));
            }
        }
    }

    let archive_path = archive_path
        .ok_or_else(|| anyhow::anyhow!("sign-update requires an <ARCHIVE.zip> path\n\n{USAGE}"))?;
    let manifest = manifest.context("sign-update requires --manifest <PATH>")?;
    Ok(CliAction::SignUpdate(Box::new(SignUpdateCliConfig {
        archive_path,
        manifest,
        url,
        key_env,
    })))
}

fn parse_update_public_key_args(
    iter: &mut impl Iterator<Item = OsString>,
) -> anyhow::Result<CliAction> {
    let mut key_env = SIGNING_KEY_ENV.to_owned();
    while let Some(arg) = iter.next() {
        let flag = arg
            .to_str()
            .ok_or_else(|| anyhow::anyhow!("non-UTF-8 argument: {arg:?}"))?;
        match flag {
            "-h" | "--help" => return Ok(CliAction::Help),
            "--key-env" => key_env = next_string(iter, flag)?,
            other => bail!("unknown update-public-key argument: {other}\n\n{USAGE}"),
        }
    }
    Ok(CliAction::UpdatePublicKey { key_env })
}

fn resolve_version(
    version: Option<String>,
    package_json: Option<&std::path::Path>,
) -> anyhow::Result<String> {
    if let Some(v) = version {
        return Ok(v);
    }
    if let Some(path) = package_json {
        return Ok(read_package_metadata(path)?.version);
    }
    bail!("--version or --package-json is required\n\n{USAGE}")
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
        CliAction::Sign(cli_cfg) => run_sign(&cli_cfg),
        CliAction::Entitlements { kind, out } => {
            if let Some(path) = out {
                if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
                    fs::create_dir_all(parent).with_context(|| {
                        format!("failed to create parent dir {}", parent.display())
                    })?;
                }
                fs::write(&path, kind.plist_xml())
                    .with_context(|| format!("failed to write {}", path.display()))?;
            } else {
                print!("{}", kind.plist_xml());
            }
            Ok(())
        }
        CliAction::Archive(cli_cfg) => run_archive(&cli_cfg),
        CliAction::Manifest(cli_cfg) => run_manifest(&cli_cfg),
        CliAction::SignUpdate(cli_cfg) => {
            sign_update(
                &cli_cfg.archive_path,
                &cli_cfg.manifest,
                cli_cfg.url.as_deref(),
                &cli_cfg.key_env,
                |k| std::env::var(k).ok(),
            )?;
            println!("{}", cli_cfg.manifest.display());
            Ok(())
        }
        CliAction::UpdatePublicKey { key_env } => {
            let pair = signing_key_from_env(&key_env, |k| std::env::var(k).ok())?;
            println!("{}", public_key_base64(&pair));
            Ok(())
        }
    }
}

fn run_archive(cli_cfg: &ArchiveCliConfig) -> anyhow::Result<()> {
    let cmd = build_ditto_command(&cli_cfg.archive)?;
    if cli_cfg.dry_run {
        println!("{}", cmd.shell_display());
        return Ok(());
    }
    let archive_path = cmd.execute(cli_cfg.archive.overwrite)?;
    println!("{}", archive_path.display());

    if let Some(manifest_path) = &cli_cfg.manifest_out {
        let manifest = UpdateManifest::from_archive_file(
            &cli_cfg.archive.version,
            &archive_path,
            None,
            cli_cfg.release_date.clone(),
        )?;
        manifest.write_to(manifest_path)?;
    }
    Ok(())
}

fn run_manifest(cli_cfg: &ManifestCliConfig) -> anyhow::Result<()> {
    let manifest = UpdateManifest::from_archive_file(
        &cli_cfg.version,
        &cli_cfg.archive_path,
        cli_cfg.url.clone(),
        cli_cfg.release_date.clone(),
    )?;
    if let Some(path) = &cli_cfg.out {
        manifest.write_to(path)?;
    } else {
        print!("{}", manifest.render_yaml()?);
    }
    Ok(())
}

fn run_sign(cli_cfg: &SignCliConfig) -> anyhow::Result<()> {
    let (native_ent, cli_ent) = if let Some(dir) = &cli_cfg.write_entitlements_dir {
        let (written_native, written_cli) = write_entitlements_plists(dir)?;
        (
            cli_cfg
                .native_entitlements
                .clone()
                .unwrap_or(written_native),
            cli_cfg.cli_entitlements.clone().or(Some(written_cli)),
        )
    } else {
        (
            cli_cfg
                .native_entitlements
                .clone()
                .context("--native-entitlements is required")?,
            cli_cfg.cli_entitlements.clone(),
        )
    };

    let mut cfg = SignConfig::new(&cli_cfg.bundle_dir, cli_cfg.identity.clone(), native_ent);
    cfg.cli_entitlements = cli_ent;
    cfg.claude_policy = cli_cfg.claude_policy;
    cfg.claude_helper = cli_cfg.claude_helper.clone();
    for path in &cli_cfg.extra_helpers {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "helper".to_owned());
        cfg.extra_helpers
            .push(HelperTarget::new(path, None, format!("helper:{name}")));
    }
    if cli_cfg.bundle_dir.is_dir() {
        cfg.discover_helpers()?;
    }

    let plan = build_sign_plan(&cfg)?;

    if cli_cfg.dry_run {
        for cmd in &plan.commands {
            println!("{}", cmd.shell_display());
        }
        if cli_cfg.verify {
            println!("{}", plan.verify_command.shell_display());
        }
        return Ok(());
    }

    plan.execute(cli_cfg.verify)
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

    #[test]
    fn parses_sign_subcommand_adhoc_and_developer_id() {
        let action = parse_args_with_env(
            [
                "claudius-bundle",
                "sign",
                "/tmp/Claudius Native.app",
                "--native-entitlements",
                "/tmp/entitlements.native.plist",
                "--dry-run",
                "--verify",
            ],
            |_| None,
        )
        .unwrap();

        let CliAction::Sign(cfg) = action else {
            panic!("expected Sign");
        };
        assert_eq!(cfg.bundle_dir, PathBuf::from("/tmp/Claudius Native.app"));
        assert_eq!(cfg.identity, SigningIdentity::AdHoc);
        assert_eq!(cfg.claude_policy, ClaudeSigningPolicy::KeepUpstream);
        assert!(cfg.dry_run);
        assert!(cfg.verify);

        let action = parse_args_with_env(
            [
                "claudius-bundle",
                "sign",
                "/tmp/Claudius Native.app",
                "--native-entitlements",
                "/tmp/entitlements.native.plist",
                "--cli-entitlements",
                "/tmp/entitlements.cli.plist",
                "--resign-claude",
            ],
            |k| {
                if k == "APPLE_DEVELOPER_ID" {
                    Some("Developer ID Application: Claudius Network (TEAM1234)".to_owned())
                } else {
                    None
                }
            },
        )
        .unwrap();

        let CliAction::Sign(cfg) = action else {
            panic!("expected Sign");
        };
        assert_eq!(
            cfg.identity,
            SigningIdentity::DeveloperId(
                "Developer ID Application: Claudius Network (TEAM1234)".to_owned()
            )
        );
        assert_eq!(cfg.claude_policy, ClaudeSigningPolicy::Resign);
        assert_eq!(
            cfg.cli_entitlements,
            Some(PathBuf::from("/tmp/entitlements.cli.plist"))
        );
    }

    #[test]
    fn parses_entitlements_subcommand() {
        let action = parse_args(["claudius-bundle", "entitlements", "native"]).unwrap();
        assert!(matches!(
            action,
            CliAction::Entitlements {
                kind: EntitlementsKind::Native,
                out: None
            }
        ));

        let action = parse_args([
            "claudius-bundle",
            "entitlements",
            "cli",
            "--out",
            "/tmp/entitlements.cli.plist",
        ])
        .unwrap();
        assert!(matches!(
            action,
            CliAction::Entitlements {
                kind: EntitlementsKind::Cli,
                out: Some(_)
            }
        ));
    }

    #[test]
    fn parses_archive_subcommand() {
        let action = parse_args([
            "claudius-bundle",
            "archive",
            "/tmp/Claudius Native.app",
            "--out-dir",
            "/tmp/release",
            "--version",
            "0.3.330",
            "--arch",
            "arm64",
            "--manifest",
            "/tmp/release/latest-native-mac.yml",
            "--release-date",
            "2026-12-07T04:00:00.000Z",
            "--overwrite",
            "--dry-run",
        ])
        .unwrap();

        let CliAction::Archive(cfg) = action else {
            panic!("expected Archive");
        };
        assert_eq!(
            cfg.archive.bundle_dir,
            PathBuf::from("/tmp/Claudius Native.app")
        );
        assert_eq!(cfg.archive.out_dir, PathBuf::from("/tmp/release"));
        assert_eq!(cfg.archive.version, "0.3.330");
        assert_eq!(cfg.archive.arch, MacArch::Arm64);
        assert_eq!(cfg.archive.prefix, DEFAULT_ARCHIVE_PREFIX);
        assert!(cfg.archive.overwrite);
        assert!(cfg.dry_run);
        assert_eq!(
            cfg.manifest_out,
            Some(PathBuf::from("/tmp/release/latest-native-mac.yml"))
        );
        assert_eq!(
            cfg.release_date.as_deref(),
            Some("2026-12-07T04:00:00.000Z")
        );
    }

    #[test]
    fn parses_sign_update_and_public_key_subcommands() {
        let action = parse_args([
            "claudius-bundle",
            "sign-update",
            "/tmp/release/Claudius-Native-0.3.330-mac-arm64.zip",
            "--manifest",
            "/tmp/release/latest-native-mac.yml",
        ])
        .unwrap();
        let CliAction::SignUpdate(cfg) = action else {
            panic!("expected SignUpdate");
        };
        assert_eq!(
            *cfg,
            SignUpdateCliConfig {
                archive_path: PathBuf::from("/tmp/release/Claudius-Native-0.3.330-mac-arm64.zip"),
                manifest: PathBuf::from("/tmp/release/latest-native-mac.yml"),
                url: None,
                key_env: SIGNING_KEY_ENV.to_owned(),
            }
        );
        let action = parse_args([
            "claudius-bundle",
            "sign-update",
            "/tmp/a.zip",
            "--manifest",
            "/tmp/m.yml",
            "--url",
            "b.zip",
            "--key-env",
            "MY_KEY",
        ])
        .unwrap();
        let CliAction::SignUpdate(cfg) = action else {
            panic!("expected SignUpdate");
        };
        assert_eq!(cfg.url.as_deref(), Some("b.zip"));
        assert_eq!(cfg.key_env, "MY_KEY");
        // The manifest is required, and so is the zip.
        assert!(parse_args(["claudius-bundle", "sign-update", "/tmp/a.zip"]).is_err());
        assert!(
            parse_args(["claudius-bundle", "sign-update", "--manifest", "/tmp/m.yml"]).is_err()
        );

        assert!(matches!(
            parse_args(["claudius-bundle", "update-public-key"]).unwrap(),
            CliAction::UpdatePublicKey { key_env } if key_env == SIGNING_KEY_ENV
        ));
        assert!(matches!(
            parse_args(["claudius-bundle", "update-public-key", "--key-env", "K"]).unwrap(),
            CliAction::UpdatePublicKey { key_env } if key_env == "K"
        ));
    }

    #[test]
    fn parses_manifest_subcommand() {
        let action = parse_args([
            "claudius-bundle",
            "manifest",
            "/tmp/release/Claudius-Native-0.3.330-mac-x64.zip",
            "--version",
            "0.3.330",
            "--out",
            "/tmp/release/latest-native-mac.yml",
            "--release-date",
            "2026-12-07T04:00:00.000Z",
        ])
        .unwrap();

        let CliAction::Manifest(cfg) = action else {
            panic!("expected Manifest");
        };
        assert_eq!(
            cfg.archive_path,
            PathBuf::from("/tmp/release/Claudius-Native-0.3.330-mac-x64.zip")
        );
        assert_eq!(cfg.version, "0.3.330");
        assert_eq!(cfg.url, None);
        assert_eq!(
            cfg.release_date.as_deref(),
            Some("2026-12-07T04:00:00.000Z")
        );
        assert_eq!(
            cfg.out,
            Some(PathBuf::from("/tmp/release/latest-native-mac.yml"))
        );
    }
}
