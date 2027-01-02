//! A picture that is forgotten when nothing shows it any more (GF669).
//!
//! GPUI keeps what it decoded, and a texture in each window that drew it,
//! until told otherwise. A view holds a [`Picture`]; when the last clone of
//! it goes (its tab, page or chip closed), both are freed. Equal pictures
//! share one.
//!
//! An SVG is drawn again, larger, when a window shows it at a higher scale
//! (the page zoom, a denser display), so it stays sharp (GF612).

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};

use futures::StreamExt as _;
use futures::channel::mpsc;
use gpui_kit::{
    App, Asset, AssetLogger, Global, Image, ImageCacheError, ImageFormat, ImageSource, Img,
    PictureFit, RenderImage, SvgLimits, Window, img, picture_is_turned,
};

/// For a small box a picture is cropped to: a chip, a prompt's thumbnail.
pub const CHIP: PictureFit = PictureFit {
    short: 128,
    long: 512,
    pixels: 1 << 24,
};

/// For a tile of a grid.
pub const TILE: PictureFit = PictureFit {
    short: 512,
    long: 2048,
    pixels: 1 << 24,
};

/// The format of a picture's bytes, as a browser reads it: their own
/// signature, whatever they are declared as, then what the first of
/// `declared` (a MIME type or a file name's extension) that is known says
/// (GF903).
pub fn picture_format(bytes: &[u8], declared: &[&str]) -> Option<ImageFormat> {
    signature(bytes)
        .or_else(|| declared.iter().find_map(|d| declared_format(d)))
        .or_else(|| {
            let head = String::from_utf8_lossy(&bytes[..bytes.len().min(1024)]);
            head.contains("<svg").then_some(ImageFormat::Svg)
        })
}

fn signature(b: &[u8]) -> Option<ImageFormat> {
    if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(ImageFormat::Png)
    } else if b.starts_with(&[0xff, 0xd8, 0xff]) {
        Some(ImageFormat::Jpeg)
    } else if b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a") {
        Some(ImageFormat::Gif)
    } else if b.len() >= 12 && &b[..4] == b"RIFF" && &b[8..12] == b"WEBP" {
        Some(ImageFormat::Webp)
    } else if b.starts_with(b"BM") {
        Some(ImageFormat::Bmp)
    } else if b.starts_with(b"II*\0") || b.starts_with(b"MM\0*") {
        Some(ImageFormat::Tiff)
    } else if b.starts_with(&[0, 0, 1, 0]) {
        Some(ImageFormat::Ico)
    } else {
        None
    }
}

fn declared_format(declared: &str) -> Option<ImageFormat> {
    let name = declared.split(';').next()?.trim().to_ascii_lowercase();
    Some(match name.strip_prefix("image/").unwrap_or(&name) {
        "png" => ImageFormat::Png,
        "jpeg" | "jpg" => ImageFormat::Jpeg,
        "webp" => ImageFormat::Webp,
        "gif" => ImageFormat::Gif,
        "svg+xml" | "svg" => ImageFormat::Svg,
        "bmp" => ImageFormat::Bmp,
        "tiff" | "tif" => ImageFormat::Tiff,
        "x-icon" | "vnd.microsoft.icon" | "ico" => ImageFormat::Ico,
        _ => return None,
    })
}

/// The encoded bytes' id, and the size it is decoded for.
type Key = (u64, PictureFit);

/// See the module docs.
#[derive(Clone)]
pub struct Picture(Arc<Shown>);

struct Shown {
    load: Load,
    /// An SVG made for the size it is drawn at.
    sized: bool,
    /// The largest scale it was asked for at ([`svg_scale`]); 0 before.
    scale: AtomicU32,
    /// What a window drew.
    drawn: Mutex<Option<Arc<RenderImage>>>,
    turned: OnceLock<bool>,
    gone: mpsc::UnboundedSender<Gone>,
}

struct Gone {
    load: Load,
    scale: u32,
    drawn: Option<Arc<RenderImage>>,
}

impl Drop for Shown {
    fn drop(&mut self) {
        let drawn = self.drawn.get_mut().unwrap_or_else(PoisonError::into_inner);
        // No receiver: the app is gone.
        let _ = self.gone.unbounded_send(Gone {
            load: self.load.clone(),
            scale: self.scale.load(Relaxed),
            drawn: drawn.take(),
        });
    }
}

impl PartialEq for Picture {
    fn eq(&self, other: &Self) -> bool {
        self.0.load.key == other.0.load.key
    }
}

impl std::fmt::Debug for Picture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Picture").field(&self.0.load.key.0).finish()
    }
}

impl Picture {
    /// `image`, decoded for `fit` when first drawn.
    pub fn open(image: Arc<Image>, fit: PictureFit, cx: &mut App) -> Self {
        Self::shown(image, fit, false, cx)
    }

    /// An SVG already made for the window it is drawn in: not drawn larger
    /// for its scale.
    pub fn open_sized(image: Arc<Image>, cx: &mut App) -> Self {
        Self::shown(image, PictureFit::FULL, true, cx)
    }

    fn shown(image: Arc<Image>, fit: PictureFit, sized: bool, cx: &mut App) -> Self {
        if !cx.has_global::<Pictures>() {
            Pictures::start(cx);
        }
        let key = (image.id(), fit);
        let pictures = cx.global_mut::<Pictures>();
        if let Some(shown) = pictures.by_key.get(&key).and_then(Weak::upgrade) {
            return Self(shown);
        }
        let shown = Arc::new(Shown {
            load: Load {
                key,
                image,
                scale: 1,
            },
            sized,
            scale: AtomicU32::new(0),
            drawn: Mutex::default(),
            turned: OnceLock::new(),
            gone: pictures.gone.clone(),
        });
        pictures.by_key.insert(key, Arc::downgrade(&shown));
        Self(shown)
    }

    /// The same picture as large as anything is drawn.
    pub fn full(&self, cx: &mut App) -> Self {
        if self.0.load.key.1 == PictureFit::FULL {
            return self.clone();
        }
        Self::open(self.0.load.image.clone(), PictureFit::FULL, cx)
    }

    /// The encoded picture.
    pub fn image(&self) -> &Arc<Image> {
        &self.0.load.image
    }

    /// Whether it is shown on its side, its width being the height its
    /// header names (GF906).
    pub fn is_turned(&self) -> bool {
        *self
            .0
            .turned
            .get_or_init(|| picture_is_turned(self.0.load.image.bytes()))
    }

    /// How many are held now (for the tests).
    pub fn count(cx: &App) -> usize {
        let held = |p: &Pictures| p.by_key.values().filter(|w| w.strong_count() > 0).count();
        cx.try_global::<Pictures>().map_or(0, held)
    }

    /// What was drawn of it, if anything.
    pub fn drawn(&self) -> Option<Arc<RenderImage>> {
        self.0.lock().clone()
    }

    /// The element that draws it, keeping it meanwhile.
    pub fn img(&self) -> Img {
        let picture = self.clone();
        img(ImageSource::Custom(Arc::new(move |window, cx| {
            picture.load(window, cx)
        })))
    }

    /// What to draw, once decoded: an [`ImageSource::Custom`]'s answer.
    pub fn load(
        &self,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Result<Arc<RenderImage>, ImageCacheError>> {
        let want = match picture_format(self.0.load.image.bytes(), &[]) {
            Some(ImageFormat::Svg) if !self.0.sized => svg_scale(window.scale_factor()),
            _ => 1,
        };
        let scale = self.0.scale.fetch_max(want, Relaxed).max(want);
        let load = self.0.load.at(scale);
        let got = window.use_asset::<AssetLogger<Decode>>(&load, cx);
        let mut shown = self.0.lock();
        match &got {
            Some(Ok(drawn)) => {
                let old = shown.replace(drawn.clone());
                // Another window may show it still: it draws anew.
                if let Some(old) = old.filter(|old| old.id != drawn.id) {
                    let load = self.0.load.clone();
                    cx.defer(move |cx| {
                        for s in 1..scale {
                            cx.remove_asset::<AssetLogger<Decode>>(&load.at(s));
                        }
                        cx.drop_image(old, None);
                        cx.refresh_windows();
                    });
                }
                got
            }
            // The smaller one until then.
            _ => shown.clone().map(Ok).or(got),
        }
    }
}

/// How many times its own size an SVG is drawn for a window's scale factor,
/// halved as GPUI draws it at twice that. Whole, so that few zoom steps draw
/// it again.
fn svg_scale(scale_factor: f32) -> u32 {
    (scale_factor / 2.).ceil().clamp(1., 8.) as u32
}

impl Shown {
    fn lock(&self) -> std::sync::MutexGuard<'_, Option<Arc<RenderImage>>> {
        self.drawn.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The pictures some view holds.
struct Pictures {
    by_key: HashMap<Key, Weak<Shown>>,
    gone: mpsc::UnboundedSender<Gone>,
}

impl Global for Pictures {}

impl Pictures {
    fn start(cx: &mut App) {
        let (gone, mut dropped) = mpsc::unbounded();
        cx.set_global(Self {
            by_key: HashMap::new(),
            gone,
        });
        // Freed outside any window's update, so that every window is reached.
        cx.spawn(async move |cx| {
            while let Some(gone) = dropped.next().await {
                cx.update(|cx| Self::free(gone, cx));
            }
        })
        .detach();
    }

    fn free(gone: Gone, cx: &mut App) {
        let by_key = &mut cx.global_mut::<Self>().by_key;
        // Opened again meanwhile: the new one frees it.
        if let Some(shown) = by_key.get(&gone.load.key).and_then(Weak::upgrade) {
            let mut drawn = shown.lock();
            shown.scale.fetch_max(gone.scale, Relaxed);
            if drawn.is_none() {
                *drawn = gone.drawn;
            }
            return;
        }
        by_key.remove(&gone.load.key);
        for s in 1..=gone.scale.max(1) {
            cx.remove_asset::<AssetLogger<Decode>>(&gone.load.at(s));
        }
        if let Some(drawn) = gone.drawn {
            cx.drop_image(drawn, None);
        }
    }
}

#[derive(Clone)]
struct Load {
    key: Key,
    image: Arc<Image>,
    /// See [`svg_scale`]; 1 for any other format.
    scale: u32,
}

impl Load {
    fn at(&self, scale: u32) -> Self {
        Self {
            scale,
            ..self.clone()
        }
    }
}

impl Hash for Load {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.key.hash(state);
        self.scale.hash(state);
    }
}

enum Decode {}

impl Asset for Decode {
    type Source = Load;
    type Output = Result<Arc<RenderImage>, ImageCacheError>;

    fn load(source: Load, cx: &mut App) -> impl Future<Output = Self::Output> + Send + 'static {
        let renderer = cx.svg_renderer();
        async move {
            if source.scale > 1 {
                return renderer
                    .render_limited(
                        source.image.bytes(),
                        source.scale as f32,
                        source.key.1,
                        SvgLimits::DEFAULT,
                    )
                    .map_err(Into::into);
            }
            source
                .image
                .to_image_data_within(renderer, source.key.1)
                .map_err(Into::into)
        }
    }
}
