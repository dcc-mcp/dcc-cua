"""Unit tests for the CI-safe DCC-CUA performance benchmark suite runner."""

from __future__ import annotations

import unittest

from scripts.run_perf_benchmarks import render_markdown


class PerfBenchmarkRunnerTests(unittest.TestCase):
    def test_render_markdown_formats_all_three_tiers_cleanly(self):
        report = {
            "schema": "dcc-cua.perf_benchmark_suite.v1",
            "generated_at_utc": "2026-12-19T00:00:00Z",
            "environment": {
                "os": "win32",
                "arch": "AMD64",
                "cpu_count": 32,
                "git_revision": "a" * 40,
            },
            "protocol": {
                "version": "1.33.0",
                "binary_sha256": "b" * 64,
                "trials": 100,
                "warm_samples_per_trial": 10,
                "summary": {
                    "groups": [
                        {
                            "phase": "cold",
                            "stage": "startup",
                            "attempts": 100,
                            "successes": 100,
                            "p50_ms": 14.5,
                            "p95_ms": 22.1,
                            "max_ms": 31.0,
                            "tail_sample_warning": False,
                        },
                        {
                            "phase": "warm",
                            "stage": "end_to_end",
                            "attempts": 1000,
                            "successes": 1000,
                            "p50_ms": 0.42,
                            "p95_ms": 0.85,
                            "max_ms": 4.1,
                            "tail_sample_warning": False,
                        },
                    ]
                },
            },
            "microbench": {
                "benchmarks": [
                    {
                        "name": "frame_gate_changed_1080p",
                        "iterations": 200,
                        "p50_us": 45.2,
                        "p95_us": 60.1,
                        "mean_us": 46.8,
                        "output_bytes": None,
                        "throughput_mpx_per_sec": 45885.0,
                    },
                    {
                        "name": "wic_jpeg_encode_1080p_q75",
                        "iterations": 30,
                        "p50_us": 4200.0,
                        "p95_us": 4800.0,
                        "mean_us": 4300.0,
                        "output_bytes": 65536,
                        "throughput_mpx_per_sec": 493.7,
                    },
                ],
                "comparisons": {
                    "wic_jpeg_vs_png_rgba_p50_speedup": 5.4,
                },
            },
            "shm_bench": {
                "benchmarks": [
                    {
                        "name": "shared_mailbox_ring_256kib",
                        "iterations": 200,
                        "payload_bytes": 262144,
                        "p50_us": 18.5,
                        "p95_us": 27.0,
                        "mean_us": 19.2,
                    }
                ],
                "comparisons": {
                    "mailbox_vs_legacy_256kib_p50_speedup": 12.3,
                },
            },
        }
        md = render_markdown(report)
        self.assertIn("`cold/startup`", md)
        self.assertIn("`warm/end_to_end`", md)
        self.assertIn("`frame_gate_changed_1080p`", md)
        self.assertIn("64.0 KiB", md)
        self.assertIn("`wic_jpeg_vs_png_rgba_p50_speedup`: **5.4x**", md)
        self.assertIn("`mailbox_vs_legacy_256kib_p50_speedup`: **12.3x**", md)


if __name__ == "__main__":
    unittest.main()
