//! Offline localization inside an already authorized workbench crop.
//! No window handles, I/O, text output or input authority cross this boundary.
use std::time::{Duration, Instant};
use windows::{
    Foundation::{AsyncStatus, Rect},
    Globalization::Language,
    Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap},
    Media::Ocr::OcrEngine,
    Storage::Streams::DataWriter,
    Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
};
use zeroize::{Zeroize, Zeroizing};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RecognitionError {
    Unavailable,
    Ambiguous,
    Invalid,
}

use RecognitionError::{Ambiguous, Invalid, Unavailable};
type Checked<T> = Result<T, RecognitionError>;

impl From<windows::core::Error> for RecognitionError {
    fn from(_: windows::core::Error) -> Self {
        Unavailable
    }
}

const LABEL: &str = "智能机器人";
pub(crate) mod cards;
pub(crate) mod rail;
const MAX_PIXELS: u32 = 6 * 1024 * 1024;
const MAX_WORDS: u32 = 2048;
const MAX_TILES: usize = 128;

struct Apartment;

impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: created only after successful initialization on this same thread.
        unsafe { RoUninitialize() }
    }
}

pub(super) fn recognize_bot(
    bgra: &[u8],
    width: u32,
    height: u32,
) -> Result<Option<[i32; 4]>, RecognitionError> {
    let scale = scale_for(bgra.len(), width, height)?;
    let _apartment = Apartment::enter()?;
    let engine = chinese_engine()?;
    let words = read_words(&engine, bgra, width, height, scale, None)?;
    locate(
        words,
        (width * scale) as i32,
        (height * scale) as i32,
        scale as i32,
    )
}

/// The caller proves the active workbench, application roles and complete tile
/// set. An index identifies one caption in that set, never a click permission.
/// Do not inspect gaps between tiles or turn a partial OCR pass into a winner.
pub(super) fn recognize_bot_tiles(
    bgra: &[u8],
    width: u32,
    height: u32,
    tiles: &[[i32; 4]],
) -> Result<Option<usize>, RecognitionError> {
    recognize_tiles(bgra, width, height, tiles, None)
}

/// Contrast correction must not obscure a short command. Disagreement with
/// the very same crop before correction can veto, but never authorize, a hit.
pub(super) fn recognize_grid_captions(
    prepared: &[u8],
    original: &[u8],
    width: u32,
    height: u32,
    tiles: &[[i32; 4]],
) -> Checked<Option<usize>> {
    if original.len() != prepared.len() {
        return Err(Invalid);
    }
    recognize_tiles(prepared, width, height, tiles, Some(original))
}

fn recognize_tiles(
    bgra: &[u8],
    width: u32,
    height: u32,
    tiles: &[[i32; 4]],
    original: Option<&[u8]>,
) -> Checked<Option<usize>> {
    scale_for(bgra.len(), width, height)?;
    let cards = checked_tiles(tiles, width, height)?;
    if cards.is_empty() {
        return Ok(None);
    }
    let _apartment = Apartment::enter()?;
    let engine = chinese_engine()?;
    let deadline = Instant::now() + Duration::from_secs(2);
    unique_tile(cards.len(), |index| {
        if Instant::now() >= deadline {
            return Err(Unavailable);
        }
        let card = cards[index];
        let w = (card.right - card.left) as u32;
        let h = card.height() as u32;
        let crop = |bytes: &[u8]| {
            let mut pixels = Zeroizing::new(Vec::with_capacity((w * h * 4) as usize));
            for y in card.top..card.bottom {
                let start = ((y as u32 * width + card.left as u32) * 4) as usize;
                pixels.extend_from_slice(&bytes[start..start + w as usize * 4]);
            }
            pixels
        };
        let pixels = crop(bgra);
        let mut scale = scale_for(pixels.len(), w, h)?;
        let mut words = read_words(&engine, &pixels, w, h, scale, Some(deadline))?;
        // The local engine can omit short captions on an enlarged tile. Retry
        // only a completely blank result on the same authorized bytes, never
        // a rejected, conflicting or partial reading.
        if words.is_empty() && scale > 1 {
            scale -= 1;
            words = read_words(&engine, &pixels, w, h, scale, Some(deadline))?;
        }
        if let Some(source) = original {
            let label = compact(&words);
            if label.chars().count() < 2 {
                return Ok(Caption::Unreadable);
            }
            if label.chars().count() <= 3 {
                let unadjusted = crop(source);
                if unadjusted != pixels {
                    let raw = read_words(&engine, &unadjusted, w, h, scale, Some(deadline))?;
                    if unsafe_context(&raw, true) {
                        return Err(Invalid);
                    }
                    if !raw.is_empty() && compact(&raw) != label {
                        return Err(Ambiguous);
                    }
                }
            }
        }
        drop(pixels);
        classify_tile(words, (w * scale) as i32, (h * scale) as i32, scale as i32)
    })
}

impl Apartment {
    fn enter() -> Checked<Self> {
        // SAFETY: no references are passed. An incompatible caller apartment fails closed.
        unsafe { RoInitialize(RO_INIT_MULTITHREADED)? };
        Ok(Self)
    }
}

fn chinese_engine() -> Checked<OcrEngine> {
    let language = Language::CreateLanguage(&"zh-Hans-CN".into())?;
    let engine = OcrEngine::TryCreateFromLanguage(&language)?;
    let tag = engine
        .RecognizerLanguage()?
        .LanguageTag()?
        .to_string_lossy();
    if !matches!(tag.as_str(), "zh-Hans-CN" | "zh-Hans" | "zh-CN") {
        return Err(Unavailable);
    }
    Ok(engine)
}

fn read_words(
    engine: &OcrEngine,
    bgra: &[u8],
    width: u32,
    height: u32,
    scale: u32,
    deadline: Option<Instant>,
) -> Checked<Vec<Word>> {
    let w = width * scale;
    let h = height * scale;
    if w.max(h) > OcrEngine::MaxImageDimension()? {
        return Err(Invalid);
    }
    let writer = DataWriter::new()?;
    let pixels = Zeroizing::new(grayscale(bgra, width as usize, scale as usize));
    writer.WriteBytes(&pixels)?;
    drop(pixels);
    let bitmap = SoftwareBitmap::CreateCopyFromBuffer(
        &writer.DetachBuffer()?,
        BitmapPixelFormat::Gray8,
        w as i32,
        h as i32,
    )?;
    writer.Close()?;
    let deadline = deadline.unwrap_or_else(|| Instant::now() + Duration::from_secs(2));
    if Instant::now() >= deadline {
        return Err(Unavailable);
    }
    let operation = engine.RecognizeAsync(&bitmap)?;
    while operation.Status()? == AsyncStatus::Started {
        if Instant::now() >= deadline {
            let _ = operation.Cancel();
            return Err(Unavailable);
        }
        std::thread::sleep(Duration::from_millis(4));
    }
    let result = operation.GetResults()?;
    bitmap.Close()?;
    let lines = result.Lines()?;
    let count = lines.Size()?;
    if count > MAX_WORDS {
        return Err(Invalid);
    }
    let mut words = Vec::new();
    for line in 0..count {
        let items = lines.GetAt(line)?.Words()?;
        let length = items.Size()?;
        if length > MAX_WORDS - words.len() as u32 {
            return Err(Invalid);
        }
        for index in 0..length {
            let word = items.GetAt(index)?;
            let text = word.Text()?;
            if text.is_empty() || text.len() > 256 {
                return Err(Invalid);
            }
            words.push(Word {
                bounds: Bounds::checked(word.BoundingRect()?, w, h)?,
                text: text.to_string_lossy(),
                line,
            });
        }
    }
    if Instant::now() >= deadline {
        return Err(Unavailable);
    }
    Ok(words)
}

fn scale_for(bytes: usize, width: u32, height: u32) -> Checked<u32> {
    let area = width.checked_mul(height).ok_or(Invalid)?;
    if !(32..=4096).contains(&width)
        || !(12..=4096).contains(&height)
        || area > MAX_PIXELS
        || bytes != area as usize * 4
    {
        return Err(Invalid);
    }
    Ok(if area <= MAX_PIXELS / 9 && width.max(height) <= 3000 {
        3
    } else if area <= MAX_PIXELS / 4 {
        2
    } else {
        1
    })
}

// The crop may originate from a top-down BGRX DIB, whose fourth byte is reserved.
// Interpolate only inside the crop. OCR handles both light and dark backgrounds.
fn grayscale(bgra: &[u8], width: usize, scale: usize) -> Vec<u8> {
    let mut gray: Vec<u8> = bgra
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| {
            ((29 * u32::from(b[0]) + 150 * u32::from(b[1]) + 77 * u32::from(b[2]) + 128) >> 8) as u8
        })
        .collect();
    if scale == 1 {
        return gray;
    }
    let mut output = Vec::with_capacity(gray.len() * scale * scale);
    let blend = |a: u8, b: u8, k: usize| {
        ((usize::from(a) * (scale - k) + usize::from(b) * k + scale / 2) / scale) as u8
    };
    for (y, row) in gray.chunks_exact(width).enumerate() {
        let below = gray
            .get((y + 1) * width..)
            .filter(|r| !r.is_empty())
            .unwrap_or(row);
        for j in 0..scale {
            let mut a = blend(row[0], below[0], j);
            for x in 0..width {
                let next = (x + 1).min(width - 1);
                let b = blend(row[next], below[next], j);
                for i in 0..scale {
                    output.push(blend(a, b, i));
                }
                a = b;
            }
        }
    }
    gray.zeroize();
    output
}

#[derive(Clone, Copy)]
struct Bounds {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

impl Bounds {
    fn checked(r: Rect, width: u32, height: u32) -> Checked<Self> {
        if !(r.X >= 0.
            && r.Y >= 0.
            && r.Width >= 1.
            && r.Height >= 1.
            && r.X + r.Width <= width as f32
            && r.Y + r.Height <= height as f32)
        {
            return Err(Invalid);
        }
        Ok(Self {
            left: r.X.floor() as i32,
            top: r.Y.floor() as i32,
            right: (r.X + r.Width).ceil() as i32,
            bottom: (r.Y + r.Height).ceil() as i32,
        })
    }

    fn height(self) -> i32 {
        self.bottom - self.top
    }

    fn same_row(self, other: Self) -> bool {
        let overlap = self.bottom.min(other.bottom) - self.top.max(other.top);
        overlap * 2 >= self.height().min(other.height())
    }

    fn extend(&mut self, other: Self) {
        self.left = self.left.min(other.left);
        self.top = self.top.min(other.top);
        self.right = self.right.max(other.right);
        self.bottom = self.bottom.max(other.bottom);
    }

    fn original(self, w: i32, h: i32, scale: i32) -> Checked<[i32; 4]> {
        let width = self.right - self.left;
        let height = self.height();
        // A clipped caption may be a suffix of a longer control name.
        if self.left < scale * 2
            || self.top < scale
            || self.right > w - scale * 2
            || self.bottom > h - scale
            || !(8 * scale..=96 * scale).contains(&height)
            || width * 2 < height * 5
            || width > height * 8
        {
            return Err(Invalid);
        }
        let x = self.left / scale;
        let y = self.top / scale;
        Ok([
            x,
            y,
            (self.right + scale - 1) / scale - x,
            (self.bottom + scale - 1) / scale - y,
        ])
    }
}

// Intentionally not Debug or serializable. Work only with word boxes, never a
// page transcription. No partial result survives an unsafe or ambiguous crop.
struct Word {
    bounds: Bounds,
    text: String,
    line: u32,
}

impl Drop for Word {
    fn drop(&mut self) {
        self.text.zeroize();
    }
}

fn sensitive(words: &[Word]) -> bool {
    unsafe_context(words, false)
}

fn unsafe_context(words: &[Word], strict: bool) -> bool {
    // Match split field names even when punctuation separates OCR words.
    if words.iter().any(|word| {
        ["••", "●●", "＊＊", "**"]
            .iter()
            .any(|s| word.text.contains(s))
    }) {
        return true;
    }
    let key = Zeroizing::new(
        words
            .iter()
            .flat_map(|word| word.text.chars())
            .filter(|c| c.is_alphanumeric())
            .map(|c| c.to_ascii_lowercase())
            .collect::<String>(),
    );
    // Short action captions are especially prone to a dropped or substituted
    // glyph. Treat residual warning signs as a veto, never as positive evidence.
    let short_warning = strict
        && key.chars().count() <= 3
        && (key.contains([
            '授', '权', '消', '息', '输', '密', '码', '聊', '创', '编', '辑', '修', '改', '发',
            '送',
        ]) || (key.contains('请') && key.contains('入')));
    if strict
        && (short_warning
            || key.as_str() == "管理"
            || [
                "创建",
                "新建",
                "添加",
                "编辑",
                "修改",
                "更改",
                "开通",
                "授权",
                "二维码",
                "配置",
                "发送",
                "聊天",
                "会话",
                "消息",
                "联系人",
                "群聊",
                "对话",
                "搜索",
                "create",
                "edit",
                "modify",
                "authorize",
                "permission",
                "message",
                "chat",
                "send",
                "qrcode",
            ]
            .iter()
            .any(|word| key.contains(word)))
    {
        return true;
    }
    [
        "密码",
        "口令",
        "验证码",
        "验证身份",
        "扫码",
        "登录",
        "凭据",
        "凭证",
        "密钥",
        "秘钥",
        "令牌",
        "回调地址",
        "输入",
        "机器人id",
        "应用id",
        "创建智能机器人",
        "新建智能机器人",
        "添加智能机器人",
        "botid",
        "agentid",
        "appid",
        "secret",
        "webhook",
        "token",
        "password",
        "credential",
        "apikey",
        "http",
        "login",
        "signin",
        "accesskey",
        "verificationcode",
    ]
    .iter()
    .any(|needle| key.contains(needle))
}

fn checked_tiles(tiles: &[[i32; 4]], width: u32, height: u32) -> Checked<Vec<Bounds>> {
    if tiles.len() > MAX_TILES {
        return Err(Invalid);
    }
    let mut cards: Vec<Bounds> = Vec::with_capacity(tiles.len());
    for &[left, top, w, h] in tiles {
        let right = left.checked_add(w).ok_or(Invalid)?;
        let bottom = top.checked_add(h).ok_or(Invalid)?;
        if left < 0 || top < 0 || w < 32 || h < 12 || right > width as i32 || bottom > height as i32
        {
            return Err(Invalid);
        }
        if cards.iter().any(|other| {
            left < other.right && right > other.left && top < other.bottom && bottom > other.top
        }) {
            return Err(Ambiguous);
        }
        cards.push(Bounds {
            left,
            top,
            right,
            bottom,
        });
    }
    Ok(cards)
}

#[derive(Clone, Copy)]
enum Caption {
    Exact,
    Other,
    Unreadable,
}

fn unique_tile(
    count: usize,
    mut inspect: impl FnMut(usize) -> Checked<Caption>,
) -> Checked<Option<usize>> {
    let mut found = None;
    let mut incomplete = false;
    for i in 0..count {
        match inspect(i)? {
            Caption::Exact => {
                if found.replace(i).is_some() {
                    return Err(Ambiguous);
                }
            }
            Caption::Unreadable => incomplete = true,
            Caption::Other => {}
        }
    }
    if found.is_some() && incomplete {
        return Err(Ambiguous);
    }
    Ok(found)
}

fn compact(words: &[Word]) -> Zeroizing<String> {
    Zeroizing::new(
        words
            .iter()
            .flat_map(|word| word.text.chars())
            .filter(|c| !matches!(c, ' ' | '　'))
            .collect::<String>(),
    )
}

fn classify_tile(mut words: Vec<Word>, w: i32, h: i32, scale: i32) -> Checked<Caption> {
    if words.is_empty() {
        return Ok(Caption::Unreadable);
    }
    words.sort_by_key(|word| (word.line, word.bounds.left));
    if unsafe_context(&words, true) {
        return Err(Invalid);
    }
    let caption = compact(&words);
    if caption.as_str() != LABEL {
        // A qualifier, badge, or second caption cannot be discarded to force a match.
        if caption.contains(LABEL) {
            return Err(Ambiguous);
        }
        return Ok(
            if caption.is_empty() || caption.contains("机器人") || caption.contains("智能机")
            {
                Caption::Unreadable
            } else {
                Caption::Other
            },
        );
    }
    let first = &words[0];
    let mut bounds = first.bounds;
    for pair in words.windows(2) {
        let left = pair[0].bounds;
        let right = pair[1].bounds;
        let height = left.height().min(right.height());
        let gap = right.left - left.right;
        if pair[1].line != first.line
            || !first.bounds.same_row(right)
            || !left.same_row(right)
            || left.height().max(right.height()) > 2 * height
            || gap * 2 > height
            || gap * 3 < -height
        {
            return Err(Invalid);
        }
        bounds.extend(right);
    }
    bounds.original(w, h, scale)?;
    Ok(Caption::Exact)
}

fn locate(mut words: Vec<Word>, w: i32, h: i32, scale: i32) -> Checked<Option<[i32; 4]>> {
    if sensitive(&words) {
        return Err(Invalid);
    }
    // Engines can split individual Han characters across words or even lines.
    // Reconstruct complete spatial captions, including adjacent qualifiers.
    words.sort_unstable_by_key(|word| word.bounds.top);
    let mut found = None;
    let mut remaining = words.as_mut_slice();
    while let Some(first) = remaining.first() {
        let reference = first.bounds;
        let length = remaining
            .iter()
            .take_while(|word| reference.same_row(word.bounds))
            .count();
        let (row, rest) = remaining.split_at_mut(length);
        remaining = rest;
        row.sort_unstable_by_key(|word| word.bounds.left);
        if sensitive(row) {
            return Err(Invalid);
        }
        let mut row = &row[..];
        while let Some(first) = row.first() {
            let mut bounds = first.bounds;
            let mut caption = Zeroizing::new(String::new());
            while let Some((word, next)) = row.split_first() {
                if word.bounds.left - bounds.right > bounds.height().max(word.bounds.height()) {
                    break;
                }
                caption.extend(word.text.chars().filter(|c| !matches!(c, ' ' | '　')));
                bounds.extend(word.bounds);
                row = next;
            }
            if caption.as_str() == LABEL {
                if found.is_some() {
                    return Err(Ambiguous);
                }
                found = Some(bounds.original(w, h, scale)?);
            }
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(text: &str, x: i32, y: i32) -> Word {
        let width = text.chars().count() as i32 * 16;
        Word {
            bounds: Bounds {
                left: x,
                top: y,
                right: x + width,
                bottom: y + 16,
            },
            text: text.to_owned(),
            line: 0,
        }
    }

    #[test]
    fn invalid_bytes_and_overflows_are_rejected_before_winrt() {
        for (w, h) in [
            (0, 100),
            (33, 0),
            (1, 1),
            (u32::MAX, 2),
            (4096, 4096),
            (160, 56),
        ] {
            assert_eq!(recognize_bot(&[], w, h), Err(Invalid));
        }
        assert_eq!(scale_for(160 * 56 * 4 + 1, 160, 56), Err(Invalid));
        assert_eq!(scale_for(160 * 56 * 4, 160, 56), Ok(3));
        assert_eq!(scale_for(1200 * 720 * 4, 1200, 720), Ok(2));
        assert_eq!(scale_for(2000 * 1200 * 4, 2000, 1200), Ok(1));
    }

    #[test]
    fn split_tokens_are_joined_by_geometry_only() {
        let pieces = vec![
            word("日历", 200, 20),
            word("机器人", 55, 21),
            word("智", 21, 20),
            word("能", 38, 19),
        ];
        assert_eq!(locate(pieces, 400, 120, 2), Ok(Some([10, 9, 42, 10])));
        let split = vec![word("智能", 12, 20), word("机器人", 12, 64)];
        assert_eq!(locate(split, 400, 120, 1), Ok(None));
        let far = vec![word("智能", 12, 20), word("机器人", 160, 20)];
        assert_eq!(locate(far, 400, 120, 1), Ok(None));
    }

    #[test]
    fn no_substrings_variants_or_duplicates() {
        for value in [
            "创建智能机器人",
            "智能机器人管理",
            "智能机罱人",
            "智能*机器人",
            "智能机器人。",
        ] {
            assert!(!matches!(
                locate(vec![word(value, 12, 18)], 500, 128, 1),
                Ok(Some(_))
            ));
        }
        let suffix = vec![word(LABEL, 12, 20), word("说明", 93, 20)];
        assert_eq!(locate(suffix, 500, 128, 1), Ok(None));
        let prefix = vec![word("创建", 12, 18), word(LABEL, 45, 19)];
        assert_eq!(locate(prefix, 500, 128, 1), Err(Invalid));
        for (x, y) in [(160, 20), (12, 60)] {
            assert_eq!(
                locate(vec![word(LABEL, 12, 20), word(LABEL, x, y)], 500, 128, 1),
                Err(Ambiguous)
            );
        }
    }

    #[test]
    fn reject_credential_and_input_context_even_with_a_unique_label() {
        for (a, b) in [
            ("请输入", "内容"),
            ("机 器 人", "ID"),
            ("B o t", "-ID"),
            ("Se", "cRet"),
            ("Web", "Hook"),
            ("密", "码"),
        ] {
            let words = vec![word(LABEL, 12, 18), word(a, 12, 54), word(b, 180, 54)];
            assert_eq!(locate(words, 500, 128, 1), Err(Invalid));
        }
    }

    #[test]
    fn reject_invalid_or_clipped_boxes() {
        for (x, y, w, h) in [
            (f32::NAN, 0., 4., 4.),
            (1., 1., f32::INFINITY, 4.),
            (1., 1., 0., 1.),
            (-1., 1., 3., 4.),
            (5., 5., 100., 9.),
        ] {
            assert!(
                Bounds::checked(
                    Rect {
                        X: x,
                        Y: y,
                        Width: w,
                        Height: h
                    },
                    100,
                    100
                )
                .is_err()
            );
        }
        assert_eq!(locate(vec![word(LABEL, 0, 22)], 120, 100, 1), Err(Invalid));
        assert_eq!(locate(vec![word(LABEL, 40, 22)], 120, 100, 1), Err(Invalid));
    }

    #[test]
    fn tile_geometry_is_validated_before_engine_start() {
        let image = vec![0; 160 * 80 * 4];
        let recognize = |cards: &[[i32; 4]]| recognize_bot_tiles(&image, 160, 80, cards);
        assert_eq!(recognize(&[]), Ok(None));
        for tile in [
            [-1, 1, 60, 40],
            [0, -1, 64, 24],
            [1, 1, -1, 8],
            [8, 1, i32::MAX, 42],
            [0, i32::MAX, 80, 42],
            [2, 0, 160, 80],
            [2, 6, 120, 80],
        ] {
            assert_eq!(recognize(&[tile]), Err(Invalid));
        }
        assert_eq!(
            recognize(&[[0, 0, 80, 80], [79, 0, 80, 80]]),
            Err(Ambiguous)
        );
        assert_eq!(recognize(&[[0, 0, 80, 80]; MAX_TILES + 1]), Err(Invalid));
        assert!(checked_tiles(&[[0, 0, 80, 80], [80, 0, 80, 80]], 160, 80).is_ok());
        assert_eq!(
            recognize_bot_tiles(&image[4..], 160, 80, &[[0, 0, 160, 80]]),
            Err(Invalid)
        );
    }

    fn tile_result(cards: Vec<Vec<Word>>) -> Checked<Option<usize>> {
        let mut iter = cards.into_iter();
        unique_tile(iter.len(), |_| {
            classify_tile(iter.next().unwrap(), 360, 120, 1)
        })
    }

    #[test]
    fn only_one_complete_tile_line_can_win() {
        let ordinary = || vec![word("日历", 40, 42)];
        let target = || {
            vec![
                word("机器人", 74, 42),
                word("智", 40, 42),
                word("能", 57, 43),
            ]
        };
        assert_eq!(tile_result(vec![ordinary(), target()]), Ok(Some(1)));
        assert_eq!(tile_result(vec![target(), ordinary()]), Ok(Some(0)));
        assert_eq!(tile_result(vec![target(), target()]), Err(Ambiguous));
        assert_eq!(tile_result(vec![target(), vec![]]), Err(Ambiguous));
        assert_eq!(
            tile_result(vec![
                vec![word("智能", 40, 42)],
                vec![word("机器人", 74, 42)]
            ]),
            Ok(None)
        );
        let mut split = target();
        split[0].line = 1;
        assert_eq!(tile_result(vec![split]), Err(Invalid));
        for (x, y) in [(170, 42), (74, 82), (45, 42)] {
            assert_eq!(
                tile_result(vec![vec![word("智能", 40, 42), word("机器人", x, y)]]),
                Err(Invalid)
            );
        }
        assert_eq!(
            unique_tile(2, |i| if i == 0 {
                Ok(Caption::Exact)
            } else {
                Err(Unavailable)
            }),
            Err(Unavailable)
        );
    }

    #[test]
    fn reject_qualifiers_dialogs_chat_and_secret_context() {
        for label in [
            "管理",
            "详情",
            "授权",
            "创建",
            "添加",
            "聊天",
            "机器人管理",
            "发送",
            "二维码",
            "输入密码",
            "Bot-ID",
        ] {
            let card = vec![word(LABEL, 20, 18), word(label, 172, 18)];
            assert!(!matches!(tile_result(vec![card]), Ok(Some(_))));
        }
        for label in [
            "授权",
            "新建",
            "消息",
            "聊天",
            "密码",
            "发送",
            "机器人 ID",
            "配置",
            "创建智能机器人",
        ] {
            assert!(
                tile_result(vec![vec![word(LABEL, 40, 42)], vec![word(label, 40, 42)]]).is_err()
            );
        }
        for label in [
            "智能机器人管理",
            "智能*机器人",
            "智能机 器 人。",
            "智能机罱人",
        ] {
            assert!(!matches!(
                tile_result(vec![vec![word(label, 40, 42)]]),
                Ok(Some(_))
            ));
        }
    }

    // Draw only known test strings into an in-memory DIB. No screen or window DC.
    fn synthetic(text: &str, size: i32, dark: bool) -> Vec<u8> {
        use std::ptr::null_mut;
        use windows_sys::Win32::Graphics::Gdi::*;
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: 360,
                biHeight: -120,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut pixels = null_mut();
        let face: Vec<u16> = "Microsoft YaHei UI\0".encode_utf16().collect();
        let glyphs: Vec<u16> = text.encode_utf16().collect();
        let mut bgra = vec![if dark { 24 } else { 255 }; 360 * 120 * 4];
        // SAFETY: owned memory DC and top-down 32-bit DIB, flush before copying;
        // unselect objects before freeing them. No HWND or desktop pixels.
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            assert!(!dc.is_null());
            let dib = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut pixels, null_mut(), 0);
            assert!(!dib.is_null() && !pixels.is_null());
            let font = CreateFontW(
                -size,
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
            assert!(!font.is_null());
            let old_bitmap = SelectObject(dc, dib);
            let old_font = SelectObject(dc, font);
            let bytes = pixels.cast::<u8>();
            std::ptr::copy_nonoverlapping(bgra.as_ptr(), bytes, bgra.len());
            SetBkColor(dc, if dark { 0x181818 } else { 0xffffff });
            SetTextColor(dc, if dark { 0xffffff } else { 0 });
            let drawn = TextOutW(dc, 45, 32, glyphs.as_ptr(), glyphs.len() as i32);
            GdiFlush();
            std::ptr::copy_nonoverlapping(bytes, bgra.as_mut_ptr(), bgra.len());
            SelectObject(dc, old_font);
            SelectObject(dc, old_bitmap);
            DeleteObject(font);
            DeleteObject(dib);
            DeleteDC(dc);
            assert_ne!(drawn, 0);
        }
        bgra
    }

    #[test]
    fn incomplete_action_labels_veto_automatic_selection_only() {
        for marker in [
            "编辑", "修改", "编", "辑", "修", "改", "发", "送", "edit", "modify",
        ] {
            let words = vec![word(marker, 10, 20)];
            assert!(unsafe_context(&words, true));
            assert!(!sensitive(&words));
        }
    }

    #[test]
    #[ignore = "requires local Windows zh-Hans OCR and Microsoft YaHei UI"]
    fn offline_synthetic_tile_vetoes() {
        let cards = [[0, 0, 360, 120], [0, 120, 360, 120]];
        let target = synthetic(LABEL, 16, false);
        for risk in [
            "授权",
            "聊天",
            "管理",
            "创建",
            "编辑",
            "修改",
            "发送",
            "密码",
            "消息",
            "智能机器人管理",
            "创建智能机器人",
            "请输入",
            "机器人 ID",
        ] {
            for size in [14, 16, 22, 24] {
                for dark in [false, true] {
                    let mut bytes = target.clone();
                    bytes.extend(synthetic(risk, size, dark));
                    assert!(matches!(
                        recognize_bot_tiles(&bytes, 360, 240, &cards),
                        Err(Invalid | Ambiguous) | Ok(None)
                    ));
                }
            }
        }
    }

    #[test]
    #[ignore = "requires local Windows zh-Hans OCR and Microsoft YaHei UI"]
    fn offline_synthetic_tiles() {
        // Reversed input order; the unapproved gap contains a duplicate synthetic
        // caption. Only the two supplied cards may be passed to OCR.
        let cards = [[0, 240, 360, 120], [0, 0, 360, 120]];
        let run = |a: &str, b: &str| {
            let mut bytes = synthetic(a, 16, false);
            bytes.extend(synthetic(LABEL, 16, false));
            bytes.extend(synthetic(b, 24, true));
            recognize_bot_tiles(&bytes, 360, 360, &cards)
        };
        assert_eq!(run("日历", LABEL), Ok(Some(0)));
        assert_eq!(run(LABEL, "日历"), Ok(Some(1)));
        assert_eq!(run(LABEL, LABEL), Err(Ambiguous));
        for (a, b) in [
            ("智能", "机器人"),
            ("创建智能机器人", "日历"),
            ("日历", "智能机器人管理"),
        ] {
            assert!(!matches!(run(a, b), Ok(Some(_))));
        }
    }

    #[test]
    #[ignore = "requires local Windows zh-Hans OCR and Microsoft YaHei UI"]
    fn offline_synthetic_caption() {
        for (size, dark) in [(14, false), (16, false), (24, true), (32, false)] {
            let input = synthetic(LABEL, size, dark);
            let [x, y, w, h] = recognize_bot(&input, 360, 120)
                .expect("offline engine")
                .expect("unique match");
            use crate::guide::region::{Outcome, project};
            use dcc_cua_protocol::guide::RegionBounds;
            let area = RegionBounds {
                x: -810,
                y: 274,
                width: 360,
                height: 120,
            };
            assert_eq!(
                project(area, Ok(Some([x, y, w, h]))),
                Outcome::Hint(RegionBounds {
                    x: x - 810,
                    y: y + 274,
                    width: w,
                    height: h
                })
            );
            // Character ascenders and OCR padding can shift the top of the box.
            // The pointing position must remain inside the actual drawn caption.
            assert!((38..55).contains(&x) && (32..32 + size + 8).contains(&(y + h / 2)));
            assert!((x + w / 2 - (45 + size * 5 / 2)).abs() <= size / 2);
            assert!((size * 4..=size * 6).contains(&w) && h >= size / 2 && h <= size * 2);
        }
        for label in ["创建智能机器人", "智能机器人管理", "日历"] {
            let input = synthetic(label, 22, false);
            assert!(matches!(
                recognize_bot(&input, 360, 120),
                Ok(None) | Err(Invalid)
            ));
        }
        assert_eq!(recognize_bot(&vec![255; 360 * 120 * 4], 360, 120), Ok(None));
    }
}
