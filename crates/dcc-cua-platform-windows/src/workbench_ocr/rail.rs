//! Fixed-label sidebar recognition. The caller gets a verified caption box or
//! a closed failure, never the text of a row or any image data.
use super::*;
mod layout;
pub(crate) use layout::horizontal;

#[derive(Default, serde::Serialize)]
pub(crate) struct Checks {
    has_contrast: bool,
    icon_bands: bool,
    horizontal_pairs: bool,
    split_found: bool,
    aligned_icons: bool,
    caption_ink: bool,
    text_detected: bool,
    peer_detected: bool,
    aligned_peers: bool,
    exact_caption: bool,
    whole_caption: bool,
    multiple_peers: bool,
    nearby_peer: bool,
    second_exact: bool,
    row_icon: bool,
    consistent: bool,
}

const PEERS: &[&str] = &[
    "消息",
    "通讯录",
    "邮件",
    "日程",
    "日历",
    "会议",
    "文档",
    "微盘",
    "更多",
    "效率",
    "云盘",
    "汇报",
    "收藏",
    "待办",
    "公告",
    "聊天",
    "邮箱",
];

fn locate_caption(
    mut words: Vec<Word>,
    width: i32,
    height: i32,
    dpi: u32,
    scale: i32,
    checks: &mut Checks,
) -> Checked<Option<[i32; 4]>> {
    if words.len() > 96 || sensitive(&words) {
        return Err(Invalid);
    }
    checks.text_detected |= !words.is_empty();
    words.sort_unstable_by_key(|word| word.bounds.top);
    let mut rest = words.as_mut_slice();
    let mut hit = None;
    let mut peers = Vec::new();
    while let Some(first) = rest.first() {
        let reference = first.bounds;
        let n = rest
            .iter()
            .take_while(|w| reference.same_row(w.bounds))
            .count();
        let (row, next) = rest.split_at_mut(n);
        rest = next;
        row.sort_unstable_by_key(|w| w.bounds.left);
        let caption = compact(row);
        let exact = caption.as_str() == "工作台";
        if !exact && caption.contains("工作台") {
            return Err(Ambiguous);
        }
        if !exact && !PEERS.contains(&caption.as_str()) {
            continue;
        }
        let mut box2 = reference;
        for w in row.iter() {
            box2.extend(w.bounds);
        }
        let dip = |v: i32| v * 96 / (dpi as i32 * scale);
        let centered = (22..=56).contains(&dip(box2.left));
        let size = (7..=22).contains(&dip(box2.height()))
            && (13..=56).contains(&dip(box2.right - box2.left));
        if !centered || !size {
            if exact {
                return Err(Invalid);
            }
            continue;
        }
        if exact {
            checks.exact_caption = true;
            if hit.is_some() {
                return Err(Ambiguous);
            }
            if box2.left < scale
                || box2.top < scale
                || box2.right > width * scale - scale
                || box2.bottom > height * scale - scale
                || box2.right - box2.left < 2 * box2.height()
                || box2.right - box2.left > 5 * box2.height()
            {
                return Err(Invalid);
            }
            let x = box2.left / scale;
            let y = box2.top / scale;
            hit = Some([
                x,
                y,
                (box2.right + scale - 1) / scale - x,
                (box2.bottom + scale - 1) / scale - y,
            ]);
        } else {
            checks.peer_detected = true;
            peers.push((
                PEERS
                    .iter()
                    .position(|s| *s == caption.as_str())
                    .ok_or(Invalid)?,
                (box2.top + box2.bottom) / (2 * scale),
                box2.left / scale,
            ));
        }
    }
    let Some([x, y, w, h]) = hit else {
        return Ok(None);
    };
    let center = y + h / 2;
    checks.whole_caption = true;
    let dip = |v: i32| v.abs() * 96 / dpi as i32;
    checks.multiple_peers = peers.len() >= 2;
    checks.nearby_peer = peers
        .iter()
        .any(|(_, py, px)| (26..=115).contains(&dip(center - py)) && dip(px - x) <= 6);
    // A target at the end of the sidebar has its nearest peer last. Compare
    // distance from the target independently of OCR reading order.
    checks.aligned_peers = peers.iter().enumerate().any(|(i, (a, ay, ax))| {
        let da = dip(center - ay);
        dip(ax - x) <= 6
            && peers[i + 1..].iter().any(|(b, by, bx)| {
                let db = dip(center - by);
                let (near, far) = (da.min(db), da.max(db));
                a != b
                    && dip(bx - x) <= 6
                    && (26..=115).contains(&near)
                    && far <= 310
                    && dip(ay - by) >= 26
                    && (1..=5).any(|k: i32| (near * k - far).abs() <= 9)
            })
    });
    if !checks.aligned_peers {
        return Err(Invalid);
    }
    Ok(Some([x, y, w, h]))
}

pub(crate) fn recognize(
    image: &[u8],
    width: u32,
    height: u32,
    dpi: u32,
    checks: &mut Checks,
) -> Checked<Option<[i32; 4]>> {
    if !(96..=384).contains(&dpi) || width > 360 || height > 2500 {
        return Err(Invalid);
    }
    let scale = scale_for(image.len(), width, height)?;
    let _apt = Apartment::enter()?;
    let scale = scale.min(OcrEngine::MaxImageDimension()? / height);
    let engine = chinese_engine()?;
    let deadline = Instant::now() + Duration::from_secs(3);
    if scale < 2 {
        return Err(Unavailable);
    }
    let (labels, icons) = layout::labels(image, width as usize, dpi, checks).ok_or(Invalid)?;
    let read = |factor: u32, report: &mut Checks| {
        let words = read_words(&engine, &labels, width, height, factor, Some(deadline))?;
        locate_caption(
            words,
            width as i32,
            height as i32,
            dpi,
            factor as i32,
            report,
        )
    };
    let Some(a) = read(scale, checks)? else {
        return Ok(None);
    };
    let mut second = Checks::default();
    let result = read(scale - 1, &mut second);
    checks.second_exact = second.exact_caption;
    let Some(b) = result? else {
        return Err(Invalid);
    };
    if a.iter().zip(b).any(|(p, q)| (p - q).abs() > 4) {
        return Err(Ambiguous);
    }
    if !icons
        .iter()
        .any(|&cy| (cy as i32 - a[1] - a[3] / 2).abs() * 96 <= 8 * dpi as i32)
    {
        return Err(Invalid);
    }
    checks.row_icon = true;
    checks.consistent = true;
    Ok(Some(a))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn row(txt: &str, y: i32) -> Word {
        let half = txt.chars().count() as i32 * 6;
        Word {
            text: txt.to_owned(),
            bounds: Bounds {
                left: 55 - half,
                right: 55 + half,
                top: y,
                bottom: y + 12,
            },
            line: y as u32,
        }
    }
    fn find(rows: Vec<Word>) -> Checked<Option<[i32; 4]>> {
        locate_caption(rows, 90, 480, 96, 1, &mut Checks::default())
    }
    #[test]
    fn workbench_auto_rail_needs_one_exact_caption_and_aligned_neighbors() {
        let rows = || vec![row("邮件", 40), row("工作台", 100), row("通讯录", 160)];
        assert_eq!(find(rows()), Ok(Some([37, 100, 36, 12])));
        assert!(matches!(
            find(vec![row("邮件", 32), row("文档", 72), row("工作台", 112)]),
            Ok(Some(_))
        ));
        for bad in ["工作台", "工作台设置", "登录", "密码"] {
            let mut input = rows();
            input.push(row(bad, 220));
            assert!(find(input).is_err());
        }
        assert!(find(vec![row("工作台", 40)]).is_err());
        assert!(find(vec![row("文档", 40), row("工作台", 55), row("会议", 65)]).is_err());
        assert_eq!(find(vec![row("工作", 60), row("台", 100)]), Ok(None));
    }
}
