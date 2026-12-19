# DCC-CUA Performance Benchmark Results & CI Feasibility

This directory stores reproducible, schema-versioned benchmark evidence collected on `dcc-cua` (`v1.33.0`) following [`docs/design/latency-benchmark.md`](../../docs/design/latency-benchmark.md). Protocol, Rust hot-path microbenchmarks, shared-memory handoff, and live GPU/WGC Blender workloads are kept strictly separated so no single component is conflated with end-to-end throughput.

## Testbed & Provenance

| Field | Value |
| --- | --- |
| **CPU** | AMD Ryzen 9 9950X 16-Core Processor (16C / 32T) |
| **RAM** | 189.7 GiB |
| **GPU** | NVIDIA GeForce RTX 5080 (+ AMD Radeon Graphics iGPU) |
| **OS** | Windows 11 Pro Build 26100 (`x86_64`) |
| **Rust Toolchain** | `1.95.0` (`--release --locked`) |
| **Blender (Live Takes)** | Blender `5.1.1` (pure DCC-CUA — zero `bpy` / zero `dcc-mcp-blender`) |
| **Baseline (`origin/main`)** | `59805376` (`dcc-cua 1.33.0`, SHA-256 `b204fd2fb3e9...5037e12`) |
| **Candidate (Optimized Branch)** | `sketchup_architecture_analysis_dccca` (`dcc-cua 1.33.0`, SHA-256 `801274b405b7...310567f`) |

---

## 1. MCP Protocol Latency A/B (`scripts/cua_latency.py protocol`)

Raw artifact: [`windows-x86_64-rtx5080-protocol-ab.json`](windows-x86_64-rtx5080-protocol-ab.json).
Uncontended sequential runs (`100` cold process trials x `10` warm pings each = `100` cold samples + `1,000` warm samples per build; `0` errors, `0` timeouts, `tail_sample_warning = false`).

| Phase / Stage | Baseline p50 (ms) | Candidate p50 (ms) | Delta p50 | Baseline p95 (ms) | Candidate p95 (ms) | Delta p95 | Success |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `cold/startup` | 631.19 | **591.42** | **-6.30%** | 869.45 | 913.00 | +5.01% | 100/100 |
| `warm/end_to_end` (`ping`) | 10.87 | **7.38** | **-32.08%** (`1.47x`) | 27.32 | **19.65** | **-28.07%** | 1000/1000 |
| `cold/cleanup` | 106.52 | 134.44 | +26.22% | 239.35 | 246.94 | +3.17% | 100/100 |

---

## 2. Core Rust Hot-Path Microbenchmarks (`perf_bench`)

Raw artifact: [`windows-x86_64-rtx5080-suite.json`](windows-x86_64-rtx5080-suite.json).
Deterministic release-mode (`1920x1080` synthetic DCC viewport BGRA = `8.29 MB` input; nearest-rank percentiles with `std::hint::black_box`).

| Kernel | Iters | p50 (us) | p95 (us) | Mean (us) | Output Size | Throughput | Key Takeaway |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| `bgra_to_rgba_1080p` | 100 | **650.40** | 1390.70 | 791.09 | - | 3,188 MPx/s | 4-pixel `u128` swap |
| `rgb_digest_4lane_1080p` | 100 | **865.90** | 3243.10 | 1264.36 | - | 2,395 MPx/s | **6.08x** faster vs scalar FNV-1a |
| `rgb_digest_scalar_baseline_1080p` | 100 | 5262.50 | 7339.30 | 5652.80 | - | 394 MPx/s | Pre-optimization serial baseline |
| `frame_gate_unchanged_1080p` | 200 | **75.20** | 103.30 | 79.41 | - | 27,574 MPx/s | 0.075 ms zero-encode skip |
| `frame_gate_changed_1080p` | 200 | **86.80** | 162.70 | 94.05 | - | 23,889 MPx/s | 256x160 dense luma dirty rect |
| `busy_region_suppressor_1080p` | 160 | **59.80** | 139.80 | 73.24 | - | 34,676 MPx/s | Suppresses spinner/clock noise |
| `crop_bgra_region_320x240_from_1080p` | 200 | **3.70** | 4.10 | 3.70 | - | 20,757 MPx/s | Sub-4 us padded ROI extraction |
| `fast_path_resolve_hit` | 5000 | **0.60** | 1.00 | 0.61 | - | - | Zero-screenshot / zero-VLM routing |
| `fast_path_resolve_reject_multistep` | 5000 | **0.30** | 0.40 | 0.31 | - | - | Fail-closed multi-step guard |
| `i420_convert_parallel_1080p` | 60 | **882.80** | 1149.00 | 917.26 | 2.97 MiB | 2,349 MPx/s | 4-thread scoped 1:1 I420 (**3.20x** vs 1T NV12) |
| `nv12_convert_1080p_bt709` | 60 | **2827.70** | 3770.70 | 2976.71 | 2.97 MiB | 733 MPx/s | Single-pass HW encoder NV12 input |
| `nv12_convert_scaled_1262x900_bt709` | 60 | **1415.60** | 2124.50 | 1551.66 | 1.62 MiB | 802 MPx/s | Scaled showcase NV12 |
| `i420_convert_parallel_scaled_1262x900` | 60 | **1567.20** | 2985.90 | 1755.26 | 1.62 MiB | 725 MPx/s | Parallel scaled OpenH264 I420 |
| `png_encode_fast_rgba_1080p` | 25 | 5987.90 | 7862.40 | 6028.88 | 215.0 KiB | 346 MPx/s | Production fast-deflate RGBA PNG |
| `png_encode_fast_rgb_1080p` | 25 | 8983.40 | 12802.80 | 9447.17 | 204.0 KiB | 231 MPx/s | Alpha-stripped RGB PNG (`0.95x` bytes) |
| `wic_jpeg_encode_1080p_q75` (Windows) | 30 | **4194.10** | 7257.20 | 4634.81 | **64.6 KiB** | 494 MPx/s | **1.43x** faster & **3.33x** smaller vs PNG |
| `wic_jpeg_encode_dirty_crop_320x240_q75` (Windows) | 60 | **124.50** | 204.20 | 139.75 | **5.1 KiB** | 617 MPx/s | **48.10x** faster & **41.94x** smaller vs full PNG |
| `interrupt_broadcast_and_soft_pause` | 2000 | **0.00** | 0.10 | 0.05 | - | - | Lock-free cooperative stop atomics |

> **Benchmark-Driven Discovery**: Initial profiling of `wic_jpeg` exposed `~22 ms` per-call COM overhead from loading/unloading `ole32.dll` and recreating `IWICImagingFactory` on every call (`23.14 ms` for a `320x240` crop, `29.37 ms` for `1080p`). Caching `Ole32` process-wide (`OnceLock`) plus a thread-local `IWICImagingFactory` and reusable BGR24 scratch buffer cut `320x240` crop encode from `23.14 ms` to **`0.125 ms`** (**`185x` faster**) and `1080p` encode from `29.37 ms` to **`4.19 ms`** (**`7.0x` faster**).

**Windows Platform Probes (captured live in `perf_bench`)**:
- Hardware Media Foundation NV12 encoders discovered (`4` total): `NVIDIA H.264 Encoder MFT` (preferred H.264), `NVIDIA HEVC Encoder MFT` (preferred HEVC), `AMDh264Encoder`, `AMDh265Encoder`.
- Virtual session host probe: `win32_create_desktop_supported = true`, `rdp_client_available = true`, `current_session_id = 12`.

---

## 3. Shared-Memory Frame Handoff (`shm_bench`)

Raw artifact: [`windows-x86_64-rtx5080-suite.json`](windows-x86_64-rtx5080-suite.json).
Compares legacy per-frame OS segment creation/teardown (`SharedImage`) against the Skydive-inspired persistent triple-slot ring mailbox (`SharedFrameMailbox`).

| Payload | Legacy `SharedImage` p50 (us) | `SharedFrameMailbox` p50 (us) | Speedup (p50) | Mailbox p95 (us) |
| --- | ---: | ---: | ---: | ---: |
| `256 KiB` (typical JPEG/PNG observation) | 296.00 | **8.10** | **36.54x** | 15.40 |
| `2.00 MiB` (high-DPI PNG / tile) | 2330.40 | **512.00** | **4.55x** | 902.90 |

---

## 4. Real GPU WGC Capture & Pure-CUA Blender 5.1.1 Modeling Evidence

Raw artifact: [`windows-x86_64-rtx5080-wgc-blender.json`](windows-x86_64-rtx5080-wgc-blender.json) (extracted via `scripts/measure_wgc_input.py` with SHA-256 sidecar verification).

| Take | Encoded Res / Target FPS | Frames | Duration (s) | Clock Err (ms) | Admission p95 (us) | Mux p95 (us) | Actions | Modeling Outcome |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| `v1_baseline_153_cubes` | `854x900 @ 30` | 2,314 | 96.50 | 2 | 3 | 250 | 497 | 153 cubes in `87.81 s` |
| `v2_speed_opt_512_objs` | `1262x900 @ 10` | 137 | 17.94 | 1 | 3 | 250 | 466 | 512 objects in **`14.74 s`** (**`5.96x` speedup**, `201–231.7 keys/s`) |
| `v3_artisan_curved_126_objs` | `1262x900 @ 10` | 568 | 116.84 | 2 | 7 | 500 | 933 | 126 beveled curved Edit-Mode meshes (`157,330` verts / `311,964` tris, `0` errors) |
| `v3_360_orbit_verify` | `1262x900 @ 10` | 53 | 13.63 | 1 | 5 | 500 | 9 | 360-deg orbit + wireframe/topology check |

Local disposable pointer CI check (`scripts/test_blender_workflows.py --pointer-sequence`): **`success = true`**, `start_task = 82 ms`, `workflow_wall_ms = 18,054 ms`, `3` native full-PNG captures = `966,524` base64 bytes (`~322 KB/image`).

---

## 5. CI Execution Feasibility Matrix

Can this benchmark suite run in GitHub Actions CI? **Yes — split into three explicit tiers** matching runner capabilities and isolation guarantees:

| Tier | Benchmark Scope | Runs on GitHub-Hosted CI? | Workflow / Runner | Notes & Limits |
| --- | --- | --- | --- | --- |
| **Tier 1: Headless Core & Protocol** | `cua_latency.py protocol`, `perf_bench`, `shm_bench`, `bazaar-adaptive-encounter` policy/metrics gates | **Yes (100% deterministic, zero desktop)** | [`.github/workflows/perf-benchmarks.yml`](../../.github/workflows/perf-benchmarks.yml) (`ubuntu-latest`, `windows-latest`, `macos-15`) | Runs on every relevant PR/push and `workflow_dispatch`; uploads JSON + renders tables directly in `$GITHUB_STEP_SUMMARY`. Note: hosted VMs have higher variance than bare-metal workstations, so track relative ratios (`4-lane vs scalar`, `mailbox vs legacy`, `WIC JPEG vs PNG`) alongside absolute `p50/p95`. |
| **Tier 2: Disposable Blender GUI Workflows** | `test_blender_workflows.py` (`model`, `rig`, `pointer-sequence`, `checkpoint-resume`, `structured_only` projection) | **Yes (already active in CI)** | [`.github/workflows/blender-workflows.yml`](../../.github/workflows/blender-workflows.yml) (`windows-latest` + Mesa `llvmpipe`, `ubuntu-latest` + `Xvfb/Openbox`, `macos-15`) | Verifies functional correctness, exact-window guards, and response-projection byte/token budgets across all 3 OSes. Uses software OpenGL (`llvmpipe`) on Windows/Linux, so wall-clock timings reflect CPU software rendering rather than real GPU speed. |
| **Tier 3: Real GPU WGC & Lock-Screen Virtual Sessions** | `measure_wgc_input.py` hardware WGC delivery, NVENC/AMF hardware encoding, RTX 5080 high-density modeling (`200+ keys/s`) | **No on hosted runners (requires self-hosted GPU runner)** | Dedicated Windows/macOS self-hosted runner with interactive desktop & GPU | GitHub-hosted Windows runners lack physical GPUs/NVENC and run headless/software-composited sessions. Run Tier 3 on bare-metal GPU hosts and archive verified JSON summaries here. |

## Reproducing Locally

```powershell
vx cargo build --release --locked -p dcc-cua-cli
vx cargo build --release --locked -p dcc-cua-core --example perf_bench
vx cargo build --release --locked -p dcc-cua-shm --example shm_bench

vx uv run --no-project python -B scripts/run_perf_benchmarks.py `
  --binary target/release/dcc-cua.exe `
  --perf-bench target/release/examples/perf_bench.exe `
  --shm-bench target/release/examples/shm_bench.exe `
  --trials 100 --warm-samples 10 `
  --output benchmarks/results/local-suite.json `
  --markdown-output benchmarks/results/local-suite.md
```
