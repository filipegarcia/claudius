use crate::{FontId, GlyphId, Pixels, PlatformTextSystem, Point, SharedString, Size, point, px};
use collections::{FxHashMap, FxHashSet};
use itertools::Itertools;
use smallvec::SmallVec;
use std::{
    borrow::Borrow,
    cell::RefCell,
    hash::{Hash, Hasher},
    ops::Range,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

use super::LineWrapper;

/// A laid out and styled line of text
#[derive(Default, Debug)]
pub struct LineLayout {
    /// The font size for this line
    pub font_size: Pixels,
    /// The width of the line
    pub width: Pixels,
    /// The ascent of the line
    pub ascent: Pixels,
    /// The descent of the line
    pub descent: Pixels,
    /// The shaped runs that make up this line
    pub runs: Vec<ShapedRun>,
    /// The length of the line in utf-8 bytes
    pub len: usize,
}

/// A run of text that has been shaped .
#[derive(Debug, Clone)]
pub struct ShapedRun {
    /// The font id for this run
    pub font_id: FontId,
    /// The glyphs that make up this run
    pub glyphs: Vec<ShapedGlyph>,
}

/// A single glyph, ready to paint.
#[derive(Clone, Debug)]
pub struct ShapedGlyph {
    /// The ID for this glyph, as determined by the text system.
    pub id: GlyphId,

    /// The position of this glyph in its containing line.
    pub position: Point<Pixels>,

    /// The index of this glyph in the original text.
    pub index: usize,

    /// Whether this glyph is an emoji
    pub is_emoji: bool,
}

impl LineLayout {
    /// The index for the character at the given x coordinate
    pub fn index_for_x(&self, x: Pixels) -> Option<usize> {
        if x >= self.width {
            None
        } else {
            for run in self.runs.iter().rev() {
                for glyph in run.glyphs.iter().rev() {
                    if glyph.position.x <= x {
                        return Some(glyph.index);
                    }
                }
            }
            Some(0)
        }
    }

    /// closest_index_for_x returns the character boundary closest to the given x coordinate
    /// (e.g. to handle aligning up/down arrow keys)
    pub fn closest_index_for_x(&self, x: Pixels) -> usize {
        let mut prev_index = 0;
        let mut prev_x = px(0.);

        for run in self.runs.iter() {
            for glyph in run.glyphs.iter() {
                if glyph.position.x >= x {
                    if glyph.position.x - x < x - prev_x {
                        return glyph.index;
                    } else {
                        return prev_index;
                    }
                }
                prev_index = glyph.index;
                prev_x = glyph.position.x;
            }
        }

        if self.len == 1 {
            if x > self.width / 2. {
                return 1;
            } else {
                return 0;
            }
        }

        self.len
    }

    /// The x position of the character at the given index
    pub fn x_for_index(&self, index: usize) -> Pixels {
        for run in &self.runs {
            for glyph in &run.glyphs {
                if glyph.index >= index {
                    return glyph.position.x;
                }
            }
        }
        self.width
    }

    /// The corresponding Font at the given index
    pub fn font_id_for_index(&self, index: usize) -> Option<FontId> {
        for run in &self.runs {
            for glyph in &run.glyphs {
                if glyph.index >= index {
                    return Some(run.font_id);
                }
            }
        }
        None
    }

    /// Split this layout at a byte index, returning `(prefix, suffix)`.
    ///
    /// - `prefix` contains glyphs for bytes `[0, byte_index)` with original positions.
    ///   Its width equals the x-advance up to the split point.
    /// - `suffix` contains glyphs for bytes `[byte_index, len)` with positions
    ///   shifted left so the first glyph starts at x=0, and byte indices rebased to 0.
    /// - `font_size`, `ascent`, and `descent` are copied to both halves.
    pub fn split_at(&self, byte_index: usize) -> (LineLayout, LineLayout) {
        let x_offset = self.x_for_index(byte_index);

        // Partition glyph runs. A single run may contribute glyphs to both halves.
        let mut left_runs = Vec::new();
        let mut right_runs = Vec::new();

        for run in &self.runs {
            let split_pos = run.glyphs.partition_point(|g| g.index < byte_index);

            if split_pos > 0 {
                left_runs.push(ShapedRun {
                    font_id: run.font_id,
                    glyphs: run.glyphs[..split_pos].to_vec(),
                });
            }

            if split_pos < run.glyphs.len() {
                let right_glyphs = run.glyphs[split_pos..]
                    .iter()
                    .map(|g| ShapedGlyph {
                        id: g.id,
                        position: point(g.position.x - x_offset, g.position.y),
                        index: g.index - byte_index,
                        is_emoji: g.is_emoji,
                    })
                    .collect();
                right_runs.push(ShapedRun {
                    font_id: run.font_id,
                    glyphs: right_glyphs,
                });
            }
        }

        let left = LineLayout {
            font_size: self.font_size,
            width: x_offset,
            ascent: self.ascent,
            descent: self.descent,
            runs: left_runs,
            len: byte_index,
        };

        let right = LineLayout {
            font_size: self.font_size,
            width: self.width - x_offset,
            ascent: self.ascent,
            descent: self.descent,
            runs: right_runs,
            len: self.len - byte_index,
        };

        (left, right)
    }

    // Claudius U36c2k1b: only the crate's tests call this; the layout calls
    // `wrap_boundaries`.
    #[cfg(test)]
    fn compute_wrap_boundaries(
        &self,
        text: &str,
        wrap_width: Pixels,
        max_lines: Option<usize>,
        scratch: &mut WrapScratch,
    ) -> SmallVec<[WrapBoundary; 1]> {
        self.wrap_boundaries(text, wrap_width, max_lines, scratch, None)
            .0
    }

    /// The wrap boundaries of this line at `wrap_width`. Given `reshape`, a
    /// line may also break inside a shaped cluster (Claudius U36c2k1b): those
    /// breaks come second, for [`Self::split_clusters`].
    fn wrap_boundaries(
        &self,
        text: &str,
        wrap_width: Pixels,
        max_lines: Option<usize>,
        scratch: &mut WrapScratch,
        mut reshape: Option<&mut Reshape<'_>>,
    ) -> (SmallVec<[WrapBoundary; 1]>, SmallVec<[ClusterBreak; 1]>) {
        let mut boundaries = SmallVec::new();
        let mut cluster_breaks = SmallVec::new();
        let mut current_segment: Option<Range<usize>> = None;
        let mut last_candidate_ix = None;
        let mut last_candidate_x = px(0.);
        let mut last_boundary = WrapBoundary {
            run_ix: 0,
            glyph_ix: 0,
        };
        let mut last_boundary_x = px(0.);
        // Claudius U36c2k1b: the byte the line starts at (its first glyph's,
        // or one inside that glyph's cluster after a break there, where
        // `last_boundary_x` is where the rest of the cluster, shaped alone,
        // would start), and the last candidate's.
        let mut last_boundary_byte = 0;
        let mut last_candidate_byte = 0;
        // Shaping can combine characters across a line break opportunity, so we ignore those
        // break opportunities that would separate them.
        let WrapScratch {
            glyph_indices,
            break_indices,
            cluster_indices,
            candidates,
        } = scratch;
        glyph_indices.clear();
        glyph_indices.extend(
            self.runs
                .iter()
                .flat_map(|run| run.glyphs.iter().map(|glyph| glyph.index)),
        );
        break_indices.clear();
        // Claudius U36c2k1b: unless the caller can shape the two sides of such
        // a break apart, as Chromium shapes each line apart (and so breaks
        // inside Geist's `->` ligature). Only a line whose glyphs are in text
        // order (no bidi reordering) breaks inside a cluster.
        cluster_indices.clear();
        candidates.clear();
        for index in LineWrapper::break_indices(text) {
            if glyph_indices.contains(&index) {
                break_indices.push(index);
            } else if index < text.len() && reshape.is_some() {
                cluster_indices.push(index);
            }
        }
        if !cluster_indices.is_empty() && !self.in_text_order() {
            cluster_indices.clear();
        }
        let mut glyphs = self
            .runs
            .iter()
            .enumerate()
            .flat_map(move |(run_ix, run)| {
                run.glyphs.iter().enumerate().map(move |(glyph_ix, glyph)| {
                    (
                        WrapBoundary { run_ix, glyph_ix },
                        glyph.index,
                        glyph.position.x,
                    )
                })
            })
            .dedup_by(|(_, previous_index, ..), (_, index, ..)| previous_index == index)
            .peekable();

        'glyphs: while let Some((boundary, index, x)) = glyphs.next() {
            let byte = text.as_bytes()[index];
            // Claudius U13f8: let spaces after text hang at the soft edge.
            // Their advances still count when the next word is measured.
            if byte == b'\n' || (byte == b' ' && current_segment.is_some()) {
                continue;
            }

            if byte != b' '
                && current_segment
                    .as_ref()
                    .is_none_or(|segment| !segment.contains(&index))
            {
                // Detect transitions between line-break segments rather than matching glyph
                // indices directly, to accommodate RTL text. Workaround for the lack of complete
                // UAX #9 support.
                let segment = break_indices.partition_point(|break_index| *break_index <= index);
                if current_segment.is_some() {
                    last_candidate_ix = Some(boundary);
                    last_candidate_x = x;
                    // Claudius U36c2k1b: a later opportunity than any inside
                    // a cluster before this glyph.
                    last_candidate_byte = index;
                    candidates.clear();
                }
                let start = segment
                    .checked_sub(1)
                    .and_then(|previous| break_indices.get(previous))
                    .copied()
                    .unwrap_or(0);
                let end = break_indices.get(segment).copied().unwrap_or(text.len());
                current_segment = Some(start..end);
            }

            let next_x = glyphs.peek().map_or(self.width, |(_, _, x)| *x);
            // Claudius U36c2k1b: the opportunities inside this glyph's cluster
            // (up to the next glyph's byte) are candidates after its start.
            let in_cluster = !cluster_indices.is_empty() && {
                let end = glyphs.peek().map_or(text.len(), |(_, index, _)| *index);
                let first = cluster_indices.partition_point(|at| *at <= index);
                let count = cluster_indices[first..].partition_point(|at| *at < end);
                candidates.extend(cluster_indices[first..first + count].iter().map(|&at| {
                    ClusterCandidate {
                        boundary,
                        start: index,
                        at,
                        end,
                        x,
                        end_x: next_x,
                    }
                }));
                count > 0
            };
            let width = next_x - last_boundary_x;

            if width > wrap_width && boundary > last_boundary {
                // When used line_clamp, we should limit the number of lines.
                if let Some(max_lines) = max_lines
                    && boundaries.len() >= max_lines.saturating_sub(1)
                {
                    break;
                }

                // Claudius U36c2k1b: the last opportunity inside a cluster
                // where the line fits, its end shaped apart.
                let line = (last_boundary_byte, last_boundary_x);
                let fitting = reshape.as_deref_mut().and_then(|reshape| {
                    candidates.iter().rev().find_map(|candidate| {
                        let start_x = candidate.fits(line, wrap_width, reshape)?;
                        Some((*candidate, start_x))
                    })
                });
                if let Some((candidate, start_x)) = fitting {
                    last_candidate_ix = None;
                    cluster_breaks.push(candidate.to_break(boundaries.len(), last_boundary_byte));
                    last_boundary = candidate.boundary;
                    last_boundary_byte = candidate.at;
                    last_boundary_x = start_x;
                } else if let Some(last_candidate_ix) = last_candidate_ix.take() {
                    last_boundary = last_candidate_ix;
                    last_boundary_x = last_candidate_x;
                    last_boundary_byte = last_candidate_byte;
                } else {
                    last_boundary = boundary;
                    last_boundary_x = x;
                    last_boundary_byte = index;
                }
                boundaries.push(last_boundary);
                // Claudius U36c2k1b: opportunities after the new line's start.
                if !candidates.is_empty() {
                    let start = (last_boundary, last_boundary_byte);
                    candidates.retain(|candidate| (candidate.boundary, candidate.at) > start);
                }
            }

            // Claudius U36c2k1b: while the rest of this glyph's cluster
            // overflows the line, break inside it where the line fits.
            while in_cluster
                && next_x - last_boundary_x > wrap_width
                && let Some(reshape) = reshape.as_deref_mut()
            {
                let line = (last_boundary_byte, last_boundary_x);
                let Some((candidate, start_x)) = candidates
                    .iter()
                    .rev()
                    .filter(|candidate| candidate.boundary == boundary)
                    .find_map(|candidate| {
                        let start_x = candidate.fits(line, wrap_width, reshape)?;
                        Some((*candidate, start_x))
                    })
                else {
                    break;
                };
                if let Some(max_lines) = max_lines
                    && boundaries.len() >= max_lines.saturating_sub(1)
                {
                    break 'glyphs;
                }
                last_candidate_ix = None;
                cluster_breaks.push(candidate.to_break(boundaries.len(), last_boundary_byte));
                last_boundary = boundary;
                last_boundary_byte = candidate.at;
                last_boundary_x = start_x;
                boundaries.push(boundary);
                candidates.retain(|later| (later.boundary, later.at) > (boundary, candidate.at));
            }
        }

        (boundaries, cluster_breaks)
    }

    /// Claudius U36c2k1b: whether every glyph's byte index is at or after
    /// the one before it.
    fn in_text_order(&self) -> bool {
        let mut last = 0;
        self.runs
            .iter()
            .flat_map(|run| &run.glyphs)
            .all(|glyph| std::mem::replace(&mut last, glyph.index) <= glyph.index)
    }

    /// Claudius U36c2k1b: this line with the text around each break inside a
    /// cluster ([`ClusterBreak::start`] to [`ClusterBreak::end`]) replaced by
    /// its pieces, each shaped alone (`reshape`, as the wrap measured them),
    /// and the glyphs after it moved by the change in width, so paint,
    /// hit-testing and `x_for_index` see what the wrap measured. Returns it
    /// with `boundaries` moved onto its glyphs (the line after a break inside
    /// a cluster starts at its piece's first glyph), or `None` if a piece the
    /// wrap measured can't be had again or a boundary finds no glyph.
    fn split_clusters(
        &self,
        boundaries: &[WrapBoundary],
        breaks: &[ClusterBreak],
        reshape: &mut Reshape<'_>,
    ) -> Option<(LineLayout, SmallVec<[WrapBoundary; 1]>)> {
        fn push(runs: &mut Vec<ShapedRun>, font_id: FontId, glyph: ShapedGlyph) -> WrapBoundary {
            match runs.last_mut() {
                Some(run) if run.font_id == font_id => run.glyphs.push(glyph),
                _ => runs.push(ShapedRun {
                    font_id,
                    glyphs: vec![glyph],
                }),
            }
            WrapBoundary {
                run_ix: runs.len() - 1,
                glyph_ix: runs[runs.len() - 1].glyphs.len() - 1,
            }
        }
        // Each boundary, and the byte it starts at inside a cluster.
        let wanted: SmallVec<[(WrapBoundary, Option<usize>); 2]> = boundaries
            .iter()
            .enumerate()
            .map(|(ix, boundary)| {
                let at = breaks.iter().find(|b| b.boundary == ix).map(|b| b.at);
                (*boundary, at)
            })
            .collect();
        let glyphs: Vec<(WrapBoundary, FontId, &ShapedGlyph)> = self
            .runs
            .iter()
            .enumerate()
            .flat_map(|(run_ix, run)| {
                run.glyphs.iter().enumerate().map(move |(glyph_ix, glyph)| {
                    (WrapBoundary { run_ix, glyph_ix }, run.font_id, glyph)
                })
            })
            .collect();
        let mut moved = SmallVec::with_capacity(boundaries.len());
        let mut runs = Vec::with_capacity(self.runs.len() + 2 * breaks.len());
        let mut shift = px(0.);
        let mut breaks = breaks.iter().peekable();
        let mut ix = 0;
        while let Some(&(old, font_id, glyph)) = glyphs.get(ix) {
            let Some(first) = breaks.next_if(|b| b.start <= glyph.index) else {
                let new = push(
                    &mut runs,
                    font_id,
                    ShapedGlyph {
                        position: point(glyph.position.x + shift, glyph.position.y),
                        ..glyph.clone()
                    },
                );
                if wanted.get(moved.len()) == Some(&(old, None)) {
                    moved.push(new);
                }
                ix += 1;
                continue;
            };
            // The breaks whose replaced text overlaps: each starts at the
            // break before it, so their pieces follow each other.
            let mut cuts: SmallVec<[usize; 2]> = SmallVec::from_slice(&[first.at]);
            let mut end = first.end;
            while let Some(next) = breaks.next_if(|b| b.start < end) {
                cuts.push(next.at);
                end = next.end;
            }
            let end_ix = ix + glyphs[ix..].partition_point(|(.., g)| g.index < end);
            let end_x = glyphs
                .get(end_ix)
                .map_or(self.width, |(.., g)| g.position.x);
            let x = glyph.position.x + shift;
            let mut pen = x;
            let mut start = first.start;
            for piece_end in cuts.iter().copied().chain([end]) {
                let piece = reshape(start..piece_end)?;
                // The boundary at the first piece is the line's start at its
                // glyph; any other piece's starts a line inside the cluster.
                let wants = |(boundary, at): &(WrapBoundary, Option<usize>)| {
                    if start == first.start {
                        *boundary == old && at.is_none()
                    } else {
                        *at == Some(start)
                    }
                };
                let mut first_glyph = true;
                for run in &piece.runs {
                    for piece_glyph in &run.glyphs {
                        let new = push(
                            &mut runs,
                            run.font_id,
                            ShapedGlyph {
                                id: piece_glyph.id,
                                position: point(
                                    pen + piece_glyph.position.x,
                                    piece_glyph.position.y,
                                ),
                                index: start + piece_glyph.index,
                                is_emoji: piece_glyph.is_emoji,
                            },
                        );
                        if first_glyph && wanted.get(moved.len()).is_some_and(wants) {
                            moved.push(new);
                        }
                        first_glyph = false;
                    }
                }
                pen += piece.width;
                start = piece_end;
            }
            shift += pen - x - (end_x - glyph.position.x);
            ix = end_ix;
        }
        debug_assert_eq!(moved.len(), boundaries.len());
        let layout = LineLayout {
            font_size: self.font_size,
            width: self.width + shift,
            ascent: self.ascent,
            descent: self.descent,
            runs,
            len: self.len,
        };
        (moved.len() == boundaries.len()).then_some((layout, moved))
    }
}

/// Claudius U36c2k1b: shapes `text[range]` of the line being wrapped on its
/// own, or returns `None` when the result can't be a piece of a wrapped line
/// (no glyphs, its first glyph not at its first byte, or glyphs out of text
/// order).
type Reshape<'a> = dyn FnMut(Range<usize>) -> Option<Arc<LineLayout>> + 'a;

/// Claudius U36c2k1b: a wrap at a byte inside a shaped cluster.
#[derive(Clone, Copy, Debug)]
struct ClusterBreak {
    /// The wrap's position among the line's wrap boundaries (at the
    /// cluster's glyph until [`LineLayout::split_clusters`] moves it).
    boundary: usize,
    /// The byte the next line starts at.
    at: usize,
    /// The text the two sides' glyphs replace: from the cluster's start (or
    /// the line's, if it starts inside the cluster) to the cluster's end.
    start: usize,
    end: usize,
}

/// Claudius U36c2k1b: a break opportunity inside a shaped cluster.
#[derive(Clone, Copy, Debug)]
struct ClusterCandidate {
    /// The cluster's (first) glyph.
    boundary: WrapBoundary,
    /// The cluster's bytes, `start..end`, and the opportunity among them.
    start: usize,
    at: usize,
    end: usize,
    /// Where the cluster starts and ends in the unwrapped line.
    x: Pixels,
    end_x: Pixels,
}

impl ClusterCandidate {
    /// When the line starting at `(byte, x)` breaks here and fits
    /// `wrap_width`: where the next line starts, in the unwrapped line
    /// (where the rest of the cluster, shaped on its own, would start).
    ///
    /// Each side of the break is shaped on its own from the cluster's
    /// edges, and the glyphs before and after the cluster keep their
    /// shaping: Chromium shapes a paragraph once and reshapes a line's ends
    /// only from the nearest safe-to-break point, so after `x->x` breaks as
    /// `x-|>x` its `-` is shaped alone and not kerned against the `x`
    /// before it (headless Chromium 147, Geist 14 px).
    fn fits(
        &self,
        (line_start, line_x): (usize, Pixels),
        wrap_width: Pixels,
        reshape: &mut Reshape<'_>,
    ) -> Option<Pixels> {
        let (start, before) = if line_start > self.start {
            (line_start, px(0.))
        } else {
            (self.start, self.x - line_x)
        };
        if before + reshape(start..self.at)?.width > wrap_width {
            return None;
        }
        let next_line_start = reshape(self.at..self.end)?;
        Some(self.end_x - next_line_start.width)
    }

    fn to_break(self, boundary: usize, line_start: usize) -> ClusterBreak {
        ClusterBreak {
            boundary,
            at: self.at,
            start: self.start.max(line_start),
            end: self.end,
        }
    }
}

/// A line of text that has been wrapped to fit a given width
#[derive(Default, Debug)]
pub struct WrappedLineLayout {
    /// The line layout, pre-wrapping.
    pub unwrapped_layout: Arc<LineLayout>,

    /// The boundaries at which the line was wrapped
    pub wrap_boundaries: SmallVec<[WrapBoundary; 1]>,

    /// The width of the line, if it was wrapped
    pub wrap_width: Option<Pixels>,
}

/// A boundary at which a line was wrapped
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct WrapBoundary {
    /// The index in the run just before the line was wrapped
    pub run_ix: usize,
    /// The index of the glyph just before the line was wrapped
    pub glyph_ix: usize,
}

impl WrappedLineLayout {
    /// The length of the underlying text, in utf8 bytes.
    #[allow(clippy::len_without_is_empty)]
    pub fn len(&self) -> usize {
        self.unwrapped_layout.len
    }

    /// The width of this line, in pixels, whether or not it was wrapped.
    pub fn width(&self) -> Pixels {
        self.wrap_width
            .unwrap_or(Pixels::MAX)
            .min(self.unwrapped_layout.width)
    }

    /// The size of the whole wrapped text, for the given line_height.
    /// can span multiple lines if there are multiple wrap boundaries.
    pub fn size(&self, line_height: Pixels) -> Size<Pixels> {
        Size {
            width: self.width(),
            height: line_height * (self.wrap_boundaries.len() + 1),
        }
    }

    /// The ascent of a line in this layout
    pub fn ascent(&self) -> Pixels {
        self.unwrapped_layout.ascent
    }

    /// The descent of a line in this layout
    pub fn descent(&self) -> Pixels {
        self.unwrapped_layout.descent
    }

    /// The wrap boundaries in this layout
    pub fn wrap_boundaries(&self) -> &[WrapBoundary] {
        &self.wrap_boundaries
    }

    /// The font size of this layout
    pub fn font_size(&self) -> Pixels {
        self.unwrapped_layout.font_size
    }

    /// The runs in this layout, sans wrapping
    pub fn runs(&self) -> &[ShapedRun] {
        &self.unwrapped_layout.runs
    }

    /// The index corresponding to a given position in this layout for the given line height.
    ///
    /// See also [`Self::closest_index_for_position`].
    pub fn index_for_position(
        &self,
        position: Point<Pixels>,
        line_height: Pixels,
    ) -> Result<usize, usize> {
        self._index_for_position(position, line_height, false)
    }

    /// The closest index to a given position in this layout for the given line height.
    ///
    /// Closest means the character boundary closest to the given position.
    ///
    /// See also [`LineLayout::closest_index_for_x`].
    pub fn closest_index_for_position(
        &self,
        position: Point<Pixels>,
        line_height: Pixels,
    ) -> Result<usize, usize> {
        self._index_for_position(position, line_height, true)
    }

    fn _index_for_position(
        &self,
        position: Point<Pixels>,
        line_height: Pixels,
        closest: bool,
    ) -> Result<usize, usize> {
        let wrapped_line_ix = (position.y / line_height) as usize;

        let wrapped_line_start_index;
        let wrapped_line_start_x;
        if wrapped_line_ix > 0 {
            let Some(line_start_boundary) = self.wrap_boundaries.get(wrapped_line_ix - 1) else {
                return Err(0);
            };
            let run = &self.unwrapped_layout.runs[line_start_boundary.run_ix];
            let glyph = &run.glyphs[line_start_boundary.glyph_ix];
            wrapped_line_start_index = glyph.index;
            wrapped_line_start_x = glyph.position.x;
        } else {
            wrapped_line_start_index = 0;
            wrapped_line_start_x = Pixels::ZERO;
        };

        let wrapped_line_end_index;
        let wrapped_line_end_x;
        if wrapped_line_ix < self.wrap_boundaries.len() {
            let next_wrap_boundary_ix = wrapped_line_ix;
            let next_wrap_boundary = self.wrap_boundaries[next_wrap_boundary_ix];
            let run = &self.unwrapped_layout.runs[next_wrap_boundary.run_ix];
            let glyph = &run.glyphs[next_wrap_boundary.glyph_ix];
            wrapped_line_end_index = glyph.index;
            wrapped_line_end_x = glyph.position.x;
        } else {
            wrapped_line_end_index = self.unwrapped_layout.len;
            wrapped_line_end_x = self.unwrapped_layout.width;
        };

        let mut position_in_unwrapped_line = position;
        position_in_unwrapped_line.x += wrapped_line_start_x;
        if position_in_unwrapped_line.x < wrapped_line_start_x {
            Err(wrapped_line_start_index)
        } else if position_in_unwrapped_line.x >= wrapped_line_end_x {
            Err(wrapped_line_end_index)
        } else {
            if closest {
                Ok(self
                    .unwrapped_layout
                    .closest_index_for_x(position_in_unwrapped_line.x))
            } else {
                // The shaper can place a trailing zero-width wrap boundary glyph slightly past
                // the line's width, so the row can extend past where `index_for_x` has glyphs.
                self.unwrapped_layout
                    .index_for_x(position_in_unwrapped_line.x)
                    .ok_or(wrapped_line_end_index)
            }
        }
    }

    /// Returns the pixel position for the given byte index.
    pub fn position_for_index(&self, index: usize, line_height: Pixels) -> Option<Point<Pixels>> {
        let mut line_start_ix = 0;
        let line_end_indices = self
            .wrap_boundaries
            .iter()
            .map(|wrap_boundary| {
                let run = &self.unwrapped_layout.runs[wrap_boundary.run_ix];
                let glyph = &run.glyphs[wrap_boundary.glyph_ix];
                glyph.index
            })
            .chain([self.len()])
            .enumerate();
        for (ix, line_end_ix) in line_end_indices {
            let line_y = ix as f32 * line_height;
            if index < line_start_ix {
                break;
            } else if index > line_end_ix {
                line_start_ix = line_end_ix;
                continue;
            } else {
                let line_start_x = self.unwrapped_layout.x_for_index(line_start_ix);
                let x = self.unwrapped_layout.x_for_index(index) - line_start_x;
                return Some(point(x, line_y));
            }
        }

        None
    }
}

pub(crate) struct LineLayoutCache {
    state: RefCell<LineLayoutCacheState>,
    wrap_scratch: RefCell<WrapScratch>,
    platform_text_system: Arc<dyn PlatformTextSystem>,
    /// Advances when [`TextSystem::add_fonts`] successfully changes the font database.
    font_generation: Arc<AtomicUsize>,
    /// Records the generation represented by both frame caches.
    cached_font_generation: AtomicUsize,
}

#[derive(Default)]
struct WrapScratch {
    glyph_indices: FxHashSet<usize>,
    break_indices: Vec<usize>,
    // Claudius U36c2k1b: the break opportunities inside a shaped cluster, and
    // those after the line's last candidate at a glyph's start.
    cluster_indices: Vec<usize>,
    candidates: Vec<ClusterCandidate>,
}

#[derive(Default)]
struct LineLayoutCacheState {
    // U05v: retained StyledText skips measurement for entire frames. Keep
    // its live glyphs discoverable without pinning them or reusing wraps.
    retained: FxHashMap<Arc<CacheKey>, std::sync::Weak<LineLayout>>,
    frames_since_sweep: u8,
    previous_frame: FrameCache,
    current_frame: FrameCache,
}

#[derive(Default)]
struct FrameCache {
    lines: FxHashMap<Arc<CacheKey>, Arc<LineLayout>>,
    wrapped_lines: FxHashMap<Arc<CacheKey>, Arc<WrappedLineLayout>>,
    used_lines: Vec<Arc<CacheKey>>,
    used_wrapped_lines: Vec<Arc<CacheKey>>,
}

#[derive(Clone, Default)]
pub(crate) struct LineLayoutIndex {
    font_generation: usize,
    lines_index: usize,
    wrapped_lines_index: usize,
}

impl LineLayoutCache {
    pub fn new(
        platform_text_system: Arc<dyn PlatformTextSystem>,
        font_generation: Arc<AtomicUsize>,
    ) -> Self {
        let cached_font_generation = font_generation.load(Ordering::Acquire);
        Self {
            state: RefCell::default(),
            wrap_scratch: RefCell::default(),
            platform_text_system,
            font_generation,
            cached_font_generation: AtomicUsize::new(cached_font_generation),
        }
    }

    pub fn layout_index(&self) -> LineLayoutIndex {
        let font_generation = self.clear_if_font_generation_changed();
        let state = self.state.borrow();
        let frame = &state.current_frame;
        LineLayoutIndex {
            font_generation,
            lines_index: frame.used_lines.len(),
            wrapped_lines_index: frame.used_wrapped_lines.len(),
        }
    }

    pub fn reuse_layouts(&self, range: Range<LineLayoutIndex>) {
        let font_generation = self.clear_if_font_generation_changed();
        if range.start.font_generation != font_generation
            || range.end.font_generation != font_generation
        {
            return;
        }
        let mut state = self.state.borrow_mut();
        let LineLayoutCacheState {
            previous_frame,
            current_frame,
            ..
        } = &mut *state;

        for key in &previous_frame.used_lines[range.start.lines_index..range.end.lines_index] {
            if let Some((key, line)) = previous_frame.lines.remove_entry(key) {
                current_frame.lines.insert(key, line);
            }
            current_frame.used_lines.push(key.clone());
        }

        for key in &previous_frame.used_wrapped_lines
            [range.start.wrapped_lines_index..range.end.wrapped_lines_index]
        {
            if let Some((key, line)) = previous_frame.wrapped_lines.remove_entry(key) {
                current_frame.wrapped_lines.insert(key, line);
            }
            current_frame.used_wrapped_lines.push(key.clone());
        }
    }

    pub fn truncate_layouts(&self, index: LineLayoutIndex) {
        let font_generation = self.clear_if_font_generation_changed();
        if index.font_generation != font_generation {
            return;
        }
        let mut state = self.state.borrow_mut();
        let current_frame = &mut state.current_frame;
        current_frame.used_lines.truncate(index.lines_index);
        current_frame
            .used_wrapped_lines
            .truncate(index.wrapped_lines_index);
    }

    pub fn finish_frame(&self) {
        let _font_generation = self.clear_if_font_generation_changed();
        let LineLayoutCacheState {
            previous_frame,
            current_frame,
            retained,
            frames_since_sweep,
        } = &mut *self.state.borrow_mut();
        std::mem::swap(previous_frame, current_frame);
        current_frame.wrapped_lines.clear();
        // Drop the outgoing wraps first so cache-only lines disappear.
        for (key, line) in current_frame.lines.drain() {
            if Arc::strong_count(&line) > 1 {
                retained.insert(key, Arc::downgrade(&line));
            }
        }
        // Amortize cleanup of keys whose last external owner went away.
        *frames_since_sweep += 1;
        if *frames_since_sweep == 60 {
            retained.retain(|_, line| line.strong_count() > 0);
            *frames_since_sweep = 0;
        }
        current_frame.used_lines.clear();
        current_frame.used_wrapped_lines.clear();
    }

    pub fn layout_wrapped_line<Text>(
        &self,
        text: Text,
        font_size: Pixels,
        runs: &[FontRun],
        wrap_width: Option<Pixels>,
        max_lines: Option<usize>,
    ) -> Arc<WrappedLineLayout>
    where
        Text: AsRef<str>,
        SharedString: From<Text>,
    {
        let _font_generation = self.clear_if_font_generation_changed();
        let key = &CacheKeyRef {
            text: text.as_ref(),
            font_size,
            runs,
            wrap_width,
            force_width: None,
            max_lines, // Claudius U36c2k1b: see `CacheKey::max_lines`.
        } as &dyn AsCacheKeyRef;

        let state = self.state.borrow();
        if let Some(layout) = state.current_frame.wrapped_lines.get(key) {
            return layout.clone();
        }
        drop(state);

        let mut state = self.state.borrow_mut();
        let previous_frame_entry = state.previous_frame.wrapped_lines.remove_entry(key);
        if let Some((key, layout)) = previous_frame_entry {
            state
                .current_frame
                .wrapped_lines
                .insert(key.clone(), layout.clone());
            state.current_frame.used_wrapped_lines.push(key);
            layout
        } else {
            drop(state);
            let text = SharedString::from(text);
            let mut unwrapped_layout =
                self.layout_line::<&SharedString>(&text, font_size, runs, None);
            let wrap_boundaries = if let Some(wrap_width) = wrap_width {
                // Claudius U36c2k1b: a wrap may break inside a shaped cluster,
                // its two sides shaped apart (`shape_piece`, each piece once
                // per wrap); this line's layout then holds the pieces.
                let mut pieces = SmallVec::<[(Range<usize>, Option<Arc<LineLayout>>); 4]>::new();
                let mut reshape = |range: Range<usize>| {
                    if let Some((_, piece)) = pieces.iter().find(|(piece, _)| *piece == range) {
                        return piece.clone();
                    }
                    let piece = self.shape_piece(&text, range.clone(), font_size, runs);
                    pieces.push((range, piece.clone()));
                    piece
                };
                let (mut boundaries, breaks) = unwrapped_layout.wrap_boundaries(
                    text.as_ref(),
                    wrap_width,
                    max_lines,
                    &mut self.wrap_scratch.borrow_mut(),
                    Some(&mut reshape),
                );
                if breaks.is_empty() {
                    boundaries
                } else if let Some((layout, moved)) =
                    unwrapped_layout.split_clusters(&boundaries, &breaks, &mut reshape)
                {
                    unwrapped_layout = Arc::new(layout);
                    moved
                } else {
                    // Break before the clusters instead (never expected).
                    boundaries.dedup();
                    boundaries
                }
            } else {
                SmallVec::new()
            };
            let layout = Arc::new(WrappedLineLayout {
                unwrapped_layout,
                wrap_boundaries,
                wrap_width,
            });
            let key = Arc::new(CacheKey {
                text,
                font_size,
                runs: SmallVec::from(runs),
                wrap_width,
                force_width: None,
                max_lines, // Claudius U36c2k1b
            });

            let mut state = self.state.borrow_mut();
            state
                .current_frame
                .wrapped_lines
                .insert(key.clone(), layout.clone());
            state.current_frame.used_wrapped_lines.push(key);

            layout
        }
    }

    pub fn layout_line<Text>(
        &self,
        text: Text,
        font_size: Pixels,
        runs: &[FontRun],
        force_width: Option<Pixels>,
    ) -> Arc<LineLayout>
    where
        Text: AsRef<str>,
        SharedString: From<Text>,
    {
        let _font_generation = self.clear_if_font_generation_changed();
        let key = &CacheKeyRef {
            text: text.as_ref(),
            font_size,
            runs,
            wrap_width: None,
            force_width,
            max_lines: None, // Claudius U36c2k1b
        } as &dyn AsCacheKeyRef;

        let state = self.state.borrow();
        if let Some(layout) = state.current_frame.lines.get(key) {
            return layout.clone();
        }
        drop(state);

        let mut state = self.state.borrow_mut();
        let LineLayoutCacheState {
            previous_frame,
            current_frame,
            retained,
            ..
        } = &mut *state;
        let hit = previous_frame.lines.remove_entry(key).or_else(|| {
            let (key, line) = retained.remove_entry(key)?;
            Some((key, line.upgrade()?))
        });
        if let Some((key, layout)) = hit {
            current_frame.lines.insert(key.clone(), layout.clone());
            current_frame.used_lines.push(key);
            layout
        } else {
            let text = SharedString::from(text);
            let mut layout = self
                .platform_text_system
                .layout_line(&text, font_size, runs);

            if let Some(force_width) = force_width {
                apply_force_width_to_layout(&mut layout, force_width);
            } else {
                apply_tab_stops(
                    &mut layout,
                    &text,
                    runs,
                    font_size,
                    &*self.platform_text_system,
                );
            }

            let key = Arc::new(CacheKey {
                text,
                font_size,
                runs: SmallVec::from(runs),
                wrap_width: None,
                force_width,
                max_lines: None, // Claudius U36c2k1b
            });
            let layout = Arc::new(layout);
            current_frame.lines.insert(key.clone(), layout.clone());
            current_frame.used_lines.push(key);
            layout
        }
    }

    fn clear_if_font_generation_changed(&self) -> usize {
        let font_generation = self.font_generation.load(Ordering::Acquire);
        if self.cached_font_generation.load(Ordering::Acquire) == font_generation {
            return font_generation;
        }

        let mut state = self.state.borrow_mut();
        if self.cached_font_generation.load(Ordering::Acquire) == font_generation {
            return font_generation;
        }

        *state = LineLayoutCacheState::default();
        self.cached_font_generation
            .store(font_generation, Ordering::Release);
        font_generation
    }

    /// Claudius U36c2k1b: `text[range]` shaped on its own (and cached as its
    /// own line), with the runs' fonts over it: one side of a wrap inside a
    /// shaped cluster, as Chromium shapes each line apart. `None` when it
    /// can't be a piece of the wrapped line (see [`Reshape`]).
    fn shape_piece(
        &self,
        text: &str,
        range: Range<usize>,
        font_size: Pixels,
        runs: &[FontRun],
    ) -> Option<Arc<LineLayout>> {
        let mut piece_runs = SmallVec::<[FontRun; 2]>::new();
        let mut run_start = 0;
        for run in runs {
            let run_end = run_start + run.len;
            let len = run_end
                .min(range.end)
                .saturating_sub(run_start.max(range.start));
            if len > 0 {
                piece_runs.push(FontRun {
                    len,
                    font_id: run.font_id,
                });
            }
            run_start = run_end;
        }
        let piece = self.layout_line(&text[range], font_size, &piece_runs, None);
        let first = piece.runs.iter().flat_map(|run| &run.glyphs).next()?;
        (first.index == 0 && piece.in_text_order()).then_some(piece)
    }
}

/// CSS `tab-size`'s initial value: a tab stop every 8 space advances.
const TAB_SIZE: f32 = 8.;

/// Claudius (U36c2r): a tab advances to Chromium's `tab-size: 8` stop, not
/// the platform's (CoreText stops every 28 px). Blink's `Font::TabWidth`
/// stops every [`TAB_SIZE`] spaces of the font from the line's start and
/// skips a stop nearer than half a space; the space is the requested run's
/// font's (Blink's primary font), shaped as `" "`. Each tab's glyph keeps
/// its place, and every glyph after it, and the width, move by the change in
/// its advance, so hit-testing, `x_for_index` and wrap boundaries follow.
/// A line whose glyphs are out of text order (a bidi reordering) keeps the
/// platform's stops.
fn apply_tab_stops(
    layout: &mut LineLayout,
    text: &str,
    runs: &[FontRun],
    font_size: Pixels,
    text_system: &dyn PlatformTextSystem,
) {
    if !text.contains('\t') {
        return;
    }
    let mut last = 0;
    for glyph in layout.runs.iter().flat_map(|run| &run.glyphs) {
        if glyph.index < last {
            return;
        }
        last = glyph.index;
    }
    let font_at = |index: usize| {
        let mut end = 0;
        runs.iter()
            .find(|run| {
                end += run.len;
                index < end
            })
            .map(|run| run.font_id)
    };
    let mut spaces: SmallVec<[(FontId, f32); 2]> = SmallVec::new();
    let mut space = |font_id: FontId| {
        if let Some((_, space)) = spaces.iter().find(|(id, _)| *id == font_id) {
            return *space;
        }
        let space = f32::from(
            text_system
                .layout_line(" ", font_size, &[FontRun { len: 1, font_id }])
                .width,
        );
        spaces.push((font_id, space));
        space
    };
    let xs: Vec<Pixels> = layout
        .runs
        .iter()
        .flat_map(|run| &run.glyphs)
        .map(|glyph| glyph.position.x)
        .collect();
    let width = layout.width;
    let bytes = text.as_bytes();
    let mut shift = px(0.);
    let mut i = 0;
    for run in &mut layout.runs {
        let run_font = run.font_id;
        for glyph in &mut run.glyphs {
            glyph.position.x += shift;
            if bytes.get(glyph.index) == Some(&b'\t') {
                let space = space(font_at(glyph.index).unwrap_or(run_font));
                let interval = TAB_SIZE * space;
                if interval > 0. {
                    let platform_advance = xs.get(i + 1).copied().unwrap_or(width) - xs[i];
                    let pen = f32::from(glyph.position.x);
                    let mut advance = interval - pen.rem_euclid(interval);
                    if advance < space / 2. {
                        advance += interval;
                    }
                    shift += px(advance) - platform_advance;
                }
            }
            i += 1;
        }
    }
    layout.width = width + shift;
}

// Combining marks (e.g. Thai vowel signs, Arabic diacritics) are shaped by
// HarfBuzz at the same x position as their base character. The force-width
// loop must not advance the cell counter for these zero-advance glyphs,
// otherwise they get displaced into the next cell. We detect them by checking
// whether shaped x has advanced by at least half a cell beyond the last base.
fn apply_force_width_to_layout(layout: &mut LineLayout, force_width: Pixels) {
    let mut glyph_pos: usize = 0;
    // NEG_INFINITY ensures the first glyph is always classified as a base.
    let mut last_base_shaped_x = px(f32::NEG_INFINITY);
    let mut last_base_actual_x = px(0.);

    for run in layout.runs.iter_mut() {
        for glyph in run.glyphs.iter_mut() {
            let shaped_x = glyph.position.x;

            if shaped_x > last_base_shaped_x + force_width * 0.5 {
                let forced_x = glyph_pos * force_width;
                if (shaped_x - forced_x).abs() > px(1.) {
                    glyph.position.x = forced_x;
                }
                last_base_shaped_x = shaped_x;
                last_base_actual_x = glyph.position.x;
                glyph_pos += 1;
            } else {
                glyph.position.x = last_base_actual_x + (shaped_x - last_base_shaped_x);
            }
        }
    }
}

/// A run of text with a single font.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash)]
#[expect(missing_docs)]
pub struct FontRun {
    pub len: usize,
    pub font_id: FontId,
}

trait AsCacheKeyRef {
    fn as_cache_key_ref(&self) -> CacheKeyRef<'_>;
}

#[derive(Clone, Debug, Eq)]
struct CacheKey {
    text: SharedString,
    font_size: Pixels,
    runs: SmallVec<[FontRun; 1]>,
    wrap_width: Option<Pixels>,
    force_width: Option<Pixels>,
    // Claudius U36c2k1b: a line clamp decides which wraps a wrapped line
    // has, and so which shaped clusters it splits.
    max_lines: Option<usize>,
}

#[derive(Copy, Clone, PartialEq, Eq, Hash)]
struct CacheKeyRef<'a> {
    text: &'a str,
    font_size: Pixels,
    runs: &'a [FontRun],
    wrap_width: Option<Pixels>,
    force_width: Option<Pixels>,
    max_lines: Option<usize>, // Claudius U36c2k1b
}

impl PartialEq for dyn AsCacheKeyRef + '_ {
    fn eq(&self, other: &dyn AsCacheKeyRef) -> bool {
        self.as_cache_key_ref() == other.as_cache_key_ref()
    }
}

impl Eq for dyn AsCacheKeyRef + '_ {}

impl Hash for dyn AsCacheKeyRef + '_ {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.as_cache_key_ref().hash(state)
    }
}

impl AsCacheKeyRef for CacheKey {
    fn as_cache_key_ref(&self) -> CacheKeyRef<'_> {
        CacheKeyRef {
            text: &self.text,
            font_size: self.font_size,
            runs: self.runs.as_slice(),
            wrap_width: self.wrap_width,
            force_width: self.force_width,
            max_lines: self.max_lines, // Claudius U36c2k1b
        }
    }
}

impl PartialEq for CacheKey {
    fn eq(&self, other: &Self) -> bool {
        self.as_cache_key_ref().eq(&other.as_cache_key_ref())
    }
}

impl Hash for CacheKey {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.as_cache_key_ref().hash(state);
    }
}

impl<'a> Borrow<dyn AsCacheKeyRef + 'a> for Arc<CacheKey> {
    fn borrow(&self) -> &(dyn AsCacheKeyRef + 'a) {
        self.as_ref() as &dyn AsCacheKeyRef
    }
}

impl AsCacheKeyRef for CacheKeyRef<'_> {
    fn as_cache_key_ref(&self) -> CacheKeyRef<'_> {
        *self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::GlyphId;

    fn glyph_at(x: f32, index: usize) -> ShapedGlyph {
        ShapedGlyph {
            id: GlyphId(0),
            position: point(px(x), px(0.)),
            index,
            is_emoji: false,
        }
    }

    fn make_layout(glyphs: Vec<ShapedGlyph>) -> LineLayout {
        LineLayout {
            font_size: px(16.),
            width: px(100.),
            ascent: px(12.),
            descent: px(4.),
            runs: vec![ShapedRun {
                font_id: FontId(0),
                glyphs,
            }],
            len: 0,
        }
    }

    fn glyph_x_positions(layout: &LineLayout) -> Vec<f32> {
        layout.runs[0]
            .glyphs
            .iter()
            .map(|g| f32::from(g.position.x))
            .collect()
    }

    #[test]
    fn test_wrap_preserves_shaped_clusters() {
        let mut layout = make_layout(vec![
            glyph_at(0., 0),
            glyph_at(5., 0),
            glyph_at(10., 3),
            glyph_at(15., 3),
        ]);
        layout.width = px(20.);
        layout.len = "你好".len();
        assert_eq!(
            layout
                .compute_wrap_boundaries("你好", px(15.), None, &mut WrapScratch::default())
                .as_slice(),
            &[WrapBoundary {
                run_ix: 0,
                glyph_ix: 2
            }],
        );

        let mut layout = make_layout(vec![glyph_at(0., 0), glyph_at(10., 0)]);
        layout.width = px(20.);
        layout.len = 1;
        assert!(
            layout
                .compute_wrap_boundaries("a", px(10.), None, &mut WrapScratch::default())
                .is_empty()
        );
    }

    #[test]
    fn test_wrap_right_to_left_text() {
        for (text, indices, expected_boundaries) in [
            ("אבג דהו", vec![11, 9, 7, 6, 4, 2, 0], vec![4]),
            ("a אבג b", vec![0, 1, 6, 4, 2, 8, 9], vec![2, 6]),
        ] {
            let mut layout = make_layout(
                indices
                    .iter()
                    .enumerate()
                    .map(|(position, index)| glyph_at(position as f32 * 10., *index))
                    .collect(),
            );
            layout.width = px(indices.len() as f32 * 10.);
            layout.len = text.len();
            assert_eq!(
                layout.compute_wrap_boundaries(text, px(40.), None, &mut WrapScratch::default()),
                expected_boundaries
                    .into_iter()
                    .map(|glyph_ix| WrapBoundary {
                        run_ix: 0,
                        glyph_ix
                    })
                    .collect::<SmallVec<[WrapBoundary; 1]>>(),
                "{text:?}",
            );
        }
    }

    #[test]
    fn test_wrap_ignores_breaks_inside_shaped_clusters() {
        let text = "x a-bcde";
        let mut layout = make_layout(
            [0, 1, 2, 5, 6, 7]
                .into_iter()
                .map(|index| glyph_at(index as f32 * 10., index))
                .collect(),
        );
        layout.width = px(80.);
        layout.len = text.len();
        assert_eq!(
            layout
                .compute_wrap_boundaries(text, px(60.), None, &mut WrapScratch::default())
                .as_slice(),
            &[WrapBoundary {
                run_ix: 0,
                glyph_ix: 2
            }],
        );
    }

    #[test]
    fn test_force_width_latin_unchanged() {
        let cell_width = px(8.);
        let mut layout = make_layout(vec![glyph_at(0., 0), glyph_at(8., 1), glyph_at(16., 2)]);

        apply_force_width_to_layout(&mut layout, cell_width);

        let positions = glyph_x_positions(&layout);
        assert_eq!(positions, vec![0., 8., 16.]);
    }

    #[test]
    fn test_force_width_combining_marks_not_advanced() {
        let cell_width = px(8.);
        // Simulates Thai "กี" — base consonant at x=0, combining vowel also at x=0
        let mut layout = make_layout(vec![
            glyph_at(0., 0), // ก (base)
            glyph_at(0., 3), // ี (combining mark, same x)
        ]);

        apply_force_width_to_layout(&mut layout, cell_width);

        let positions = glyph_x_positions(&layout);
        assert_eq!(positions, vec![0., 0.]);
    }

    #[test]
    fn test_force_width_base_after_combining_mark() {
        let cell_width = px(8.);
        let mut layout = make_layout(vec![glyph_at(0., 0), glyph_at(0., 3), glyph_at(8., 6)]);

        apply_force_width_to_layout(&mut layout, cell_width);

        let positions = glyph_x_positions(&layout);
        assert_eq!(positions, vec![0., 0., 8.]);
    }

    #[test]
    fn test_force_width_multiple_combining_marks() {
        let cell_width = px(8.);
        // Simulates "ก้" — base + vowel + tone mark (two combining marks stacked)
        let mut layout = make_layout(vec![
            glyph_at(0., 0), // ก (base)
            glyph_at(0., 3), // vowel (combining)
            glyph_at(0., 6), // tone mark (combining)
            glyph_at(8., 9), // next base
        ]);

        apply_force_width_to_layout(&mut layout, cell_width);

        let positions = glyph_x_positions(&layout);
        assert_eq!(positions, vec![0., 0., 0., 8.]);
    }

    #[test]
    fn test_force_width_corrects_drifted_base_positions() {
        let cell_width = px(8.);
        // Font metrics don't perfectly match cell grid — glyphs drift >1px from cell boundary
        let mut layout = make_layout(vec![
            glyph_at(0.5, 0),  // within 1px tolerance, kept as-is
            glyph_at(10.2, 1), // >1px off from 8.0, corrected
            glyph_at(19.8, 2), // >1px off from 16.0, corrected
        ]);

        apply_force_width_to_layout(&mut layout, cell_width);

        let positions = glyph_x_positions(&layout);
        assert_eq!(positions, vec![0.5, 8., 16.]);
    }

    #[test]
    fn test_force_width_combining_mark_after_within_tolerance_base() {
        let cell_width = px(8.);
        // Base glyph is within 1px of grid so it keeps its shaped position.
        // The combining mark must align to the base's actual position, not the grid slot.
        let mut layout = make_layout(vec![glyph_at(0.5, 0), glyph_at(0.5, 3)]);

        apply_force_width_to_layout(&mut layout, cell_width);

        let positions = glyph_x_positions(&layout);
        assert_eq!(positions, vec![0.5, 0.5]);
    }
}
