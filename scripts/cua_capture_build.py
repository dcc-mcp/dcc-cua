"""Build a local DCC-CUA recorder and check the actual OpenH264 build.

Uses Cargo's native host target, a supplied output directory and explicit
profile. No downloads of build tools, global configuration or installation.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import platform
import shutil
import subprocess
from pathlib import Path

X64 = ("amd64", "x86_64")
ARM64 = ("arm64", "aarch64")
NASM_PARTS = ("cpuid", "dct", "satd_sad")


def codec_output(lines) -> Path:
    outputs = set()
    for line in lines:
        if not line.strip():
            continue
        event = json.loads(line)
        if event.get(
            "reason"
        ) == "build-script-executed" and "#openh264-sys2@" in event.get(
            "package_id", ""
        ):
            outputs.add(Path(event["out_dir"]))
    if len(outputs) != 1:
        raise ValueError("Expected one OpenH264 build directory for this target")
    return outputs.pop()


def verify_codec(out: Path, arch: str) -> str:
    if arch in ARM64:
        return "native-arm"
    if arch not in X64:
        raise ValueError("Unsupported native architecture")
    report = (out.parent / "output").read_text(encoding="utf-8", errors="replace")
    if any(
        s in report
        for s in (
            "Failed to compile NASM",
            "No NASM configuration",
            "NASM compilation disabled",
        )
    ):
        raise ValueError(
            "OpenH264 reported an assembly fallback. Check NASM and use a new target directory."
        )
    for part in NASM_PARTS:
        if not any(
            f.is_file() and f.stat().st_size
            for f in (out / (part + ".o"), out / (part + ".obj"))
        ):
            raise ValueError(
                f"Missing OpenH264 assembly object {part}. Use a new target directory."
            )
    return "nasm"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--target-dir", required=True, type=Path)
    parser.add_argument(
        "--profile",
        choices=("release", "dev"),
        default="release",
        help="Use dev for a local recording build with the native codec checks.",
    )
    parser.add_argument(
        "--nasm",
        type=Path,
        help="Optional explicit NASM executable for Intel/AMD builds",
    )
    args = parser.parse_args()
    arch = platform.machine().lower()
    system = platform.system()
    if arch not in X64 + ARM64 or system not in ("Windows", "Darwin", "Linux"):
        parser.error("Expected x64 or arm64 on Windows, macOS or Linux")
    if os.environ.get("CARGO_BUILD_TARGET"):
        parser.error("Use a native shell without a cross-compilation target")
    env = dict(os.environ)
    asm_version = None
    if arch in X64:
        exe = args.nasm or env.get("NASM") or shutil.which("nasm")
        if not exe or "OPENH264_NO_ASM" in env:
            parser.error(
                "Set --nasm to an installed assembler and leave OPENH264_NO_ASM unset"
            )
        env["NASM"] = str(Path(exe).resolve(strict=True))
        # Also cover toolchains which only look for nasm in PATH.
        env["PATH"] = str(Path(env["NASM"]).parent) + os.pathsep + env.get("PATH", "")
        asm_version = subprocess.check_output(
            [env["NASM"], "-v"], text=True, timeout=10
        ).strip()
    target = args.target_dir.resolve()
    root = Path(__file__).resolve().parents[1]
    if not (root / "Cargo.toml").is_file():
        parser.error("Run this build helper inside the DCC-CUA source tree")
    packages = ["dcc-cua-cli", "dcc-cua-sdk"]
    if system == "Windows":
        packages.append("dcc-cua-uia")
    cmd = [
        "cargo",
        "build",
        "--locked",
        "--profile",
        args.profile,
        "--target-dir",
        str(target),
        "--message-format=json-render-diagnostics",
    ]
    if args.profile == "dev":
        # Separate the accelerated objects from an ordinary dev build that
        # might have cached the C++ fallback before NASM became available.
        cmd.extend(["--config", "profile.dev.package.openh264-sys2.debug=0"])
    for package in packages:
        cmd.extend(["-p", package])
    result = subprocess.run(cmd, cwd=root, env=env, stdout=subprocess.PIPE, check=True)
    out = codec_output(result.stdout.splitlines())
    if not out.resolve().is_relative_to(target):
        raise ValueError("Unexpected codec output location")
    mode = verify_codec(out, arch)
    artifacts = "debug" if args.profile == "dev" else "release"
    binary = target / artifacts / ("dcc-cua.exe" if system == "Windows" else "dcc-cua")
    with binary.open("rb") as f:
        digest = hashlib.file_digest(f, "sha256").hexdigest()
    print(
        json.dumps(
            {
                "os": system,
                "arch": arch,
                "codec_build": mode,
                "profile": args.profile,
                "assembler": asm_version,
                "runtime": str(binary),
                "sha256": digest,
            }
        )
    )


if __name__ == "__main__":
    main()
