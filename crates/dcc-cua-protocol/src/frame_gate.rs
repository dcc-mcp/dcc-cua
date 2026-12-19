//! Dense luma change-region detection (`FrameGate`), busy-region suppression,
//! and padded BGRA region cropping for low-latency visual-servoing loops.
//!
//! Inspired by high-frequency desktop agent frame gating:
//! - Samples a dense `256 x 160` luma grid (`40,960` cell centers, ~5 px pitch
//!   on 1280 px frames) directly from raw BGRA pixels so small edits (typed
//!   characters, status readouts, numeric modals) are never missed.
//! - Computes the exact changed bounding rectangle `[x, y, width, height]` in
//!   source pixels rather than a coarse full-frame boolean hash.
//! - Tracks repeatedly animating regions (playheads, spinners, tickers, clocks)
//!   and suppresses redundant VLM frames when changes stay inside an already
//!   active busy region and semantic state has not changed, while immediately
//!   emitting any change outside that region or upon heartbeat expiry.

use serde::{Deserialize, Serialize};

/// Dense horizontal sample resolution (one sample every ~5 px at 1280 px wide).
pub const FRAME_GATE_COLS: usize = 256;
/// Dense vertical sample resolution (one sample every ~5 px at 800 px tall).
pub const FRAME_GATE_ROWS: usize = 160;
/// Total luma grid samples per frame (`256 * 160 = 40,960`).
pub const FRAME_GATE_CELLS: usize = FRAME_GATE_COLS * FRAME_GATE_ROWS;
/// Default per-cell luma delta threshold (0..=255) required to mark a cell changed.
pub const DEFAULT_LUMA_THRESHOLD: u8 = 6;

/// Pixel bounding rectangle `[x, y, width, height]` in source image coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PixelRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl PixelRect {
    #[must_use]
    pub const fn new(x: u32, y: u32, width: u32, height: u32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    #[must_use]
    pub const fn right(self) -> u32 {
        self.x.saturating_add(self.width)
    }

    #[must_use]
    pub const fn bottom(self) -> u32 {
        self.y.saturating_add(self.height)
    }

    #[must_use]
    pub const fn area(self) -> u64 {
        (self.width as u64).saturating_mul(self.height as u64)
    }

    /// Returns `true` when `other` is completely contained within `self`
    /// expanded by `margin` pixels on each edge.
    #[must_use]
    pub const fn contains_with_margin(self, other: Self, margin: u32) -> bool {
        let min_x = self.x.saturating_sub(margin);
        let min_y = self.y.saturating_sub(margin);
        let max_x = self.right().saturating_add(margin);
        let max_y = self.bottom().saturating_add(margin);
        other.x >= min_x && other.y >= min_y && other.right() <= max_x && other.bottom() <= max_y
    }

    /// Smallest rectangle enclosing both `self` and `other`.
    #[must_use]
    pub fn union(self, other: Self) -> Self {
        let x0 = self.x.min(other.x);
        let y0 = self.y.min(other.y);
        let x1 = self.right().max(other.right());
        let y1 = self.bottom().max(other.bottom());
        Self {
            x: x0,
            y: y0,
            width: x1.saturating_sub(x0),
            height: y1.saturating_sub(y0),
        }
    }

    /// Expand `self` by `pad` pixels on all sides, clamped to `(width, height)`.
    #[must_use]
    pub fn padded_and_clamped(self, pad: u32, frame_width: u32, frame_height: u32) -> Self {
        let x0 = self.x.saturating_sub(pad).min(frame_width);
        let y0 = self.y.saturating_sub(pad).min(frame_height);
        let x1 = self.right().saturating_add(pad).min(frame_width);
        let y1 = self.bottom().saturating_add(pad).min(frame_height);
        Self {
            x: x0,
            y: y0,
            width: x1.saturating_sub(x0),
            height: y1.saturating_sub(y0),
        }
    }
}

/// Summary of a detected pixel change between consecutive frames.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct FrameDiff {
    pub changed_rect: PixelRect,
    pub changed_cells: u32,
    pub total_cells: u32,
    /// Fraction of the frame covered by `changed_rect` (`0.0..=1.0`).
    pub changed_area_ratio: f32,
}

/// Decision returned by [`BusyRegionSuppressor`] for whether a captured frame
/// should be forwarded to a vision model.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum FrameGateDecision {
    /// Initial frame or heartbeat refresh requiring full-frame inspection.
    EmitFull { diff: Option<FrameDiff> },
    /// Meaningful change detected outside any suppressed busy region.
    EmitChanged { diff: FrameDiff },
    /// Identical frame within the heartbeat window; skip encoding & upload.
    SkipUnchanged,
    /// Change occurred strictly inside an already-animating busy region with
    /// no semantic-tree change; skip redundant model upload.
    SuppressBusyRegion { diff: FrameDiff },
}

/// Stateful dense luma change detector returning exact changed rectangles.
#[derive(Debug, Clone)]
pub struct FrameGate {
    threshold: u8,
    last_grid: Option<Vec<u8>>,
    last_dims: Option<(u32, u32)>,
}

impl Default for FrameGate {
    fn default() -> Self {
        Self::new(DEFAULT_LUMA_THRESHOLD)
    }
}

impl FrameGate {
    #[must_use]
    pub fn new(threshold: u8) -> Self {
        Self {
            threshold,
            last_grid: None,
            last_dims: None,
        }
    }

    #[must_use]
    pub const fn threshold(&self) -> u8 {
        self.threshold
    }

    pub fn reset(&mut self) {
        self.last_grid = None;
        self.last_dims = None;
    }

    /// Sample a `256 x 160` integer Rec.601 luma grid from tightly-packed or
    /// strided BGRA pixels (`row_stride_bytes >= width * 4`).
    #[must_use]
    pub fn sample_luma_grid(
        bgra: &[u8],
        width: u32,
        height: u32,
        row_stride_bytes: usize,
    ) -> Option<Vec<u8>> {
        if width == 0 || height == 0 {
            return None;
        }
        let w = width as usize;
        let h = height as usize;
        let min_row = w.checked_mul(4)?;
        if row_stride_bytes < min_row {
            return None;
        }
        let required = row_stride_bytes
            .checked_mul(h - 1)?
            .checked_add(min_row)?;
        if bgra.len() < required {
            return None;
        }

        // Precompute cell-center X byte offsets once per frame.
        let mut x_offsets = [0usize; FRAME_GATE_COLS];
        for (c, slot) in x_offsets.iter_mut().enumerate() {
            let sx = ((c * w + (w / 2)) / FRAME_GATE_COLS).min(w - 1);
            *slot = sx * 4;
        }

        let mut grid = vec![0u8; FRAME_GATE_CELLS];
        for r in 0..FRAME_GATE_ROWS {
            let sy = ((r * h + (h / 2)) / FRAME_GATE_ROWS).min(h - 1);
            let row_slice = &bgra[sy * row_stride_bytes..sy * row_stride_bytes + min_row];
            let out_row = &mut grid[r * FRAME_GATE_COLS..(r + 1) * FRAME_GATE_COLS];
            for (c, &ox) in x_offsets.iter().enumerate() {
                let b = u32::from(row_slice[ox]);
                let g = u32::from(row_slice[ox + 1]);
                let r_ch = u32::from(row_slice[ox + 2]);
                out_row[c] = ((b * 29 + g * 150 + r_ch * 77) >> 8) as u8;
            }
        }
        Some(grid)
    }

    /// Feed a BGRA frame; returns `None` when unchanged or invalid dimensions,
    /// otherwise returns the changed pixel bounding box and updates baseline.
    ///
    /// Note: when unchanged, the previous baseline is intentionally preserved
    /// so gradual multi-frame drifts accumulate instead of slipping beneath
    /// the threshold one step at a time.
    pub fn feed_bgra(
        &mut self,
        bgra: &[u8],
        width: u32,
        height: u32,
        row_stride_bytes: usize,
    ) -> Option<FrameDiff> {
        let grid = Self::sample_luma_grid(bgra, width, height, row_stride_bytes)?;
        self.feed_grid(grid, width, height)
    }

    /// Compare a pre-sampled luma grid against the stored baseline.
    pub fn feed_grid(&mut self, grid: Vec<u8>, width: u32, height: u32) -> Option<FrameDiff> {
        if grid.len() != FRAME_GATE_CELLS || width == 0 || height == 0 {
            return None;
        }
        let Some(prev) = self.last_grid.as_ref() else {
            self.last_grid = Some(grid);
            self.last_dims = Some((width, height));
            return Some(FrameDiff {
                changed_rect: PixelRect::new(0, 0, width, height),
                changed_cells: FRAME_GATE_CELLS as u32,
                total_cells: FRAME_GATE_CELLS as u32,
                changed_area_ratio: 1.0,
            });
        };
        if self.last_dims != Some((width, height)) || prev.len() != grid.len() {
            self.last_grid = Some(grid);
            self.last_dims = Some((width, height));
            return Some(FrameDiff {
                changed_rect: PixelRect::new(0, 0, width, height),
                changed_cells: FRAME_GATE_CELLS as u32,
                total_cells: FRAME_GATE_CELLS as u32,
                changed_area_ratio: 1.0,
            });
        }

        let thresh = self.threshold;
        let mut min_c = FRAME_GATE_COLS;
        let mut min_r = FRAME_GATE_ROWS;
        let mut max_c = 0usize;
        let mut max_r = 0usize;
        let mut changed_cells = 0u32;

        for r in 0..FRAME_GATE_ROWS {
            let base = r * FRAME_GATE_COLS;
            let cur_row = &grid[base..base + FRAME_GATE_COLS];
            let prev_row = &prev[base..base + FRAME_GATE_COLS];
            for c in 0..FRAME_GATE_COLS {
                if cur_row[c].abs_diff(prev_row[c]) > thresh {
                    changed_cells += 1;
                    if c < min_c {
                        min_c = c;
                    }
                    if c > max_c {
                        max_c = c;
                    }
                    if r < min_r {
                        min_r = r;
                    }
                    if r > max_r {
                        max_r = r;
                    }
                }
            }
        }

        if changed_cells == 0 {
            return None;
        }

        self.last_grid = Some(grid);
        let cw = f64::from(width) / FRAME_GATE_COLS as f64;
        let rh = f64::from(height) / FRAME_GATE_ROWS as f64;
        let x0 = ((min_c as f64) * cw).floor() as u32;
        let y0 = ((min_r as f64) * rh).floor() as u32;
        let x1 = (((max_c + 1) as f64) * cw).ceil().min(f64::from(width)) as u32;
        let y1 = (((max_r + 1) as f64) * rh).ceil().min(f64::from(height)) as u32;
        let rect = PixelRect::new(
            x0,
            y0,
            x1.saturating_sub(x0).max(1),
            y1.saturating_sub(y0).max(1),
        );
        let total_area = (u64::from(width) * u64::from(height)).max(1);
        let changed_area_ratio = (rect.area() as f64 / total_area as f64).clamp(0.0, 1.0) as f32;
        Some(FrameDiff {
            changed_rect: rect,
            changed_cells,
            total_cells: FRAME_GATE_CELLS as u32,
            changed_area_ratio,
        })
    }
}

/// Configuration for [`BusyRegionSuppressor`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BusyRegionConfig {
    /// Pixel margin around a tracked busy region when testing containment.
    pub containment_margin_px: u32,
    /// Consecutive hits in the same small area required before classifying it
    /// as a busy region (default: 2).
    pub hits_to_classify_busy: u32,
    /// Maximum fraction of total frame area eligible for busy suppression
    /// (default: 0.25, so full-window navigation is never suppressed).
    pub max_busy_area_ratio: f32,
    /// Maximum silence interval in milliseconds before forcing a heartbeat frame.
    pub heartbeat_ms: u64,
}

impl Default for BusyRegionConfig {
    fn default() -> Self {
        Self {
            containment_margin_px: 16,
            hits_to_classify_busy: 2,
            max_busy_area_ratio: 0.25,
            heartbeat_ms: 2_000,
        }
    }
}

/// Combines [`FrameGate`] with busy-region tracking so animated banners,
/// blinking carets, and timeline playheads do not flood the VLM while new
/// changes elsewhere on the window pass through immediately.
#[derive(Debug, Clone)]
pub struct BusyRegionSuppressor {
    gate: FrameGate,
    config: BusyRegionConfig,
    last_emitted_ms: Option<u64>,
    candidate_busy_rect: Option<PixelRect>,
    candidate_hits: u32,
}

impl BusyRegionSuppressor {
    #[must_use]
    pub fn new(threshold: u8, config: BusyRegionConfig) -> Self {
        Self {
            gate: FrameGate::new(threshold),
            config,
            last_emitted_ms: None,
            candidate_busy_rect: None,
            candidate_hits: 0,
        }
    }

    pub fn reset(&mut self) {
        self.gate.reset();
        self.last_emitted_ms = None;
        self.candidate_busy_rect = None;
        self.candidate_hits = 0;
    }

    /// Evaluate a captured BGRA frame at timestamp `now_ms`.
    ///
    /// Pass `semantic_changed = true` whenever the target window's UIA/focus
    /// state changed since the last emitted frame so semantic transitions are
    /// never suppressed.
    pub fn evaluate(
        &mut self,
        bgra: &[u8],
        width: u32,
        height: u32,
        row_stride_bytes: usize,
        now_ms: u64,
        semantic_changed: bool,
    ) -> FrameGateDecision {
        let is_first = self.last_emitted_ms.is_none();
        let diff = self.gate.feed_bgra(bgra, width, height, row_stride_bytes);
        if is_first {
            self.last_emitted_ms = Some(now_ms);
            return FrameGateDecision::EmitFull { diff };
        }
        let heartbeat_due = self
            .last_emitted_ms
            .is_none_or(|t| now_ms.saturating_sub(t) >= self.config.heartbeat_ms);

        let Some(diff) = diff else {
            if semantic_changed || heartbeat_due {
                self.last_emitted_ms = Some(now_ms);
                return FrameGateDecision::EmitFull { diff: None };
            }
            return FrameGateDecision::SkipUnchanged;
        };

        if semantic_changed {
            self.candidate_busy_rect = None;
            self.candidate_hits = 0;
            self.last_emitted_ms = Some(now_ms);
            return FrameGateDecision::EmitChanged { diff };
        }

        let eligible_for_busy = diff.changed_area_ratio <= self.config.max_busy_area_ratio;
        if eligible_for_busy {
            match self.candidate_busy_rect {
                Some(busy)
                    if busy.contains_with_margin(
                        diff.changed_rect,
                        self.config.containment_margin_px,
                    ) =>
                {
                    let merged = busy.union(diff.changed_rect);
                    let total_area = (u64::from(width) * u64::from(height)).max(1);
                    let merged_ratio = merged.area() as f32 / total_area as f32;
                    if merged_ratio <= self.config.max_busy_area_ratio {
                        self.candidate_busy_rect = Some(merged);
                        self.candidate_hits = self.candidate_hits.saturating_add(1);
                        if self.candidate_hits >= self.config.hits_to_classify_busy
                            && !heartbeat_due
                        {
                            return FrameGateDecision::SuppressBusyRegion { diff };
                        }
                    } else {
                        self.candidate_busy_rect = Some(diff.changed_rect);
                        self.candidate_hits = 1;
                    }
                }
                _ => {
                    self.candidate_busy_rect = Some(diff.changed_rect);
                    self.candidate_hits = 1;
                }
            }
        } else {
            self.candidate_busy_rect = None;
            self.candidate_hits = 0;
        }

        self.last_emitted_ms = Some(now_ms);
        FrameGateDecision::EmitChanged { diff }
    }
}

/// Extract a tightly-packed BGRA crop for `rect` (expanded by `pad_px` and
/// clamped to frame bounds). Returns `(cropped_bgra, actual_rect)`.
#[must_use]
pub fn crop_bgra_region(
    bgra: &[u8],
    width: u32,
    height: u32,
    row_stride_bytes: usize,
    rect: PixelRect,
    pad_px: u32,
) -> Option<(Vec<u8>, PixelRect)> {
    if width == 0 || height == 0 {
        return None;
    }
    let min_row = (width as usize).checked_mul(4)?;
    if row_stride_bytes < min_row {
        return None;
    }
    let required = row_stride_bytes
        .checked_mul(height as usize - 1)?
        .checked_add(min_row)?;
    if bgra.len() < required {
        return None;
    }
    let actual = rect.padded_and_clamped(pad_px, width, height);
    if actual.width == 0 || actual.height == 0 {
        return None;
    }
    let copy_bytes = (actual.width as usize).checked_mul(4)?;
    let mut out = Vec::with_capacity(copy_bytes.checked_mul(actual.height as usize)?);
    let x_byte = actual.x as usize * 4;
    for row in actual.y..actual.bottom() {
        let start = row as usize * row_stride_bytes + x_byte;
        out.extend_from_slice(&bgra[start..start + copy_bytes]);
    }
    Some((out, actual))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid_bgra(width: u32, height: u32, bgra: [u8; 4]) -> Vec<u8> {
        let mut buf = vec![0u8; width as usize * height as usize * 4];
        for px in buf.chunks_exact_mut(4) {
            px.copy_from_slice(&bgra);
        }
        buf
    }

    fn paint_rect(buf: &mut [u8], width: u32, rect: PixelRect, bgra: [u8; 4]) {
        for y in rect.y..rect.bottom() {
            for x in rect.x..rect.right() {
                let i = (y as usize * width as usize + x as usize) * 4;
                buf[i..i + 4].copy_from_slice(&bgra);
            }
        }
    }

    #[test]
    fn frame_gate_detects_small_localized_edit_and_skips_identical_frames() {
        let mut gate = FrameGate::default();
        let (w, h) = (1280, 800);
        let mut frame = solid_bgra(w, h, [32, 32, 32, 255]);

        let first = gate.feed_bgra(&frame, w, h, w as usize * 4).unwrap();
        assert_eq!(first.changed_rect, PixelRect::new(0, 0, w, h));
        assert!(gate.feed_bgra(&frame, w, h, w as usize * 4).is_none());

        // Paint a small 16x16 edit (like a typed glyph or readout change).
        paint_rect(&mut frame, w, PixelRect::new(600, 300, 16, 16), [220, 220, 220, 255]);
        let diff = gate.feed_bgra(&frame, w, h, w as usize * 4).unwrap();
        // 1280 / 256 = 5 px cell width; cell centers at 602, 607, 612 hit [600..616) -> [600..615).
        assert!(diff.changed_rect.x <= 600);
        assert!(diff.changed_rect.right() >= 615);
        assert!(diff.changed_rect.y <= 300);
        assert!(diff.changed_rect.bottom() >= 315);
        assert!(diff.changed_area_ratio < 0.01);
        assert!(gate.feed_bgra(&frame, w, h, w as usize * 4).is_none());
    }

    #[test]
    fn busy_region_suppressor_drops_repeated_banner_updates_but_passes_new_area() {
        let mut sup = BusyRegionSuppressor::new(DEFAULT_LUMA_THRESHOLD, BusyRegionConfig::default());
        let (w, h) = (1280, 800);
        let stride = w as usize * 4;
        let mut frame = solid_bgra(w, h, [40, 40, 40, 255]);

        assert!(matches!(
            sup.evaluate(&frame, w, h, stride, 0, false),
            FrameGateDecision::EmitFull { .. }
        ));
        assert_eq!(
            sup.evaluate(&frame, w, h, stride, 100, false),
            FrameGateDecision::SkipUnchanged
        );

        // First animation tick in bottom banner -> emitted (candidate hit 1).
        paint_rect(&mut frame, w, PixelRect::new(900, 740, 120, 40), [180, 180, 180, 255]);
        assert!(matches!(
            sup.evaluate(&frame, w, h, stride, 250, false),
            FrameGateDecision::EmitChanged { .. }
        ));

        // Second animation tick in the exact same banner -> suppressed as busy!
        paint_rect(&mut frame, w, PixelRect::new(900, 740, 120, 40), [90, 90, 90, 255]);
        assert!(matches!(
            sup.evaluate(&frame, w, h, stride, 500, false),
            FrameGateDecision::SuppressBusyRegion { .. }
        ));

        // Third animation tick, still suppressed before heartbeat.
        paint_rect(&mut frame, w, PixelRect::new(905, 742, 110, 36), [230, 230, 230, 255]);
        assert!(matches!(
            sup.evaluate(&frame, w, h, stride, 750, false),
            FrameGateDecision::SuppressBusyRegion { .. }
        ));

        // Change in a brand-new area (top-left viewport) -> immediately emitted!
        paint_rect(&mut frame, w, PixelRect::new(100, 100, 80, 80), [240, 200, 180, 255]);
        assert!(matches!(
            sup.evaluate(&frame, w, h, stride, 900, false),
            FrameGateDecision::EmitChanged { .. }
        ));
    }

    #[test]
    fn crop_bgra_region_extracts_exact_padded_pixels() {
        let (w, h) = (32, 24);
        let mut frame = solid_bgra(w, h, [10, 20, 30, 255]);
        paint_rect(&mut frame, w, PixelRect::new(10, 8, 4, 4), [200, 150, 100, 255]);
        let (cropped, rect) =
            crop_bgra_region(&frame, w, h, w as usize * 4, PixelRect::new(10, 8, 4, 4), 2).unwrap();
        assert_eq!(rect, PixelRect::new(8, 6, 8, 8));
        assert_eq!(cropped.len(), 8 * 8 * 4);
        // Top-left padding pixel is background; (2, 2) inside crop is painted.
        assert_eq!(&cropped[0..4], &[10, 20, 30, 255]);
        let inner = (2 * 8 + 2) * 4;
        assert_eq!(&cropped[inner..inner + 4], &[200, 150, 100, 255]);
    }
}
