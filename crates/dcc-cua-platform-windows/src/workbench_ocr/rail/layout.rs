//! Detect the horizontal icon/text layout inside the authorized navigation column.
use super::{Checks, Zeroizing};

struct Lines {
    ink: Zeroizing<Vec<u8>>,
    width: usize,
    dpi: usize,
    bands: Vec<(usize, usize)>,
}
impl Lines {
    fn px(&self, dip: usize) -> usize {
        (dip * self.dpi + 48) / 96
    }
    fn parse(image: &[u8], width: usize, dpi: u32) -> Option<Self> {
        if !(96..=384).contains(&dpi)
            || !(32..=360).contains(&width)
            || !image.len().is_multiple_of(width * 4)
        {
            return None;
        }
        let height = image.len() / (width * 4);
        if !(200..=2500).contains(&height) {
            return None;
        }
        let mut lines = Self {
            ink: Zeroizing::new(Vec::with_capacity(width * height)),
            width,
            dpi: dpi as usize,
            bands: vec![],
        };
        for row in image.chunks_exact(width * 4) {
            let light = |p: &[u8]| {
                (u32::from(p[0]) * 29 + u32::from(p[1]) * 150 + u32::from(p[2]) * 77) as usize / 256
            };
            let mut freq = [0usize; 32];
            for p in row.as_chunks::<4>().0 {
                freq[light(p) / 8] += 1;
            }
            // The glyph and icon can occupy most of a narrow sample. Prefer
            // matching margins then fall back to the dominant row tone.
            let edge = light(row) / 8;
            let margins = [1, 2, width - 2, width - 1];
            let base = if margins.iter().all(|&i| light(&row[i * 4..]) / 8 == edge) {
                edge * 8 + 4
            } else {
                freq.iter().enumerate().max_by_key(|(_, n)| *n)?.0 * 8 + 4
            };
            lines.ink.extend(
                row.as_chunks::<4>()
                    .0
                    .iter()
                    .map(|p| base.abs_diff(light(p)) as u8),
            );
        }
        let noise = lines.px(2).max(2);
        for (y, row) in lines.ink.chunks_exact(width).enumerate() {
            if row.iter().filter(|&&v| v >= 38).count() < noise {
                continue;
            }
            if let Some(last) = lines.bands.last_mut()
                && y <= last.1 + noise
            {
                last.1 = y + 1;
            } else {
                lines.bands.push((y, y + 1));
            }
        }
        let (min, max) = (lines.px(9), lines.px(31));
        lines.bands.retain(|(a, b)| (min..=max).contains(&(b - a)));
        Some(lines)
    }

    fn split(&self, checks: &mut Checks) -> Option<(usize, Vec<usize>)> {
        checks.has_contrast = self.ink.iter().filter(|&&n| n > 38).count() > self.px(35);
        checks.icon_bands = self.bands.len() >= 3;
        if !checks.icon_bands {
            return None;
        }
        let mut votes = Vec::new();
        for &(a, b) in &self.bands {
            let row = &self.ink[a * self.width..b * self.width];
            let mut cols = Zeroizing::new(vec![false; self.width]);
            for line in row.chunks_exact(self.width) {
                for (col, &v) in cols.iter_mut().zip(line) {
                    *col |= v >= 38
                }
            }
            let Some(start) = cols.iter().position(|&x| x) else {
                continue;
            };
            if start > self.px(21) {
                continue;
            }
            let mut gaps = Vec::new();
            let mut last = start;
            for (x, &present) in cols.iter().enumerate().skip(start + 1) {
                if !present {
                    continue;
                }
                if x - last > self.px(3)
                    && last - start >= self.px(9)
                    && last - start <= self.px(27)
                    && x >= self.px(24)
                    && x <= self.px(48)
                    && x + 1 < self.width
                {
                    gaps.push((x - last, (x + last) / 2));
                }
                last = x;
            }
            if let Some((_, split)) = gaps.into_iter().max() {
                votes.push((split, (a + b) / 2));
            }
        }
        checks.horizontal_pairs = votes.len() >= 3;
        if !checks.horizontal_pairs {
            return None;
        }
        votes.sort_unstable();
        let center = votes[votes.len() / 2].0;
        checks.split_found = (self.px(18)..=self.px(44)).contains(&center);
        let aligned: Vec<_> = votes
            .into_iter()
            .filter(|(x, _)| x.abs_diff(center) <= self.px(5))
            .map(|(_, y)| y)
            .collect();
        checks.aligned_icons = aligned.len() >= 3;
        (checks.split_found && checks.aligned_icons).then_some((center, aligned))
    }
}

pub(crate) fn horizontal(image: &[u8], width: usize, dpi: u32, checks: &mut Checks) -> bool {
    Lines::parse(image, width, dpi)
        .and_then(|layout| layout.split(checks))
        .is_some()
}

type LabelPlane = (Zeroizing<Vec<u8>>, Vec<usize>);
pub(super) fn labels(
    image: &[u8],
    width: usize,
    dpi: u32,
    checks: &mut Checks,
) -> Option<LabelPlane> {
    let lines = Lines::parse(image, width, dpi)?;
    let (cut, centers) = lines.split(checks)?;
    let mut pixels = Zeroizing::new(vec![255u8; image.len()]);
    for (n, (p, &ink)) in pixels
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(lines.ink.iter())
        .enumerate()
    {
        if n % width < cut {
            continue;
        }
        let v = ink.saturating_sub(14).saturating_mul(2);
        p[..3].fill(255 - v);
        checks.caption_ink |= v >= 80;
    }
    Some((pixels, centers))
}

#[test]
fn workbench_auto_rail_needs_repeated_horizontal_pairs_before_caption_inspection() {
    let mut image = vec![255u8; 48 * 400 * 4];
    let mut checks = Checks::default();
    assert!(!horizontal(&image, 48, 96, &mut checks));
    for x in [7, 33] {
        for top in [40, 92, 144, 196] {
            for y in top..top + 15 {
                for k in x..x + 13 {
                    let i = (y * 48 + k) * 4;
                    image[i..i + 3].fill(20);
                }
            }
        }
        assert_eq!(horizontal(&image, 48, 96, &mut checks), x == 33);
    }
}
