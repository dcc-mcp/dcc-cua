//! Deterministic, zero-desktop release microbenchmark for DCC-CUA hot paths.
//!
//! Measures per-kernel latency distributions (`p50_us`, `p95_us`, `mean_us`,
//! `min_us`, `max_us`) using nearest-rank percentiles and `std::hint::black_box`
//! so results are comparable across local developer workstations and CI runners
//! (Windows, Linux, macOS) without requiring a live GUI or GPU display session.

use std::hint::black_box;
use std::time::Instant;

use dcc_cua_interrupt::{broadcast_interrupt, set_soft_pause};
use dcc_cua_protocol::fast_path::{FastPathAppContext, resolve_fast_path};
use dcc_cua_protocol::frame_gate::{
    BusyRegionConfig, BusyRegionSuppressor, DEFAULT_LUMA_THRESHOLD, FrameGate, PixelRect,
    crop_bgra_region,
};
use dcc_cua_protocol::visual_servo::{bgra_rgb_digest, bgra_to_rgba};
use dcc_cua_showcase::{I420FrameConverter, Nv12ColorMatrix, Nv12FrameConverter};
use png::{BitDepth, ColorType, Compression, Encoder};
use serde_json::{Value, json};

const FRAME_W: u32 = 1920;
const FRAME_H: u32 = 1080;
const FRAME_STRIDE: usize = (FRAME_W as usize) * 4;
const SCALED_W: u32 = 1262;
const SCALED_H: u32 = 900;

struct BenchStats {
    name: &'static str,
    iterations: usize,
    p50_us: f64,
    p95_us: f64,
    mean_us: f64,
    min_us: f64,
    max_us: f64,
    input_bytes: usize,
    output_bytes: Option<usize>,
    throughput_mpx_per_sec: Option<f64>,
}

impl BenchStats {
    fn to_json(&self) -> Value {
        let mut obj = json!({
            "name": self.name,
            "iterations": self.iterations,
            "p50_us": round2(self.p50_us),
            "p95_us": round2(self.p95_us),
            "mean_us": round2(self.mean_us),
            "min_us": round2(self.min_us),
            "max_us": round2(self.max_us),
            "input_bytes": self.input_bytes,
        });
        if let Some(out) = self.output_bytes {
            obj["output_bytes"] = json!(out);
        }
        if let Some(mpx) = self.throughput_mpx_per_sec {
            obj["throughput_mpx_per_sec"] = json!(round2(mpx));
        }
        obj
    }
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

fn nearest_rank(sorted: &[f64], percentile: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let rank = ((percentile / 100.0) * sorted.len() as f64).ceil() as usize;
    sorted[rank.saturating_sub(1).min(sorted.len() - 1)]
}

fn measure<F, R>(
    name: &'static str,
    warmup: usize,
    iterations: usize,
    input_bytes: usize,
    pixels: Option<u64>,
    mut f: F,
) -> (BenchStats, R)
where
    F: FnMut() -> R,
{
    let mut last = None;
    for _ in 0..warmup {
        last = Some(black_box(f()));
    }
    let mut samples_us = Vec::with_capacity(iterations);
    for _ in 0..iterations {
        let start = Instant::now();
        let res = black_box(f());
        let elapsed = start.elapsed().as_secs_f64() * 1_000_000.0;
        samples_us.push(elapsed);
        last = Some(res);
    }
    samples_us.sort_by(f64::total_cmp);
    let p50 = nearest_rank(&samples_us, 50.0);
    let p95 = nearest_rank(&samples_us, 95.0);
    let mean = samples_us.iter().sum::<f64>() / samples_us.len() as f64;
    let min = *samples_us.first().unwrap_or(&0.0);
    let max = *samples_us.last().unwrap_or(&0.0);
    let throughput_mpx_per_sec = pixels.map(|px| if p50 > 0.0 { px as f64 / p50 } else { 0.0 });
    (
        BenchStats {
            name,
            iterations,
            p50_us: p50,
            p95_us: p95,
            mean_us: mean,
            min_us: min,
            max_us: max,
            input_bytes,
            output_bytes: None,
            throughput_mpx_per_sec,
        },
        last.expect("at least one iteration"),
    )
}

/// Deterministic synthetic 1920x1080 BGRA frame resembling a DCC viewport:
/// dark sidebar panels, subtle studio gradient, grid lines, and crisp UI chrome.
fn make_dcc_viewport_bgra(width: u32, height: u32) -> Vec<u8> {
    let w = width as usize;
    let h = height as usize;
    let mut bgra = vec![0u8; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            let idx = (y * w + x) * 4;
            let (b, g, r) = if y < 32 {
                // Top menu bar
                (38u8, 36u8, 34u8)
            } else if x > w - 340 {
                // Right outliner / properties dock with subtle row stripes
                let row = ((y / 24) & 1) as u8 * 8;
                (44 + row, 42 + row, 40 + row)
            } else if (x % 64 == 0 || y % 64 == 0) && y > 360 {
                // Viewport perspective grid lines
                (92, 92, 92)
            } else {
                // Smooth shaded 3D studio viewport + architectural silhouette block
                let dx = (x as i32 - (w as i32 / 2 - 120)).abs();
                let dy = (y as i32 - (h as i32 / 2)).abs();
                if dx < 280 && dy < 220 {
                    let shade = (110 + ((x * 90) / w) + ((y * 55) / h)).min(245) as u8;
                    (shade.saturating_sub(18), shade.saturating_sub(6), shade)
                } else {
                    let base = (48 + ((y * 42) / h)) as u8;
                    (base.saturating_add(6), base.saturating_add(2), base)
                }
            };
            bgra[idx] = b;
            bgra[idx + 1] = g;
            bgra[idx + 2] = r;
            bgra[idx + 3] = 255;
        }
    }
    bgra
}

fn paint_rect(buf: &mut [u8], width: u32, rect: PixelRect, color: [u8; 4]) {
    let w = width as usize;
    for y in rect.y..rect.bottom() {
        for x in rect.x..rect.right() {
            let idx = (y as usize * w + x as usize) * 4;
            buf[idx..idx + 4].copy_from_slice(&color);
        }
    }
}

/// Reference serial byte-by-byte FNV-1a RGB digest (baseline prior to 4-lane ILP).
fn scalar_fnv1a_rgb_digest(bgra: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for px in bgra.as_chunks::<4>().0 {
        hash ^= u64::from(px[2]);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
        hash ^= u64::from(px[1]);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
        hash ^= u64::from(px[0]);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

fn encode_fast_png_rgba(bgra: &[u8], width: u32, height: u32) -> Vec<u8> {
    let mut rgba = vec![0u8; bgra.len()];
    bgra_to_rgba(bgra, &mut rgba);
    let mut output = Vec::with_capacity(bgra.len() / 8);
    let mut encoder = Encoder::new(&mut output, width, height);
    encoder.set_color(ColorType::Rgba);
    encoder.set_depth(BitDepth::Eight);
    encoder.set_compression(Compression::Fast);
    let mut writer = encoder.write_header().expect("png header");
    writer.write_image_data(&rgba).expect("png rgba data");
    drop(writer);
    output
}

fn encode_fast_png_rgb(bgra: &[u8], width: u32, height: u32) -> Vec<u8> {
    let mut rgb = Vec::with_capacity((width as usize) * (height as usize) * 3);
    for px in bgra.as_chunks::<4>().0 {
        rgb.push(px[2]);
        rgb.push(px[1]);
        rgb.push(px[0]);
    }
    let mut output = Vec::with_capacity(bgra.len() / 10);
    let mut encoder = Encoder::new(&mut output, width, height);
    encoder.set_color(ColorType::Rgb);
    encoder.set_depth(BitDepth::Eight);
    encoder.set_compression(Compression::Fast);
    let mut writer = encoder.write_header().expect("png header");
    writer.write_image_data(&rgb).expect("png rgb data");
    drop(writer);
    output
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let quick = args.iter().any(|arg| arg == "--quick");
    let scale = if quick { 4usize } else { 1usize };

    let bgra = make_dcc_viewport_bgra(FRAME_W, FRAME_H);
    let mut bgra_edited = bgra.clone();
    let edit_rect = PixelRect::new(780, 420, 80, 30);
    paint_rect(&mut bgra_edited, FRAME_W, edit_rect, [240, 220, 90, 255]);
    let frame_pixels = u64::from(FRAME_W) * u64::from(FRAME_H);

    let mut results: Vec<Value> = Vec::new();

    // 1. 4-pixel u128 BGRA -> RGBA channel swap
    let mut rgba_scratch = vec![0u8; bgra.len()];
    let (bgra_swap_stats, _) = measure(
        "bgra_to_rgba_1080p",
        5,
        (100 / scale).max(10),
        bgra.len(),
        Some(frame_pixels),
        || {
            bgra_to_rgba(black_box(&bgra), &mut rgba_scratch);
            rgba_scratch[0]
        },
    );
    results.push(bgra_swap_stats.to_json());

    // 2. 4-lane unrolled RGB digest vs serial FNV-1a baseline
    let (digest_4lane_stats, _) = measure(
        "rgb_digest_4lane_1080p",
        5,
        (100 / scale).max(10),
        bgra.len(),
        Some(frame_pixels),
        || bgra_rgb_digest(black_box(&bgra)),
    );
    let (digest_scalar_stats, _) = measure(
        "rgb_digest_scalar_baseline_1080p",
        5,
        (100 / scale).max(10),
        bgra.len(),
        Some(frame_pixels),
        || scalar_fnv1a_rgb_digest(black_box(&bgra)),
    );
    results.push(digest_4lane_stats.to_json());
    results.push(digest_scalar_stats.to_json());

    // 3. Dense 256x160 luma FrameGate (changed edit + unchanged skip)
    let mut gate_changed = FrameGate::new(DEFAULT_LUMA_THRESHOLD);
    let mut toggle = false;
    let (frame_gate_changed_stats, _) = measure(
        "frame_gate_changed_1080p",
        10,
        (200 / scale).max(20),
        bgra.len(),
        Some(frame_pixels),
        || {
            toggle = !toggle;
            let frame = if toggle { &bgra } else { &bgra_edited };
            gate_changed.feed_bgra(black_box(frame), FRAME_W, FRAME_H, FRAME_STRIDE)
        },
    );
    results.push(frame_gate_changed_stats.to_json());

    let mut gate_same = FrameGate::new(DEFAULT_LUMA_THRESHOLD);
    let _ = gate_same.feed_bgra(&bgra, FRAME_W, FRAME_H, FRAME_STRIDE);
    let (frame_gate_unchanged_stats, _) = measure(
        "frame_gate_unchanged_1080p",
        10,
        (200 / scale).max(20),
        bgra.len(),
        Some(frame_pixels),
        || gate_same.feed_bgra(black_box(&bgra), FRAME_W, FRAME_H, FRAME_STRIDE),
    );
    results.push(frame_gate_unchanged_stats.to_json());

    // 4. BusyRegionSuppressor steady-state evaluation
    let mut suppressor =
        BusyRegionSuppressor::new(DEFAULT_LUMA_THRESHOLD, BusyRegionConfig::default());
    let mut spinner_a = bgra.clone();
    let mut spinner_b = bgra.clone();
    let spinner_rect = PixelRect::new(1650, 1020, 140, 40);
    paint_rect(&mut spinner_a, FRAME_W, spinner_rect, [190, 190, 190, 255]);
    paint_rect(&mut spinner_b, FRAME_W, spinner_rect, [70, 70, 70, 255]);
    let _ = suppressor.evaluate(&bgra, FRAME_W, FRAME_H, FRAME_STRIDE, 0, false);
    let _ = suppressor.evaluate(&spinner_a, FRAME_W, FRAME_H, FRAME_STRIDE, 100, false);
    let mut tick_ms = 200u64;
    let mut flip = false;
    let (busy_stats, _) = measure(
        "busy_region_suppressor_1080p",
        10,
        (160 / scale).max(20),
        bgra.len(),
        Some(frame_pixels),
        || {
            flip = !flip;
            tick_ms = tick_ms.wrapping_add(16);
            let frame = if flip { &spinner_b } else { &spinner_a };
            suppressor.evaluate(
                black_box(frame),
                FRAME_W,
                FRAME_H,
                FRAME_STRIDE,
                tick_ms,
                false,
            )
        },
    );
    results.push(busy_stats.to_json());

    // 5. Dirty-region padded crop (320x240 from 1920x1080)
    let crop_target = PixelRect::new(720, 360, 256, 176);
    let (crop_stats, cropped_pair) = measure(
        "crop_bgra_region_320x240_from_1080p",
        10,
        (200 / scale).max(20),
        320 * 240 * 4,
        Some(320 * 240),
        || {
            crop_bgra_region(
                black_box(&bgra_edited),
                FRAME_W,
                FRAME_H,
                FRAME_STRIDE,
                crop_target,
                32,
            )
            .expect("valid crop")
        },
    );
    let (cropped_bgra, cropped_rect) = cropped_pair;
    results.push(crop_stats.to_json());

    // 6. Zero-model deterministic local fast-path resolution
    let (fast_hit_stats, _) = measure(
        "fast_path_resolve_hit",
        200,
        (5000 / scale).max(200),
        16,
        None,
        || resolve_fast_path(black_box("线框模式"), FastPathAppContext::Blender),
    );
    let (fast_miss_stats, _) = measure(
        "fast_path_resolve_reject_multistep",
        200,
        (5000 / scale).max(200),
        38,
        None,
        || {
            resolve_fast_path(
                black_box("scroll down and delete selected"),
                FastPathAppContext::Blender,
            )
        },
    );
    results.push(fast_hit_stats.to_json());
    results.push(fast_miss_stats.to_json());

    // 7. NV12 converter (1:1 1080p + scaled 1262x900)
    let mut nv12_1080 =
        Nv12FrameConverter::new(FRAME_W, FRAME_H, Nv12ColorMatrix::Bt709).expect("nv12 1080");
    let (mut nv12_1080_stats, nv12_1080_len) = measure(
        "nv12_convert_1080p_bt709",
        5,
        (60 / scale).max(10),
        bgra.len(),
        Some(frame_pixels),
        || {
            nv12_1080
                .convert(black_box(&bgra), (FRAME_W, FRAME_H))
                .expect("nv12 convert")
                .raw
                .len()
        },
    );
    nv12_1080_stats.output_bytes = Some(nv12_1080_len);
    results.push(nv12_1080_stats.to_json());

    let mut nv12_scaled =
        Nv12FrameConverter::new(SCALED_W, SCALED_H, Nv12ColorMatrix::Bt709).expect("nv12 scaled");
    let (mut nv12_scaled_stats, nv12_scaled_len) = measure(
        "nv12_convert_scaled_1262x900_bt709",
        5,
        (60 / scale).max(10),
        bgra.len(),
        Some(u64::from(SCALED_W) * u64::from(SCALED_H)),
        || {
            nv12_scaled
                .convert(black_box(&bgra), (FRAME_W, FRAME_H))
                .expect("nv12 scaled convert")
                .raw
                .len()
        },
    );
    nv12_scaled_stats.output_bytes = Some(nv12_scaled_len);
    results.push(nv12_scaled_stats.to_json());

    // 8. Parallel I420 converter (1:1 1080p + scaled 1262x900)
    let mut i420_1080 = I420FrameConverter::new(FRAME_W, FRAME_H).expect("i420 1080");
    let (mut i420_1080_stats, i420_1080_len) = measure(
        "i420_convert_parallel_1080p",
        5,
        (60 / scale).max(10),
        bgra.len(),
        Some(frame_pixels),
        || {
            i420_1080
                .convert(black_box(&bgra), (FRAME_W, FRAME_H))
                .expect("i420 convert")
        },
    );
    i420_1080_stats.output_bytes = Some(i420_1080_len);
    results.push(i420_1080_stats.to_json());

    let mut i420_scaled = I420FrameConverter::new(SCALED_W, SCALED_H).expect("i420 scaled");
    let (mut i420_scaled_stats, i420_scaled_len) = measure(
        "i420_convert_parallel_scaled_1262x900",
        5,
        (60 / scale).max(10),
        bgra.len(),
        Some(u64::from(SCALED_W) * u64::from(SCALED_H)),
        || {
            i420_scaled
                .convert(black_box(&bgra), (FRAME_W, FRAME_H))
                .expect("i420 scaled convert")
        },
    );
    i420_scaled_stats.output_bytes = Some(i420_scaled_len);
    results.push(i420_scaled_stats.to_json());

    // 9. PNG Fast RGBA vs PNG Fast RGB (alpha-stripped)
    let (mut png_rgba_stats, png_rgba_bytes) = measure(
        "png_encode_fast_rgba_1080p",
        3,
        (25 / scale).max(6),
        bgra.len(),
        Some(frame_pixels),
        || encode_fast_png_rgba(black_box(&bgra), FRAME_W, FRAME_H),
    );
    png_rgba_stats.output_bytes = Some(png_rgba_bytes.len());
    results.push(png_rgba_stats.to_json());

    let (mut png_rgb_stats, png_rgb_bytes) = measure(
        "png_encode_fast_rgb_1080p",
        3,
        (25 / scale).max(6),
        bgra.len(),
        Some(frame_pixels),
        || encode_fast_png_rgb(black_box(&bgra), FRAME_W, FRAME_H),
    );
    png_rgb_stats.output_bytes = Some(png_rgb_bytes.len());
    results.push(png_rgb_stats.to_json());

    // 10. Cooperative interrupt + soft pause atomics
    let mut paused = false;
    let (interrupt_stats, _) = measure(
        "interrupt_broadcast_and_soft_pause",
        100,
        (2000 / scale).max(200),
        0,
        None,
        || {
            paused = !paused;
            let generation = broadcast_interrupt();
            let sp = set_soft_pause(paused);
            generation ^ sp
        },
    );
    let _ = set_soft_pause(false);
    results.push(interrupt_stats.to_json());

    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut comparisons = json!({
        "rgb_digest_4lane_vs_scalar_p50_speedup": round2(
            digest_scalar_stats.p50_us / digest_4lane_stats.p50_us.max(0.001)
        ),
        "png_rgb_vs_rgba_size_ratio": round2(
            png_rgb_bytes.len() as f64 / png_rgba_bytes.len().max(1) as f64
        ),
        "i420_1080p_vs_nv12_1080p_p50_ratio": round2(
            nv12_1080_stats.p50_us / i420_1080_stats.p50_us.max(0.001)
        ),
    });

    // 11. Windows-native WIC JPEG (full 1080p + FrameGate dirty crop) and host probes
    #[cfg(windows)]
    let platform_probes = {
        use dcc_cua_platform_windows::hardware_encoders::enumerate_hardware_encoders;
        use dcc_cua_platform_windows::virtual_desktop::probe_virtual_session_capabilities;
        use dcc_cua_platform_windows::wic_jpeg::{
            DEFAULT_WIC_JPEG_QUALITY, encode_bgra_to_wic_jpeg,
        };

        let (mut wic_full_stats, wic_full_bytes) = measure(
            "wic_jpeg_encode_1080p_q75",
            3,
            (30 / scale).max(8),
            bgra.len(),
            Some(frame_pixels),
            || {
                encode_bgra_to_wic_jpeg(
                    black_box(&bgra),
                    FRAME_W,
                    FRAME_H,
                    FRAME_STRIDE,
                    DEFAULT_WIC_JPEG_QUALITY,
                )
                .expect("wic jpeg 1080p")
            },
        );
        wic_full_stats.output_bytes = Some(wic_full_bytes.len());
        results.push(wic_full_stats.to_json());

        let crop_stride = (cropped_rect.width as usize) * 4;
        let crop_pixels = u64::from(cropped_rect.width) * u64::from(cropped_rect.height);
        let (mut wic_crop_stats, wic_crop_bytes) = measure(
            "wic_jpeg_encode_dirty_crop_320x240_q75",
            5,
            (60 / scale).max(12),
            cropped_bgra.len(),
            Some(crop_pixels),
            || {
                encode_bgra_to_wic_jpeg(
                    black_box(&cropped_bgra),
                    cropped_rect.width,
                    cropped_rect.height,
                    crop_stride,
                    DEFAULT_WIC_JPEG_QUALITY,
                )
                .expect("wic jpeg crop")
            },
        );
        wic_crop_stats.output_bytes = Some(wic_crop_bytes.len());
        results.push(wic_crop_stats.to_json());

        comparisons["wic_jpeg_vs_png_rgba_p50_speedup"] = json!(round2(
            png_rgba_stats.p50_us / wic_full_stats.p50_us.max(0.001)
        ));
        comparisons["wic_jpeg_vs_png_rgba_size_reduction_ratio"] = json!(round2(
            png_rgba_bytes.len() as f64 / wic_full_bytes.len().max(1) as f64
        ));
        comparisons["wic_jpeg_dirty_crop_vs_full_png_rgba_p50_speedup"] = json!(round2(
            png_rgba_stats.p50_us / wic_crop_stats.p50_us.max(0.001)
        ));
        comparisons["wic_jpeg_dirty_crop_vs_full_png_rgba_size_reduction_ratio"] = json!(round2(
            png_rgba_bytes.len() as f64 / wic_crop_bytes.len().max(1) as f64
        ));

        let encoders = enumerate_hardware_encoders();
        let virtual_session = probe_virtual_session_capabilities();
        json!({
            "hardware_encoders": encoders,
            "virtual_session": virtual_session,
        })
    };

    #[cfg(not(windows))]
    let platform_probes = {
        let _ = (&cropped_bgra, cropped_rect);
        json!({})
    };

    let report = json!({
        "schema": "dcc-cua.microbench.v1",
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "cpu_threads": std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get),
        "frame_dimensions": [FRAME_W, FRAME_H],
        "scaled_dimensions": [SCALED_W, SCALED_H],
        "quick_mode": quick,
        "benchmarks": results,
        "comparisons": comparisons,
        "platform_probes": platform_probes,
    });
    println!(
        "{}",
        serde_json::to_string_pretty(&report).expect("serialize microbench report")
    );
}
