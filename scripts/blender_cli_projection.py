"""Measure image projection on an existing Blender window using only the CLI."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import json
from pathlib import Path
import subprocess
import time
import uuid


MAX_RESPONSE_BYTES = 16 * 1024 * 1024
NO_CONSOLE = getattr(subprocess, "CREATE_NO_WINDOW", 0)


def verify_cli_projection(binary, pid, window):
    binary = str(Path(binary).resolve())
    manifest = json.loads(subprocess.check_output(
        [binary, "manifest"], timeout=20, creationflags=NO_CONSOLE))
    if min(pid, window) <= 0:
        raise ValueError("expected a positive process ID and window handle")
    print(f'provider=dcc-cua runtime={manifest["version"]} pid={pid} hwnd={window}', flush=True)
    session = uuid.uuid4().hex
    grant = uuid.uuid4().hex
    samples = []
    with ThreadPoolExecutor(max_workers=1) as reader, subprocess.Popen(
        [binary, "host-jsonl", "--spawn", binary, "--snapshot-transport", "binary_frame",
         "--response-format", "mcp"],
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, creationflags=NO_CONSOLE,
    ) as child:
        def call(method, params, projection=None):
            request = {"method": method, "params": params, "request_id": uuid.uuid4().hex}
            if projection is not None:
                request["response_projection"] = projection
            child.stdin.write(json.dumps(request).encode("utf-8") + b"\n")
            child.stdin.flush()
            line = reader.submit(child.stdout.readline, MAX_RESPONSE_BYTES + 1).result(timeout=45)
            if len(line) > MAX_RESPONSE_BYTES or not line.endswith(b"\n"):
                raise RuntimeError("missing or oversized CLI response")
            reply = json.loads(line)
            data = reply["structuredContent"]
            if reply["isError"] or data.get("request_id") != request["request_id"]:
                raise RuntimeError(f'{method} failed or returned a different request: {data.get("code")}')
            images = [block for block in reply["content"] if block["type"] == "image"]
            return data, images, len(line)

        try:
            opened, _, _ = call("open_session", {
                "session_id": session, "grant": {"task_grant_id": grant, "process_id": pid,
                "window_handle": window, "application_label": "Blender CLI projection",
                "observation_mode": "pixels_only"},
            })
            scope = {"session_id": session, "task_grant_id": grant,
                     "window_capability": opened["window_capability"]}
            seen = set()
            for projection in (None, "structured_only", "full"):
                started = time.perf_counter()
                data, images, size = call("snapshot", scope, projection)
                obs = data["observation"]
                if (obs["process_id"], obs["window_handle"]) != (pid, window):
                    raise RuntimeError("CLI capture target changed")
                obs_id = data["observation_id"]
                if not obs_id or obs_id in seen:
                    raise RuntimeError("CLI capture omitted a fresh observation ID")
                seen.add(obs_id)
                if len(images) != int(projection != "structured_only"):
                    raise RuntimeError("unexpected CLI image block count")
                samples.append({"projection": projection or "default", "output_bytes": size,
                                "image_base64_bytes": sum(len(image["data"]) for image in images),
                                "elapsed_ms": round((time.perf_counter() - started) * 1000, 2)})
            call("stop_session", scope)
        finally:
            child.stdin.close()
            try:
                child.wait(timeout=10)
            except subprocess.TimeoutExpired:
                child.kill()
                child.wait(timeout=10)
        if child.returncode:
            raise RuntimeError(f"host-jsonl exited with status {child.returncode}")
    if samples[1]["output_bytes"] >= min(samples[0]["output_bytes"], samples[2]["output_bytes"]):
        raise RuntimeError("structured CLI receipt did not reduce output bytes")
    return {"runtime": manifest["version"], "observations": samples}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", required=True, type=Path)
    parser.add_argument("--pid", required=True, type=int)
    parser.add_argument("--window-id", required=True, type=int)
    args = parser.parse_args()
    print(json.dumps(verify_cli_projection(args.binary, args.pid, args.window_id), indent=2))

