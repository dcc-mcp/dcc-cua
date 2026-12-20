//! Deterministic cross-platform shared-memory handoff benchmark.
//!
//! Compares legacy per-frame OS shared-memory allocation (`SharedImage`) against
//! the Skydive-inspired persistent triple-slot ring mailbox (`SharedFrameMailbox`)
//! across 256 KiB and 2 MiB observation payloads without requiring desktop access.

use std::hint::black_box;
use std::time::Instant;

use dcc_cua_shm::{SharedFrameMailbox, SharedFrameMailboxReader, SharedImage, SharedImageReader};

struct Stats {
    name: &'static str,
    iterations: usize,
    payload_bytes: usize,
    p50_us: f64,
    p95_us: f64,
    mean_us: f64,
    min_us: f64,
    max_us: f64,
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
    payload_bytes: usize,
    mut f: F,
) -> Stats
where
    F: FnMut() -> R,
{
    for _ in 0..warmup {
        let _ = black_box(f());
    }
    let mut samples = Vec::with_capacity(iterations);
    for _ in 0..iterations {
        let start = Instant::now();
        let _ = black_box(f());
        samples.push(start.elapsed().as_secs_f64() * 1_000_000.0);
    }
    samples.sort_by(f64::total_cmp);
    let p50 = nearest_rank(&samples, 50.0);
    let p95 = nearest_rank(&samples, 95.0);
    let mean = samples.iter().sum::<f64>() / samples.len() as f64;
    Stats {
        name,
        iterations,
        payload_bytes,
        p50_us: p50,
        p95_us: p95,
        mean_us: mean,
        min_us: *samples.first().unwrap_or(&0.0),
        max_us: *samples.last().unwrap_or(&0.0),
    }
}

fn bench_size(payload_bytes: usize, legacy_iters: usize, mailbox_iters: usize) -> (Stats, Stats) {
    let payload: Vec<u8> = (0..payload_bytes)
        .map(|i| ((i * 31 + 17) & 0xff) as u8)
        .collect();

    let legacy_name = if payload_bytes <= 256 * 1024 {
        "shared_image_legacy_256kib"
    } else {
        "shared_image_legacy_2mib"
    };
    let mailbox_name = if payload_bytes <= 256 * 1024 {
        "shared_mailbox_ring_256kib"
    } else {
        "shared_mailbox_ring_2mib"
    };

    let legacy = measure(legacy_name, 5, legacy_iters, payload_bytes, || {
        let image = SharedImage::from_bytes(black_box(&payload), "image/jpeg")
            .expect("create shared image");
        let reader = SharedImageReader::open(image.descriptor().clone()).expect("open reader");
        let data = reader.read().expect("read shared image");
        data.len()
    });

    let mut mailbox = SharedFrameMailbox::create(payload_bytes).expect("create mailbox");
    let reader =
        SharedFrameMailboxReader::open(mailbox.descriptor().clone()).expect("open mailbox reader");
    let mut last_seq = 0u64;
    let mut ts = 1u64;
    let ring = measure(mailbox_name, 10, mailbox_iters, payload_bytes, || {
        ts = ts.wrapping_add(16_666_667);
        let seq = mailbox
            .publish(black_box(&payload), 1920, 1080, ts)
            .expect("publish frame");
        let frame = reader
            .poll_latest(last_seq)
            .expect("poll mailbox")
            .expect("newer frame available");
        last_seq = seq;
        frame.data.len()
    });

    (legacy, ring)
}

fn format_stats(s: &Stats) -> String {
    format!(
        "    {{\n      \"name\": \"{}\",\n      \"iterations\": {},\n      \"payload_bytes\": {},\n      \"p50_us\": {:.2},\n      \"p95_us\": {:.2},\n      \"mean_us\": {:.2},\n      \"min_us\": {:.2},\n      \"max_us\": {:.2}\n    }}",
        s.name,
        s.iterations,
        s.payload_bytes,
        round2(s.p50_us),
        round2(s.p95_us),
        round2(s.mean_us),
        round2(s.min_us),
        round2(s.max_us),
    )
}

fn main() {
    let quick = std::env::args().any(|arg| arg == "--quick");
    let scale = if quick { 4usize } else { 1usize };

    let (legacy_256k, ring_256k) =
        bench_size(256 * 1024, (100 / scale).max(15), (200 / scale).max(30));
    let (legacy_2m, ring_2m) =
        bench_size(2 * 1024 * 1024, (60 / scale).max(10), (120 / scale).max(20));

    let speedup_256k = round2(legacy_256k.p50_us / ring_256k.p50_us.max(0.001));
    let speedup_2m = round2(legacy_2m.p50_us / ring_2m.p50_us.max(0.001));

    println!(
        "{{\n  \"schema\": \"dcc-cua.shm_bench.v1\",\n  \"os\": \"{}\",\n  \"arch\": \"{}\",\n  \"quick_mode\": {},\n  \"benchmarks\": [\n{},\n{},\n{},\n{}\n  ],\n  \"comparisons\": {{\n    \"mailbox_vs_legacy_256kib_p50_speedup\": {:.2},\n    \"mailbox_vs_legacy_2mib_p50_speedup\": {:.2}\n  }}\n}}",
        std::env::consts::OS,
        std::env::consts::ARCH,
        quick,
        format_stats(&legacy_256k),
        format_stats(&ring_256k),
        format_stats(&legacy_2m),
        format_stats(&ring_2m),
        speedup_256k,
        speedup_2m,
    );
}
