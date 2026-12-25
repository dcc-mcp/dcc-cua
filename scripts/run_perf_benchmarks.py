"""Run the CI-safe DCC-CUA performance benchmark suite and emit JSON + Markdown.

Orchestrates the three zero-desktop, deterministic release benchmarks:
1. Official MCP protocol latency (`scripts/cua_latency.py protocol` + `summarize`)
2. Release Rust hot-path microbenchmarks (`perf_bench`: BGRA/RGBA, 4-lane vs scalar
   RGB digest, dense 256x160 FrameGate + BusyRegionSuppressor + crop, zero-model
   FastPath, NV12, parallel I420, PNG RGBA/RGB, and Windows native WIC JPEG)
3. Cross-platform shared-memory handoff benchmark (`shm_bench`: legacy per-frame
   `SharedImage` vs Skydive-inspired triple-slot `SharedFrameMailbox`)

None of these benchmarks touch the live desktop, steal focus, or require a GPU.
"""

from __future__ import annotations

import argparse
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import platform
import subprocess
import sys
import tempfile
from typing import Any

ROOT = Path(__file__).resolve().parents[1]
LATENCY_SCRIPT = ROOT / "scripts" / "cua_latency.py"


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def detect_git_revision(repo_root: Path) -> str | None:
    try:
        out = subprocess.check_output(
            ["git", "-C", str(repo_root), "rev-parse", "HEAD"],
            text=True,
            stderr=subprocess.DEVNULL,
            timeout=5,
        ).strip()
        return out if len(out) == 40 else None
    except (OSError, subprocess.SubprocessError):
        return None


def detect_binary_version(binary: Path) -> str:
    out = subprocess.check_output(
        [str(binary), "--version"],
        text=True,
        stderr=subprocess.STDOUT,
        timeout=15,
    ).strip()
    parts = out.split()
    if len(parts) < 2:
        raise RuntimeError(f"unexpected --version output from {binary}: {out!r}")
    return parts[-1]


def run_protocol_benchmark(
    *,
    binary: Path,
    trials: int,
    warm_samples: int,
    raw_output: Path,
) -> dict[str, Any]:
    binary_sha = sha256_file(binary)
    version = detect_binary_version(binary)
    subprocess.run(
        [
            sys.executable,
            "-B",
            str(LATENCY_SCRIPT),
            "protocol",
            "--binary",
            str(binary),
            "--expected-sha256",
            binary_sha,
            "--expected-version",
            version,
            "--trials",
            str(trials),
            "--warm-samples",
            str(warm_samples),
            "--output",
            str(raw_output),
        ],
        check=True,
    )
    summary_raw = subprocess.check_output(
        [
            sys.executable,
            "-B",
            str(LATENCY_SCRIPT),
            "summarize",
            str(raw_output),
        ],
        text=True,
    )
    summary = json.loads(summary_raw)
    return {
        "binary_sha256": binary_sha,
        "version": version,
        "trials": trials,
        "warm_samples_per_trial": warm_samples,
        "summary": summary,
    }


def run_json_executable(executable: Path, extra_args: list[str]) -> dict[str, Any]:
    executable = executable.resolve()
    raw = subprocess.check_output(
        [str(executable), *extra_args],
        text=True,
        timeout=300,
    )
    return json.loads(raw)


def _format_size(num_bytes: int | None) -> str:
    if num_bytes is None:
        return "-"
    if num_bytes >= 1024 * 1024:
        return f"{num_bytes / (1024 * 1024):.2f} MiB"
    if num_bytes >= 1024:
        return f"{num_bytes / 1024:.1f} KiB"
    return f"{num_bytes} B"


def render_markdown(report: dict[str, Any]) -> str:
    env = report["environment"]
    lines = [
        "# DCC-CUA Performance Benchmark Report",
        "",
        f"- **Schema**: `{report['schema']}`",
        f"- **Generated (UTC)**: `{report['generated_at_utc']}`",
        f"- **Source revision**: `{env.get('git_revision') or 'unknown'}`",
        f"- **Host**: `{env['os']} / {env['arch']}` ({env['cpu_count']} logical CPUs)",
        "",
    ]

    protocol = report.get("protocol")
    if protocol:
        lines.extend(
            [
                "## 1. MCP Protocol Latency (`cua_latency.py protocol`)",
                "",
                f"Version `{protocol['version']}`, `{protocol['trials']}` cold trials x `{protocol['warm_samples_per_trial']}` warm pings (`sha256={protocol['binary_sha256'][:12]}...`).",
                "",
                "| Phase / Stage | Successes / Attempts | p50 (ms) | p95 (ms) | max (ms) | Tail Warning |",
                "| --- | ---: | ---: | ---: | ---: | --- |",
            ]
        )
        for group in protocol["summary"].get("groups", []):
            stage = f"{group['phase']}/{group['stage']}"
            ok = f"{group['successes']}/{group['attempts']}"
            warn = "yes (<100)" if group.get("tail_sample_warning") else "no"
            lines.append(
                f"| `{stage}` | {ok} | {group['p50_ms']:.3f} | {group['p95_ms']:.3f} | {group['max_ms']:.3f} | {warn} |"
            )
        lines.append("")

    micro = report.get("microbench")
    if micro:
        lines.extend(
            [
                "## 2. Core Rust Hot-Path Microbenchmarks (`perf_bench`)",
                "",
                "| Benchmark | Iters | p50 (us) | p95 (us) | Mean (us) | Output Size | Throughput (MPx/s) |",
                "| --- | ---: | ---: | ---: | ---: | ---: | ---: |",
            ]
        )
        for item in micro.get("benchmarks", []):
            mpx = (
                f"{item['throughput_mpx_per_sec']:.1f}"
                if item.get("throughput_mpx_per_sec") is not None
                else "-"
            )
            lines.append(
                f"| `{item['name']}` | {item['iterations']} | {item['p50_us']:.2f} | "
                f"{item['p95_us']:.2f} | {item['mean_us']:.2f} | "
                f"{_format_size(item.get('output_bytes'))} | {mpx} |"
            )
        lines.append("")
        comparisons = micro.get("comparisons") or {}
        if comparisons:
            lines.append("### Derived Hot-Path Ratios")
            lines.append("")
            for key, value in comparisons.items():
                lines.append(f"- `{key}`: **{value}x**")
            lines.append("")

    shm = report.get("shm_bench")
    if shm:
        lines.extend(
            [
                "## 3. Shared-Memory Handoff (`shm_bench`: Legacy `SharedImage` vs `SharedFrameMailbox`)",
                "",
                "| Benchmark | Payload | Iters | p50 (us) | p95 (us) | Mean (us) |",
                "| --- | ---: | ---: | ---: | ---: | ---: |",
            ]
        )
        for item in shm.get("benchmarks", []):
            lines.append(
                f"| `{item['name']}` | {_format_size(item['payload_bytes'])} | "
                f"{item['iterations']} | {item['p50_us']:.2f} | {item['p95_us']:.2f} | {item['mean_us']:.2f} |"
            )
        lines.append("")
        for key, value in (shm.get("comparisons") or {}).items():
            lines.append(f"- `{key}`: **{value}x**")
        lines.append("")

    return "\n".join(lines).rstrip() + "\n"


def parse_args(argv: list[str] | None = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, help="Path to release dcc-cua CLI binary")
    parser.add_argument("--perf-bench", type=Path, help="Path to release perf_bench binary")
    parser.add_argument("--shm-bench", type=Path, help="Path to release shm_bench binary")
    parser.add_argument("--trials", type=int, default=30, help="Cold trials for protocol benchmark")
    parser.add_argument(
        "--warm-samples",
        type=int,
        default=10,
        help="Warm ping samples per cold trial",
    )
    parser.add_argument("--quick", action="store_true", help="Pass --quick to Rust microbenchmarks")
    parser.add_argument("--output", type=Path, required=True, help="Output JSON report path")
    parser.add_argument("--markdown-output", type=Path, help="Optional Markdown report path")
    return parser.parse_args(argv)


def main(argv: list[str] | None = None) -> int:
    args = parse_args(argv)
    if not any((args.binary, args.perf_bench, args.shm_bench)):
        raise SystemExit("at least one of --binary, --perf-bench, or --shm-bench is required")

    report: dict[str, Any] = {
        "schema": "dcc-cua.perf_benchmark_suite.v1",
        "generated_at_utc": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "environment": {
            "os": sys.platform,
            "platform": platform.platform(),
            "arch": platform.machine(),
            "cpu_count": os.cpu_count() or 1,
            "python_version": platform.python_version(),
            "git_revision": detect_git_revision(ROOT),
        },
    }

    extra = ["--quick"] if args.quick else []
    if args.binary is not None:
        with tempfile.TemporaryDirectory(prefix="dcc-cua-proto-bench-") as tmp_dir:
            raw_path = Path(tmp_dir) / "protocol.json"
            report["protocol"] = run_protocol_benchmark(
                binary=args.binary,
                trials=args.trials,
                warm_samples=args.warm_samples,
                raw_output=raw_path,
            )

    if args.perf_bench is not None:
        report["microbench"] = run_json_executable(args.perf_bench, extra)

    if args.shm_bench is not None:
        report["shm_bench"] = run_json_executable(args.shm_bench, extra)

    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")

    markdown = render_markdown(report)
    if args.markdown_output is not None:
        args.markdown_output.parent.mkdir(parents=True, exist_ok=True)
        args.markdown_output.write_text(markdown, encoding="utf-8")

    print(markdown)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
