//! Two things built into the binary from the repo's tree:
//!
//! **The release notes (U14e3).** `public/release-notes.json`, which
//! `scripts/release-notes.mjs` writes (gitignored) whenever Next builds or
//! its dev server starts, is built into every build that finds it, so an
//! engine with no static UI and no Next behind it (the native app's
//! in-process engine, `--no-next --no-ui`) still answers
//! `/release-notes.json` (see `static_ui::bundled_release_notes`). A tree
//! without the file (a fresh clone, CI) builds without it, and the route
//! keeps its 404. This script:
//! - sets the `claudius_release_notes` cfg and hands the file's absolute
//!   path to `include_bytes!` as `CLAUDIUS_RELEASE_NOTES_FILE`, with its
//!   mtime (seconds) as `CLAUDIUS_RELEASE_NOTES_MTIME` for `Last-Modified`;
//! - reruns, and so re-embeds, when the file changes or goes away; while it
//!   is missing, when `public/` changes (a missing path would rerun this
//!   script, and rebuild the crate, on every build). A tree with no
//!   `public/` at all (a checkout always has one: it holds tracked files)
//!   watches nothing, so a `public/` made later needs a `touch build.rs`.
//!
//! **The `embed-ui` feature's folder (N05).** Without the feature this part
//! does nothing, so the default build needs no UI on disk.
//!
//! With it, rust-embed builds the static UI (Next's `output: "export"`, N04)
//! into the binary from `CLAUDIUS_UI_EMBED_DIR` (absolute, or relative to
//! this crate), else the repo's `out/` (Next's default export folder). This
//! script:
//! - resolves that folder and hands it to `static_ui`'s `#[folder]` as
//!   `CLAUDIUS_UI_EMBED_FOLDER`;
//! - fails the build, with the fix, when the folder has no export in it
//!   (rust-embed alone fails on a missing folder only, and would embed an
//!   empty or half-written one);
//! - reruns, and so re-embeds, when the variable or anything in the folder
//!   changes. rust-embed's `include_bytes!` tracks the files it embedded,
//!   but not a file added since, and a rebuilt export renames its chunks.

use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    release_notes(&manifest);
    if std::env::var_os("CARGO_FEATURE_EMBED_UI").is_none() {
        return;
    }
    println!("cargo:rerun-if-env-changed=CLAUDIUS_UI_EMBED_DIR");
    let dir = match std::env::var_os("CLAUDIUS_UI_EMBED_DIR").filter(|v| !v.is_empty()) {
        Some(v) => manifest.join(v),
        None => manifest.join("../../../out"),
    };
    let dir = dir.canonicalize().unwrap_or(dir);
    if !dir.join("404.html").is_file() {
        panic!(
            "the `embed-ui` feature embeds the static UI, but {} has no export in it \
             (no 404.html). Build it first (N04: `output: \"export\"` writes `out/`), \
             or point CLAUDIUS_UI_EMBED_DIR at one.",
            dir.display()
        );
    }
    let dir = dir.to_str().expect("a UTF-8 folder path");
    println!("cargo:rerun-if-changed={dir}");
    println!("cargo:rustc-env=CLAUDIUS_UI_EMBED_FOLDER={dir}");
}

/// The repo's `public/release-notes.json`, when there is one (see the
/// module doc).
fn release_notes(manifest: &Path) {
    println!("cargo:rustc-check-cfg=cfg(claudius_release_notes)");
    let public = manifest.join("../../../public");
    let public = public.canonicalize().unwrap_or(public);
    let file = public.join("release-notes.json");
    let found = std::fs::metadata(&file)
        .ok()
        .filter(|m| m.is_file())
        .zip(file.to_str());
    let Some((meta, path)) = found else {
        if let Some(dir) = public.to_str().filter(|_| public.is_dir()) {
            println!("cargo:rerun-if-changed={dir}");
        }
        return;
    };
    println!("cargo:rerun-if-changed={path}");
    println!("cargo:rustc-cfg=claudius_release_notes");
    println!("cargo:rustc-env=CLAUDIUS_RELEASE_NOTES_FILE={path}");
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(String::new(), |d| d.as_secs().to_string());
    println!("cargo:rustc-env=CLAUDIUS_RELEASE_NOTES_MTIME={mtime}");
}
