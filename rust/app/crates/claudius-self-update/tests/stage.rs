//! The download and staging step (U19d) against a local fixture feed: no
//! network. The fixture serves a fake `.app` zipped with `ditto -c -k
//! --keepParent` in a temp dir, as the release job zips the real one.
//!
//! Each case asserts the statuses in the order updater.ts broadcasts them
//! (`startMacSelfReplace` / `downloadFile`, electron/ipc/updater.ts
//! L919-1012), as the TS's JSON, and that nothing is left behind but the
//! staged bundle on success, and nothing at all after a failure.
#![cfg(target_os = "macos")]

use std::collections::HashMap;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::Router;
use axum::extract::State;
use axum::http::{StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use claudius_self_update::signature::{BAD_SIGNATURE, MALFORMED_KEY, NO_SIGNATURE};
use claudius_self_update::stage::progress_percent;
use claudius_self_update::{
    FeedClient, ReleaseFile, StageFailure, StageOptions, Staged, Stager, UpdateKey, UpdateTarget,
    UpdaterStatus, sha512_base64,
};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const LABEL: &str = "0.3.330.1";
const TAG: &str = "v0.3.330.1";
const FILE: &str = "Claudius-Native-0.3.330-mac-arm64.zip";
const MANUAL: &str = r#"{"kind":"manual-download","version":"0.3.330.1","url":"https://github.com/filipegarcia/claudius/releases/latest"}"#;
const INSTALLING: &str = r#"{"kind":"installing","version":"0.3.330.1"}"#;
const DOWNLOADED: &str = r#"{"kind":"downloaded","version":"0.3.330.1"}"#;

fn downloading(percent: u32) -> String {
    format!(r#"{{"kind":"downloading","percent":{percent}}}"#)
}

fn download_path(file: &str) -> String {
    format!("/filipegarcia/claudius/releases/download/{TAG}/{file}")
}

// ---- the fake bundles and their zips -----------------------------------------

fn run(cmd: &mut Command) {
    let out = cmd.output().unwrap();
    assert!(out.status.success(), "{cmd:?}: {out:?}");
}

/// `<dir>/<name>`: an executable, a framework symlink and an extended
/// attribute, so the test sees ditto keep the first two and xattr clear the
/// third.
fn make_app(dir: &Path, name: &str) -> PathBuf {
    let app = dir.join(name);
    let macos = app.join("Contents/MacOS");
    std::fs::create_dir_all(&macos).unwrap();
    std::fs::write(
        app.join("Contents/Info.plist"),
        "<?xml version=\"1.0\"?><plist><dict/></plist>\n",
    )
    .unwrap();
    let exe = macos.join("Fake");
    std::fs::write(&exe, "#!/bin/sh\necho fake\n").unwrap();
    std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
    let versions = app.join("Contents/Frameworks/X.framework/Versions");
    std::fs::create_dir_all(versions.join("A")).unwrap();
    std::os::unix::fs::symlink("A", versions.join("Current")).unwrap();
    run(Command::new("/usr/bin/xattr")
        .args(["-w", "com.claudius.test", "1"])
        .arg(&exe));
    app
}

/// `ditto -c -k [--keepParent] <src> <out>`.
fn ditto_zip(src: &Path, out: &Path, keep_parent: bool) -> Vec<u8> {
    let mut cmd = Command::new("/usr/bin/ditto");
    cmd.args(["-c", "-k"]);
    if keep_parent {
        cmd.arg("--keepParent");
    }
    run(cmd.arg(src).arg(out));
    std::fs::read(out).unwrap()
}

/// The release zip: `Fake.app` at the top, as `ditto -c -k --keepParent`
/// makes it.
fn good_zip(dir: &Path) -> Vec<u8> {
    let src = dir.join("good-src");
    std::fs::create_dir_all(&src).unwrap();
    let app = make_app(&src, "Fake.app");
    ditto_zip(&app, &dir.join("good.zip"), true)
}

/// A zip of `apps` (bundles) and `files` (plain files, or directories
/// when the name ends in `/`) at the top.
fn zip_of(dir: &Path, tag: &str, apps: &[&str], files: &[&str]) -> Vec<u8> {
    let src = dir.join(format!("{tag}-src"));
    std::fs::create_dir_all(&src).unwrap();
    for sub in files.iter().filter_map(|f| f.strip_suffix('/')) {
        std::fs::create_dir_all(src.join(sub).join("Contents")).unwrap();
    }
    let files: Vec<&str> = files
        .iter()
        .copied()
        .filter(|f| !f.ends_with('/'))
        .collect();
    for app in apps {
        make_app(&src, app);
    }
    for file in &files {
        std::fs::write(src.join(file), "not a bundle\n").unwrap();
    }
    ditto_zip(&src, &dir.join(format!("{tag}.zip")), false)
}

fn has_test_xattr(path: &Path) -> bool {
    Command::new("/usr/bin/xattr")
        .args(["-p", "com.claudius.test"])
        .arg(path)
        .output()
        .unwrap()
        .status
        .success()
}

// ---- the fixture feeds ----------------------------------------------------------

#[derive(Clone)]
enum Reply {
    Bytes(Vec<u8>),
    Status(u16),
    Redirect(String),
}

#[derive(Default)]
struct Fixture {
    routes: HashMap<String, Reply>,
    seen: Mutex<Vec<String>>,
}

async fn answer(State(f): State<Arc<Fixture>>, uri: Uri) -> Response {
    f.seen.lock().unwrap().push(uri.path().to_string());
    match f.routes.get(uri.path()).cloned() {
        Some(Reply::Bytes(bytes)) => (StatusCode::OK, bytes).into_response(),
        Some(Reply::Status(code)) => StatusCode::from_u16(code).unwrap().into_response(),
        Some(Reply::Redirect(to)) => (StatusCode::FOUND, [(header::LOCATION, to)]).into_response(),
        None => (StatusCode::NOT_FOUND, "Not Found").into_response(),
    }
}

/// An axum feed on 127.0.0.1 answering `routes`.
async fn serve(routes: Vec<(String, Reply)>) -> (String, Arc<Fixture>) {
    let fixture = Arc::new(Fixture {
        routes: routes.into_iter().collect(),
        seen: Mutex::default(),
    });
    let app = Router::new()
        .fallback(answer)
        .with_state(Arc::clone(&fixture));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (base, fixture)
}

/// GitHub's shape: the release download redirects to the CDN, which serves
/// the bytes.
async fn serve_zip(file: &str, bytes: Vec<u8>) -> (String, Arc<Fixture>) {
    serve(vec![
        (download_path(file), Reply::Redirect(format!("/cdn/{file}"))),
        (format!("/cdn/{file}"), Reply::Bytes(bytes)),
    ])
    .await
}

/// A raw HTTP/1.1 server for what axum won't send: it answers every
/// request with `head` and then `parts`, `gap` apart (the first part goes
/// out with the head), then closes the connection.
async fn serve_raw(head: String, parts: Vec<Vec<u8>>, gap: Duration) -> (String, Arc<AtomicUsize>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let hits = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&hits);
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                return;
            };
            counter.fetch_add(1, Ordering::SeqCst);
            let head = head.clone();
            let parts = parts.clone();
            tokio::spawn(async move {
                let mut request = Vec::new();
                let mut buf = [0u8; 1024];
                while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                    match socket.read(&mut buf).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => request.extend_from_slice(&buf[..n]),
                    }
                }
                let mut first = head.into_bytes();
                let mut rest = parts.into_iter();
                if let Some(part) = rest.next() {
                    first.extend(part);
                }
                if socket.write_all(&first).await.is_err() {
                    return;
                }
                for part in rest {
                    tokio::time::sleep(gap).await;
                    if socket.write_all(&part).await.is_err() {
                        return;
                    }
                }
                let _ = socket.shutdown().await;
            });
        }
    });
    (base, hits)
}

fn head_with_length(length: usize) -> String {
    format!("HTTP/1.1 200 OK\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n")
}

/// The app's client, pointed at `base` through the dev gate.
fn client(base: &str) -> FeedClient {
    let base = base.to_string();
    FeedClient::from_env(move |name| match name {
        "CLAUDIUS_DEV" => Some("1".to_string()),
        "CLAUDIUS_DEV_UPDATE_FEED_BASE" => Some(base.clone()),
        _ => None,
    })
}

// ---- the stage under test ----------------------------------------------------------

/// A temp root holding the zips' sources, the staging dir (not created
/// yet) and the running bundle's path (never created).
struct World {
    tmp: TempDir,
    staging: String,
    bundle: String,
}

fn world() -> World {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().to_str().unwrap().to_string();
    World {
        staging: format!("{root}/staging"),
        bundle: format!("{root}/Running.app"),
        tmp,
    }
}

impl World {
    fn root(&self) -> &Path {
        self.tmp.path()
    }

    fn opts(&self) -> StageOptions<'_> {
        StageOptions {
            // Unsigned fixtures: sha512 only, whatever key the build has
            // (the signature cases set their own, U19g).
            update_key: UpdateKey::None,
            ..StageOptions::new(&self.staging, Some(&self.bundle))
        }
    }

    /// The staging dir's entries, sorted (none when it doesn't exist).
    fn staged_entries(&self) -> Vec<String> {
        entries(Path::new(&self.staging))
    }
}

fn entries(dir: &Path) -> Vec<String> {
    let Ok(read) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = read
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

fn zip_file(name: &str, bytes: &[u8], sha: bool, size: bool) -> ReleaseFile {
    ReleaseFile {
        url: name.to_string(),
        sha512: sha.then(|| sha512_base64(bytes)),
        size: size.then_some(bytes.len() as u64),
        signature: None,
    }
}

fn target(zip: Option<ReleaseFile>) -> UpdateTarget {
    UpdateTarget {
        label: LABEL.to_string(),
        tag: TAG.to_string(),
        target_version: "0.3.330".to_string(),
        target_release: Some(1.),
        files: zip.iter().cloned().collect(),
        zip,
    }
}

/// Runs the stage, returning its result and the statuses as JSON.
async fn stage(
    feed: &FeedClient,
    target: &UpdateTarget,
    opts: &StageOptions<'_>,
) -> (Result<Staged, StageFailure>, Vec<String>) {
    let mut seen = Vec::new();
    let result = Stager::new(feed)
        .stage(target, opts, |s| seen.push(s.to_json()))
        .await;
    (result, seen)
}

fn reason(result: Result<Staged, StageFailure>) -> String {
    let failure = result.expect_err("the stage should fail");
    assert_eq!(failure.status.to_json(), MANUAL);
    failure.reason
}

/// A download's statuses: `downloading 0`, then strictly rising percents
/// ending at 99 (whatever the chunking), then `rest`.
fn assert_download_then(seen: &[String], rest: &[&str]) {
    assert!(seen.len() >= 2 + rest.len(), "{seen:?}");
    assert_eq!(seen[0], downloading(0), "{seen:?}");
    let (progress, tail) = seen.split_at(seen.len() - rest.len());
    assert_eq!(tail, rest, "{seen:?}");
    let percents: Vec<u32> = progress
        .iter()
        .map(|s| {
            let status: UpdaterStatus = serde_json::from_str(s).unwrap();
            match status {
                UpdaterStatus::Downloading { percent } => percent,
                other => panic!("not a download status: {other:?} in {seen:?}"),
            }
        })
        .collect();
    assert!(percents.windows(2).all(|w| w[0] < w[1]), "{seen:?}");
    assert_eq!(percents.last(), Some(&99), "{seen:?}");
}

// ---- success ----------------------------------------------------------------

#[tokio::test]
async fn a_good_download_is_verified_unpacked_and_staged() {
    let w = world();
    let zip = good_zip(w.root());
    let (base, fixture) = serve_zip(FILE, zip.clone()).await;
    let feed = client(&base);
    let t = target(Some(zip_file(FILE, &zip, true, true)));
    let (result, seen) = stage(&feed, &t, &w.opts()).await;

    // L930, L1001, L945, L967.
    assert_download_then(&seen, &[INSTALLING, DOWNLOADED]);
    let staged = result.unwrap();
    let extract = format!("{}/claudius-update-{LABEL}", w.staging);
    assert_eq!(
        staged,
        Staged {
            app: format!("{extract}/Fake.app"),
            extract_dir: extract.clone(),
            staging_dir: w.staging.clone(),
            label: LABEL.to_string(),
            tag: TAG.to_string(),
            target_version: "0.3.330".to_string(),
            target_release: Some(1.),
        }
    );
    // Held against another app's clearing (GF259).
    let other = std::fs::File::open(&w.staging).unwrap();
    let clears = rustix::fs::FlockOperation::NonBlockingLockExclusive;
    assert!(rustix::fs::flock(&other, clears).is_err());
    // GitHub's redirect to the CDN, followed.
    assert_eq!(
        *fixture.seen.lock().unwrap(),
        vec![download_path(FILE), format!("/cdn/{FILE}")]
    );
    // Only the unpacked bundle is left: no zip, no `.part`.
    assert_eq!(w.staged_entries(), vec![format!("claudius-update-{LABEL}")]);
    assert_eq!(entries(Path::new(&extract)), vec!["Fake.app"]);

    // ditto kept the bundle's structure; xattr cleared its attributes.
    let app = Path::new(&staged.app);
    let exe = app.join("Contents/MacOS/Fake");
    let mode = std::fs::metadata(&exe).unwrap().permissions().mode();
    assert_eq!(mode & 0o111, 0o111, "{mode:o}");
    let current = app.join("Contents/Frameworks/X.framework/Versions/Current");
    assert_eq!(std::fs::read_link(&current).unwrap(), PathBuf::from("A"));
    assert!(app.join("Contents/Info.plist").is_file());
    assert!(!has_test_xattr(&exe));
    // (The source app had it: it is xattr that cleared it.)
    assert!(has_test_xattr(
        &w.root().join("good-src/Fake.app/Contents/MacOS/Fake")
    ));
}

#[tokio::test]
async fn progress_follows_the_chunks_as_the_ts_rounds_them() {
    let w = world();
    let zip = good_zip(w.root());
    let quarter = zip.len() / 4;
    // One byte (still 0%) and one byte past a quarter (25% again) arrive
    // as chunks of their own: a percent already shown isn't sent again.
    let cuts = [
        0,
        1,
        quarter,
        quarter + 1,
        2 * quarter,
        3 * quarter,
        zip.len(),
    ];
    let parts: Vec<Vec<u8>> = cuts.windows(2).map(|c| zip[c[0]..c[1]].to_vec()).collect();
    let mut expected = vec![downloading(0)];
    for &cut in &cuts[1..] {
        let shown = downloading(progress_percent(cut as u64, zip.len() as u64).unwrap());
        if expected.last() != Some(&shown) {
            expected.push(shown);
        }
    }
    expected.extend([INSTALLING.to_string(), DOWNLOADED.to_string()]);
    assert_eq!(
        expected[..5],
        [
            downloading(0),
            downloading(25),
            downloading(50),
            downloading(75),
            downloading(99)
        ]
    );

    // The total from the manifest's size...
    let (base, _) = serve_raw(
        head_with_length(zip.len()),
        parts.clone(),
        Duration::from_millis(100),
    )
    .await;
    let t = target(Some(zip_file(FILE, &zip, true, true)));
    let (result, seen) = stage(&client(&base), &t, &w.opts()).await;
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(seen, expected);

    // ...or, without one, from Content-Length.
    let w = world();
    let (base, _) = serve_raw(
        head_with_length(zip.len()),
        parts,
        Duration::from_millis(100),
    )
    .await;
    let t = target(Some(zip_file(FILE, &zip, true, false)));
    let (result, seen) = stage(&client(&base), &t, &w.opts()).await;
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(seen, expected);
}

#[tokio::test]
async fn without_a_total_there_is_no_percent_past_zero() {
    // No size in the manifest and no Content-Length (the body ends when the
    // connection closes): `total` is 0 and L1001 never reports.
    let w = world();
    let zip = good_zip(w.root());
    let head = "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n".to_string();
    let (base, _) = serve_raw(head, vec![zip.clone()], Duration::ZERO).await;
    let t = target(Some(zip_file(FILE, &zip, true, false)));
    let (result, seen) = stage(&client(&base), &t, &w.opts()).await;
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(
        seen,
        vec![downloading(0), INSTALLING.into(), DOWNLOADED.into()]
    );
}

#[tokio::test]
async fn a_manifest_without_a_digest_is_manual_download() {
    for sha in [None, Some(String::new())] {
        let w = world();
        let zip = good_zip(w.root());
        let (base, _) = serve_zip(FILE, zip.clone()).await;
        let file = ReleaseFile {
            sha512: sha,
            ..zip_file(FILE, &zip, false, true)
        };
        let (result, _) = stage(&client(&base), &target(Some(file)), &w.opts()).await;
        let why = format!("{result:?}");
        assert!(why.contains("no checksum"), "{why}");
    }
}

#[tokio::test]
async fn a_size_of_zero_is_no_size() {
    // L995: `expectedSize || ...`: 0 is falsy, Content-Length decides, and
    // there is no size to hold the download to.
    let w = world();
    let zip = good_zip(w.root());
    let (base, _) = serve_zip(FILE, zip.clone()).await;
    let file = ReleaseFile {
        size: Some(0),
        ..zip_file(FILE, &zip, true, false)
    };
    let (result, seen) = stage(&client(&base), &target(Some(file)), &w.opts()).await;
    assert!(result.is_ok(), "{result:?}");
    assert_download_then(&seen, &[INSTALLING, DOWNLOADED]);
}

#[tokio::test]
async fn leftovers_of_an_earlier_run_are_replaced_and_links_not_followed() {
    let w = world();
    let zip = good_zip(w.root());
    let (base, _) = serve_zip(FILE, zip.clone()).await;
    // An earlier, interrupted run: a `.part` that is a symlink to a file
    // outside, and an unpacked dir holding another bundle (L949 removes it).
    let staging = Path::new(&w.staging);
    let extract = staging.join(format!("claudius-update-{LABEL}"));
    std::fs::create_dir_all(extract.join("Old.app/Contents")).unwrap();
    let victim = w.root().join("victim.txt");
    std::fs::write(&victim, "keep").unwrap();
    std::os::unix::fs::symlink(&victim, staging.join(format!("{FILE}.part"))).unwrap();

    let t = target(Some(zip_file(FILE, &zip, true, true)));
    let (result, seen) = stage(&client(&base), &t, &w.opts()).await;
    assert!(result.is_ok(), "{result:?}");
    assert_download_then(&seen, &[INSTALLING, DOWNLOADED]);
    assert_eq!(std::fs::read_to_string(&victim).unwrap(), "keep");
    assert_eq!(w.staged_entries(), vec![format!("claudius-update-{LABEL}")]);
    assert_eq!(entries(&extract), vec!["Fake.app"]);

    // An unpacked "dir" that is a plain file goes too.
    let w = world();
    std::fs::create_dir_all(&w.staging).unwrap();
    std::fs::write(
        Path::new(&w.staging).join(format!("claudius-update-{LABEL}")),
        "stale",
    )
    .unwrap();
    let (result, _) = stage(&client(&base), &t, &w.opts()).await;
    assert!(result.is_ok(), "{result:?}");
}

#[tokio::test]
async fn a_bundle_on_a_writable_volume_is_staged() {
    // Under /Volumes but the probe says writable (an external disk): the
    // update goes ahead.
    let w = world();
    let zip = good_zip(w.root());
    let (base, _) = serve_zip(FILE, zip.clone()).await;
    let asked = Mutex::new(Vec::new());
    let probe = |path: &str| {
        asked.lock().unwrap().push(path.to_string());
        false
    };
    let opts = StageOptions {
        running_bundle: Some("/Volumes/External/Claudius.app"),
        read_only_volume: &probe,
        ..w.opts()
    };
    let (result, seen) = stage(
        &client(&base),
        &target(Some(zip_file(FILE, &zip, true, true))),
        &opts,
    )
    .await;
    assert!(result.is_ok(), "{result:?}");
    assert_download_then(&seen, &[INSTALLING, DOWNLOADED]);
    assert_eq!(
        *asked.lock().unwrap(),
        vec!["/Volumes/External/Claudius.app"]
    );
}

#[tokio::test]
async fn a_failing_xattr_is_ignored() {
    // L958: `spawnSync("/usr/bin/xattr", ...)`'s status is never read.
    let w = world();
    let zip = good_zip(w.root());
    let (base, _) = serve_zip(FILE, zip.clone()).await;
    let opts = StageOptions {
        xattr: "/usr/bin/false",
        ..w.opts()
    };
    let t = target(Some(zip_file(FILE, &zip, true, true)));
    let (result, seen) = stage(&client(&base), &t, &opts).await;
    assert_download_then(&seen, &[INSTALLING, DOWNLOADED]);
    let staged = result.unwrap();
    // Nothing cleared the attribute this time.
    assert!(has_test_xattr(
        &Path::new(&staged.app).join("Contents/MacOS/Fake")
    ));
}

// ---- failures: the download ----------------------------------------------------------

#[tokio::test]
async fn a_checksum_mismatch_is_manual_download() {
    let w = world();
    let zip = good_zip(w.root());
    let (base, _) = serve_zip(FILE, zip.clone()).await;
    let file = ReleaseFile {
        sha512: Some(sha512_base64(b"another build")),
        ..zip_file(FILE, &zip, false, true)
    };
    let (result, seen) = stage(&client(&base), &target(Some(file)), &w.opts()).await;
    // L939.
    assert_eq!(
        reason(result),
        "downloaded update failed checksum verification"
    );
    assert_download_then(&seen, &[MANUAL]);
    assert_eq!(w.staged_entries(), Vec::<String>::new());
}

#[tokio::test]
async fn a_truncated_download_is_manual_download() {
    let w = world();
    let zip = good_zip(w.root());
    let half = zip[..zip.len() / 2].to_vec();

    // The connection drops before its Content-Length is reached.
    let (base, _) = serve_raw(
        head_with_length(zip.len()),
        vec![half.clone()],
        Duration::ZERO,
    )
    .await;
    let t = target(Some(zip_file(FILE, &zip, true, true)));
    let (result, seen) = stage(&client(&base), &t, &w.opts()).await;
    let why = reason(result);
    assert_eq!(why, "net::ERR_CONNECTION_CLOSED");
    assert_eq!(seen[0], downloading(0));
    assert_eq!(seen.last().unwrap(), MANUAL);
    assert!(!seen.contains(&INSTALLING.to_string()), "{seen:?}");
    assert_eq!(w.staged_entries(), Vec::<String>::new());

    // A complete response of a truncated file: shorter than the manifest's
    // size...
    let w = world();
    let (base, _) = serve_zip(FILE, half.clone()).await;
    let (result, seen) = stage(&client(&base), &t, &w.opts()).await;
    assert_eq!(
        reason(result),
        format!(
            "the download ended at {} of the manifest's {} bytes",
            half.len(),
            zip.len()
        )
    );
    assert_eq!(seen[0], downloading(0));
    assert_eq!(seen.last().unwrap(), MANUAL);
    assert_eq!(w.staged_entries(), Vec::<String>::new());

    // ...and, with no size recorded, the checksum's catch (as in the TS).
    let w = world();
    let no_size = target(Some(zip_file(FILE, &zip, true, false)));
    let (result, seen) = stage(&client(&base), &no_size, &w.opts()).await;
    assert_eq!(
        reason(result),
        "downloaded update failed checksum verification"
    );
    assert_download_then(&seen, &[MANUAL]);
    assert_eq!(w.staged_entries(), Vec::<String>::new());
}

#[tokio::test]
async fn a_cancelled_stage_leaves_nothing_behind() {
    // Half the zip, then the feed stalls; the caller gives up and drops the
    // stage's future mid-download.
    let w = world();
    let zip = good_zip(w.root());
    let half = zip[..zip.len() / 2].to_vec();
    let rest = zip[zip.len() / 2..].to_vec();
    let (base, _) = serve_raw(
        head_with_length(zip.len()),
        vec![half, rest],
        Duration::from_secs(30),
    )
    .await;
    let feed = client(&base);
    let t = target(Some(zip_file(FILE, &zip, true, true)));
    let opts = w.opts();
    let seen = Mutex::new(Vec::new());
    let stager = Stager::new(&feed);
    let staging = stager.stage(&t, &opts, |s| seen.lock().unwrap().push(s.to_json()));
    let part = Path::new(&w.staging).join(format!("{FILE}.part"));
    let watch = async {
        // The `.part` holds the first half by now.
        while !part.exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    };
    tokio::select! {
        r = staging => panic!("the stage settled: {r:?}"),
        () = watch => {}
    }
    assert_eq!(*seen.lock().unwrap(), vec![downloading(0), downloading(50)]);
    assert_eq!(w.staged_entries(), Vec::<String>::new());
}

#[tokio::test]
async fn a_download_past_the_manifest_size_is_cut_off() {
    let w = world();
    let zip = good_zip(w.root());
    let mut longer = zip.clone();
    longer.extend(vec![0u8; 3 * zip.len()]);
    let (base, _) = serve_zip(FILE, longer).await;
    let t = target(Some(zip_file(FILE, &zip, true, true)));
    let (result, seen) = stage(&client(&base), &t, &w.opts()).await;
    assert_eq!(
        reason(result),
        format!(
            "the download is larger than the manifest's {} bytes",
            zip.len()
        )
    );
    assert_eq!(seen[0], downloading(0));
    assert_eq!(seen.last().unwrap(), MANUAL);
    assert_eq!(w.staged_entries(), Vec::<String>::new());
}

#[tokio::test]
async fn http_failures_are_manual_download() {
    let zip_bytes = b"PK irrelevant".to_vec();
    let file = zip_file(FILE, &zip_bytes, true, true);
    // L989-992: anything but 200, after redirects.
    for (routes, code) in [
        (vec![], 404),
        (vec![(download_path(FILE), Reply::Status(500))], 500),
        (
            vec![(
                download_path(FILE),
                Reply::Redirect("/cdn/gone".to_string()),
            )],
            404,
        ),
        (vec![(download_path(FILE), Reply::Status(204))], 204),
        (vec![(download_path(FILE), Reply::Status(206))], 206),
    ] {
        let w = world();
        let (base, _) = serve(routes).await;
        let (result, seen) = stage(&client(&base), &target(Some(file.clone())), &w.opts()).await;
        assert_eq!(reason(result), format!("download HTTP {code}"));
        assert_eq!(seen, vec![downloading(0), MANUAL.to_string()]);
        assert_eq!(w.staged_entries(), Vec::<String>::new());
    }
}

#[tokio::test]
async fn an_unreachable_feed_is_manual_download() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);
    let w = world();
    let file = zip_file(FILE, b"x", true, true);
    let (result, seen) = stage(&client(&base), &target(Some(file)), &w.opts()).await;
    assert_eq!(reason(result), "net::ERR_CONNECTION_REFUSED");
    assert_eq!(seen, vec![downloading(0), MANUAL.to_string()]);
    assert_eq!(w.staged_entries(), Vec::<String>::new());
}

// ---- failures: the archive ----------------------------------------------------------

#[tokio::test]
async fn an_archive_without_an_app_is_manual_download() {
    let w = world();
    // L955. A plain file named like a bundle doesn't count.
    for (tag, files) in [
        ("readme", vec!["README.txt"]),
        ("file-app", vec!["Fake.app"]),
    ] {
        let zip = zip_of(w.root(), tag, &[], &files);
        let (base, _) = serve_zip(FILE, zip.clone()).await;
        let t = target(Some(zip_file(FILE, &zip, true, true)));
        let (result, seen) = stage(&client(&base), &t, &w.opts()).await;
        assert_eq!(reason(result), "no .app found inside the update archive");
        assert_download_then(&seen, &[INSTALLING, MANUAL]);
        assert_eq!(w.staged_entries(), Vec::<String>::new());
    }
}

#[tokio::test]
async fn an_archive_with_two_apps_is_manual_download() {
    let w = world();
    // (APFS lists `Zed.app` before `A.app`: the reason names them sorted.)
    let zip = zip_of(w.root(), "two", &["Zed.app", "A.app"], &["README.txt"]);
    let (base, _) = serve_zip(FILE, zip.clone()).await;
    let t = target(Some(zip_file(FILE, &zip, true, true)));
    let (result, seen) = stage(&client(&base), &t, &w.opts()).await;
    assert_eq!(
        reason(result),
        "more than one .app inside the update archive (A.app, Zed.app)"
    );
    assert_download_then(&seen, &[INSTALLING, MANUAL]);
    assert_eq!(w.staged_entries(), Vec::<String>::new());
}

#[tokio::test]
async fn an_app_among_other_files_is_staged() {
    let w = world();
    let zip = zip_of(
        w.root(),
        "mixed",
        &["Claudius Native.app"],
        &["README.txt", "x.zip", "Resources/", "app/"],
    );
    let (base, _) = serve_zip(FILE, zip.clone()).await;
    let t = target(Some(zip_file(FILE, &zip, true, true)));
    let (result, seen) = stage(&client(&base), &t, &w.opts()).await;
    assert_download_then(&seen, &[INSTALLING, DOWNLOADED]);
    assert_eq!(
        result.unwrap().app,
        format!("{}/claudius-update-{LABEL}/Claudius Native.app", w.staging)
    );
}

#[tokio::test]
async fn a_corrupt_archive_is_manual_download() {
    // The digest matches what was served, but it isn't a whole zip: ditto
    // fails (L952) and its half-written bundle goes.
    let w = world();
    let zip = good_zip(w.root());
    let broken = zip[..100].to_vec();
    let (base, _) = serve_zip(FILE, broken.clone()).await;
    let t = target(Some(zip_file(FILE, &broken, true, true)));
    let (result, seen) = stage(&client(&base), &t, &w.opts()).await;
    let why = reason(result);
    assert!(why.starts_with("ditto extract failed: ditto: "), "{why}");
    assert_download_then(&seen, &[INSTALLING, MANUAL]);
    assert_eq!(w.staged_entries(), Vec::<String>::new());
}

#[tokio::test]
async fn a_hung_or_missing_ditto_is_manual_download() {
    let w = world();
    let zip = good_zip(w.root());
    let (base, _) = serve_zip(FILE, zip.clone()).await;
    let t = target(Some(zip_file(FILE, &zip, true, true)));

    let hang = w.root().join("hang.sh");
    std::fs::write(&hang, "#!/bin/sh\nexec /bin/sleep 30\n").unwrap();
    std::fs::set_permissions(&hang, std::fs::Permissions::from_mode(0o755)).unwrap();
    let hang = hang.to_str().unwrap().to_string();
    let opts = StageOptions {
        ditto: &hang,
        ditto_timeout: Duration::from_millis(300),
        ..w.opts()
    };
    let started = Instant::now();
    let (result, seen) = stage(&client(&base), &t, &opts).await;
    assert_eq!(reason(result), "ditto extract failed: null");
    assert!(started.elapsed() < Duration::from_secs(10));
    assert_download_then(&seen, &[INSTALLING, MANUAL]);
    assert_eq!(w.staged_entries(), Vec::<String>::new());

    let opts = StageOptions {
        ditto: "/nonexistent/ditto",
        ..w.opts()
    };
    let (result, seen) = stage(&client(&base), &t, &opts).await;
    let why = reason(result);
    assert!(why.starts_with("ditto extract failed: spawn "), "{why}");
    assert!(why.contains("ENOENT"), "{why}");
    assert_download_then(&seen, &[INSTALLING, MANUAL]);
    assert_eq!(w.staged_entries(), Vec::<String>::new());
}

// ---- refused up front: nothing downloaded ----------------------------------------------------------

/// A stage refused before any status but `manual-download`: no request
/// reached the feed and nothing was written.
async fn assert_refused(w: &World, t: &UpdateTarget, opts: &StageOptions<'_>, why: &str) {
    let (base, fixture) = serve(vec![]).await;
    let (result, seen) = stage(&client(&base), t, opts).await;
    assert_eq!(reason(result), why);
    assert_eq!(seen, vec![MANUAL.to_string()]);
    assert!(fixture.seen.lock().unwrap().is_empty());
    assert!(!Path::new(&w.staging).exists());
}

#[tokio::test]
async fn hostile_asset_names_never_leave_the_staging_dir() {
    let w = world();
    let root = w.root().to_str().unwrap().to_string();
    let outside = format!("{root}/evil-arm64.zip");
    for name in [
        "../evil-arm64.zip",
        "../../evil-arm64.zip",
        "sub/evil-arm64.zip",
        "sub/../../evil-arm64.zip",
        outside.as_str(),
        "/tmp/evil-arm64.zip",
        "x/..",
        "a/./..",
        "..",
        ".",
        "",
    ] {
        let t = target(Some(zip_file(name, b"x", true, true)));
        assert_refused(&w, &t, &w.opts(), &format!("unsafe asset name {name:?}")).await;
    }
    assert_eq!(entries(w.root()), Vec::<String>::new());

    // A name that resolves inside, through `..`, is the same file.
    let zip = good_zip(w.root());
    let (base, fixture) = serve_zip("sub%2F..%2Fok-arm64.zip", zip.clone()).await;
    let t = target(Some(zip_file("sub/../ok-arm64.zip", &zip, true, true)));
    let (result, seen) = stage(&client(&base), &t, &w.opts()).await;
    assert!(result.is_ok(), "{result:?}");
    assert_download_then(&seen, &[INSTALLING, DOWNLOADED]);
    assert_eq!(
        fixture.seen.lock().unwrap()[0],
        download_path("sub%2F..%2Fok-arm64.zip")
    );
}

#[tokio::test]
async fn hostile_labels_never_leave_the_staging_dir() {
    let w = world();
    for label in ["x/../../../evil", "a/b", "x/.."] {
        let t = UpdateTarget {
            label: label.to_string(),
            ..target(Some(zip_file(FILE, b"x", true, true)))
        };
        let (base, fixture) = serve(vec![]).await;
        let (result, seen) = stage(&client(&base), &t, &w.opts()).await;
        let failure = result.unwrap_err();
        assert_eq!(failure.reason, format!("unsafe label {label:?}"));
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0], failure.status.to_json());
        assert!(fixture.seen.lock().unwrap().is_empty());
    }
    assert_eq!(entries(w.root()), Vec::<String>::new());
}

#[tokio::test]
async fn a_translocated_app_is_manual_download() {
    let w = world();
    let t = target(Some(zip_file(FILE, b"x", true, true)));
    let bundle = "/private/var/folders/ab/cd/T/AppTranslocation/1C2D/d/Claudius.app";
    let opts = StageOptions {
        running_bundle: Some(bundle),
        ..w.opts()
    };
    assert_refused(
        &w,
        &t,
        &opts,
        &format!("the app runs from App Translocation ({bundle}); move it to /Applications"),
    )
    .await;
}

#[tokio::test]
async fn an_app_on_a_read_only_volume_is_manual_download() {
    let w = world();
    let t = target(Some(zip_file(FILE, b"x", true, true)));
    let asked = Mutex::new(Vec::new());
    let probe = |path: &str| {
        asked.lock().unwrap().push(path.to_string());
        true
    };
    let bundle = "/Volumes/Claudius/Claudius.app";
    let opts = StageOptions {
        running_bundle: Some(bundle),
        read_only_volume: &probe,
        ..w.opts()
    };
    assert_refused(
        &w,
        &t,
        &opts,
        "the app runs from a read-only volume (/Volumes/Claudius/Claudius.app)",
    )
    .await;
    assert_eq!(*asked.lock().unwrap(), vec![bundle]);
}

/// GF402: found before the download, not after it.
#[tokio::test]
async fn an_app_in_a_folder_we_cant_write_is_manual_download() {
    use std::os::unix::fs::PermissionsExt as _;
    let w = world();
    let t = target(Some(zip_file(FILE, b"x", true, true)));
    let folder = w.root().join("locked");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o555)).unwrap();
    let bundle = format!("{}/Claudius.app", folder.display());
    let opts = StageOptions {
        running_bundle: Some(&bundle),
        ..w.opts()
    };
    let why = format!(
        "the app can't be replaced: no permission to change {}",
        folder.display()
    );
    assert_refused(&w, &t, &opts, &why).await;
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[tokio::test]
async fn the_probe_is_asked_only_about_volumes() {
    // Elsewhere the probe isn't consulted, whatever it would say.
    let w = world();
    let zip = good_zip(w.root());
    let (base, _) = serve_zip(FILE, zip.clone()).await;
    let probe = |path: &str| -> bool { panic!("asked about {path}") };
    let opts = StageOptions {
        read_only_volume: &probe,
        ..w.opts()
    };
    let t = target(Some(zip_file(FILE, &zip, true, true)));
    let (result, _) = stage(&client(&base), &t, &opts).await;
    assert!(result.is_ok(), "{result:?}");
}

#[tokio::test]
async fn off_macos_or_outside_a_bundle_or_without_a_zip_is_manual_download() {
    let w = world();
    let t = target(Some(zip_file(FILE, b"x", true, true)));
    for platform in ["linux", "win32"] {
        let opts = StageOptions {
            platform,
            ..w.opts()
        };
        assert_refused(
            &w,
            &t,
            &opts,
            &format!("the in-place update is macOS only (platform {platform})"),
        )
        .await;
    }
    let opts = StageOptions {
        running_bundle: None,
        ..w.opts()
    };
    assert_refused(&w, &t, &opts, "not running from a .app bundle").await;
    // L920-924.
    assert_refused(
        &w,
        &target(None),
        &w.opts(),
        "the release has no zip for this Mac",
    )
    .await;
}

#[test]
fn the_stage_future_can_move_to_another_thread() {
    fn assert_send<T: Send>(_: T) {}
    let feed = client("http://127.0.0.1:9");
    let w = world();
    let t = target(None);
    let opts = w.opts();
    let mut seen = Vec::new();
    assert_send(Stager::new(&feed).stage(&t, &opts, |s| seen.push(s)));
}

// ---- signatures (U19g) ------------------------------------------------------------

/// A fresh Ed25519 key pair (ring) and the key the app would have compiled
/// in for it.
fn key_pair() -> (ring::signature::Ed25519KeyPair, UpdateKey) {
    use ring::signature::KeyPair as _;
    let rng = ring::rand::SystemRandom::new();
    let pkcs8 = ring::signature::Ed25519KeyPair::generate_pkcs8(&rng).unwrap();
    let pair = ring::signature::Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
    let public: [u8; 32] = pair.public_key().as_ref().try_into().unwrap();
    (pair, UpdateKey::Ed25519(public))
}

fn sign(pair: &ring::signature::Ed25519KeyPair, bytes: &[u8]) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(pair.sign(bytes).as_ref())
}

/// `zip`'s manifest entry with its sha512 and size, and `signature`.
fn signed_file(zip: &[u8], signature: Option<String>) -> ReleaseFile {
    ReleaseFile {
        signature,
        ..zip_file(FILE, zip, true, true)
    }
}

/// A refusal after the download and the sha512 check: every percent, then
/// `manual-download`, never `installing`; nothing left in the staging dir.
fn assert_refused_after_download(w: &World, seen: &[String]) {
    assert_download_then(seen, &[MANUAL]);
    assert!(!seen.iter().any(|s| s == INSTALLING), "{seen:?}");
    assert!(w.staged_entries().is_empty(), "{:?}", w.staged_entries());
}

#[tokio::test]
async fn a_signed_zip_is_staged_under_its_key() {
    let w = world();
    let zip = good_zip(w.root());
    let (pair, key) = key_pair();
    let (base, _) = serve_zip(FILE, zip.clone()).await;
    let t = target(Some(signed_file(&zip, Some(sign(&pair, &zip)))));
    let opts = StageOptions {
        update_key: key,
        ..w.opts()
    };
    let (result, seen) = stage(&client(&base), &t, &opts).await;
    assert!(result.is_ok(), "{result:?}");
    assert_download_then(&seen, &[INSTALLING, DOWNLOADED]);
}

#[tokio::test]
async fn a_tampered_zip_fails_its_signature() {
    // The feed serves other bytes than were signed, with a manifest whose
    // sha512 matches what it serves (a feed that rewrote both): only the
    // signature catches it.
    let w = world();
    let zip = good_zip(w.root());
    let (pair, key) = key_pair();
    let mut tampered = zip.clone();
    let last = tampered.len() - 1;
    tampered[last] ^= 0x01;
    let (base, _) = serve_zip(FILE, tampered.clone()).await;
    let t = target(Some(signed_file(&tampered, Some(sign(&pair, &zip)))));
    let opts = StageOptions {
        update_key: key,
        ..w.opts()
    };
    let (result, seen) = stage(&client(&base), &t, &opts).await;
    assert_eq!(reason(result), BAD_SIGNATURE);
    assert_refused_after_download(&w, &seen);
}

#[tokio::test]
async fn a_zip_signed_by_another_key_fails() {
    let w = world();
    let zip = good_zip(w.root());
    let (signer, _) = key_pair();
    let (_, ours) = key_pair();
    let (base, _) = serve_zip(FILE, zip.clone()).await;
    let t = target(Some(signed_file(&zip, Some(sign(&signer, &zip)))));
    let opts = StageOptions {
        update_key: ours,
        ..w.opts()
    };
    let (result, seen) = stage(&client(&base), &t, &opts).await;
    assert_eq!(reason(result), BAD_SIGNATURE);
    assert_refused_after_download(&w, &seen);
}

#[tokio::test]
async fn with_a_key_a_missing_or_unreadable_signature_fails() {
    let (_, key) = key_pair();
    for (signature, why) in [
        (None, NO_SIGNATURE),
        (Some(String::new()), NO_SIGNATURE),
        (
            Some("not base64!".to_string()),
            "the update's signature isn't base64",
        ),
        // Base64, but not 64 bytes.
        (Some("AAAA".to_string()), BAD_SIGNATURE),
    ] {
        let w = world();
        let zip = good_zip(w.root());
        let (base, _) = serve_zip(FILE, zip.clone()).await;
        let t = target(Some(signed_file(&zip, signature.clone())));
        let opts = StageOptions {
            update_key: key,
            ..w.opts()
        };
        let (result, seen) = stage(&client(&base), &t, &opts).await;
        assert_eq!(reason(result), why, "{signature:?}");
        assert_refused_after_download(&w, &seen);
    }
}

#[tokio::test]
async fn without_a_key_the_sha512_alone_decides() {
    // Today's ad-hoc builds: no signature needed, and one that is there
    // (even a bad one) is not read.
    for signature in [None, Some("not base64!".to_string())] {
        let w = world();
        let zip = good_zip(w.root());
        let (base, _) = serve_zip(FILE, zip.clone()).await;
        let t = target(Some(signed_file(&zip, signature)));
        let opts = StageOptions {
            update_key: UpdateKey::None,
            ..w.opts()
        };
        let (result, seen) = stage(&client(&base), &t, &opts).await;
        assert!(result.is_ok(), "{result:?}");
        assert_download_then(&seen, &[INSTALLING, DOWNLOADED]);
    }
}

#[tokio::test]
async fn a_malformed_compiled_in_key_refuses_every_update() {
    let w = world();
    let zip = good_zip(w.root());
    let (pair, _) = key_pair();
    let (base, _) = serve_zip(FILE, zip.clone()).await;
    let t = target(Some(signed_file(&zip, Some(sign(&pair, &zip)))));
    let opts = StageOptions {
        update_key: UpdateKey::parse(Some("not a key")),
        ..w.opts()
    };
    let (result, seen) = stage(&client(&base), &t, &opts).await;
    assert_eq!(reason(result), MALFORMED_KEY);
    assert_refused_after_download(&w, &seen);
}

#[tokio::test]
async fn the_checksum_is_checked_before_the_signature() {
    let w = world();
    let zip = good_zip(w.root());
    let (_, key) = key_pair();
    let (base, _) = serve_zip(FILE, zip.clone()).await;
    let file = ReleaseFile {
        sha512: Some(sha512_base64(b"another build")),
        signature: None,
        ..zip_file(FILE, &zip, false, true)
    };
    let opts = StageOptions {
        update_key: key,
        ..w.opts()
    };
    let (result, seen) = stage(&client(&base), &target(Some(file)), &opts).await;
    assert_eq!(
        reason(result),
        "downloaded update failed checksum verification"
    );
    assert_refused_after_download(&w, &seen);
}

#[test]
fn the_app_checks_against_the_compiled_in_key() {
    let opts = StageOptions::new("/tmp/staging", None);
    assert_eq!(opts.update_key, UpdateKey::baked());
    assert_eq!(
        UpdateKey::baked(),
        UpdateKey::parse(option_env!("CLAUDIUS_UPDATE_PUBKEY"))
    );
}
