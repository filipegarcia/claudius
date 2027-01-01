//! Claudius GF1124: how much an SVG takes to draw at a size, measured on the
//! parsed tree the way resvg walks it, so that a picture is drawn at the
//! largest size that keeps to [`SvgLimits`].

use resvg::tiny_skia::Transform;
use usvg::filter::Kind;

/// What drawing one SVG may take.
#[derive(Clone, Copy, Debug)]
pub struct SvgLimits {
    /// Pixels written, one pass over a pixel being one.
    pub work: f64,
    /// Pixels held at the same time besides the picture: layers, filter
    /// results, pattern tiles and decoded pictures.
    pub held: f64,
}

impl SvgLimits {
    /// A few seconds on a background thread, and 512 MB.
    pub const DEFAULT: Self = Self {
        work: 2.0e9,
        held: (1u64 << 27) as f64,
    };
}

/// What visiting a node takes, whatever its size.
const NODE: f64 = 500.;

/// A rectangle in the pixels of the layer being drawn.
#[derive(Clone, Copy)]
struct Area {
    left: f64,
    top: f64,
    right: f64,
    bottom: f64,
}

impl Area {
    fn sized(width: f64, height: f64) -> Self {
        Self {
            left: 0.,
            top: 0.,
            right: width,
            bottom: height,
        }
    }

    /// As far as resvg lets a layer reach past a picture this large.
    fn widened(self) -> Self {
        let (width, height) = (self.right - self.left, self.bottom - self.top);
        Self {
            left: self.left - 2. * width,
            top: self.top - 2. * height,
            right: self.right + 2. * width,
            bottom: self.bottom + 2. * height,
        }
    }

    fn of(rect: usvg::Rect, ts: Transform) -> Self {
        let (mut xs, mut ys) = ([0f64; 4], [0f64; 4]);
        let corners = [
            (rect.left(), rect.top()),
            (rect.right(), rect.top()),
            (rect.left(), rect.bottom()),
            (rect.right(), rect.bottom()),
        ];
        for (at, (x, y)) in corners.into_iter().enumerate() {
            let (x, y) = (f64::from(x), f64::from(y));
            xs[at] = x * f64::from(ts.sx) + y * f64::from(ts.kx) + f64::from(ts.tx);
            ys[at] = x * f64::from(ts.ky) + y * f64::from(ts.sy) + f64::from(ts.ty);
        }
        Self {
            left: xs.into_iter().fold(f64::INFINITY, f64::min),
            top: ys.into_iter().fold(f64::INFINITY, f64::min),
            right: xs.into_iter().fold(f64::NEG_INFINITY, f64::max),
            bottom: ys.into_iter().fold(f64::NEG_INFINITY, f64::max),
        }
    }

    fn within(self, other: Self) -> Self {
        Self {
            left: self.left.max(other.left),
            top: self.top.max(other.top),
            right: self.right.min(other.right),
            bottom: self.bottom.min(other.bottom),
        }
    }

    fn pixels(self) -> f64 {
        (self.right - self.left).max(0.) * (self.bottom - self.top).max(0.)
    }
}

/// Where something is drawn.
#[derive(Clone, Copy)]
struct Canvas {
    /// Its pixels.
    area: Area,
    /// What a layer of it may cover.
    reach: Area,
    /// The pixels held for the layers it is in.
    held: f64,
}

pub(crate) struct Work {
    limits: SvgLimits,
    work: f64,
    held: f64,
}

impl Work {
    /// What `tree` takes drawn with `ts` on `width` by `height` pixels. The
    /// walk ends once it is over the limits.
    pub fn of(
        tree: &usvg::Tree,
        ts: Transform,
        (width, height): (f64, f64),
        limits: SvgLimits,
    ) -> Self {
        let mut work = Self {
            limits,
            work: 0.,
            held: 0.,
        };
        let area = Area::sized(width, height);
        let canvas = Canvas {
            area,
            reach: area.widened(),
            held: 0.,
        };
        work.nodes(tree.root(), ts, canvas);
        work
    }

    pub fn fits(&self) -> bool {
        self.work <= self.limits.work && self.held <= self.limits.held
    }

    /// Whether it is a large part of what one picture may take.
    pub fn is_large(&self) -> bool {
        self.work > self.limits.work / 8. || self.held > self.limits.held / 8.
    }

    fn add(&mut self, pixels: f64) {
        self.work += pixels;
    }

    fn hold(&mut self, pixels: f64) {
        self.held = self.held.max(pixels);
    }

    fn nodes(&mut self, group: &usvg::Group, ts: Transform, canvas: Canvas) {
        for node in group.children() {
            if !self.fits() {
                return;
            }
            self.add(NODE);
            match node {
                usvg::Node::Group(group) => self.group(group, ts, canvas),
                usvg::Node::Text(text) => self.group(text.flattened(), ts, canvas),
                usvg::Node::Path(path) => self.path(path, ts, canvas),
                usvg::Node::Image(image) => self.image(image, ts, canvas),
            }
        }
    }

    fn group(&mut self, group: &usvg::Group, ts: Transform, canvas: Canvas) {
        let ts = ts.pre_concat(group.transform());
        if !group.should_isolate() {
            return self.nodes(group, ts, canvas);
        }
        // A layer of its own, drawn onto the canvas at the end.
        let area = Area::of(group.layer_bounding_box().to_rect(), ts).within(canvas.reach);
        let pixels = area.pixels();
        let layer = Canvas {
            area,
            held: canvas.held + pixels,
            ..canvas
        };
        self.add(2. * pixels);
        self.hold(layer.held);
        self.nodes(group, ts, layer);
        for filter in group.filters() {
            self.filter(filter, ts, layer);
        }
        let mut clip = group.clip_path();
        while let Some(path) = clip.filter(|_| self.fits()) {
            self.add(3. * pixels + NODE);
            self.hold(layer.held + 2. * pixels);
            let held = layer.held + pixels;
            self.nodes(
                path.root(),
                ts.pre_concat(path.transform()),
                Canvas { held, ..layer },
            );
            clip = path.clip_path();
        }
        let mut mask = group.mask();
        let mut held = layer.held;
        while let Some(layer_mask) = mask.filter(|_| self.fits()) {
            held += pixels;
            self.add(3. * pixels + NODE);
            self.hold(held + pixels);
            self.nodes(layer_mask.root(), ts, Canvas { held, ..layer });
            mask = layer_mask.mask();
        }
    }

    fn path(&mut self, path: &usvg::Path, ts: Transform, canvas: Canvas) {
        if !path.is_visible() {
            return;
        }
        let pixels = Area::of(path.stroke_bounding_box(), ts)
            .within(canvas.area)
            .pixels();
        let paints = [
            path.fill().map(|fill| fill.paint()),
            path.stroke().map(|stroke| stroke.paint()),
        ];
        for paint in paints.into_iter().flatten() {
            self.add(pixels);
            if let usvg::Paint::Pattern(pattern) = paint {
                self.pattern(pattern, ts, canvas);
            }
        }
    }

    fn pattern(&mut self, pattern: &usvg::Pattern, ts: Transform, canvas: Canvas) {
        let (sx, sy) = ts.pre_concat(pattern.transform()).get_scale();
        let rect = pattern.rect();
        let area = Area::sized(
            f64::from((rect.width() * sx).round()),
            f64::from((rect.height() * sy).round()),
        );
        let tile = Canvas {
            area,
            held: canvas.held + area.pixels(),
            ..canvas
        };
        self.add(2. * area.pixels());
        self.hold(tile.held);
        self.nodes(pattern.root(), Transform::from_scale(sx, sy), tile);
    }

    fn image(&mut self, image: &usvg::Image, ts: Transform, canvas: Canvas) {
        if !image.is_visible() {
            return;
        }
        let pixels = canvas.area.pixels();
        if let usvg::ImageKind::SVG(tree) = image.kind() {
            self.add(2. * pixels);
            let layer = Canvas {
                reach: canvas.area.widened(),
                held: canvas.held + pixels,
                ..canvas
            };
            self.hold(layer.held);
            return self.nodes(tree.root(), ts, layer);
        }
        let size = image.size();
        let own = f64::from(size.width()) * f64::from(size.height());
        let shown = Area::of(image.bounding_box(), ts)
            .within(canvas.area)
            .pixels();
        self.add(4. * own + 4. * shown);
        self.hold(canvas.held + own);
    }

    fn filter(&mut self, filter: &usvg::filter::Filter, ts: Transform, canvas: Canvas) {
        let whole = Area::of(filter.rect().to_rect(), ts);
        let region = whole.within(canvas.area);
        let pixels = region.pixels();
        // Each primitive's result is kept until the last one.
        let results = filter.primitives().len() as f64 + 2.;
        let held = canvas.held + pixels * results;
        self.hold(held);
        for primitive in filter.primitives() {
            if !self.fits() {
                return;
            }
            self.add(NODE + pixels * weight(primitive.kind(), ts, whole));
            if let Kind::Image(image) = primitive.kind() {
                let layer = Canvas {
                    area: region,
                    held,
                    ..canvas
                };
                self.nodes(image.root(), ts, layer);
            }
        }
    }
}

/// How often resvg passes over each pixel of a region for `kind`.
fn weight(kind: &Kind, ts: Transform, region: Area) -> f64 {
    let (sx, sy) = ts.get_scale();
    match kind {
        Kind::ColorMatrix(_)
        | Kind::ComponentTransfer(_)
        | Kind::Flood(_)
        | Kind::Offset(_)
        | Kind::Tile(_) => 1.,
        Kind::Blend(_) | Kind::Composite(_) | Kind::DisplacementMap(_) | Kind::Image(_) => 2.,
        Kind::Merge(merge) => merge.inputs().len().max(1) as f64,
        Kind::GaussianBlur(_) => 6.,
        Kind::DropShadow(_) => 10.,
        Kind::ConvolveMatrix(convolve) => {
            f64::from(convolve.matrix().columns()) * f64::from(convolve.matrix().rows())
        }
        // Each pixel looks at the whole window around it.
        Kind::Morphology(morphology) => {
            let side = |radius: f32, scale: f32, most: f64| {
                (f64::from((radius * scale).ceil()) * 2.).min(most).max(1.)
            };
            side(morphology.radius_x().get(), sx, region.right - region.left)
                * side(morphology.radius_y().get(), sy, region.bottom - region.top)
        }
        Kind::Turbulence(noise) => 8. + 8. * f64::from(noise.num_octaves().max(1)),
        Kind::DiffuseLighting(_) | Kind::SpecularLighting(_) => 12.,
    }
}
