//! Conservative in-memory segmentation of an already verified workbench grid.
//! No window or filesystem access and no inferred bounds outside the caller's crop.
use crate::workbench_ocr::{RecognitionError, recognize_grid_captions};
use std::time::Instant;
use zeroize::Zeroizing;
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum GridError {
    Invalid,
    Ambiguous,
    Unavailable,
}
type R<T> = Result<T, GridError>;
use GridError::{Ambiguous, Invalid, Unavailable};
#[derive(Clone, Copy, PartialEq, Eq)]
struct Box2 {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}
impl Box2 {
    fn right(self) -> i32 {
        self.x + self.w
    }
    fn bottom(self) -> i32 {
        self.y + self.h
    }
    fn cx(self) -> i32 {
        self.x + self.w / 2
    }
    fn cy(self) -> i32 {
        self.y + self.h / 2
    }
    fn rect(self) -> [i32; 4] {
        [self.x, self.y, self.w, self.h]
    }
    fn pad(self, n: i32) -> Self {
        Box2 {
            x: self.x - n,
            y: self.y - n,
            w: self.w + 2 * n,
            h: self.h + 2 * n,
        }
    }
    fn close(self, r: Self, t: i32) -> bool {
        self.rect()
            .iter()
            .zip(r.rect())
            .all(|(a, b)| (*a - b).abs() <= t)
    }
    fn union(self, r: Self) -> Self {
        let x = self.x.min(r.x);
        let y = self.y.min(r.y);
        Box2 {
            x,
            y,
            w: self.right().max(r.right()) - x,
            h: self.bottom().max(r.bottom()) - y,
        }
    }
}
fn median(mut v: Vec<i32>) -> i32 {
    v.sort_unstable();
    v[v.len() / 2]
}
struct Mask {
    w: i32,
    h: i32,
    dpi: i32,
    ink: Zeroizing<Vec<u8>>,
    area: i32,
}
impl Mask {
    fn d(&self, x: i32) -> i32 {
        (x * self.dpi + 48) / 96
    }
    // Estimate one dominant background without assuming light or dark mode.
    fn make(bytes: &[u8], w: u32, h: u32, dpi: u32, thresh: u8) -> R<Self> {
        if !(72..=480).contains(&dpi)
            || !(96..=4096).contains(&w)
            || !(72..=4096).contains(&h)
            || w * h > 1_500_000
            || bytes.len() != (w * h * 4) as usize
        {
            return Err(Invalid);
        }
        let mut bins = Zeroizing::new(vec![0usize; 4096]);
        let color = |p: &[u8]| {
            ((p[0] as usize >> 4) << 8) | ((p[1] as usize >> 4) << 4) | (p[2] as usize >> 4)
        };
        let pixels = bytes.as_chunks::<4>().0;
        for p in pixels.iter().step_by(7) {
            bins[color(p)] += 1
        }
        let (key, &votes) = bins.iter().enumerate().max_by_key(|x| x.1).ok_or(Invalid)?;
        if votes * 7 * 100 < bytes.len() / 4 * 46 {
            return Err(Invalid);
        }
        let bg = [
            ((key >> 8) * 16 + 8) as u8,
            (((key >> 4) & 15) * 16 + 8) as u8,
            ((key & 15) * 16 + 8) as u8,
        ];
        let mut ink = Zeroizing::new(Vec::with_capacity((w * h) as usize));
        let mut area = 0;
        for p in pixels {
            let bit = u8::from((0..3).any(|i| p[i].abs_diff(bg[i]) >= thresh));
            area += i32::from(bit);
            ink.push(bit)
        }
        if area * 100 < (w * h) as i32 || area * 2 > (w * h) as i32 {
            return Err(Invalid);
        }
        Ok(Self {
            w: w as i32,
            h: h as i32,
            dpi: dpi as i32,
            ink,
            area,
        })
    }
    // Find solid icon-sized components first. A component touching the crop
    // boundary can be a clipped card or a qualifier and invalidates the grid.
    fn icons(&self) -> R<Vec<Box2>> {
        let mut unvisited = self.ink.clone();
        let mut stack = Zeroizing::new(Vec::new());
        let mut icons = vec![];
        let mut components = 0;
        for i in 0..unvisited.len() {
            if unvisited[i] == 0 {
                continue;
            }
            components += 1;
            if components > 12000 {
                return Err(Invalid);
            }
            unvisited[i] = 0;
            stack.push(i);
            let (mut l, mut t, mut r, mut b, mut n) = (self.w, self.h, 0, 0, 0);
            while let Some(j) = stack.pop() {
                let x = j as i32 % self.w;
                let y = j as i32 / self.w;
                n += 1;
                if x < 2 || x >= self.w - 2 || y < 2 || y >= self.h - 2 {
                    return Err(Invalid);
                }
                l = l.min(x);
                r = r.max(x);
                t = t.min(y);
                b = b.max(y);
                for k in [j - 1, j + 1, j - self.w as usize, j + self.w as usize] {
                    if unvisited[k] != 0 {
                        unvisited[k] = 0;
                        stack.push(k)
                    }
                }
            }
            let w = r - l + 1;
            let h = b - t + 1;
            if w.min(h) >= self.d(24)
                && w.max(h) <= self.d(72)
                && w.min(h) * 5 >= w.max(h) * 4
                && n * 100 >= w * h * 42
            {
                icons.push(Box2 { x: l, y: t, w, h });
                if icons.len() > 48 {
                    return Err(Invalid);
                }
            }
        }
        if icons.len() < 4 {
            return Err(Invalid);
        }
        Ok(icons)
    }
    // Tight box, foreground coverage and largest internal blank column run.
    fn stats(&self, b: Box2) -> Option<(Box2, i32, i32)> {
        if b.x < 0 || b.y < 0 || b.right() > self.w || b.bottom() > self.h || b.w <= 0 || b.h <= 0 {
            return None;
        }
        let (mut l, mut t, mut r, mut end, mut n, mut gap) = (self.w, self.h, -1, -1, 0, 0);
        for x in b.x..b.right() {
            let mut any = false;
            for y in b.y..b.bottom() {
                if self.ink[(y * self.w + x) as usize] == 1 {
                    n += 1;
                    t = t.min(y);
                    end = end.max(y);
                    any = true
                }
            }
            if any {
                if r >= 0 {
                    gap = gap.max(x - r - 1)
                }
                l = l.min(x);
                r = x;
            }
        }
        if n == 0 {
            return None;
        }
        Some((
            Box2 {
                x: l,
                y: t,
                w: r - l + 1,
                h: end - t + 1,
            },
            n,
            gap,
        ))
    }
    fn grid(&self) -> R<Grid> {
        let mut icons = self.icons()?;
        let size = median(icons.iter().map(|b| b.w.max(b.h)).collect());
        let tolerance = (size / 6).max(self.d(3));
        if icons
            .iter()
            .any(|b| (b.w - size).abs() > tolerance || (b.h - size).abs() > tolerance)
        {
            return Err(Invalid);
        }
        icons.sort_unstable_by_key(|b| b.cy());
        let cols = icons
            .iter()
            .take_while(|b| b.cy() - icons[0].cy() <= tolerance)
            .count();
        if cols < 2 || cols > icons.len() / 2 || icons.len() % cols != 0 {
            return Err(Ambiguous);
        }
        let rows = icons.len() / cols;
        for row in icons.chunks_mut(cols) {
            row.sort_unstable_by_key(|b| b.cx())
        }
        let dx = (icons[cols - 1].cx() - icons[0].cx()) / (cols - 1) as i32;
        let dy = (icons[(rows - 1) * cols].cy() - icons[0].cy()) / (rows - 1) as i32;
        if dx < self.d(62) || dx > self.d(360) || dy < self.d(40) || dy > self.d(260) {
            return Err(Ambiguous);
        }
        for (k, b) in icons.iter().enumerate() {
            if (b.cx() - icons[0].cx() - (k % cols) as i32 * dx).abs() > tolerance
                || (b.cy() - icons[0].cy() - (k / cols) as i32 * dy).abs() > tolerance
            {
                return Err(Ambiguous);
            }
        }
        // Both orientations are evaluated over the whole grid. A row of chat
        // avatars or a second baseline cannot select an orientation on its own.
        let trial = |vertical: bool| -> Option<Grid> {
            let mut count = 0;
            let mut labels = Vec::new();
            let mut crops = Vec::new();
            let mut baseline = Vec::new();
            for &icon in &icons {
                let x = if vertical {
                    icon.cx() - dx / 2
                } else {
                    icon.right() + 1
                };
                let y = if vertical {
                    icon.bottom() + 1
                } else {
                    icon.cy() - dy / 2
                };
                let right = if vertical {
                    icon.cx() + dx / 2
                } else {
                    icon.x + dx - self.d(3)
                };
                let bottom = if vertical {
                    icon.y + dy - self.d(3)
                } else {
                    icon.cy() + dy / 2
                };
                let l = x.max(0);
                let top = y.max(0);
                let band = Box2 {
                    x: l,
                    y: top,
                    w: right.min(self.w) - l,
                    h: bottom.min(self.h) - top,
                };
                let (label, area, gap) = self.stats(band)?;
                if label.h < self.d(8)
                    || label.h > self.d(23)
                    || label.w * 2 < label.h * 3
                    || label.w > label.h * 10
                    || gap * 2 > label.h
                    || area * 100 < label.w * label.h * 9
                    || area * 100 > label.w * label.h * 85
                {
                    return None;
                }
                if vertical {
                    if (label.cx() - icon.cx()).abs() > tolerance
                        || label.y - icon.bottom() < self.d(3)
                        || label.y - icon.bottom() > self.d(28)
                    {
                        return None;
                    }
                    baseline.push(label.bottom() - icon.bottom())
                } else {
                    if (label.cy() - icon.cy()).abs() > tolerance
                        || label.x - icon.right() < self.d(3)
                        || label.x - icon.right() > self.d(28)
                    {
                        return None;
                    }
                    baseline.push(label.x - icon.right())
                }
                let room = if vertical {
                    label.y - icon.bottom()
                } else {
                    label.x - icon.right()
                };
                // Keep a little more blank context around small glyphs.
                let margin = if label.h <= 14 {
                    self.d(6).max(8)
                } else {
                    self.d(6)
                };
                let padding = room
                    .min(margin)
                    .min(label.x)
                    .min(label.y)
                    .min(self.w - label.right())
                    .min(self.h - label.bottom());
                if padding < self.d(3) {
                    return None;
                }
                let crop = label.pad(padding);
                let (_, inside, _) = self.stats(crop)?;
                if inside != area || crop.w < 32 || crop.h < 12 {
                    return None;
                }
                count += self.stats(icon)?.1 + area;
                labels.push(label);
                crops.push(crop);
            }
            // Account for every visible mark, including between cards.
            if count != self.area {
                return None;
            }
            let middle = median(baseline.clone());
            if baseline.iter().any(|v| (v - middle).abs() > tolerance) {
                return None;
            }
            Some(Grid {
                icons: icons.clone(),
                labels,
                crops,
                vertical,
                cols,
            })
        };
        match (trial(true), trial(false)) {
            (Some(g), None) | (None, Some(g)) => Ok(g),
            _ => Err(Ambiguous),
        }
    }
}
struct Grid {
    icons: Vec<Box2>,
    labels: Vec<Box2>,
    crops: Vec<Box2>,
    vertical: bool,
    cols: usize,
}
// On small anti-aliased captions dark pixels can join across adjacent
// strokes. Normalize only these caption pixels, once, before recognition.
fn normalize(bytes: &[u8], width: u32, grid: &Grid) -> Zeroizing<Vec<u8>> {
    let mut out = Zeroizing::new(vec![0; bytes.len()]);

    let gamma = |power: f32| -> [u8; 256] {
        std::array::from_fn(|n| (255. * (n as f32 / 255.).powf(power)) as u8)
    };
    let small = gamma(0.8);
    let short = gamma(0.65);
    for (b, label) in grid.crops.iter().zip(&grid.labels) {
        let p = (b.y as usize * width as usize + b.x as usize) * 4;
        let dark = bytes[p + 1] < 128;
        let height = label.h;
        let table = if height <= 14 && dark {
            Some(&small)
        } else if (15..=18).contains(&height) && label.w < 3 * height {
            Some(&short)
        } else {
            None
        };
        for y in b.y..b.bottom() {
            let start = (y as usize * width as usize + b.x as usize) * 4;
            let end = start + b.w as usize * 4;
            if let Some(lookup) = table {
                for (out, pixel) in out[start..end].iter_mut().zip(&bytes[start..end]) {
                    let src = if dark { 255 - *pixel } else { *pixel };
                    *out = lookup[src as usize];
                }
            } else {
                out[start..end].copy_from_slice(&bytes[start..end]);
            }
        }
    }
    out
}

fn verify(a: &Grid, b: &Grid, dpi: u32) -> bool {
    let tolerance = (dpi / 48) as i32;
    a.vertical == b.vertical
        && a.cols == b.cols
        && a.icons.len() == b.icons.len()
        && a.icons
            .iter()
            .chain(&a.labels)
            .zip(b.icons.iter().chain(&b.labels))
            .all(|(p, &q)| p.close(q, tolerance))
}
/// Region-relative physical pixels only. Not an input capability.
#[derive(Clone, PartialEq, Eq)]
pub struct GridHit {
    pub tile: [i32; 4],
    pub icon: [i32; 4],
    pub caption: [i32; 4],
    pub rows: u32,
    pub cols: u32,
}
/// The caller must establish a complete, application-only region and revalidate
/// page, authorization, host, frame and image evidence before any delivery.
pub(crate) fn locate_grid(
    bgra: &[u8],
    width: u32,
    height: u32,
    dpi: u32,
) -> Result<Option<GridHit>, GridError> {
    locate_grid_with(bgra, width, height, dpi, |prepared, original, tiles| {
        recognize_grid_captions(prepared, original, width, height, tiles).map_err(|e| match e {
            RecognitionError::Invalid => Invalid,
            RecognitionError::Ambiguous => Ambiguous,
            RecognitionError::Unavailable => Unavailable,
        })
    })
}

/// Apply a trusted caption recognizer to an already authorized, in-memory
/// panel. The recognizer must reject ambiguous or incomplete caption sets.
/// The resulting geometry cannot be submitted as an input reference.
pub fn locate_grid_with(
    bgra: &[u8],
    width: u32,
    height: u32,
    dpi: u32,
    recognize: impl FnOnce(&[u8], &[u8], &[[i32; 4]]) -> Result<Option<usize>, GridError>,
) -> Result<Option<GridHit>, GridError> {
    let start = Instant::now();
    // Rebuild the layout at a second contrast threshold, including its
    // independently inferred pitch, orientation and each caption envelope.
    let grid = Mask::make(bgra, width, height, dpi, 34)?.grid()?;
    let other = Mask::make(bgra, width, height, dpi, 58)?.grid()?;
    if !verify(&grid, &other, dpi) {
        return Err(Ambiguous);
    }
    let tiles: Vec<_> = grid.crops.iter().map(|b| b.rect()).collect();
    let normalized = normalize(bgra, width, &grid);
    if start.elapsed().as_millis() >= 2000 {
        return Err(Unavailable);
    }
    let found = recognize(&normalized, bgra, &tiles)?;
    if found.is_some_and(|index| index >= tiles.len()) {
        return Err(Invalid);
    }
    if start.elapsed().as_millis() >= 2000 {
        return Err(Unavailable);
    }
    Ok(found.map(|i| GridHit {
        tile: grid.icons[i].union(grid.labels[i]).rect(),
        icon: grid.icons[i].rect(),
        caption: grid.labels[i].rect(),
        rows: (grid.icons.len() / grid.cols) as u32,
        cols: grid.cols as u32,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Sample {
        bytes: Zeroizing<Vec<u8>>,
        w: u32,
        h: u32,
        dpi: u32,
        icons: Vec<Box2>,
        font: i32,
        dark: bool,
        vertical: bool,
    }
    impl Sample {
        fn make(rows: i32, cols: i32, dpi: u32, dark: bool, vertical: bool) -> Self {
            let d = |n: i32| (n * dpi as i32 + 48) / 96;
            let (dx, dy) = if vertical {
                (d(140), d(104))
            } else {
                (d(218), d(72))
            };
            let (w, h) = (dx * cols, dy * rows);
            let mut s = Self {
                w: w as u32,
                h: h as u32,
                dpi,
                dark,
                vertical,
                bytes: Zeroizing::new(vec![if dark { 26 } else { 250 }; (w * h * 4) as usize]),
                icons: Vec::new(),
                font: d(16),
            };
            for row in 0..rows {
                for col in 0..cols {
                    let icon = Box2 {
                        x: col * dx + if vertical { dx / 2 - d(18) } else { d(12) },
                        y: row * dy + if vertical { d(12) } else { dy / 2 - d(18) },
                        w: d(36),
                        h: d(36),
                    };
                    s.fill(
                        icon,
                        if (row + col) % 2 == 0 {
                            [200, 115, 35, 255]
                        } else {
                            [55, 165, 90, 255]
                        },
                    );
                    s.fill(icon.pad(-d(12)), [245, 245, 245, 255]);
                    s.icons.push(icon);
                }
            }
            s
        }
        fn fill(&mut self, b: Box2, value: [u8; 4]) {
            for y in b.y..b.bottom() {
                for x in b.x..b.right() {
                    let start = ((y * self.w as i32 + x) * 4) as usize;
                    self.bytes[start..start + 4].copy_from_slice(&value)
                }
            }
        }
        fn label(&self, index: usize, chars: i32) -> (i32, i32) {
            let icon = self.icons[index];
            if self.vertical {
                (
                    icon.cx() - self.font * chars / 2,
                    icon.bottom() + self.font / 2,
                )
            } else {
                (
                    icon.right() + self.font * 3 / 4,
                    icon.cy() - self.font * 5 / 8,
                )
            }
        }
        fn bars(&mut self) {
            for i in 0..self.icons.len() {
                let (x, y) = self.label(i, 4);
                for k in 0..4 {
                    let rect = Box2 {
                        x: x + k * self.font,
                        y,
                        w: self.font * 3 / 4,
                        h: self.font,
                    };
                    self.fill(rect, if self.dark { [238; 4] } else { [18; 4] });
                }
            }
        }
        fn segment(&self) -> R<Grid> {
            Mask::make(&self.bytes, self.w, self.h, self.dpi, 34)?.grid()
        }
        fn detect(&self) -> Result<Option<GridHit>, GridError> {
            locate_grid(&self.bytes, self.w, self.h, self.dpi)
        }
        // Paint fixed test captions in an owned memory DIB, never a screen or window DC.
        fn paint(&mut self, names: &[&str]) {
            use std::ptr::null_mut;
            use windows_sys::Win32::Graphics::Gdi::*;
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: self.w as i32,
                    biHeight: -(self.h as i32),
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut ptr = null_mut();
            let face: Vec<_> = "Microsoft YaHei UI\0".encode_utf16().collect();
            // SAFETY: fixture dimensions match the top-down 32-bit DIB; flush before
            // copying back, then restore the memory DC before destroying GDI objects.
            unsafe {
                let dc = CreateCompatibleDC(null_mut());
                assert!(!dc.is_null());
                let dib = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut ptr, null_mut(), 0);
                let font = CreateFontW(
                    -self.font,
                    0,
                    0,
                    0,
                    FW_NORMAL as i32,
                    0,
                    0,
                    0,
                    GB2312_CHARSET.into(),
                    0,
                    0,
                    CLEARTYPE_QUALITY.into(),
                    0,
                    face.as_ptr(),
                );
                assert!(!ptr.is_null() && !dib.is_null() && !font.is_null());
                let old = SelectObject(dc, dib);
                let existing = SelectObject(dc, font);
                std::ptr::copy_nonoverlapping(self.bytes.as_ptr(), ptr.cast(), self.bytes.len());
                SetBkColor(dc, if self.dark { 0x1a1a1a } else { 0xfafafa });
                SetTextColor(dc, if self.dark { 0xffffff } else { 0 });
                let mut ok = true;
                for (i, text) in names.iter().enumerate() {
                    let (x, y) = self.label(i, text.chars().count() as i32);
                    let glyphs: Vec<_> = text.encode_utf16().collect();
                    ok &= TextOutW(dc, x, y, glyphs.as_ptr(), glyphs.len() as i32) != 0;
                }
                GdiFlush();
                std::ptr::copy_nonoverlapping(
                    ptr.cast(),
                    self.bytes.as_mut_ptr(),
                    self.bytes.len(),
                );
                SelectObject(dc, existing);
                SelectObject(dc, old);
                DeleteObject(font);
                DeleteObject(dib);
                DeleteDC(dc);
                assert!(ok);
            }
        }
    }

    #[test]
    fn drawn_panel_routes_only_validated_captions_and_checks_the_returned_index() {
        let mut s = Sample::make(3, 4, 144, false, true);
        s.bars();
        for index in [0usize, 7, 11, 12, usize::MAX] {
            let result = locate_grid_with(&s.bytes, s.w, s.h, s.dpi, |prepared, raw, tiles| {
                assert_eq!(tiles.len(), 12);
                assert_eq!(prepared.len(), raw.len());
                Ok(Some(index))
            });
            if index >= 12 {
                assert!(matches!(result, Err(Invalid)))
            } else {
                let hit = result.unwrap().unwrap();
                assert_eq!(hit.rows, 3);
                assert_eq!(hit.cols, 4);
                assert_eq!(hit.icon, s.icons[index].rect());
            }
        }
        let mut clipped = Sample::make(1, 4, 144, true, false);
        clipped.bars();
        assert!(
            locate_grid_with(&clipped.bytes, clipped.w, clipped.h, 144, |_, _, _| panic!(
                "no grid"
            ))
            .is_err()
        );
    }

    #[test]
    fn grouped_icons_and_labels() {
        for dpi in [96, 120, 144, 192] {
            for dark in [false, true] {
                for vertical in [true, false] {
                    let mut s = Sample::make(3, 4, dpi, dark, vertical);
                    s.bars();
                    let grid = s.segment().expect("synthetic geometry");
                    assert!(
                        grid.vertical == vertical
                            && grid.cols == 4
                            && grid.icons == s.icons
                            && grid.labels.len() == 12
                    );
                }
            }
        }
    }
    #[test]
    fn reject_margins_lists_clipping_and_extra_content() {
        for (r, c) in [(1, 4), (4, 1), (1, 1)] {
            let mut s = Sample::make(r, c, 96, false, true);
            s.bars();
            assert!(s.segment().is_err());
        }
        for extra in [
            Box2 {
                x: 0,
                y: 60,
                w: 20,
                h: 14,
            },
            Box2 {
                x: 24,
                y: 83,
                w: 24,
                h: 8,
            },
            Box2 {
                x: 248,
                y: 58,
                w: 24,
                h: 12,
            },
            Box2 {
                x: 50,
                y: 9,
                w: 66,
                h: 67,
            },
        ] {
            let mut s = Sample::make(2, 2, 96, false, true);
            s.bars();
            s.fill(extra, [2; 4]);
            assert!(s.segment().is_err());
        }
        assert!(locate_grid(&[], u32::MAX, 1, 96).is_err());
        assert!(locate_grid(&[], 240, 140, 96).is_err());
    }
    #[test]
    #[ignore = "requires local zh-Hans OCR and Microsoft YaHei UI"]
    fn synthetic_grid_negative_labels() {
        for (a, b) in [
            ("日历", "工作日报"),
            ("智能机器人", "智能机器人"),
            ("智能", "机器人"),
            ("创建智能机器人", "日历"),
            ("编辑智能机器人", "日历"),
            ("授权智能机器人", "工作日志"),
            ("智能机器人管理", "日历"),
            ("智能机器人", "创建"),
            ("智能机器人", "编辑"),
            ("智能机器人", "授权"),
            ("智能机器人", "发送"),
            ("智能机器人", "聊天"),
            ("智能机器人", "管理"),
            ("智能机器人", "密码"),
            ("智能机器人", "配置"),
        ] {
            for font in [12, 14, 16] {
                for dark in [false, true] {
                    for vertical in [true, false] {
                        let mut s = Sample::make(2, 3, 96, dark, vertical);
                        s.font = font;
                        s.paint(&["日历", "工作日志", "在线文档", a, b, "应用中心"]);
                        assert!(matches!(s.detect(), Ok(None) | Err(Invalid | Ambiguous)));
                    }
                }
            }
        }
    }

    #[test]
    #[ignore = "requires local zh-Hans OCR and Microsoft YaHei UI"]
    fn synthetic_grid_verified_panel() {
        use crate::workbench_ocr::cards::{Checks, recognize};
        for dpi in [96, 144] {
            for dark in [true, false] {
                for vertical in [true, false] {
                    for (label, peer) in [
                        ("智能机器人", "日程"),
                        ("智能机器人", "智能机器人"),
                        ("添加智能机器人", "文档"),
                        ("智能机器人管理", "会议"),
                        ("智能机器人", "输入密码"),
                        ("机器人", "公告"),
                    ] {
                        let mut s = Sample::make(3, 3, dpi, dark, vertical);
                        s.paint(&[
                            "日历", "审批", "邮件", "微盘", label, "会议", "汇报", "文档", peer,
                        ]);
                        let mut checks = Checks::default();
                        let hit = recognize(&s.bytes, s.w, s.h, s.dpi, &mut checks);
                        if label == "智能机器人" && peer == "日程" {
                            let (_, point) = hit
                                .unwrap_or_else(|e| {
                                    panic!(
                                        "positive {dpi} {dark} {vertical} {e:?} {}",
                                        serde_json::to_string(&checks).unwrap()
                                    )
                                })
                                .expect("missing");
                            assert_eq!(point, (s.icons[4].cx(), s.icons[4].cy()));
                        } else {
                            assert!(
                                !matches!(hit, Ok(Some(_))),
                                "unsafe {dpi} {dark} {vertical} {label} {peer}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    #[ignore = "requires local zh-Hans OCR and Microsoft YaHei UI"]
    fn synthetic_grid_ocr() {
        for (rows, cols, dpi, points, short) in [
            (2, 3, 96, 16, false),
            (2, 3, 96, 14, false),
            (2, 3, 96, 12, false),
            (2, 3, 120, 14, false),
            (3, 4, 96, 16, false),
            (4, 6, 96, 16, false),
            (6, 8, 96, 16, false),
            (3, 4, 144, 16, false),
            (2, 3, 96, 16, true),
        ] {
            for dark in [false, true] {
                for vertical in [true, false] {
                    let mut s = Sample::make(rows, cols, dpi, dark, vertical);
                    s.font = (points * dpi as i32 + 48) / 96;
                    let names = if short {
                        ["日历", "打卡", "审批", "公告", "会议", "文档"]
                    } else {
                        [
                            "日历",
                            "工作日报",
                            "在线文档",
                            "应用中心",
                            "工作日志",
                            "应用中心",
                        ]
                    };
                    let mut labels = names
                        .into_iter()
                        .cycle()
                        .take((rows * cols) as usize)
                        .collect::<Vec<_>>();
                    labels[3] = "智能机器人";
                    s.paint(&labels);
                    let hit = s.detect().expect("valid grid").expect("unique tile");
                    assert!(hit.icon == s.icons[3].rect());
                    assert_eq!((hit.rows, hit.cols), (rows as u32, cols as u32));
                    assert!(hit.tile[2] >= hit.caption[2] && hit.tile[3] >= hit.icon[3]);
                }
            }
        }
    }
}
