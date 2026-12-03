//! High-performance pure-Rust premultiplied-BGRA32 antialiased SDF vector
//! rasterizer for Figma / Swarm-Cursors style parallel agent HUD rendering.
//!
//! Optimized for 16–32+ parallel agents at 60fps:
//! - Dirty-rect partial buffer clear (avoids full 8–33MB `memset` per frame)
//! - Squared-distance early reject before `sqrt` in circle/ring/arc loops
//! - Interior fast-path in `fill_round_rect` (skips `hypot` for non-corner pixels)
//! - Handoff Bezier arcs, workspace zone brackets, and 3-tier LOD (`Full`/`Compact`/`HiveMini`)

use dcc_cua_protocol::swarm_cursors::SwarmCursorTool;

use super::state::ActiveSwarmCursor;

#[derive(Debug, Clone, Copy)]
pub(crate) struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba {
    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    pub fn with_alpha_scale(self, scale: f32) -> Self {
        Self {
            r: self.r,
            g: self.g,
            b: self.b,
            a: (f32::from(self.a) * scale.clamp(0.0, 1.0)).round() as u8,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CursorLodStyle {
    /// Full pill + avatar + progress bar + detail toast.
    Full,
    /// Sleek compact pill (avatar + short label + progress bar, no detail toast).
    Compact,
    /// High-density Hive mini-badge (small avatar + tight name + micro progress bar).
    HiveMini,
}

/// Premultiplied BGRA32 surface compatible directly with Win32 `CreateDIBSection`
/// + `UpdateLayeredWindow(AC_SRC_ALPHA)`.
pub(crate) struct Canvas<'a> {
    pub width: i32,
    pub height: i32,
    pub pixels: &'a mut [u8],
    dirty: Vec<[i32; 4]>,
}

impl<'a> Canvas<'a> {
    pub fn new(width: i32, height: i32, pixels: &'a mut [u8]) -> Self {
        Self {
            width,
            height,
            pixels,
            dirty: Vec::with_capacity(64),
        }
    }

    pub fn clear(&mut self) {
        self.pixels.fill(0);
        self.dirty.clear();
    }

    /// Zero only the dirty rectangles painted on the previous frame (~6-12x faster
    /// than clearing an entire 1920x1112 or 4K buffer on every 60fps tick).
    pub fn clear_rects(&mut self, rects: &[[i32; 4]]) {
        self.dirty.clear();
        let stride = (self.width as usize) * 4;
        for &[x0, y0, x1, y1] in rects {
            let cx0 = x0.clamp(0, self.width);
            let cx1 = x1.clamp(0, self.width);
            let cy0 = y0.clamp(0, self.height);
            let cy1 = y1.clamp(0, self.height);
            if cx1 <= cx0 || cy1 <= cy0 {
                continue;
            }
            let row_start = (cx0 as usize) * 4;
            let row_end = (cx1 as usize) * 4;
            for y in cy0..cy1 {
                let off = (y as usize) * stride;
                self.pixels[off + row_start..off + row_end].fill(0);
            }
        }
    }

    #[inline]
    pub fn mark_dirty(&mut self, x0: i32, y0: i32, x1: i32, y1: i32) {
        let cx0 = x0.saturating_sub(2).clamp(0, self.width);
        let cy0 = y0.saturating_sub(2).clamp(0, self.height);
        let cx1 = x1.saturating_add(2).clamp(0, self.width);
        let cy1 = y1.saturating_add(2).clamp(0, self.height);
        if cx1 <= cx0 || cy1 <= cy0 {
            return;
        }
        // Coalesce with last rect if overlapping/adjacent to keep dirty list tiny
        if let Some(last) = self.dirty.last_mut()
            && cx0 <= last[2] + 8
            && cx1 + 8 >= last[0]
            && cy0 <= last[3] + 8
            && cy1 + 8 >= last[1]
        {
            last[0] = last[0].min(cx0);
            last[1] = last[1].min(cy0);
            last[2] = last[2].max(cx1);
            last[3] = last[3].max(cy1);
            return;
        }
        self.dirty.push([cx0, cy0, cx1, cy1]);
    }

    pub fn take_dirty(self) -> Vec<[i32; 4]> {
        self.dirty
    }

    #[inline]
    pub fn blend_pixel(&mut self, x: i32, y: i32, color: Rgba, coverage: f32) {
        if x < 0 || y < 0 || x >= self.width || y >= self.height {
            return;
        }
        let alpha = (f32::from(color.a) / 255.0) * coverage.clamp(0.0, 1.0);
        if alpha <= 0.002 {
            return;
        }
        let idx = ((y * self.width + x) * 4) as usize;
        let inv = 1.0 - alpha;

        let sb = f32::from(color.b) * alpha;
        let sg = f32::from(color.g) * alpha;
        let sr = f32::from(color.r) * alpha;
        let sa = 255.0 * alpha;

        let db = f32::from(self.pixels[idx]);
        let dg = f32::from(self.pixels[idx + 1]);
        let dr = f32::from(self.pixels[idx + 2]);
        let da = f32::from(self.pixels[idx + 3]);

        self.pixels[idx] = (sb + db * inv).min(255.0) as u8;
        self.pixels[idx + 1] = (sg + dg * inv).min(255.0) as u8;
        self.pixels[idx + 2] = (sr + dr * inv).min(255.0) as u8;
        self.pixels[idx + 3] = (sa + da * inv).min(255.0) as u8;
    }

    pub fn fill_circle(&mut self, cx: f32, cy: f32, radius: f32, color: Rgba) {
        if radius <= 0.0 || color.a == 0 {
            return;
        }
        let max_r = radius + 0.6;
        let max_r2 = max_r * max_r;
        let inner_r = (radius - 0.6).max(0.0);
        let inner_r2 = inner_r * inner_r;
        let min_x = (cx - radius - 1.5).floor() as i32;
        let max_x = (cx + radius + 1.5).ceil() as i32;
        let min_y = (cy - radius - 1.5).floor() as i32;
        let max_y = (cy + radius + 1.5).ceil() as i32;
        self.mark_dirty(min_x, min_y, max_x + 1, max_y + 1);
        for y in min_y.max(0)..=max_y.min(self.height - 1) {
            let dy = (y as f32 + 0.5) - cy;
            let dy2 = dy * dy;
            for x in min_x.max(0)..=max_x.min(self.width - 1) {
                let dx = (x as f32 + 0.5) - cx;
                let d2 = dx * dx + dy2;
                if d2 > max_r2 {
                    continue;
                }
                if d2 <= inner_r2 {
                    self.blend_pixel(x, y, color, 1.0);
                } else {
                    let cov = (0.5 - (d2.sqrt() - radius)).clamp(0.0, 1.0);
                    if cov > 0.0 {
                        self.blend_pixel(x, y, color, cov);
                    }
                }
            }
        }
    }

    pub fn stroke_circle(&mut self, cx: f32, cy: f32, radius: f32, thickness: f32, color: Rgba) {
        if radius <= 0.0 || color.a == 0 {
            return;
        }
        let half = thickness * 0.5;
        let outer = radius + half + 0.6;
        let inner = (radius - half - 0.6).max(0.0);
        let outer2 = outer * outer;
        let inner2 = inner * inner;
        let min_x = (cx - outer - 1.0).floor() as i32;
        let max_x = (cx + outer + 1.0).ceil() as i32;
        let min_y = (cy - outer - 1.0).floor() as i32;
        let max_y = (cy + outer + 1.0).ceil() as i32;
        self.mark_dirty(min_x, min_y, max_x + 1, max_y + 1);
        for y in min_y.max(0)..=max_y.min(self.height - 1) {
            let dy = (y as f32 + 0.5) - cy;
            let dy2 = dy * dy;
            for x in min_x.max(0)..=max_x.min(self.width - 1) {
                let dx = (x as f32 + 0.5) - cx;
                let d2 = dx * dx + dy2;
                if d2 > outer2 || d2 < inner2 {
                    continue;
                }
                let dist = (d2.sqrt() - radius).abs() - half;
                let cov = (0.5 - dist).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_pixel(x, y, color, cov);
                }
            }
        }
    }

    /// Antialiased circular progress arc starting at 12 o'clock clockwise (`fraction` in 0..=1).
    pub fn stroke_progress_arc(
        &mut self,
        cx: f32,
        cy: f32,
        radius: f32,
        thickness: f32,
        fraction: f32,
        color: Rgba,
    ) {
        let frac = fraction.clamp(0.0, 1.0);
        if frac <= 0.005 || color.a == 0 {
            return;
        }
        let sweep = frac * std::f32::consts::TAU;
        let half = thickness * 0.5;
        let outer = radius + half + 0.6;
        let inner = (radius - half - 0.6).max(0.0);
        let outer2 = outer * outer;
        let inner2 = inner * inner;
        let min_x = (cx - outer - 1.0).floor() as i32;
        let max_x = (cx + outer + 1.0).ceil() as i32;
        let min_y = (cy - outer - 1.0).floor() as i32;
        let max_y = (cy + outer + 1.0).ceil() as i32;
        self.mark_dirty(min_x, min_y, max_x + 1, max_y + 1);
        for y in min_y.max(0)..=max_y.min(self.height - 1) {
            let dy = (y as f32 + 0.5) - cy;
            let dy2 = dy * dy;
            for x in min_x.max(0)..=max_x.min(self.width - 1) {
                let dx = (x as f32 + 0.5) - cx;
                let d2 = dx * dx + dy2;
                if d2 > outer2 || d2 < inner2 {
                    continue;
                }
                let dist = (d2.sqrt() - radius).abs() - half;
                let ring_cov = (0.5 - dist).clamp(0.0, 1.0);
                if ring_cov <= 0.0 {
                    continue;
                }
                let mut angle = dx.atan2(-dy);
                if angle < 0.0 {
                    angle += std::f32::consts::TAU;
                }
                if angle <= sweep {
                    self.blend_pixel(x, y, color, ring_cov);
                }
            }
        }
    }

    pub fn fill_round_rect(&mut self, x0: f32, y0: f32, w: f32, h: f32, radius: f32, color: Rgba) {
        if w <= 0.0 || h <= 0.0 || color.a == 0 {
            return;
        }
        let r = radius.min(w * 0.5).min(h * 0.5);
        let cx = x0 + w * 0.5;
        let cy = y0 + h * 0.5;
        let bx = w * 0.5 - r;
        let by = h * 0.5 - r;
        let min_x = (x0 - 1.5).floor() as i32;
        let max_x = (x0 + w + 1.5).ceil() as i32;
        let min_y = (y0 - 1.5).floor() as i32;
        let max_y = (y0 + h + 1.5).ceil() as i32;
        self.mark_dirty(min_x, min_y, max_x + 1, max_y + 1);
        let r_inner = r - 0.6;
        for y in min_y.max(0)..=max_y.min(self.height - 1) {
            let py = (y as f32 + 0.5 - cy).abs() - by;
            for x in min_x.max(0)..=max_x.min(self.width - 1) {
                let px = (x as f32 + 0.5 - cx).abs() - bx;
                // Fast interior path: skip `hypot` for 80%+ of pixels inside pills/panels
                if px <= 0.0 && py <= 0.0 {
                    let interior = px.max(py) - r;
                    if interior <= -0.6 {
                        self.blend_pixel(x, y, color, 1.0);
                    } else {
                        let cov = (0.5 - interior).clamp(0.0, 1.0);
                        if cov > 0.0 {
                            self.blend_pixel(x, y, color, cov);
                        }
                    }
                    continue;
                }
                let qx = px.max(0.0);
                let qy = py.max(0.0);
                let d2 = qx * qx + qy * qy;
                if d2 > (r + 0.6) * (r + 0.6) {
                    continue;
                }
                let dist = if r_inner > 0.0 && d2 < r_inner * r_inner {
                    -1.0
                } else {
                    d2.sqrt() - r
                };
                let cov = (0.5 - dist).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_pixel(x, y, color, cov);
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn stroke_round_rect(
        &mut self,
        x0: f32,
        y0: f32,
        w: f32,
        h: f32,
        radius: f32,
        thickness: f32,
        color: Rgba,
    ) {
        if w <= 0.0 || h <= 0.0 || color.a == 0 {
            return;
        }
        let r = radius.min(w * 0.5).min(h * 0.5);
        let half = thickness * 0.5;
        let cx = x0 + w * 0.5;
        let cy = y0 + h * 0.5;
        let bx = w * 0.5 - r;
        let by = h * 0.5 - r;
        let min_x = (x0 - half - 1.5).floor() as i32;
        let max_x = (x0 + w + half + 1.5).ceil() as i32;
        let min_y = (y0 - half - 1.5).floor() as i32;
        let max_y = (y0 + h + half + 1.5).ceil() as i32;
        self.mark_dirty(min_x, min_y, max_x + 1, max_y + 1);
        let skip_inner = half + 1.0;
        for y in min_y.max(0)..=max_y.min(self.height - 1) {
            let py = (y as f32 + 0.5 - cy).abs() - by;
            for x in min_x.max(0)..=max_x.min(self.width - 1) {
                let px = (x as f32 + 0.5 - cx).abs() - bx;
                // Skip pixels deep inside the rectangle interior
                if px < -skip_inner && py < -skip_inner {
                    continue;
                }
                let qx = px.max(0.0);
                let qy = py.max(0.0);
                let sdf = (qx * qx + qy * qy).sqrt() + px.max(py).min(0.0) - r;
                let dist = sdf.abs() - half;
                let cov = (0.5 - dist).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_pixel(x, y, color, cov);
                }
            }
        }
    }

    pub fn draw_line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, thickness: f32, color: Rgba) {
        if color.a == 0 {
            return;
        }
        let half = thickness * 0.5;
        let pad = half + 1.5;
        let min_x = (x0.min(x1) - pad).floor() as i32;
        let max_x = (x0.max(x1) + pad).ceil() as i32;
        let min_y = (y0.min(y1) - pad).floor() as i32;
        let max_y = (y0.max(y1) + pad).ceil() as i32;
        self.mark_dirty(min_x, min_y, max_x + 1, max_y + 1);
        let dx = x1 - x0;
        let dy = y1 - y0;
        let len_sq = (dx * dx + dy * dy).max(1e-5);
        let max_d2 = (half + 0.6) * (half + 0.6);
        for y in min_y.max(0)..=max_y.min(self.height - 1) {
            let py = y as f32 + 0.5;
            for x in min_x.max(0)..=max_x.min(self.width - 1) {
                let px = x as f32 + 0.5;
                let t = (((px - x0) * dx + (py - y0) * dy) / len_sq).clamp(0.0, 1.0);
                let ex = px - (x0 + t * dx);
                let ey = py - (y0 + t * dy);
                let d2 = ex * ex + ey * ey;
                if d2 > max_d2 {
                    continue;
                }
                let cov = (0.5 - (d2.sqrt() - half)).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_pixel(x, y, color, cov);
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_dashed_line(
        &mut self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        thickness: f32,
        dash: f32,
        gap: f32,
        color: Rgba,
    ) {
        if !x0.is_finite() || !y0.is_finite() || !x1.is_finite() || !y1.is_finite() {
            return;
        }
        // Clip segment to expanded canvas bounds (Liang-Barsky) so extreme offscreen
        // finite anchors can never stall the 60fps render thread.
        let pad = thickness.max(1.0) + 4.0;
        let min_x = -pad;
        let max_x = self.width as f32 + pad;
        let min_y = -pad;
        let max_y = self.height as f32 + pad;
        let dx = x1 - x0;
        let dy = y1 - y0;
        let mut t0 = 0.0_f32;
        let mut t1 = 1.0_f32;
        for (p, q) in [
            (-dx, x0 - min_x),
            (dx, max_x - x0),
            (-dy, y0 - min_y),
            (dy, max_y - y0),
        ] {
            if p.abs() <= 1e-6 {
                if q < 0.0 {
                    return;
                }
            } else {
                let r = q / p;
                if p < 0.0 {
                    if r > t1 {
                        return;
                    }
                    t0 = t0.max(r);
                } else {
                    if r < t0 {
                        return;
                    }
                    t1 = t1.min(r);
                }
            }
        }
        let cx0 = x0 + t0 * dx;
        let cy0 = y0 + t0 * dy;
        let cx1 = x0 + t1 * dx;
        let cy1 = y0 + t1 * dy;
        let total = (cx1 - cx0).hypot(cy1 - cy0);
        if !total.is_finite() || total < 1.0 {
            return;
        }
        let step = (dash + gap).max(2.0);
        let ux = (cx1 - cx0) / total;
        let uy = (cy1 - cy0) / total;
        let mut d = 0.0;
        while d < total {
            let seg_end = (d + dash).min(total);
            self.draw_line(
                cx0 + ux * d,
                cy0 + uy * d,
                cx0 + ux * seg_end,
                cy0 + uy * seg_end,
                thickness,
                color,
            );
            d += step;
        }
    }

    /// Softly breathing 4-edge inner-glow target window border dynamically colored
    /// by the active companion skin (`primary` ↔ `secondary`), matching the classic
    /// `dcc-cua` control frame with quadratic inward falloff and zero interior cost.
    pub fn draw_breathing_target_frame(
        &mut self,
        thickness: i32,
        outer_alpha: u8,
        primary: (u8, u8, u8),
        secondary: (u8, u8, u8),
        wave: f32,
    ) {
        let w = self.width;
        let h = self.height;
        if w < 16 || h < 16 || thickness <= 1 || outer_alpha == 0 {
            return;
        }
        let thick = thickness.min(w / 4).min(h / 4).max(2);
        let thick_f = thick as f32;
        let max_a = f32::from(outer_alpha);
        let w_f = (w - 1).max(1) as f32;
        let h_f = (h - 1).max(1) as f32;

        // Mark only the 4 thin edge bands dirty so interior pixels stay zero-cost!
        self.mark_dirty(0, 0, w, thick);
        self.mark_dirty(0, h - thick, w, h);
        self.mark_dirty(0, thick, thick, h - thick);
        self.mark_dirty(w - thick, thick, w, h - thick);

        let pr = f32::from(primary.0);
        let pg = f32::from(primary.1);
        let pb = f32::from(primary.2);
        let sr = f32::from(secondary.0);
        let sg = f32::from(secondary.1);
        let sb = f32::from(secondary.2);
        let wave_bias = (wave.clamp(0.0, 1.0) - 0.5) * 0.28;

        let paint_px = |canvas: &mut Self, x: i32, y: i32, dist_edge: i32| {
            let frac = (1.0 - (dist_edge as f32) / thick_f).clamp(0.0, 1.0);
            // Quadratic inward fade matching `target_frame_band_alpha` + crisp 2px outer luminous rim
            let mut a = max_a * frac * frac;
            if dist_edge < 2 {
                a = a.max((max_a * 1.65).min(235.0));
            }
            if a <= 1.0 {
                return;
            }
            // Smooth diagonal skin gradient (`primary` top-left ↔ `secondary` bottom-right) gently breathing
            let diag = (((x as f32) / w_f) + ((y as f32) / h_f)) * 0.5;
            let mix_t = (diag + wave_bias).clamp(0.0, 1.0);
            let r = (pr + (sr - pr) * mix_t).clamp(0.0, 255.0) as u8;
            let g = (pg + (sg - pg) * mix_t).clamp(0.0, 255.0) as u8;
            let b = (pb + (sb - pb) * mix_t).clamp(0.0, 255.0) as u8;
            canvas.blend_pixel(x, y, Rgba::new(r, g, b, a.clamp(0.0, 255.0) as u8), 1.0);
        };

        // Top & bottom horizontal bands (full width)
        for y in 0..thick {
            for x in 0..w {
                let d = y.min(x).min(w - 1 - x);
                paint_px(self, x, y, d);
            }
        }
        for y in (h - thick)..h {
            let dy = h - 1 - y;
            for x in 0..w {
                let d = dy.min(x).min(w - 1 - x);
                paint_px(self, x, y, d);
            }
        }
        // Left & right vertical bands (between top and bottom bands — zero overdraw!)
        for y in thick..(h - thick) {
            for x in 0..thick {
                paint_px(self, x, y, x);
            }
            for x in (w - thick)..w {
                paint_px(self, x, y, w - 1 - x);
            }
        }
    }

    /// Crisp 4-point star sparkle for celebration & star click bursts.
    pub fn draw_four_point_star(
        &mut self,
        cx: f32,
        cy: f32,
        radius: f32,
        thickness: f32,
        color: Rgba,
    ) {
        if radius <= 0.5 || color.a == 0 {
            return;
        }
        self.draw_line(cx - radius, cy, cx + radius, cy, thickness, color);
        self.draw_line(cx, cy - radius, cx, cy + radius, thickness, color);
        let diag = radius * 0.48;
        let sub = (thickness * 0.72).max(1.0);
        self.draw_line(
            cx - diag,
            cy - diag,
            cx + diag,
            cy + diag,
            sub,
            color.with_alpha_scale(0.8),
        );
        self.draw_line(
            cx - diag,
            cy + diag,
            cx + diag,
            cy - diag,
            sub,
            color.with_alpha_scale(0.8),
        );
        self.fill_circle(cx, cy, (thickness * 0.85).max(1.4), color);
    }

    /// Bilinearly-sampled RGBA8888 sprite blitter with optional horizontal gaze flip,
    /// squash-and-stretch box scaling, and alpha compositing onto premultiplied BGRA32.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_sprite_rgba(
        &mut self,
        sprite_w: u32,
        sprite_h: u32,
        rgba: &[u8],
        cx: f32,
        cy: f32,
        half_w: f32,
        half_h: f32,
        flip_x: bool,
        opacity: f32,
    ) {
        self.draw_sprite_region_rgba(
            sprite_w, sprite_h, rgba, 0, 0, sprite_w, sprite_h, cx, cy, half_w, half_h, flip_x,
            opacity,
        );
    }

    /// Bilinearly-sampled sub-rectangle blitter from an RGBA8888 sprite atlas (zero per-frame slicing).
    #[allow(clippy::too_many_arguments)]
    pub fn draw_sprite_region_rgba(
        &mut self,
        atlas_w: u32,
        atlas_h: u32,
        rgba: &[u8],
        src_x: u32,
        src_y: u32,
        src_w: u32,
        src_h: u32,
        cx: f32,
        cy: f32,
        half_w: f32,
        half_h: f32,
        flip_x: bool,
        opacity: f32,
    ) {
        if atlas_w == 0
            || atlas_h == 0
            || src_w == 0
            || src_h == 0
            || src_x + src_w > atlas_w
            || src_y + src_h > atlas_h
            || half_w <= 0.5
            || half_h <= 0.5
            || opacity <= 0.005
            || rgba.len() < (atlas_w as usize) * (atlas_h as usize) * 4
        {
            return;
        }
        let x0 = (cx - half_w).floor() as i32;
        let y0 = (cy - half_h).floor() as i32;
        let x1 = (cx + half_w).ceil() as i32;
        let y1 = (cy + half_h).ceil() as i32;
        self.mark_dirty(x0, y0, x1 + 1, y1 + 1);

        let inv_w = 1.0 / (half_w * 2.0);
        let inv_h = 1.0 / (half_h * 2.0);
        let max_lx = (src_w - 1) as f32;
        let max_ly = (src_h - 1) as f32;
        let max_sx = (src_x + src_w - 1) as usize;
        let max_sy = (src_y + src_h - 1) as usize;
        let atlas_w_usize = atlas_w as usize;

        for y in y0.max(0)..=y1.min(self.height - 1) {
            let v = ((y as f32 + 0.5) - (cy - half_h)) * inv_h;
            if !(0.0..=1.0).contains(&v) {
                continue;
            }
            let ly = v * max_ly;
            let sy0 = src_y as usize + ly.floor() as usize;
            let sy1 = (sy0 + 1).min(max_sy);
            let fy = ly - ly.floor();

            for x in x0.max(0)..=x1.min(self.width - 1) {
                let mut u = ((x as f32 + 0.5) - (cx - half_w)) * inv_w;
                if !(0.0..=1.0).contains(&u) {
                    continue;
                }
                if flip_x {
                    u = 1.0 - u;
                }
                let lx = u * max_lx;
                let sx0 = src_x as usize + lx.floor() as usize;
                let sx1 = (sx0 + 1).min(max_sx);
                let fx = lx - lx.floor();

                let i00 = (sy0 * atlas_w_usize + sx0) * 4;
                let i10 = (sy0 * atlas_w_usize + sx1) * 4;
                let i01 = (sy1 * atlas_w_usize + sx0) * 4;
                let i11 = (sy1 * atlas_w_usize + sx1) * 4;

                let w00 = (1.0 - fx) * (1.0 - fy);
                let w10 = fx * (1.0 - fy);
                let w01 = (1.0 - fx) * fy;
                let w11 = fx * fy;

                // Premultiplied bilinear interpolation prevents dark halos on transparent sprite edges!
                let a00 = f32::from(rgba[i00 + 3]);
                let a10 = f32::from(rgba[i10 + 3]);
                let a01 = f32::from(rgba[i01 + 3]);
                let a11 = f32::from(rgba[i11 + 3]);
                let a = a00 * w00 + a10 * w10 + a01 * w01 + a11 * w11;
                if a <= 1.0 {
                    continue;
                }
                let inv_a = 1.0 / a;
                let r = (f32::from(rgba[i00]) * a00 * w00
                    + f32::from(rgba[i10]) * a10 * w10
                    + f32::from(rgba[i01]) * a01 * w01
                    + f32::from(rgba[i11]) * a11 * w11)
                    * inv_a;
                let g = (f32::from(rgba[i00 + 1]) * a00 * w00
                    + f32::from(rgba[i10 + 1]) * a10 * w10
                    + f32::from(rgba[i01 + 1]) * a01 * w01
                    + f32::from(rgba[i11 + 1]) * a11 * w11)
                    * inv_a;
                let b = (f32::from(rgba[i00 + 2]) * a00 * w00
                    + f32::from(rgba[i10 + 2]) * a10 * w10
                    + f32::from(rgba[i01 + 2]) * a01 * w01
                    + f32::from(rgba[i11 + 2]) * a11 * w11)
                    * inv_a;

                self.blend_pixel(
                    x,
                    y,
                    Rgba::new(
                        r.clamp(0.0, 255.0) as u8,
                        g.clamp(0.0, 255.0) as u8,
                        b.clamp(0.0, 255.0) as u8,
                        a.clamp(0.0, 255.0) as u8,
                    ),
                    opacity,
                );
            }
        }
    }

    /// Glowing quadratic Bezier handoff arc with an animated travelling energy pulse.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_handoff_arc(
        &mut self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        scale: f32,
        color: Rgba,
        progress: f32,
    ) {
        let dx = x1 - x0;
        let dy = y1 - y0;
        let dist = dx.hypot(dy);
        if dist < 12.0 || color.a == 0 {
            return;
        }
        // Arc control point bowed upward/perpendicular
        let lift = (dist * 0.24).clamp(24.0 * scale, 110.0 * scale);
        let cx = (x0 + x1) * 0.5;
        let cy = (y0 + y1) * 0.5 - lift;
        let segments = 14usize;
        let mut prev = (x0, y0);
        for i in 1..=segments {
            let t = i as f32 / segments as f32;
            let omt = 1.0 - t;
            let px = omt * omt * x0 + 2.0 * omt * t * cx + t * t * x1;
            let py = omt * omt * y0 + 2.0 * omt * t * cy + t * t * y1;
            if i % 2 == 1 {
                self.draw_line(
                    prev.0,
                    prev.1,
                    px,
                    py,
                    2.0 * scale,
                    color.with_alpha_scale(0.8),
                );
            }
            prev = (px, py);
        }
        // Travelling glowing bead along arc
        let bt = progress.clamp(0.0, 1.0);
        let omt = 1.0 - bt;
        let bx = omt * omt * x0 + 2.0 * omt * bt * cx + bt * bt * x1;
        let by = omt * omt * y0 + 2.0 * omt * bt * cy + bt * bt * y1;
        self.fill_circle(bx, by, 7.5 * scale, color.with_alpha_scale(0.35));
        self.fill_circle(bx, by, 3.8 * scale, Rgba::new(255, 255, 255, color.a));
    }

    /// Subtle corner-bracketed 3D workspace zone claimed by one agent.
    pub fn draw_zone_rect(&mut self, rect: [f32; 4], scale: f32, color: Rgba) {
        let [x, y, w, h] = rect;
        if w < 12.0 || h < 12.0 || color.a == 0 {
            return;
        }
        self.fill_round_rect(x, y, w, h, 10.0 * scale, color.with_alpha_scale(0.06));
        let corner = (16.0 * scale).min(w * 0.28).min(h * 0.28);
        let th = 1.8 * scale;
        let edge = color.with_alpha_scale(0.55);
        // 4 crisp corner brackets
        self.draw_line(x, y, x + corner, y, th, edge);
        self.draw_line(x, y, x, y + corner, th, edge);
        self.draw_line(x + w, y, x + w - corner, y, th, edge);
        self.draw_line(x + w, y, x + w, y + corner, th, edge);
        self.draw_line(x, y + h, x + corner, y + h, th, edge);
        self.draw_line(x, y + h, x, y + h - corner, th, edge);
        self.draw_line(x + w, y + h, x + w - corner, y + h, th, edge);
        self.draw_line(x + w, y + h, x + w, y + h - corner, th, edge);
    }

    /// Antialiased polygon fill + optional outline (used for sleek cursor pointer).
    pub fn fill_and_stroke_polygon(
        &mut self,
        pts: &[(f32, f32)],
        fill: Rgba,
        stroke: Rgba,
        stroke_width: f32,
    ) {
        if pts.len() < 3 {
            return;
        }
        let mut min_x = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        for &(x, y) in pts {
            min_x = min_x.min(x);
            max_x = max_x.max(x);
            min_y = min_y.min(y);
            max_y = max_y.max(y);
        }
        let pad = stroke_width * 0.5 + 1.5;
        let ix0 = (min_x - pad).floor() as i32;
        let ix1 = (max_x + pad).ceil() as i32;
        let iy0 = (min_y - pad).floor() as i32;
        let iy1 = (max_y + pad).ceil() as i32;
        self.mark_dirty(ix0, iy0, ix1 + 1, iy1 + 1);
        for y in iy0.max(0)..=iy1.min(self.height - 1) {
            let py = y as f32 + 0.5;
            for x in ix0.max(0)..=ix1.min(self.width - 1) {
                let px = x as f32 + 0.5;
                let mut inside = false;
                let mut min_edge_d2 = f32::INFINITY;
                let n = pts.len();
                for i in 0..n {
                    let (ax, ay) = pts[i];
                    let (bx, by) = pts[(i + 1) % n];
                    if ((ay > py) != (by > py)) && (px < (bx - ax) * (py - ay) / (by - ay) + ax) {
                        inside = !inside;
                    }
                    let ex = bx - ax;
                    let ey = by - ay;
                    let t = (((px - ax) * ex + (py - ay) * ey) / (ex * ex + ey * ey).max(1e-5))
                        .clamp(0.0, 1.0);
                    let dx = px - (ax + t * ex);
                    let dy = py - (ay + t * ey);
                    min_edge_d2 = min_edge_d2.min(dx * dx + dy * dy);
                }
                let min_edge_dist = min_edge_d2.sqrt();
                let signed = if inside {
                    -min_edge_dist
                } else {
                    min_edge_dist
                };
                let fill_cov = (0.5 - signed).clamp(0.0, 1.0);
                if fill_cov > 0.0 {
                    self.blend_pixel(x, y, fill, fill_cov);
                }
                if stroke_width > 0.0 {
                    let stroke_cov = (0.5 - (min_edge_dist - stroke_width * 0.5)).clamp(0.0, 1.0);
                    if stroke_cov > 0.0 {
                        self.blend_pixel(x, y, stroke, stroke_cov);
                    }
                }
            }
        }
    }
}

/// Text layout emitted by `draw_swarm_cursor_chrome`.
pub(crate) struct CursorTextLayout {
    pub title_text: String,
    pub title_rect: [i32; 4],
    pub compact_font: bool,
    pub detail_rect: Option<[i32; 4]>,
    pub detail_text: Option<String>,
    pub detail_opacity: f32,
    pub opacity: f32,
}

/// Format the headline text for a cursor according to its LOD tier.
pub(crate) fn format_cursor_title(cursor: &ActiveSwarmCursor, style: CursorLodStyle) -> String {
    match style {
        CursorLodStyle::HiveMini => {
            if cursor.target_progress.is_some() {
                let pct = (cursor.display_progress * 100.0).round() as i32;
                format!("{} {}%", cursor.name, pct.clamp(0, 100))
            } else {
                cursor.name.clone()
            }
        }
        CursorLodStyle::Compact | CursorLodStyle::Full => {
            match (&cursor.verb, cursor.target_progress) {
                (Some(verb), Some(_)) => {
                    let pct = (cursor.display_progress * 100.0).round() as i32;
                    format!("{} · {} {}%", cursor.name, verb, pct.clamp(0, 100))
                }
                (Some(verb), None) => format!("{} · {}", cursor.name, verb),
                (None, Some(_)) => {
                    let pct = (cursor.display_progress * 100.0).round() as i32;
                    format!("{} · {}%", cursor.name, pct.clamp(0, 100))
                }
                (None, None) => cursor.name.clone(),
            }
        }
    }
}

/// Compute desired pill + detail bounding rect `[x, y, w, h]` before 2D repulsion.
#[allow(clippy::too_many_arguments)]
pub(crate) fn compute_desired_pill_rect(
    cursor: &ActiveSwarmCursor,
    style: CursorLodStyle,
    scale: f32,
    measured_title_px: i32,
    measured_detail_px: i32,
    canvas_w: i32,
    canvas_h: i32,
    reserved_right: i32,
) -> ([i32; 4], i32, i32) {
    let (avatar_d, pad_x, gap, pill_h) = match style {
        CursorLodStyle::HiveMini => (
            (18.0 * scale).round() as i32,
            (6.0 * scale).round() as i32,
            (5.0 * scale).round() as i32,
            (25.0 * scale).round() as i32,
        ),
        CursorLodStyle::Compact => (
            (22.0 * scale).round() as i32,
            (8.0 * scale).round() as i32,
            (7.0 * scale).round() as i32,
            (31.0 * scale).round() as i32,
        ),
        CursorLodStyle::Full => (
            (26.0 * scale).round() as i32,
            (10.0 * scale).round() as i32,
            (8.0 * scale).round() as i32,
            (36.0 * scale).round() as i32,
        ),
    };
    let pill_w = (pad_x + avatar_d + gap + measured_title_px + pad_x).max((78.0 * scale) as i32);
    let show_detail =
        style == CursorLodStyle::Full && cursor.detail.is_some() && cursor.detail_opacity > 0.02;
    let total_h = if show_detail {
        pill_h + (29.0 * scale).round() as i32
    } else {
        pill_h
    };
    let total_w = if show_detail {
        pill_w.max(measured_detail_px + (18.0 * scale).round() as i32)
    } else {
        pill_w
    };
    let cx = cursor.x as i32;
    let cy = cursor.y as i32;
    let max_right = (canvas_w - reserved_right - 10).max(200);
    let mut px = cx + (16.0 * scale).round() as i32;
    if px + total_w > max_right {
        px = (cx - total_w - (14.0 * scale).round() as i32).max(10);
    }
    let mut py = cy + (14.0 * scale).round() as i32;
    if py + total_h > canvas_h - 14 {
        py = (cy - total_h - (14.0 * scale).round() as i32).max(54);
    }
    ([px, py, total_w, total_h], pill_w, pill_h)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_swarm_cursor_chrome(
    canvas: &mut Canvas<'_>,
    cursor: &ActiveSwarmCursor,
    style: CursorLodStyle,
    scale: f32,
    title_text: String,
    pill_x: i32,
    pill_y: i32,
    pill_w: i32,
    pill_h: i32,
    measured_detail_px: i32,
) -> CursorTextLayout {
    let op = cursor.opacity;
    let (r, g, b) = cursor.rgb;
    let accent = Rgba::new(r, g, b, (255.0 * op) as u8);
    let white = Rgba::new(255, 255, 255, (255.0 * op) as u8);
    let cx = cursor.x as f32;
    let cy = cursor.y as f32;

    // 0. Claimed 3D workspace zone brackets
    if let Some(zone) = cursor.zone_rect {
        canvas.draw_zone_rect(zone, scale, accent);
    }

    // 1. Optional target highlight box
    if let Some([rx, ry, rw, rh]) = cursor.highlight_rect {
        let glow = Rgba::new(r, g, b, (30.0 * op) as u8);
        let edge = Rgba::new(r, g, b, (215.0 * op) as u8);
        canvas.fill_round_rect(rx, ry, rw, rh, 8.0 * scale, glow);
        canvas.stroke_round_rect(rx, ry, rw, rh, 8.0 * scale, 2.0 * scale, edge);
    }

    // 2. Handoff Bezier arc from peer agent
    if let Some([hx, hy]) = cursor.handoff_from {
        let life = (1.0 - cursor.handoff_age_secs / 1.65).clamp(0.0, 1.0);
        let travel = (cursor.handoff_age_secs / 0.85).clamp(0.0, 1.0);
        canvas.draw_handoff_arc(
            hx,
            hy,
            cx,
            cy,
            scale,
            Rgba::new(r, g, b, (235.0 * op * life) as u8),
            travel,
        );
    }

    // 3. Optional rubber-band guide line (NURBS CVs / node wire / bone chain)
    if let Some([ox, oy]) = cursor.rubber_band_from {
        canvas.draw_dashed_line(
            ox,
            oy,
            cx,
            cy,
            2.1 * scale,
            7.0 * scale,
            5.0 * scale,
            Rgba::new(r, g, b, (215.0 * op) as u8),
        );
        canvas.fill_circle(ox, oy, 4.5 * scale, accent);
        canvas.fill_circle(ox, oy, 2.0 * scale, white);
    }

    // 4. Smooth motion comet trail
    for i in 1..cursor.trail.len() {
        let prev = cursor.trail[i - 1];
        let curr = cursor.trail[i];
        let frac = (i as f32) / (cursor.trail.len() as f32);
        let age_fade = (1.0 - curr.age_secs / 0.42).clamp(0.0, 1.0);
        let trail_a = (135.0 * frac * age_fade * op) as u8;
        canvas.draw_line(
            prev.x,
            prev.y,
            curr.x,
            curr.y,
            (1.4 + 2.4 * frac) * scale,
            Rgba::new(r, g, b, trail_a),
        );
    }

    // 5. Expanding click pulse ripples
    for pulse in &cursor.pulses {
        let t = (pulse.age_secs / 0.52).clamp(0.0, 1.0);
        let eased = 1.0 - (1.0 - t) * (1.0 - t);
        let radius = (8.0 + eased * 32.0) * scale;
        let alpha = ((1.0 - t) * 230.0 * op) as u8;
        canvas.stroke_circle(
            pulse.x,
            pulse.y,
            radius,
            (2.8 - 1.6 * t) * scale,
            Rgba::new(r, g, b, alpha),
        );
    }

    // 6. Subtle connector leader line if 2D repulsion displaced the pill from cursor tip
    let pill_anchor_x = (pill_x + 12) as f32;
    let pill_anchor_y = (pill_y + pill_h / 2) as f32;
    let dist_to_pill = (pill_anchor_x - cx).hypot(pill_anchor_y - cy);
    if dist_to_pill > 46.0 * scale {
        canvas.draw_line(
            cx + 6.0 * scale,
            cy + 6.0 * scale,
            pill_anchor_x,
            pill_anchor_y,
            1.2 * scale,
            Rgba::new(r, g, b, (115.0 * op) as u8),
        );
    }

    // 7. Tool-morphing vector cursor glyph
    let tool_scale = if style == CursorLodStyle::HiveMini {
        scale * 0.86
    } else {
        scale
    };
    draw_tool_cursor(
        canvas,
        cursor.tool,
        cx,
        cy,
        tool_scale,
        accent,
        white,
        op,
        cursor.anim_phase,
    );

    // 8. Pill Badge with Agent Bot Avatar + Progress Ring + Progress Bar
    let (avatar_d, pad_x, gap) = match style {
        CursorLodStyle::HiveMini => (
            (18.0 * scale).round() as i32,
            (6.0 * scale).round() as i32,
            (5.0 * scale).round() as i32,
        ),
        CursorLodStyle::Compact => (
            (22.0 * scale).round() as i32,
            (8.0 * scale).round() as i32,
            (7.0 * scale).round() as i32,
        ),
        CursorLodStyle::Full => (
            (26.0 * scale).round() as i32,
            (10.0 * scale).round() as i32,
            (8.0 * scale).round() as i32,
        ),
    };
    let pill_r = (pill_h as f32) * 0.5;

    // Soft drop shadow
    canvas.fill_round_rect(
        pill_x as f32 + 2.0 * scale,
        pill_y as f32 + 3.0 * scale,
        pill_w as f32,
        pill_h as f32,
        pill_r,
        Rgba::new(0, 0, 0, (115.0 * op) as u8),
    );
    // Dark translucent glass pill
    let bg_alpha = if style == CursorLodStyle::HiveMini {
        (205.0 * op) as u8
    } else {
        (234.0 * op) as u8
    };
    canvas.fill_round_rect(
        pill_x as f32,
        pill_y as f32,
        pill_w as f32,
        pill_h as f32,
        pill_r,
        Rgba::new(14, 20, 32, bg_alpha),
    );
    canvas.stroke_round_rect(
        pill_x as f32,
        pill_y as f32,
        pill_w as f32,
        pill_h as f32,
        pill_r,
        (if style == CursorLodStyle::HiveMini {
            1.2
        } else {
            1.6
        }) * scale,
        Rgba::new(r, g, b, (220.0 * op) as u8),
    );

    if cursor.target_progress.is_some() {
        let bar_x = pill_x as f32 + (pad_x + avatar_d + gap) as f32;
        let bar_w = (pill_w - pad_x - avatar_d - gap - pad_x).max(20) as f32;
        let bar_h = (if style == CursorLodStyle::HiveMini {
            2.4
        } else {
            3.2
        }) * scale;
        let bar_y = (pill_y + pill_h) as f32
            - (if style == CursorLodStyle::HiveMini {
                4.2
            } else {
                6.0
            }) * scale;
        canvas.fill_round_rect(
            bar_x,
            bar_y,
            bar_w,
            bar_h,
            bar_h * 0.5,
            Rgba::new(255, 255, 255, (42.0 * op) as u8),
        );
        let fill_w = (bar_w * cursor.display_progress.clamp(0.0, 1.0)).max(bar_h);
        canvas.fill_round_rect(bar_x, bar_y, fill_w, bar_h, bar_h * 0.5, accent);
    }

    // Mini-bot avatar medallion + circular progress halo
    let av_cx = pill_x as f32 + pad_x as f32 + (avatar_d as f32) * 0.5;
    let av_cy = pill_y as f32 + (pill_h as f32) * 0.5;
    let av_r = (avatar_d as f32) * 0.44;
    canvas.fill_circle(av_cx, av_cy, av_r, accent);
    draw_agent_bot_avatar(canvas, av_cx, av_cy, av_r, cursor.tool, op);
    if cursor.target_progress.is_some() && style != CursorLodStyle::HiveMini {
        canvas.stroke_circle(
            av_cx,
            av_cy,
            av_r + 2.0 * scale,
            1.6 * scale,
            Rgba::new(255, 255, 255, (45.0 * op) as u8),
        );
        canvas.stroke_progress_arc(
            av_cx,
            av_cy,
            av_r + 2.0 * scale,
            2.0 * scale,
            cursor.display_progress,
            white,
        );
    }

    let title_top_offset = if cursor.target_progress.is_some() {
        (if style == CursorLodStyle::HiveMini {
            1.5
        } else {
            3.0
        } * scale) as i32
    } else {
        (5.0 * scale) as i32
    };
    let title_rect = [
        pill_x + pad_x + avatar_d + gap,
        pill_y + title_top_offset,
        pill_x + pill_w - pad_x,
        pill_y + pill_h - (4.0 * scale) as i32,
    ];

    // 9. Auto-fading Action Annotation Toast (only in Full LOD / focal promoted cursors)
    let (detail_rect, detail_text) = if style == CursorLodStyle::Full
        && let Some(detail) = cursor
            .detail
            .as_ref()
            .filter(|_| cursor.detail_opacity > 0.02)
    {
        let dop = op * cursor.detail_opacity;
        let dh = (24.0 * scale).round() as i32;
        let dw = (measured_detail_px + (18.0 * scale).round() as i32).max((80.0 * scale) as i32);
        let dx = pill_x.clamp(8, (canvas.width - dw - 8).max(8));
        let dy = pill_y + pill_h + (5.0 * scale).round() as i32;
        if dy + dh < canvas.height - 4 {
            canvas.fill_round_rect(
                dx as f32 + 1.5 * scale,
                dy as f32 + 2.0 * scale,
                dw as f32,
                dh as f32,
                7.0 * scale,
                Rgba::new(0, 0, 0, (95.0 * dop) as u8),
            );
            canvas.fill_round_rect(
                dx as f32,
                dy as f32,
                dw as f32,
                dh as f32,
                7.0 * scale,
                Rgba::new(19, 25, 38, (218.0 * dop) as u8),
            );
            canvas.stroke_round_rect(
                dx as f32,
                dy as f32,
                dw as f32,
                dh as f32,
                7.0 * scale,
                1.0 * scale,
                Rgba::new(r, g, b, (135.0 * dop) as u8),
            );
            (
                Some([
                    dx + (9.0 * scale) as i32,
                    dy + (3.0 * scale) as i32,
                    dx + dw - (6.0 * scale) as i32,
                    dy + dh - (2.0 * scale) as i32,
                ]),
                Some(detail.clone()),
            )
        } else {
            (None, None)
        }
    } else {
        (None, None)
    };

    CursorTextLayout {
        title_text,
        title_rect,
        compact_font: style == CursorLodStyle::HiveMini,
        detail_rect,
        detail_text,
        detail_opacity: cursor.detail_opacity,
        opacity: op,
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_tool_cursor(
    canvas: &mut Canvas<'_>,
    tool: SwarmCursorTool,
    cx: f32,
    cy: f32,
    scale: f32,
    accent: Rgba,
    white: Rgba,
    op: f32,
    phase: f32,
) {
    let draw_arrow = |canvas: &mut Canvas<'_>, ox: f32, oy: f32, s: f32| {
        let shadow_pts = [
            (ox + 1.5 * s, oy + 2.5 * s),
            (ox + 1.5 * s, oy + 20.5 * s),
            (ox + 6.5 * s, oy + 16.0 * s),
            (ox + 10.5 * s, oy + 22.0 * s),
            (ox + 13.0 * s, oy + 20.5 * s),
            (ox + 9.2 * s, oy + 14.8 * s),
            (ox + 15.5 * s, oy + 14.5 * s),
        ];
        canvas.fill_and_stroke_polygon(
            &shadow_pts,
            Rgba::new(0, 0, 0, (110.0 * op) as u8),
            Rgba::new(0, 0, 0, 0),
            0.0,
        );
        let pts = [
            (ox, oy),
            (ox, oy + 18.5 * s),
            (ox + 5.0 * s, oy + 14.0 * s),
            (ox + 9.0 * s, oy + 20.0 * s),
            (ox + 11.5 * s, oy + 18.5 * s),
            (ox + 7.7 * s, oy + 12.8 * s),
            (ox + 14.0 * s, oy + 12.5 * s),
        ];
        canvas.fill_and_stroke_polygon(&pts, accent, white, 1.8 * s);
    };

    match tool {
        SwarmCursorTool::Brush => {
            let pulse = 1.0 + 0.08 * phase.sin();
            let ring_r = 15.0 * scale * pulse;
            canvas.fill_circle(cx, cy, ring_r, accent.with_alpha_scale(0.14));
            canvas.stroke_circle(cx, cy, ring_r, 2.0 * scale, accent);
            canvas.stroke_circle(
                cx,
                cy,
                ring_r + 1.5 * scale,
                1.0 * scale,
                white.with_alpha_scale(0.75),
            );
            canvas.fill_circle(cx, cy, 2.5 * scale, white);
            draw_arrow(canvas, cx + 7.5 * scale, cy + 7.5 * scale, scale * 0.70);
        }
        SwarmCursorTool::Pen | SwarmCursorTool::NodeWire => {
            let arm = 9.5 * scale;
            canvas.draw_line(cx - arm, cy, cx + arm, cy, 1.6 * scale, white);
            canvas.draw_line(cx, cy - arm, cx, cy + arm, 1.6 * scale, white);
            let d = 5.2 * scale;
            let diamond = [(cx, cy - d), (cx + d, cy), (cx, cy + d), (cx - d, cy)];
            canvas.fill_and_stroke_polygon(&diamond, accent, white, 1.6 * scale);
        }
        SwarmCursorTool::RigAxis => {
            let r = 12.5 * scale;
            canvas.stroke_circle(cx, cy, r, 1.8 * scale, accent);
            canvas.draw_line(
                cx,
                cy,
                cx + 14.0 * scale,
                cy + 3.0 * scale,
                2.1 * scale,
                Rgba::new(255, 78, 78, (245.0 * op) as u8),
            );
            canvas.draw_line(
                cx,
                cy,
                cx,
                cy - 14.0 * scale,
                2.1 * scale,
                Rgba::new(72, 232, 118, (245.0 * op) as u8),
            );
            canvas.draw_line(
                cx,
                cy,
                cx - 10.5 * scale,
                cy + 8.5 * scale,
                2.1 * scale,
                Rgba::new(78, 168, 255, (245.0 * op) as u8),
            );
            canvas.fill_circle(cx, cy, 3.0 * scale, white);
        }
        SwarmCursorTool::Type => {
            let h = 11.0 * scale;
            let w = 4.5 * scale;
            canvas.draw_line(cx, cy - h, cx, cy + h, 2.2 * scale, white);
            canvas.draw_line(cx - w, cy - h, cx + w, cy - h, 2.0 * scale, accent);
            canvas.draw_line(cx - w, cy + h, cx + w, cy + h, 2.0 * scale, accent);
        }
        SwarmCursorTool::Inspect => {
            let b = 11.5 * scale;
            let l = 4.8 * scale;
            for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                canvas.draw_line(
                    cx + sx * b,
                    cy + sy * b,
                    cx + sx * (b - l),
                    cy + sy * b,
                    2.1 * scale,
                    accent,
                );
                canvas.draw_line(
                    cx + sx * b,
                    cy + sy * b,
                    cx + sx * b,
                    cy + sy * (b - l),
                    2.1 * scale,
                    accent,
                );
            }
            canvas.fill_circle(cx, cy, 2.4 * scale, white);
        }
        SwarmCursorTool::Pointer | SwarmCursorTool::Click | SwarmCursorTool::Drag => {
            draw_arrow(canvas, cx, cy, scale);
        }
    }
}

fn draw_agent_bot_avatar(
    canvas: &mut Canvas<'_>,
    cx: f32,
    cy: f32,
    r: f32,
    tool: SwarmCursorTool,
    op: f32,
) {
    let white = Rgba::new(255, 255, 255, (248.0 * op) as u8);
    let dark = Rgba::new(16, 22, 34, (235.0 * op) as u8);
    let vw = r * 1.18;
    let vh = r * 0.78;
    canvas.fill_round_rect(cx - vw * 0.5, cy - vh * 0.42, vw, vh, vh * 0.42, dark);
    let eye_y = cy - vh * 0.04;
    let eye_dx = vw * 0.22;
    let eye_r = (r * 0.16).max(1.3);
    canvas.fill_circle(cx - eye_dx, eye_y, eye_r, white);
    canvas.fill_circle(cx + eye_dx, eye_y, eye_r, white);
    match tool {
        SwarmCursorTool::Brush | SwarmCursorTool::RigAxis => {
            canvas.draw_line(cx, cy - vh * 0.44, cx, cy - r * 0.76, 1.2, white);
            canvas.fill_circle(cx, cy - r * 0.78, (r * 0.14).max(1.2), white);
        }
        _ => {
            canvas.fill_round_rect(
                cx - r * 0.28,
                cy - r * 0.72,
                r * 0.56,
                (r * 0.18).max(1.3),
                1.0,
                white,
            );
        }
    }
}
