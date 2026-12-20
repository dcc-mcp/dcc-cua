use rstest::rstest;

use super::*;

#[rstest]
fn wic_encodes_1920x1080_bgra_into_compact_valid_jpeg() {
    let (w, h) = (1920u32, 1080u32);
    let mut bgra = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let i = ((y * w + x) * 4) as usize;
            bgra[i] = ((x * 255) / w) as u8;
            bgra[i + 1] = ((y * 255) / h) as u8;
            bgra[i + 2] = (((x + y) * 127) / (w + h)) as u8;
            bgra[i + 3] = 255;
        }
    }
    let started = std::time::Instant::now();
    let jpeg = encode_bgra_to_wic_jpeg(&bgra, w, h, (w * 4) as usize, 0.75)
        .expect("WIC JPEG encode should succeed on Windows");
    let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
    assert!(jpeg.starts_with(&[0xFF, 0xD8]), "missing JPEG SOI");
    assert!(jpeg.ends_with(&[0xFF, 0xD9]), "missing JPEG EOI");
    // Smooth 1920x1080 frame compresses from 8.29 MB raw BGRA to well under 150 KB.
    assert!(
        jpeg.len() < 200_000,
        "unexpectedly large JPEG: {} bytes (elapsed {:.2} ms)",
        jpeg.len(),
        elapsed_ms
    );
}

#[rstest]
fn quality_parameter_controls_output_size() {
    let (w, h) = (640u32, 360u32);
    let mut bgra = vec![0u8; (w * h * 4) as usize];
    // Textured checker + gradient pattern so quality differences clearly show up.
    for y in 0..h {
        for x in 0..w {
            let i = ((y * w + x) * 4) as usize;
            let hi = (((x / 4) ^ (y / 4)) & 1) as u8 * 180;
            bgra[i] = hi.wrapping_add((x & 0x3F) as u8);
            bgra[i + 1] = hi.wrapping_add((y & 0x3F) as u8);
            bgra[i + 2] = 255u8.saturating_sub(hi);
            bgra[i + 3] = 255;
        }
    }
    let low = encode_bgra_to_wic_jpeg(&bgra, w, h, (w * 4) as usize, 0.35).unwrap();
    let high = encode_bgra_to_wic_jpeg(&bgra, w, h, (w * 4) as usize, 0.95).unwrap();
    assert!(
        low.len() < high.len(),
        "expected q=0.35 ({}) < q=0.95 ({})",
        low.len(),
        high.len()
    );
}
