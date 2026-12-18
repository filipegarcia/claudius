//! [`FixtureAssetsData`]: the page's data from memory, for the tests and
//! the screenshots. It keeps the project's rows and their uses, the
//! Account scope's rows, the image bytes, and every call; it filters and
//! pages as `listAssets` does (type, `q` as a hash prefix or a session id,
//! newest first, 60 a page, the cursor); the list and the delete can be
//! made to fail, and the list, the uses and the delete held back (to see
//! "loading…", "Loading…" and "Deleting…").

use std::collections::BTreeMap;
use std::io::Cursor;
use std::sync::{Arc, Mutex};

use futures::channel::oneshot;
use futures::future::{BoxFuture, FutureExt as _};

use crate::data::AssetsData;
use crate::page::{LIMIT, ListQuery, Listing};
use crate::types::{AssetRow, Scope, TypeFilter, UseRow};
use crate::view::RouteInfo;

/// The demo workspace's root.
pub const DEMO_CWD: &str = "/Users/demo/src/claudius";
/// The demo workspace's id (the shell fixture's first workspace).
pub const DEMO_WORKSPACE: &str = "wks_3f2a9c81d0e4";

/// The route on [`DEMO_WORKSPACE`]: what the tests and the screenshots
/// sync the screen to.
pub fn demo_route() -> RouteInfo {
    RouteInfo {
        workspace: DEMO_WORKSPACE.into(),
        cwd: DEMO_CWD.into(),
    }
}

/// The demo's "now" (a fixed instant).
pub const DEMO_NOW: f64 = 1_795_723_200_000.0;

/// A request the page made.
#[derive(Clone, Debug, PartialEq)]
pub enum Call {
    List(ListQuery),
    More(ListQuery),
    Uses { cwd: String, hash: String },
    Delete { cwd: String, hash: String },
    Image { cwd: String, hash: String },
}

/// The answers that can be held back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gate {
    List,
    /// Load more.
    More,
    Uses,
    Delete,
}

struct State {
    rows: Vec<AssetRow>,
    account: Vec<AssetRow>,
    uses: BTreeMap<String, Vec<UseRow>>,
    images: BTreeMap<String, (Vec<u8>, String)>,
    list_error: Option<String>,
    delete_ok: bool,
    page_size: usize,
    held: Vec<(Gate, oneshot::Sender<()>)>,
    holding: Vec<Gate>,
    calls: Vec<Call>,
}

/// See the module docs. Clones share their state.
#[derive(Clone)]
pub struct FixtureAssetsData {
    state: Arc<Mutex<State>>,
}

impl Default for FixtureAssetsData {
    fn default() -> Self {
        Self::empty()
    }
}

/// A PNG of `w × h` drawn from `f(x, y)`.
pub fn png(w: u32, h: u32, f: impl Fn(u32, u32) -> [u8; 3]) -> Vec<u8> {
    let img = image::RgbImage::from_fn(w, h, |x, y| image::Rgb(f(x, y)));
    let mut out = Vec::new();
    img.write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
        .expect("a PNG in memory");
    out
}

/// A demo hash: 64 hex digits from a seed.
pub fn demo_hash(seed: u32) -> String {
    let mut s = String::new();
    let mut x = seed.wrapping_mul(2_654_435_761).wrapping_add(12345);
    while s.len() < 64 {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        s.push_str(&format!("{x:08x}"));
    }
    s.truncate(64);
    s
}

/// An image row of the demo project.
pub fn image_row(seed: u32, w: f64, h: f64, size: f64, ago_ms: f64, uses: f64) -> AssetRow {
    AssetRow {
        hash: demo_hash(seed),
        media_type: "image/png".into(),
        size_bytes: size,
        width: Some(w),
        height: Some(h),
        first_seen_ms: DEMO_NOW - ago_ms - 86_400_000.0,
        last_seen_ms: DEMO_NOW - ago_ms,
        uses,
        cwd: Some(DEMO_CWD.into()),
    }
}

/// A file row of the demo project.
pub fn file_row(seed: u32, media_type: &str, size: f64, ago_ms: f64) -> AssetRow {
    AssetRow {
        hash: demo_hash(seed),
        media_type: media_type.into(),
        size_bytes: size,
        width: None,
        height: None,
        first_seen_ms: DEMO_NOW - ago_ms,
        last_seen_ms: DEMO_NOW - ago_ms,
        uses: 1.0,
        cwd: Some(DEMO_CWD.into()),
    }
}

/// The demo's picture for a seed: a two-color gradient with a band.
fn picture(seed: u32, w: u32, h: u32) -> Vec<u8> {
    let palette: [([u8; 3], [u8; 3]); 6] = [
        ([56, 189, 248], [99, 102, 241]),
        ([251, 191, 36], [239, 68, 68]),
        ([52, 211, 153], [14, 116, 144]),
        ([244, 114, 182], [124, 58, 237]),
        ([226, 232, 240], [71, 85, 105]),
        ([163, 230, 53], [22, 101, 52]),
    ];
    let (a, b) = palette[seed as usize % palette.len()];
    png(w, h, move |x, y| {
        let t = (x + y) as f32 / (w + h) as f32;
        let mix = |i: usize| (a[i] as f32 * (1.0 - t) + b[i] as f32 * t) as u8;
        let band = (y * 5 / h.max(1)).is_multiple_of(2) && x * 4 / w.max(1) == 1;
        if band {
            [255, 255, 255]
        } else {
            [mix(0), mix(1), mix(2)]
        }
    })
}

impl FixtureAssetsData {
    /// No assets anywhere.
    pub fn empty() -> Self {
        FixtureAssetsData {
            state: Arc::new(Mutex::new(State {
                rows: Vec::new(),
                account: Vec::new(),
                uses: BTreeMap::new(),
                images: BTreeMap::new(),
                list_error: None,
                delete_ok: true,
                page_size: LIMIT.parse().unwrap_or(60),
                held: Vec::new(),
                holding: Vec::new(),
                calls: Vec::new(),
            })),
        }
    }

    /// The demo project: nine screenshots, a PDF and a binary file, with
    /// their uses, and two rows of another project on the Account scope.
    pub fn demo() -> Self {
        let f = Self::empty();
        let hour = 3_600_000.0;
        let shots = [
            (1, 1440., 900., 182_734., 0.5, 3.),
            (2, 1280., 800., 96_210., 2., 1.),
            (3, 800., 800., 48_133., 5., 2.),
            (4, 1920., 1080., 1_536_000., 26., 1.),
            (5, 640., 480., 31_744., 30., 4.),
            (6, 390., 844., 120_832., 49., 1.),
            (7, 1024., 768., 1_280., 72., 1.),
            (8, 2560., 1440., 2_411_725., 98., 2.),
            (9, 512., 512., 812., 140., 1.),
        ];
        for (seed, w, h, size, ago, uses) in shots {
            let row = image_row(seed, w, h, size, ago * hour, uses);
            let (pw, ph) = ((w / 8.0) as u32, (h / 8.0) as u32);
            f.put_image(row, picture(seed, pw, ph));
        }
        f.put_row(file_row(10, "application/pdf", 254_115., 4. * hour));
        f.put_row(file_row(11, "application/octet-stream", 3_200., 60. * hour));
        for (seed, sessions) in [(1u32, 3usize), (3, 2), (5, 4), (8, 2), (2, 1)] {
            let hash = demo_hash(seed);
            let uses = (0..sessions)
                .map(|i| UseRow {
                    session_id: format!("{:08x}-4e1c-4b8a-9d3f-{:012x}", 0x3fa8_5f64 + i, i),
                    message_uuid: format!("msg-{seed}-{i}"),
                    ordinal: (i % 2 + 1) as f64,
                    occurred_ms: DEMO_NOW - (i as f64 + 0.5) * 7.0 * hour,
                })
                .collect();
            f.set_uses(&hash, uses);
        }
        f.set_uses(&demo_hash(10), Vec::new());
        let other = "-Users-demo-src-website";
        for (seed, ago) in [(21u32, 1.0), (22, 200.0)] {
            let mut row = image_row(seed, 1200., 630., 88_000., ago * hour, 1.);
            row.cwd = Some(other.into());
            f.state.lock().unwrap().account.push(row);
        }
        f
    }

    /// Adds a project row.
    pub fn put_row(&self, row: AssetRow) {
        self.state.lock().unwrap().rows.push(row);
    }

    /// Adds a project row and its bytes.
    pub fn put_image(&self, row: AssetRow, bytes: Vec<u8>) {
        let mut s = self.state.lock().unwrap();
        s.images
            .insert(row.hash.clone(), (bytes, row.media_type.clone()));
        s.rows.push(row);
    }

    pub fn set_uses(&self, hash: &str, uses: Vec<UseRow>) {
        self.state.lock().unwrap().uses.insert(hash.into(), uses);
    }

    /// The project's rows now.
    pub fn rows(&self) -> Vec<AssetRow> {
        self.state.lock().unwrap().rows.clone()
    }

    /// The page size (60, as the route's `limit`).
    pub fn set_page_size(&self, n: usize) {
        self.state.lock().unwrap().page_size = n;
    }

    /// Makes the list fail with `message` (`None`: answer again).
    pub fn fail_list(&self, message: Option<&str>) {
        self.state.lock().unwrap().list_error = message.map(str::to_owned);
    }

    /// Makes the delete answer not ok.
    pub fn fail_delete(&self, fail: bool) {
        self.state.lock().unwrap().delete_ok = !fail;
    }

    /// Holds the gate's answers back until [`Self::release`].
    pub fn hold(&self, gate: Gate) {
        self.state.lock().unwrap().holding.push(gate);
    }

    /// Lets the gate's held answers through (and stops holding it).
    pub fn release(&self, gate: Gate) {
        let mut s = self.state.lock().unwrap();
        s.holding.retain(|g| *g != gate);
        let held = std::mem::take(&mut s.held);
        for (g, tx) in held {
            if g == gate {
                let _ = tx.send(());
            } else {
                s.held.push((g, tx));
            }
        }
    }

    /// Every call so far.
    pub fn calls(&self) -> Vec<Call> {
        self.state.lock().unwrap().calls.clone()
    }

    fn log(&self, call: Call) {
        self.state.lock().unwrap().calls.push(call);
    }

    fn gate(&self, gate: Gate) -> Option<oneshot::Receiver<()>> {
        let mut s = self.state.lock().unwrap();
        if !s.holding.contains(&gate) {
            return None;
        }
        let (tx, rx) = oneshot::channel();
        s.held.push((gate, tx));
        Some(rx)
    }

    /// `listAssets` over the rows.
    fn listing(&self, q: &ListQuery) -> Listing {
        let s = self.state.lock().unwrap();
        let source = match q.scope {
            Scope::Project => &s.rows,
            Scope::Account => &s.account,
        };
        let mut rows: Vec<AssetRow> = source
            .iter()
            .filter(|r| match q.type_filter {
                TypeFilter::All => true,
                TypeFilter::Image => r.is_image(),
                TypeFilter::File => !r.is_image(),
            })
            .filter(|r| {
                q.q.is_empty()
                    || r.hash.starts_with(&q.q)
                    || (q.scope == Scope::Project
                        && s.uses
                            .get(&r.hash)
                            .is_some_and(|u| u.iter().any(|u| u.session_id.contains(&q.q))))
            })
            .filter(|r| q.cursor.is_none_or(|c| r.last_seen_ms < c))
            .cloned()
            .collect();
        rows.sort_by(|a, b| b.last_seen_ms.total_cmp(&a.last_seen_ms));
        rows.truncate(s.page_size);
        let next = (rows.len() == s.page_size)
            .then(|| rows.last().map(|r| r.last_seen_ms))
            .flatten();
        (rows, next)
    }
}

impl AssetsData for FixtureAssetsData {
    fn list(&self, query: &ListQuery) -> BoxFuture<'static, Result<Listing, String>> {
        self.log(Call::List(query.clone()));
        let gate = self.gate(Gate::List);
        let this = self.clone();
        let query = query.clone();
        async move {
            if let Some(rx) = gate {
                let _ = rx.await;
            }
            let error = this.state.lock().unwrap().list_error.clone();
            match error {
                Some(e) => Err(e),
                None => Ok(this.listing(&query)),
            }
        }
        .boxed()
    }

    fn more(&self, query: &ListQuery) -> BoxFuture<'static, Option<Listing>> {
        self.log(Call::More(query.clone()));
        let page = self.listing(query);
        let gate = self.gate(Gate::More);
        async move {
            if let Some(rx) = gate {
                let _ = rx.await;
            }
            Some(page)
        }
        .boxed()
    }

    fn uses(&self, cwd: &str, hash: &str) -> BoxFuture<'static, Option<Vec<UseRow>>> {
        self.log(Call::Uses {
            cwd: cwd.into(),
            hash: hash.into(),
        });
        let gate = self.gate(Gate::Uses);
        let this = self.clone();
        let hash = hash.to_owned();
        async move {
            if let Some(rx) = gate {
                let _ = rx.await;
            }
            let uses = this.state.lock().unwrap().uses.get(&hash).cloned();
            Some(uses.unwrap_or_default())
        }
        .boxed()
    }

    fn delete(&self, cwd: &str, hash: &str) -> BoxFuture<'static, bool> {
        self.log(Call::Delete {
            cwd: cwd.into(),
            hash: hash.into(),
        });
        let gate = self.gate(Gate::Delete);
        let this = self.clone();
        let hash = hash.to_owned();
        async move {
            if let Some(rx) = gate {
                let _ = rx.await;
            }
            let mut s = this.state.lock().unwrap();
            if !s.delete_ok {
                return false;
            }
            let before = s.rows.len();
            s.rows.retain(|r| r.hash != hash);
            s.images.remove(&hash);
            s.uses.remove(&hash);
            // The route answers 404 for a hash it doesn't have.
            s.rows.len() < before
        }
        .boxed()
    }

    fn image(&self, cwd: &str, hash: &str) -> BoxFuture<'static, Option<(Vec<u8>, String)>> {
        self.log(Call::Image {
            cwd: cwd.into(),
            hash: hash.into(),
        });
        // The Account rows' cwd is a folder name, which the route refuses.
        let got = if cwd.starts_with('/') {
            self.state.lock().unwrap().images.get(hash).cloned()
        } else {
            None
        };
        async move { got }.boxed()
    }
}
