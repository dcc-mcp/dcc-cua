//! In-memory recognition inside an independently verified Workbench panel.
//! Allow section headings around the grid. Require two separate OCR scales,
//! the full caption, aligned application names and a corresponding icon.
use super::*;
mod icons;

#[derive(Default, serde::Serialize)]
pub(crate) struct Checks {
    contrast: bool,
    text_detected: bool,
    private_veto: bool,
    named_peer: bool,
    multiple_peers: bool,
    robot_fragment: bool,
    exact_caption: bool,
    whole_caption: bool,
    aligned: bool,
    icon: bool,
    second_exact: bool,
    consistent: bool,
    square_icons: bool,
    icon_row: bool,
    icon_column: bool,
    text_row: bool,
    text_column: bool,
    has_prefix: bool,
    has_suffix: bool,
    duplicate: bool,
    clipped: bool,
}
type Hit = ([i32; 4], (i32, i32));
const APPS: &[&str] = &[
    "审批",
    "打卡",
    "汇报",
    "公告",
    "日程",
    "会议",
    "文档",
    "微盘",
    "邮件",
    "企业邮箱",
    "邮箱",
    "直播",
    "客户联系",
    "客户群",
    "客户朋友圈",
    "收集表",
    "智能表格",
    "微文档",
    "上下游",
    "企业支付",
    "对外收款",
    "人事助手",
    "腾讯会议",
    "会议室",
    "通讯录",
    "公费电话",
    "健康上报",
    "待办",
    "考勤",
    "问卷",
    "企业互联",
    "企业广场",
    "效率工具",
    "企业名片",
    "微盘文档",
    "企业微信客服",
    "腾讯文档",
    "工作邮箱",
    "日历",
    "微信客服",
    "报销",
    "微信支付",
    "企业通讯录",
    "腾讯问卷",
    "同事吧",
    "紧急通知",
    "自建应用",
    "添加应用",
];

fn caption(
    mut words: Vec<Word>,
    width: i32,
    height: i32,
    scale: i32,
    dpi: i32,
    checks: &mut Checks,
) -> Checked<Option<[i32; 4]>> {
    checks.text_detected = !words.is_empty();
    if sensitive(&words) {
        checks.private_veto = true;
        return Err(Invalid);
    }
    words.sort_unstable_by_key(|w| w.bounds.top);
    let mut rest = words.as_mut_slice();
    let mut hit = None;
    let mut peers = vec![];
    let mut qualified = false;
    while let Some(first) = rest.first() {
        let base = first.bounds;
        let n = rest.iter().take_while(|w| base.same_row(w.bounds)).count();
        let (row, tail) = rest.split_at_mut(n);
        rest = tail;
        row.sort_unstable_by_key(|w| w.bounds.left);
        let mut row = &row[..];
        while let Some(first) = row.first() {
            let mut bounds = first.bounds;
            let mut name = Zeroizing::new(String::new());
            while let Some((word, next)) = row.split_first() {
                if word.bounds.left - bounds.right > bounds.height().max(word.bounds.height()) {
                    break;
                }
                name.extend(word.text.chars().filter(|c| !matches!(c, ' ' | '　')));
                bounds.extend(word.bounds);
                row = next;
            }
            checks.robot_fragment |= name.contains("机器人") || name.contains("智能机");
            if name.as_str() == LABEL {
                checks.exact_caption = true;
                if hit.is_some() {
                    checks.duplicate = true;
                    return Err(Ambiguous);
                }
                let r = bounds
                    .original(width * scale, height * scale, scale)
                    .inspect_err(|_| checks.clipped = true)?;
                if !(7..=27).contains(&(r[3] * 96 / dpi)) {
                    return Err(Invalid);
                }
                checks.whole_caption = true;
                hit = Some(r);
            } else if name.contains(LABEL) {
                checks.has_prefix |= !name.starts_with(LABEL);
                checks.has_suffix |= !name.ends_with(LABEL);
                qualified = true;
            } else if let Some(i) = APPS.iter().position(|x| *x == name.as_str()) {
                peers.push((i, bounds));
            }
        }
    }
    checks.named_peer = !peers.is_empty();
    checks.multiple_peers = peers.iter().any(|(a, _)| peers.iter().any(|(b, _)| a != b));
    if qualified {
        return Err(Ambiguous);
    }
    let Some([x, y, w, h]) = hit else {
        return Ok(None);
    };
    let dip = |d: i32| d.abs() * 96 / dpi;
    let mut same_row = false;
    let mut column = false;
    for (_, b) in &peers {
        if (b.height() / scale - h).abs() > h / 2 {
            continue;
        }
        let dx = (b.left + b.right) / (2 * scale) - (x + w / 2);
        let dy = (b.top + b.bottom) / (2 * scale) - (y + h / 2);
        same_row |= dip(dy) <= 9 && (60..=420).contains(&dip(dx));
        column |= (dip(dx) <= 12 || dip(b.left / scale - x) <= 12) && (46..=400).contains(&dip(dy));
    }
    checks.text_row = same_row;
    checks.text_column = column;
    checks.aligned = same_row && column;
    Ok(Some([x, y, w, h]))
}

fn icon_above_or_left(bytes: &[u8], width: i32, height: i32, dpi: i32, r: [i32; 4]) -> Option<Hit> {
    let [x, y, w, h] = r;
    let d = |n: i32| (n * dpi + 48) / 96;
    let pixel = |a: i32, b: i32| {
        let n = ((b * width + a) * 4) as usize;
        &bytes[n..n + 3]
    };
    let cx = x + w / 2;
    let cy = y + h / 2;
    let mut found = None;
    for vertical in [true, false] {
        let (left, top, right, bottom) = if vertical {
            (cx - d(27), y - d(66), cx + d(27), y - d(2))
        } else {
            (x - d(66), cy - d(27), x - d(2), cy + d(27))
        };
        if left < 0 || top < 0 || right > width || bottom > height {
            continue;
        }
        let background = if vertical {
            pixel(cx, bottom - 1)
        } else {
            pixel(right - 1, cy)
        };
        let (mut a, mut b, mut c, mut e) = (right, bottom, left, top);
        let mut ink = 0;
        for py in top..bottom {
            for px in left..right {
                if pixel(px, py)
                    .iter()
                    .zip(background)
                    .any(|(p, q)| p.abs_diff(*q) >= 43)
                {
                    a = a.min(px);
                    b = b.min(py);
                    c = c.max(px + 1);
                    e = e.max(py + 1);
                    ink += 1;
                }
            }
        }
        let iw = c - a;
        let ih = e - b;
        if iw < d(18)
            || ih < d(18)
            || iw > d(52)
            || ih > d(52)
            || (iw - ih).abs() > d(8)
            || ink * 7 < iw * ih
            || a == left
            || b == top
            || c == right
            || e == bottom
        {
            continue;
        }
        if vertical && ((a + c) / 2 - cx).abs() > d(7)
            || !vertical && ((b + e) / 2 - cy).abs() > d(7)
        {
            continue;
        }
        let tile = [
            x.min(a),
            y.min(b),
            (x + w).max(c) - x.min(a),
            (y + h).max(e) - y.min(b),
        ];
        if found.replace((tile, ((a + c) / 2, (b + e) / 2))).is_some() {
            return None;
        }
    }
    found
}

pub(crate) fn recognize(
    bytes: &[u8],
    w: u32,
    h: u32,
    dpi: u32,
    checks: &mut Checks,
) -> Checked<Option<Hit>> {
    let scale = scale_for(bytes.len(), w, h)?;
    if !(96..=384).contains(&dpi) || w * h > 1_500_000 || scale < 2 {
        return Err(Invalid);
    }
    let p = &bytes[..3];
    checks.contrast = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .step_by(13)
        .filter(|q| q[..3].iter().zip(p).any(|(a, b)| a.abs_diff(*b) > 32))
        .take(100)
        .count()
        >= 100;
    if !checks.contrast {
        return Err(Invalid);
    }
    let _apt = Apartment::enter()?;
    let engine = chinese_engine()?;
    let deadline = Instant::now() + Duration::from_millis(3400);
    let markers = icons::squares(bytes, w as usize, h as usize, dpi as i32);
    checks.square_icons = markers.len() >= 3;
    let cleaned = icons::text_plane(bytes, w as usize, &markers);
    let first_scale = if w * h <= 600_000 && w.max(h) <= 1800 {
        2
    } else {
        1
    };
    let words = read_words(&engine, &cleaned, w, h, first_scale, Some(deadline))?;
    let Some(a) = caption(
        words,
        w as i32,
        h as i32,
        first_scale as i32,
        dpi as i32,
        checks,
    )?
    else {
        return Ok(None);
    };
    let paired = icons::pair(&markers, a, dpi as i32, checks)?;
    let hit = paired.or_else(|| icon_above_or_left(bytes, w as i32, h as i32, dpi as i32, a));
    checks.icon = hit.is_some();
    let [x, y, cw, ch] = a;
    let pad = 5
        .min(x)
        .min(y)
        .min(w as i32 - x - cw)
        .min(h as i32 - y - ch);
    if pad < 3 {
        checks.clipped = true;
        return Err(Invalid);
    }
    let crop = [x - pad, y - pad, cw + 2 * pad, ch + 2 * pad];
    let exact = recognize_bot_tiles(bytes, w, h, &[crop])? == Some(0);
    checks.second_exact = exact;
    checks.consistent = exact && checks.whole_caption;
    // Short peer captions are sometimes unreadable even when the independently
    // segmented artwork forms a regular grid. Require two different named
    // applications and both axes of either the caption or the icon grid.
    let grid = checks.aligned || (checks.icon_row && checks.icon_column && markers.len() >= 4);
    if !exact || !checks.multiple_peers || !checks.icon || !grid {
        return Err(Invalid);
    }
    if Instant::now() >= deadline {
        return Err(Unavailable);
    }
    hit.map(Some).ok_or(Invalid)
}
