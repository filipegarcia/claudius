//! The feed client (U19c) against a local axum fixture feed: no network.
//!
//! Each case asserts the exact `ClaudiusUpdaterStatus` JSON updater.ts
//! broadcasts for the same feed (electron/ipc/updater.ts lines cited). Where
//! the TS's message would carry a JS stack trace, response headers or the
//! releases.atom XML, the Rust message stops before them (see `feed`'s
//! module docs); the kind, and the words the classifiers read, are the TS's.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use claudius_self_update::feed::{decide, js_semver, manifest_files, parse_manifest};
use claudius_self_update::{
    CheckResult, DEFAULT_MANIFEST, FeedClient, GITHUB_BASE, InstalledRelease, RELEASES_URL,
    ReleaseFile, Running, UpdateTarget, UpdaterStatus, classify_check_error, feed_base,
    is_missing_release_manifest, is_transient_network_error,
};

// ---- the fixture feed ----------------------------------------------------------

#[derive(Clone)]
struct Reply {
    status: u16,
    body: String,
    location: Option<String>,
}

fn ok(body: &str) -> Reply {
    Reply {
        status: 200,
        body: body.to_string(),
        location: None,
    }
}

fn status(code: u16, body: &str) -> Reply {
    Reply {
        status: code,
        body: body.to_string(),
        location: None,
    }
}

fn redirect(to: &str) -> Reply {
    Reply {
        status: 302,
        body: String::new(),
        location: Some(to.to_string()),
    }
}

/// One request as the fixture saw it: the raw path and its `accept`.
#[derive(Clone, Debug, PartialEq)]
struct Seen {
    path: String,
    accept: Option<String>,
    user_agent: Option<String>,
}

#[derive(Default)]
struct Fixture {
    routes: HashMap<String, Reply>,
    seen: Mutex<Vec<Seen>>,
}

async fn answer(State(f): State<Arc<Fixture>>, uri: Uri, headers: HeaderMap) -> Response {
    let text = |name: header::HeaderName| {
        headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string)
    };
    f.seen.lock().unwrap().push(Seen {
        path: uri.path().to_string(),
        accept: text(header::ACCEPT),
        user_agent: text(header::USER_AGENT),
    });
    let Some(reply) = f.routes.get(uri.path()).cloned() else {
        return (StatusCode::NOT_FOUND, "Not Found").into_response();
    };
    let code = StatusCode::from_u16(reply.status).unwrap();
    match reply.location {
        Some(to) => (code, [(header::LOCATION, to)], reply.body).into_response(),
        None => (code, reply.body).into_response(),
    }
}

/// Serves `routes` on 127.0.0.1 and returns the base URL and the fixture.
async fn serve(routes: &[(&str, Reply)]) -> (String, Arc<Fixture>) {
    let fixture = Arc::new(Fixture {
        routes: routes
            .iter()
            .map(|(p, r)| (p.to_string(), r.clone()))
            .collect(),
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

/// The client the app builds, pointed at `base` through the dev gate.
fn client(base: &str) -> FeedClient {
    let base = base.to_string();
    FeedClient::from_env(move |name| match name {
        "CLAUDIUS_DEV" => Some("1".to_string()),
        "CLAUDIUS_DEV_UPDATE_FEED_BASE" => Some(base.clone()),
        _ => None,
    })
}

const LATEST: &str = "/filipegarcia/claudius/releases/latest";

fn latest_json(tag: &str) -> Reply {
    ok(&format!(
        r#"{{"id":1,"tag_name":"{tag}","update_url":"/filipegarcia/claudius/releases/tag/{tag}"}}"#
    ))
}

fn download(tag: &str, file: &str) -> String {
    format!("/filipegarcia/claudius/releases/download/{tag}/{file}")
}

/// An electron-builder `latest-mac.yml` for `version`, both arches.
fn manifest(version: &str) -> String {
    format!(
        "version: {version}\n\
         files:\n  \
           - url: Claudius-Native-{version}-mac-x64.zip\n    \
             sha512: eDY0LXNoYTUxMg==\n    \
             size: 371000000\n  \
           - url: Claudius-Native-{version}-mac-arm64.zip\n    \
             sha512: YXJtNjQtc2hhNTEy\n    \
             size: 369000000\n\
         path: Claudius-Native-{version}-mac-arm64.zip\n\
         sha512: YXJtNjQtc2hhNTEy\n\
         releaseDate: '2026-12-07T04:00:00.000Z'\n"
    )
}

fn files(version: &str) -> Vec<ReleaseFile> {
    vec![
        ReleaseFile {
            url: format!("Claudius-Native-{version}-mac-x64.zip"),
            sha512: Some("eDY0LXNoYTUxMg==".into()),
            size: Some(371_000_000),
            signature: None,
        },
        ReleaseFile {
            url: format!("Claudius-Native-{version}-mac-arm64.zip"),
            sha512: Some("YXJtNjQtc2hhNTEy".into()),
            size: Some(369_000_000),
            signature: None,
        },
    ]
}

/// The running build: 0.3.327, counter 2, on an arm64 Mac.
fn running() -> Running<'static> {
    Running {
        version: "0.3.327",
        release: Some(2.),
        installed: None,
        platform: "darwin",
        arch: "arm64",
    }
}

fn json(result: &CheckResult) -> String {
    result.status.to_json()
}

/// The status a failure message gets, through U19b's classifiers.
fn classified(message: &str) -> String {
    classify_check_error(message, "darwin").to_json()
}

// ---- the fixture cases ------------------------------------------------------------

#[tokio::test]
async fn newer_release_is_available_with_its_tag_files_and_arch_zip() {
    // GitHub answers the manifest with a redirect to its CDN.
    let cdn = "/cdn/release-asset/latest-native-mac.yml";
    let (base, fx) = serve(&[
        (LATEST, latest_json("v0.3.330.1")),
        (&download("v0.3.330.1", DEFAULT_MANIFEST), redirect(cdn)),
        (cdn, ok(&manifest("0.3.330"))),
    ])
    .await;
    let feed = client(&base);
    let got = feed.check(&running()).await;
    // L802-838: `available` with releaseLabel's x.y.z.n; L821-830 parks the
    // target (the tag's counter, as its semver is the manifest's).
    assert_eq!(json(&got), r#"{"kind":"available","version":"0.3.330.1"}"#);
    assert_eq!(
        got.update,
        Some(UpdateTarget {
            label: "0.3.330.1".into(),
            tag: "v0.3.330.1".into(),
            target_version: "0.3.330".into(),
            target_release: Some(1.),
            files: files("0.3.330"),
            zip: Some(files("0.3.330")[1].clone()),
        })
    );
    let seen = fx.seen.lock().unwrap().clone();
    let paths: Vec<&str> = seen.iter().map(|s| s.path.as_str()).collect();
    assert_eq!(
        paths,
        [
            LATEST,
            download("v0.3.330.1", "latest-native-mac.yml").as_str(),
            cdn
        ]
    );
    // GitHubProvider.getLatestTagName: `Accept: application/json`.
    assert_eq!(seen[0].accept.as_deref(), Some("application/json"));
    assert_eq!(
        seen[0].user_agent.as_deref(),
        Some("claudius-native-updater")
    );

    // The x64 build takes the x64 zip (Rust's arch name works too).
    let x64 = feed
        .check(&Running {
            arch: "x86_64",
            ..running()
        })
        .await;
    assert_eq!(
        x64.update.unwrap().zip.unwrap().url,
        "Claudius-Native-0.3.330-mac-x64.zip"
    );
}

#[tokio::test]
async fn equal_version_and_counter_is_up_to_date() {
    let (base, _fx) = serve(&[
        (LATEST, latest_json("v0.3.327.2")),
        (
            &download("v0.3.327.2", DEFAULT_MANIFEST),
            ok(&manifest("0.3.327")),
        ),
    ])
    .await;
    let feed = client(&base);
    // L853: buildLabel(app.getVersion(), runningRelease()).
    let got = feed.check(&running()).await;
    assert_eq!(json(&got), r#"{"kind":"up-to-date","version":"0.3.327.2"}"#);
    assert_eq!(got.update, None);
    // A build without a counter never sees a re-release (release-counter L95).
    let got = feed
        .check(&Running {
            release: None,
            ..running()
        })
        .await;
    assert_eq!(json(&got), r#"{"kind":"up-to-date","version":"0.3.327"}"#);
}

#[tokio::test]
async fn same_version_rerelease_tag_is_available() {
    let (base, _fx) = serve(&[
        (LATEST, latest_json("v0.3.327.5")),
        (
            &download("v0.3.327.5", DEFAULT_MANIFEST),
            ok(&manifest("0.3.327")),
        ),
    ])
    .await;
    let got = client(&base).check(&running()).await;
    // L839-851 then offerRerelease L896-906.
    assert_eq!(json(&got), r#"{"kind":"available","version":"0.3.327.5"}"#);
    assert_eq!(
        got.update,
        Some(UpdateTarget {
            label: "0.3.327.5".into(),
            tag: "v0.3.327.5".into(),
            target_version: "0.3.327".into(),
            target_release: Some(5.),
            files: files("0.3.327"),
            zip: Some(files("0.3.327")[1].clone()),
        })
    );
    // Off macOS the re-release is a manual download (L908).
    let got = client(&base)
        .check(&Running {
            platform: "linux",
            ..running()
        })
        .await;
    assert_eq!(
        json(&got),
        format!(r#"{{"kind":"manual-download","version":"0.3.327.5","url":"{RELEASES_URL}"}}"#)
    );
    assert_eq!(got.update, None);
}

#[tokio::test]
async fn the_installed_rerelease_is_not_offered_again() {
    let (base, _fx) = serve(&[
        (LATEST, latest_json("v0.3.327.5")),
        (
            &download("v0.3.327.5", DEFAULT_MANIFEST),
            ok(&manifest("0.3.327")),
        ),
    ])
    .await;
    let installed = InstalledRelease {
        tag: "v0.3.327.5".into(),
        version: "0.3.327".into(),
    };
    // L847 readInstalledRelease → release-counter L99, then L853.
    let got = client(&base)
        .check(&Running {
            installed: Some(&installed),
            ..running()
        })
        .await;
    assert_eq!(json(&got), r#"{"kind":"up-to-date","version":"0.3.327.2"}"#);
    // Another installed tag doesn't block this one.
    let other = InstalledRelease {
        tag: "v0.3.327.4".into(),
        version: "0.3.327".into(),
    };
    let got = client(&base)
        .check(&Running {
            installed: Some(&other),
            ..running()
        })
        .await;
    assert_eq!(json(&got), r#"{"kind":"available","version":"0.3.327.5"}"#);
}

#[tokio::test]
async fn a_missing_manifest_is_feed_unavailable() {
    let (base, _fx) = serve(&[(LATEST, latest_json("v0.3.330.1"))]).await;
    let got = client(&base).check(&running()).await;
    let message = format!(
        "Cannot find latest-native-mac.yml in the latest release artifacts ({base}/filipegarcia/claudius/releases/download/v0.3.330.1/latest-native-mac.yml): HttpError: 404 Not Found"
    );
    // GitHubProvider's fetchData 404 text; L674-676.
    let want = format!(
        r#"{{"kind":"feed-unavailable","message":{}}}"#,
        serde_json::to_string(&message).unwrap()
    );
    assert_eq!(json(&got), want);
    assert!(is_missing_release_manifest(&message));
    assert_eq!(classified(&message), want);
    assert_eq!(got.update, None);
    // The regular releases don't carry the native app yet (N20).
    assert!(claudius_self_update::is_before_native_releases(&message));
    for other in [
        message.replace("latest-native-mac.yml", "latest-mac.yml"),
        message.replace("404 Not Found", "500 Internal Server Error"),
        "HttpError: 404".to_owned(),
    ] {
        assert!(
            !claudius_self_update::is_before_native_releases(&other),
            "{other}"
        );
    }
}

#[tokio::test]
async fn bad_yaml_is_an_error_but_feed_unavailable_under_electrons_manifest_name() {
    let bad = "version: [0.3.330\nfiles: :\n";
    let (base, _fx) = serve(&[
        (LATEST, latest_json("v0.3.330.1")),
        (&download("v0.3.330.1", DEFAULT_MANIFEST), ok(bad)),
        (&download("v0.3.330.1", "latest-mac.yml"), ok(bad)),
    ])
    .await;
    // parseUpdateInfo's text; nothing in it matches L1086 with the native
    // manifest's name, so classifyUpdaterError (L682 → L317) makes it `error`.
    let got = client(&base).check(&running()).await;
    let message = format!(
        "Cannot parse update info from latest-native-mac.yml in the latest release artifacts ({base}/filipegarcia/claudius/releases/download/v0.3.330.1/latest-native-mac.yml): invalid YAML"
    );
    let want = format!(
        r#"{{"kind":"error","message":{}}}"#,
        serde_json::to_string(&message).unwrap()
    );
    assert_eq!(json(&got), want);
    assert_eq!(classified(&message), want);
    // Under `latest-mac.yml` the same text names the file L1086 looks for:
    // `feed-unavailable` (L674-676), as the TS does.
    let got = client(&base)
        .with_manifest("latest-mac.yml")
        .check(&running())
        .await;
    let message = format!(
        "Cannot parse update info from latest-mac.yml in the latest release artifacts ({base}/filipegarcia/claudius/releases/download/v0.3.330.1/latest-mac.yml): invalid YAML"
    );
    assert_eq!(
        json(&got),
        format!(
            r#"{{"kind":"feed-unavailable","message":{}}}"#,
            serde_json::to_string(&message).unwrap()
        )
    );
}

#[tokio::test]
async fn connection_refused_is_offline() {
    // A port nothing listens on.
    let port = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let got = client(&format!("http://127.0.0.1:{port}"))
        .check(&running())
        .await;
    // Electron's net error text; isTransientNetworkError (L1107-1117) →
    // classifyUpdaterError's `offline` (L302-304), via L682.
    assert_eq!(
        json(&got),
        r#"{"kind":"offline","message":"net::ERR_CONNECTION_REFUSED"}"#
    );
    assert!(is_transient_network_error("net::ERR_CONNECTION_REFUSED"));
    assert_eq!(
        classified("net::ERR_CONNECTION_REFUSED"),
        r#"{"kind":"offline","message":"net::ERR_CONNECTION_REFUSED"}"#
    );
    assert_eq!(got.update, None);
}

// ---- more of the TS's outcomes ------------------------------------------------------

#[tokio::test]
async fn a_feed_that_never_answers_times_out_offline() {
    // Accepts the connection, then says nothing.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let held = tokio::spawn(async move {
        let mut sockets = Vec::new();
        loop {
            let (s, _) = listener.accept().await.unwrap();
            sockets.push(s);
        }
    });
    let start = std::time::Instant::now();
    let got = client(&base)
        .with_timeout(Duration::from_millis(300))
        .check(&running())
        .await;
    assert!(start.elapsed() < Duration::from_secs(10));
    // builder-util-runtime's socket timeout text, `request timed out` in
    // L1115.
    assert_eq!(
        json(&got),
        r#"{"kind":"offline","message":"Request timed out"}"#
    );
    held.abort();
}

#[tokio::test]
async fn no_latest_release_is_feed_unavailable_and_no_tag_an_error() {
    // /releases/latest 404s: getLatestTagName's wrapper keeps `HttpError:
    // 404`, which L1086 reads as a missing manifest.
    let (base, _fx) = serve(&[]).await;
    let got = client(&base).check(&running()).await;
    let message = format!(
        "Unable to find latest version on GitHub ({base}/filipegarcia/claudius/releases/latest), please ensure a production release exists: HttpError: 404 Not Found"
    );
    assert_eq!(
        json(&got),
        format!(
            r#"{{"kind":"feed-unavailable","message":{}}}"#,
            serde_json::to_string(&message).unwrap()
        )
    );

    // A 5xx or a 429 there is GitHub's bad moment (GF117).
    for (code, reason) in [
        (500, "500 Internal Server Error"),
        (504, "504 Gateway Timeout"),
        (429, "429 Too Many Requests"),
    ] {
        let (base, _fx) = serve(&[(LATEST, status(code, "oops"))]).await;
        let got = client(&base).check(&running()).await;
        assert_eq!(
            got.status,
            UpdaterStatus::Offline {
                message: format!(
                    "Unable to find latest version on GitHub ({base}/filipegarcia/claudius/releases/latest), please ensure a production release exists: HttpError: {reason}"
                )
            }
        );
    }

    // JSON without a tag, or no body at all: "No published versions".
    for reply in [ok(r#"{"id":1}"#), ok(""), status(204, "")] {
        let (base, _fx) = serve(&[(LATEST, reply)]).await;
        let got = client(&base).check(&running()).await;
        assert_eq!(
            json(&got),
            r#"{"kind":"error","message":"No published versions on GitHub"}"#
        );
    }

    // Not JSON: the parse error, wrapped.
    let (base, _fx) = serve(&[(LATEST, ok("<html>"))]).await;
    let got = client(&base).check(&running()).await;
    let UpdaterStatus::Error { message } = got.status else {
        panic!("{got:?}")
    };
    assert!(
        message.starts_with(&format!(
            "Unable to find latest version on GitHub ({base}/filipegarcia/claudius/releases/latest), please ensure a production release exists: SyntaxError: "
        )),
        "{message}"
    );
}

#[tokio::test]
async fn a_redirect_loop_is_an_error() {
    let (base, fx) = serve(&[(LATEST, redirect(LATEST))]).await;
    let got = client(&base).check(&running()).await;
    // builder-util-runtime's text, after maxRedirects (10).
    assert_eq!(
        json(&got),
        r#"{"kind":"error","message":"Too many redirects (> 10)"}"#
    );
    assert_eq!(fx.seen.lock().unwrap().len(), 11);
}

#[tokio::test]
async fn a_failing_manifest_request_names_its_url() {
    let (base, _fx) = serve(&[
        (LATEST, latest_json("v0.3.330.1")),
        (
            &download("v0.3.330.1", DEFAULT_MANIFEST),
            status(503, "oops"),
        ),
        (
            &download("v0.3.330.1", "latest-mac.yml"),
            redirect("/cdn/asset?filename=latest-mac.yml"),
        ),
        ("/cdn/asset", status(429, "")),
    ])
    .await;
    // fetchData rethrows the HttpError as it is (its message names the URL).
    let got = client(&base).check(&running()).await;
    assert_eq!(
        got.status,
        UpdaterStatus::Offline {
            message: format!(
                "HttpError: 503 Service Unavailable\nmethod: GET url: {base}/filipegarcia/claudius/releases/download/v0.3.330.1/latest-native-mac.yml"
            )
        }
    );
    // The manifest's name in it blames no release.
    let got = client(&base)
        .with_manifest("latest-mac.yml")
        .check(&running())
        .await;
    assert_eq!(
        got.status,
        UpdaterStatus::Offline {
            message: format!(
                "HttpError: 429 Too Many Requests\nmethod: GET url: {base}/cdn/asset?filename=latest-mac.yml"
            )
        }
    );
}

#[tokio::test]
async fn an_empty_or_versionless_manifest_is_an_error() {
    let (base, _fx) = serve(&[
        (LATEST, latest_json("v0.3.330.1")),
        (&download("v0.3.330.1", DEFAULT_MANIFEST), ok("")),
    ])
    .await;
    // parseUpdateInfo's null rawData.
    let got = client(&base).check(&running()).await;
    assert_eq!(
        got.status,
        UpdaterStatus::Error {
            message: format!(
                "Cannot parse update info from latest-native-mac.yml in the latest release artifacts ({base}/filipegarcia/claudius/releases/download/v0.3.330.1/latest-native-mac.yml): rawData: null"
            )
        }
    );

    for (body, shown) in [
        ("files: []\n", "undefined"),
        ("version: 1.0\n", "1"),
        ("version: 0.3\n", "0.3"),
        ("version: v0.3.330.1\n", "v0.3.330.1"),
        ("version: ~\n", "null"),
        ("version: [1, 2]\n", "1,2"),
        ("version: [1, ~, [2, 3]]\n", "1,,2,3"),
        ("version: true\n", "true"),
        ("version: {a: 1}\n", "[object Object]"),
        ("- 0.3.330\n", "undefined"),
        ("just text\n", "undefined"),
    ] {
        let (base, _fx) = serve(&[
            (LATEST, latest_json("v0.3.330.1")),
            (&download("v0.3.330.1", DEFAULT_MANIFEST), ok(body)),
        ])
        .await;
        let got = client(&base).check(&running()).await;
        // AppUpdater.isUpdateAvailable's text.
        assert_eq!(
            got.status,
            UpdaterStatus::Error {
                message: format!(
                    "This file could not be downloaded, or the latest version (from update server) does not have a valid semver version: \"{shown}\""
                )
            },
            "{body:?}"
        );
    }
}

#[tokio::test]
async fn older_is_up_to_date_and_off_macos_newer_is_manual_download() {
    let (base, _fx) = serve(&[
        (LATEST, latest_json("v0.3.326.9")),
        (
            &download("v0.3.326.9", DEFAULT_MANIFEST),
            ok(&manifest("0.3.326")),
        ),
    ])
    .await;
    // No downgrades (allowDowngrade is false): L853.
    let got = client(&base).check(&running()).await;
    assert_eq!(json(&got), r#"{"kind":"up-to-date","version":"0.3.327.2"}"#);

    let (base, _fx) = serve(&[
        (LATEST, latest_json("v0.3.330.1")),
        (
            &download("v0.3.330.1", DEFAULT_MANIFEST),
            ok(&manifest("0.3.330")),
        ),
    ])
    .await;
    // L805-809.
    let got = client(&base)
        .check(&Running {
            platform: "linux",
            ..running()
        })
        .await;
    assert_eq!(
        json(&got),
        format!(r#"{{"kind":"manual-download","version":"0.3.330.1","url":"{RELEASES_URL}"}}"#)
    );
    assert_eq!(got.update, None);
}

#[tokio::test]
async fn a_tag_whose_semver_differs_from_the_manifest_labels_with_the_manifest() {
    let (base, _fx) = serve(&[
        (LATEST, latest_json("release-2026")),
        (
            &download("release-2026", DEFAULT_MANIFEST),
            ok(&manifest("0.3.330")),
        ),
    ])
    .await;
    let got = client(&base).check(&running()).await;
    // releaseLabel falls back to the semver; no counter (L828).
    assert_eq!(json(&got), r#"{"kind":"available","version":"0.3.330"}"#);
    let target = got.update.unwrap();
    assert_eq!(target.tag, "release-2026");
    assert_eq!(target.target_release, None);
}

#[tokio::test]
async fn a_version_that_reads_as_a_permission_denial_is_blocked_on_macos() {
    // The TS quirk, mirrored: the bad-version message quotes the manifest's
    // `version`, and on darwin "not permitted" anywhere in a message is App
    // Management (L305-315).
    let (base, _fx) = serve(&[
        (LATEST, latest_json("v0.3.330.1")),
        (
            &download("v0.3.330.1", DEFAULT_MANIFEST),
            ok("version: not permitted\n"),
        ),
    ])
    .await;
    let message = "This file could not be downloaded, or the latest version (from update server) does not have a valid semver version: \"not permitted\"";
    let got = client(&base).check(&running()).await;
    assert_eq!(
        got.status,
        UpdaterStatus::BlockedAppManagement {
            message: message.into()
        }
    );
    let got = client(&base)
        .check(&Running {
            platform: "linux",
            ..running()
        })
        .await;
    assert_eq!(
        got.status,
        UpdaterStatus::Error {
            message: message.into()
        }
    );
}

#[tokio::test]
async fn an_invalid_running_version_fails_before_any_request() {
    let (base, fx) = serve(&[(LATEST, latest_json("v0.3.330.1"))]).await;
    let got = client(&base)
        .check(&Running {
            version: "dev",
            ..running()
        })
        .await;
    // AppUpdater's constructor.
    assert_eq!(
        json(&got),
        r#"{"kind":"error","message":"App version is not a valid semver version: \"dev\""}"#
    );
    assert!(fx.seen.lock().unwrap().is_empty());
}

#[tokio::test]
async fn the_tag_and_manifest_name_are_escaped_in_the_url() {
    let tag = "v0.3.330.1 rc/1?x#y";
    let (base, fx) = serve(&[(LATEST, latest_json(tag))]).await;
    let got = client(&base)
        .with_manifest("my manifest?.yml")
        .check(&running())
        .await;
    // The 404 names the manifest: "Cannot find my manifest?.yml in the
    // latest release artifacts".
    assert_eq!(got.status.kind(), "feed-unavailable");
    let seen = fx.seen.lock().unwrap().clone();
    assert_eq!(
        seen[1].path,
        "/filipegarcia/claudius/releases/download/v0.3.330.1%20rc%2F1%3Fx%23y/my%20manifest%3F.yml"
    );
}

// ---- where the feed lives ---------------------------------------------------------

#[test]
fn the_feed_host_moves_only_with_the_dev_switch() {
    let local = Some("http://127.0.0.1:4000");
    assert_eq!(feed_base(None, None), GITHUB_BASE);
    assert_eq!(feed_base(None, local), GITHUB_BASE);
    for off in ["", "0", "false", " 0 "] {
        assert_eq!(feed_base(Some(off), local), GITHUB_BASE, "{off:?}");
    }
    for on in ["1", "true", " yes "] {
        assert_eq!(
            feed_base(Some(on), local),
            "http://127.0.0.1:4000",
            "{on:?}"
        );
    }
    assert_eq!(
        feed_base(Some("1"), Some(" https://feed.example/ ")),
        "https://feed.example"
    );
    // Only a bare http(s) origin.
    for bad in [
        "",
        "ftp://127.0.0.1",
        "file:///tmp/feed",
        "127.0.0.1:4000",
        "http://127.0.0.1:4000/sub",
        "http://127.0.0.1:4000/?q=1",
        "http://127.0.0.1:4000/#f",
        "http://user:pw@127.0.0.1:4000",
        "http://:pw@127.0.0.1:4000",
        "http://user@127.0.0.1:4000",
        "not a url",
    ] {
        assert_eq!(feed_base(Some("1"), Some(bad)), GITHUB_BASE, "{bad:?}");
    }
    assert_eq!(feed_base(Some("1"), None), GITHUB_BASE);
    // Trimmed as a Rust string (the URL parser alone keeps an NBSP).
    assert_eq!(
        feed_base(Some("1"), Some("\u{a0}http://127.0.0.1:4000\u{a0}")),
        "http://127.0.0.1:4000"
    );
}

#[test]
fn the_client_reads_the_env_once_and_builds_the_feed_urls() {
    let prod = FeedClient::from_env(|name| {
        (name == "CLAUDIUS_DEV_UPDATE_FEED_BASE").then(|| "http://127.0.0.1:1".to_string())
    });
    assert_eq!(prod.base(), "https://github.com");
    assert_eq!(prod.manifest(), "latest-native-mac.yml");
    assert_eq!(
        prod.latest_url(),
        "https://github.com/filipegarcia/claudius/releases/latest"
    );
    assert_eq!(
        prod.manifest_url("v0.3.330.1").unwrap(),
        "https://github.com/filipegarcia/claudius/releases/download/v0.3.330.1/latest-native-mac.yml"
    );
    // releaseAssetUrl's URL on github.com; the same path on a dev feed.
    assert_eq!(
        prod.asset_url("v0.3.330.1", "Claudius Native-0.3.330-mac-arm64.zip")
            .unwrap(),
        "https://github.com/filipegarcia/claudius/releases/download/v0.3.330.1/Claudius%20Native-0.3.330-mac-arm64.zip"
    );
    assert_eq!(
        prod.asset_url("0.3.330", "a.zip").unwrap(),
        "https://github.com/filipegarcia/claudius/releases/download/v0.3.330/a.zip"
    );
    let dev = client("http://localhost:4000").with_manifest("latest-mac.yml");
    assert_eq!(dev.base(), "http://localhost:4000");
    assert_eq!(
        dev.manifest_url("v1").unwrap(),
        "http://localhost:4000/filipegarcia/claudius/releases/download/v1/latest-mac.yml"
    );
    assert_eq!(
        dev.asset_url("v1", "a.zip").unwrap(),
        "http://localhost:4000/filipegarcia/claudius/releases/download/v1/a.zip"
    );
    // The process env: CLAUDIUS_DEV isn't set under clean-env, so github.
    if std::env::var_os("CLAUDIUS_DEV").is_none() {
        assert_eq!(FeedClient::from_process_env().base(), GITHUB_BASE);
    }
}

// ---- the decision, without a feed -------------------------------------------------

/// node-semver 7.7.4 (electron-updater's): `[latest, current, parse(latest)
/// ok, eq, gt]`, recorded with par/9a-U19c/scratch/semver-check.mjs.
const SEMVER: &[(&str, &str, bool, bool, bool)] = &[
    ("0.3.328", "0.3.327", true, false, true),
    ("0.3.327", "0.3.327", true, true, false),
    ("0.3.326", "0.3.327", true, false, false),
    ("v0.3.328", "0.3.327", true, false, true),
    (" 0.3.328 ", "0.3.327", true, false, true),
    ("V0.3.328", "0.3.327", false, false, false),
    ("=0.3.328", "0.3.327", false, false, false),
    ("0.3.328.1", "0.3.327", false, false, false),
    ("0.3", "0.3.327", false, false, false),
    ("1.0.0-beta.1", "0.3.327", true, false, true),
    ("0.3.327-beta.1", "0.3.327", true, false, false),
    ("0.3.328-beta.1", "0.3.327", true, false, true),
    ("0.3.327+build.5", "0.3.327", true, true, false),
    ("0.3.328+build.5", "0.3.327", true, false, true),
    ("0.3.327-rc.2", "0.3.327-rc.10", true, false, false),
    ("0.3.327-rc.10", "0.3.327-rc.2", true, false, true),
    ("0.3.327-alpha", "0.3.327-1", true, false, true),
    ("0.3.327-alpha.1", "0.3.327-alpha", true, false, true),
    ("01.3.328", "0.3.327", false, false, false),
    ("0.3.328-01", "0.3.327", false, false, false),
    ("9007199254740991.0.0", "0.3.327", true, false, true),
    ("9007199254740992.0.0", "0.3.327", false, false, false),
    ("0.9007199254740992.0", "0.3.327", false, false, false),
    ("0.0.9007199254740992", "0.3.327", false, false, false),
    ("0.9007199254740991.0", "0.3.327", true, false, true),
    ("0.3.328\u{a0}", "0.3.327", true, false, true),
    ("\u{feff}0.3.328", "0.3.327", true, false, true),
    ("\u{85}0.3.328", "0.3.327", false, false, false),
    ("vv0.3.328", "0.3.327", false, false, false),
    ("", "0.3.327", false, false, false),
    ("0.3.328-", "0.3.327", false, false, false),
    ("0.3.328+", "0.3.327", false, false, false),
    ("1.2.3-a..b", "0.3.327", false, false, false),
    ("1.2.3-a_b", "0.3.327", false, false, false),
    ("\u{ff11}.2.3", "0.3.327", false, false, false),
];

#[test]
fn versions_compare_as_node_semver() {
    for &(latest, current, parses, eq, gt) in SEMVER {
        let l = js_semver(latest);
        assert_eq!(l.is_some(), parses, "parse {latest:?}");
        let (Some(l), Some(c)) = (l, js_semver(current)) else {
            continue;
        };
        assert_eq!(
            l.cmp_precedence(&c).is_eq(),
            eq,
            "eq {latest:?} {current:?}"
        );
        assert_eq!(
            l.cmp_precedence(&c).is_gt(),
            gt,
            "gt {latest:?} {current:?}"
        );
    }
    // MAX_LENGTH 256, counted before the trim.
    let at = format!("1.2.3-{}", "a".repeat(250));
    assert!(js_semver(&at).is_some());
    assert!(js_semver(&format!("{at}a")).is_none());
    assert!(js_semver(&format!(" {at}")).is_none());
}

/// A semver-equal manifest with build metadata goes to the re-release check
/// with its version verbatim, which then doesn't equal the running one.
#[test]
fn decide_uses_the_manifest_version_verbatim() {
    let current = js_semver("0.3.327").unwrap();
    let m = parse_manifest("version: 0.3.327+b\n").unwrap();
    let got = decide("v0.3.327.9", &m, &current, &running()).unwrap();
    assert_eq!(
        got.status,
        UpdaterStatus::UpToDate {
            version: "0.3.327.2".into()
        }
    );
    // `v`-prefixed and padded versions are newer, and label as they are.
    let m = parse_manifest("version: ' v0.3.330 '\n").unwrap();
    let got = decide("v0.3.330.1", &m, &current, &running()).unwrap();
    assert_eq!(
        got.status,
        UpdaterStatus::Available {
            version: " v0.3.330 ".into()
        }
    );
    assert_eq!(got.update.unwrap().target_release, None);
}

#[test]
fn manifest_parsing() {
    // An empty mapping parses; so do documents that aren't mappings (as
    // empty ones); a syntax error doesn't.
    assert_eq!(parse_manifest("{}\n").unwrap().len(), 0);
    assert_eq!(parse_manifest("- a\n").unwrap().len(), 0);
    assert_eq!(parse_manifest("hello\n").unwrap().len(), 0);
    assert_eq!(parse_manifest("").unwrap().len(), 0);
    assert!(parse_manifest("version: [1\n").is_none());
    assert!(parse_manifest("a: 1\na: 2\n").is_none());
    // A value aliased inside itself can't become JSON.
    assert!(parse_manifest("a: &x\n  b: *x\n").is_none());
    assert_eq!(
        parse_manifest("version: 0.3.330\n").unwrap()["version"],
        "0.3.330"
    );

    // `files`: entries with a string url; sha512 when a string, size when a
    // whole non-negative number.
    let m = parse_manifest(
        "files:\n  - url: a.zip\n    sha512: s\n    size: 12\n  - url: 7\n  - sha512: t\n  - url: b.dmg\n    sha512: 3\n    size: -1\n  - url: c.zip\n    size: 1.5\n  - url: d.zip\n    size: 9007199254740991\n  - url: e.zip\n    size: 9007199254740992\n  - url: f.zip\n    size: '12'\n  - url: g.zip\n    size: 0\n",
    )
    .unwrap();
    assert_eq!(
        manifest_files(&m),
        vec![
            ReleaseFile {
                url: "a.zip".into(),
                sha512: Some("s".into()),
                size: Some(12),
                signature: None,
            },
            ReleaseFile {
                url: "b.dmg".into(),
                sha512: None,
                size: None,
                signature: None,
            },
            ReleaseFile {
                url: "c.zip".into(),
                sha512: None,
                size: None,
                signature: None,
            },
            ReleaseFile {
                url: "d.zip".into(),
                sha512: None,
                size: Some(9_007_199_254_740_991),
                signature: None,
            },
            ReleaseFile {
                url: "e.zip".into(),
                sha512: None,
                size: None,
                signature: None,
            },
            ReleaseFile {
                url: "f.zip".into(),
                sha512: None,
                size: None,
                signature: None,
            },
            ReleaseFile {
                url: "g.zip".into(),
                sha512: None,
                size: Some(0),
                signature: None,
            },
        ]
    );
    assert!(manifest_files(&parse_manifest("files: x\n").unwrap()).is_empty());
    assert!(manifest_files(&parse_manifest("version: 1.0.0\n").unwrap()).is_empty());
}

#[test]
fn check_errors_classify_as_updater_ts() {
    // A network error before a missing manifest before no feed.
    assert_eq!(
        classify_check_error(
            "Cannot find latest-mac.yml: net::ERR_TIMED_OUT ENOENT",
            "darwin"
        )
        .kind(),
        "offline"
    );
    assert_eq!(
        classify_check_error("Cannot find latest-mac.yml ... ENOENT", "darwin").kind(),
        "feed-unavailable"
    );
    assert_eq!(
        classify_check_error("ENOENT: app-update.yml", "darwin"),
        UpdaterStatus::Idle
    );
    assert_eq!(
        classify_check_error("net::ERR_TIMED_OUT", "darwin").kind(),
        "offline"
    );
    assert_eq!(
        classify_check_error("EPERM: operation not permitted", "darwin").kind(),
        "blocked-app-management"
    );
    assert_eq!(
        classify_check_error("EPERM: operation not permitted", "linux").kind(),
        "error"
    );
    assert_eq!(
        classify_check_error("net::ERR_CERT_INVALID", "darwin").kind(),
        "error"
    );
}
