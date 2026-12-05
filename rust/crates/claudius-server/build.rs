//! The `embed-ui` feature's folder (N05). Without the feature this does
//! nothing, so the default build needs no UI on disk.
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

use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var_os("CARGO_FEATURE_EMBED_UI").is_none() {
        return;
    }
    println!("cargo:rerun-if-env-changed=CLAUDIUS_UI_EMBED_DIR");
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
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
