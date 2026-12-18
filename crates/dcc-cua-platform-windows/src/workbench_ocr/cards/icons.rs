//! Find filled application artwork before OCR. Text, even when close to an
//! icon, is never erased unless it is inside the verified colored square.
use super::*;

pub(super) fn squares(bytes: &[u8], width: usize, height: usize, dpi: i32) -> Vec<[i32; 4]> {
    let d = |n: i32| (dpi * n + 48) / 96;
    let mut mask = Zeroizing::new(
        bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| {
                let min = p[0].min(p[1]).min(p[2]);
                let max = p[0].max(p[1]).max(p[2]);
                u8::from(max - min >= 55 && max >= 100)
            })
            .collect::<Vec<_>>(),
    );
    let mut results = vec![];
    let mut todo = Zeroizing::new(Vec::new());
    for i in 0..mask.len() {
        if mask[i] == 0 {
            continue;
        }
        mask[i] = 0;
        todo.push(i);
        let (mut x0, mut y0, mut x1, mut y1) = (width, height, 0, 0);
        let mut ink = 0;
        while let Some(pos) = todo.pop() {
            let x = pos % width;
            let y = pos / width;
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x + 1);
            y1 = y1.max(y + 1);
            ink += 1;
            let mut visit = |n: usize| {
                if mask[n] != 0 {
                    mask[n] = 0;
                    todo.push(n);
                }
            };
            if x > 0 {
                visit(pos - 1);
            }
            if x + 1 < width {
                visit(pos + 1);
            }
            if y > 0 {
                visit(pos - width);
            }
            if y + 1 < height {
                visit(pos + width);
            }
        }
        let (w, h) = ((x1 - x0) as i32, (y1 - y0) as i32);
        if x0 == 0
            || y0 == 0
            || x1 == width
            || y1 == height
            || w < d(18)
            || h < d(18)
            || w > d(58)
            || h > d(58)
            || (w - h).abs() > d(6)
            || ink * 3 < w * h
        {
            continue;
        }
        results.push([x0 as i32, y0 as i32, w, h]);
    }
    results
}

pub(super) fn text_plane(bytes: &[u8], width: usize, icons: &[[i32; 4]]) -> Zeroizing<Vec<u8>> {
    let mut masked = Zeroizing::new(bytes.to_vec());
    for &[x, y, w, h] in icons {
        let start = (y as usize - 1) * width * 4 + (x as usize - 1) * 4;
        let bg = &bytes[start..start + 4];
        for py in y..y + h {
            let idx = (py as usize * width + x as usize) * 4;
            for pixel in masked[idx..idx + w as usize * 4].as_chunks_mut::<4>().0 {
                pixel.copy_from_slice(bg);
            }
        }
    }
    masked
}

pub(super) fn pair(
    icons: &[[i32; 4]],
    label: [i32; 4],
    dpi: i32,
    checks: &mut Checks,
) -> Checked<Option<Hit>> {
    let [x, y, w, h] = label;
    let d = |n: i32| (dpi * n + 48) / 96;
    let mut matched = None;
    for &[a, b, c, e] in icons {
        let center = (a + c / 2, b + e / 2);
        let vertical =
            (center.0 - x - w / 2).abs() <= d(10) && (d(2)..=d(29)).contains(&(y - b - e));
        let horizontal =
            (center.1 - y - h / 2).abs() <= d(10) && (d(2)..=d(29)).contains(&(x - a - c));
        if !vertical && !horizontal {
            continue;
        }
        checks.icon = true;
        let tile = [
            x.min(a),
            y.min(b),
            (x + w).max(a + c) - x.min(a),
            (y + h).max(b + e) - y.min(b),
        ];
        if matched.replace((tile, center)).is_some() {
            return Err(Ambiguous);
        }
        let mut row = false;
        let mut col = false;
        for &[l, t, p, q] in icons {
            if (c - p).abs() > d(6) || (e - q).abs() > d(6) {
                continue;
            }
            let dx = (l + p / 2 - center.0).abs();
            let dy = (t + q / 2 - center.1).abs();
            row |= dy <= d(9) && (d(58)..=d(430)).contains(&dx);
            col |= dx <= d(9) && (d(40)..=d(430)).contains(&dy);
        }
        checks.icon_row = row;
        checks.icon_column = col;
    }
    Ok(matched)
}

#[test]
fn workbench_auto_panel_requires_icon_alignment_in_both_dimensions() {
    let mut bytes = vec![246u8; 450 * 250 * 4];
    for (x, y) in [(30, 30), (190, 30), (30, 120), (190, 120)] {
        for r in y..y + 36 {
            for c in x..x + 36 {
                let pos = 4 * (r * 450 + c);
                bytes[pos..pos + 4].copy_from_slice(&[234, 152, 30, 255]);
            }
        }
    }
    let icons = squares(&bytes, 450, 250, 96);
    assert_eq!(icons.len(), 4);
    let mut check = Checks::default();
    assert_eq!(
        pair(&icons, [78, 39, 80, 18], 96, &mut check).unwrap(),
        Some(([30, 30, 128, 36], (48, 48)))
    );
    assert!(check.icon_row && check.icon_column);
    assert_eq!(
        pair(&icons, [350, 80, 68, 16], 96, &mut check).unwrap(),
        None
    );
}
