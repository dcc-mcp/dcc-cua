"""A verified single-window DCC-CUA task on a dedicated DCC-MCP connection."""

from __future__ import annotations

import base64
import hashlib
import io
import json
import os
import platform
import shutil
import time
from pathlib import Path

from cua_latency import ProtocolProcess


class Refusal(RuntimeError):
    """Stop the run on changed identity, interruption or invalid evidence."""


def require(condition, reason):
    if not condition:
        raise Refusal(reason)


def sha256_file(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def check_binding(target, pid, hwnd):
    require(
        isinstance(target, dict)
        and target.get("process_id") == pid
        and target.get("window_handle") == hwnd,
        "target_changed",
    )


def pixel_mapping(system, proof, source_rect, shape):
    """CGWindow bounds are points. The same rectangle on Windows is physical."""
    require(
        isinstance(source_rect, (list, tuple))
        and len(source_rect) == 4
        and all(type(n) is int for n in source_rect)
        and min(source_rect[2:]) > 0
        and min(shape) > 0,
        "invalid_source_rect",
    )
    w, h = source_rect[2:]
    x, y = shape
    if system == "Darwin":
        require(
            proof.get("native_bounds_units") == "display_points"
            and proof.get("coordinate_units") == "image_pixels"
            and proof.get("native_window_bounds") == list(source_rect),
            "macos_coordinate_contract_changed",
        )
        # Allow integer rounding of bounds at fractional backing scales.
        require(abs(x * h - y * w) <= max(x, y, w, h) * 2, "anisotropic_capture_scale")
        unit = "display_points"
    else:
        require((w, h) == (x, y), "physical_pixel_mapping_changed")
        unit = "physical_pixels"
    return {
        "origin": list(source_rect[:2]),
        "size": [w, h],
        "units": unit,
        "pixels_per_unit": [round(x / w, 6), round(y / h, 6)],
        "dpi": proof.get("window_dpi"),
    }


def require_x11_delivery(body, pid, hwnd):
    result = body.get("result") or {}
    check_binding(result.get("target"), pid, hwnd)
    delivery = result.get("delivery") or {}
    require(body.get("status") == "succeeded" and result.get("success") is True
            and result.get("route") == "x11_exact_window_events"
            and delivery.get("delivery_completed") is True
            and delivery.get("post_dispatch_validated") is True,
            "unverified_x11_delivery")


def native_key(proof, system):
    key = proof.get("process_start" if system == "Darwin" else "native_instance")
    if system == "Linux" and proof.get("backend") == "x11-get-image-exact":
        key = proof.get("process_start_ticks")
        require(type(key) is int and key > 0 and proof.get("window_lifecycle_subscription") is True
                and proof.get("occlusion_checked") is True, "incomplete_x11_proof")
    if system in ("Windows", "Darwin"):
        require(key is not None and key != {}, "missing_native_identity")
    return hashlib.sha256(json.dumps(key, sort_keys=True).encode()).hexdigest()


def elapsed_ms(start):
    return round((time.perf_counter_ns() - start) / 1e6, 4)


def validated_samples(receipt, request, proof, observation, body):
    """Only pass unambiguous patches tied to this observation to a selector."""
    colors = receipt.get("samples")
    require(
        receipt.get("status") == "sampled"
        and receipt.get("observation_id")
        == (observation.get("observation_id") or body.get("observation_id"))
        and receipt.get("sequence") == proof.get("live_frame_sequence")
        and all(receipt.get(k) == request[k] for k in ("width", "height", "radius"))
        and isinstance(colors, list)
        and len(colors) == len(request["points"])
        and all(
            isinstance(rgb, list)
            and len(rgb) == 3
            and all(type(v) is int and 0 <= v <= 255 for v in rgb)
            for rgb in colors
        ),
        "unverified_pixel_samples",
    )
    return tuple(tuple(c) for c in colors)


def state_sample(body, clock_ns):
    data = body.get("result", {})
    if data.get("active") is not True or data.get("paused") or data.get("terminal_reason"):
        fields = (
            "active",
            "paused",
            "pause_reason",
            "terminal_reason",
            "capture_failures",
            "capture_mode",
            "frames_captured",
            "last_capture_error_code",
        )
        evidence = {k: data.get(k) for k in fields}
        raise Refusal(f"producer_not_live: {evidence}")
    return {
        "clock_ns": clock_ns,
        **{
            key: data.get(key)
            for key in (
                "stream_id",
                "frames_captured",
                "frames_replaced",
                "capture_failures",
                "effective_fps",
                "recent_effective_fps",
                "target_fps",
                "capture_mode",
                "pixel_snapshot_source",
                "latest_sequence",
                "last_compositor_timing",
                "last_capture_pipeline",
            )
        },
    }


def source_summary(first, last):
    require(
        first["stream_id"] == last["stream_id"] and first["stream_id"] is not None,
        "producer_changed",
    )
    span = (last["clock_ns"] - first["clock_ns"]) / 1e9
    count = last["frames_captured"] - first["frames_captured"]
    failures = last["capture_failures"] - first["capture_failures"]
    require(span > 0 and count >= 0 and failures >= 0, "producer_counter_regressed")
    return {
        "source_fps": round(count / span, 3),
        "source_frames": count,
        "source_span_s": round(span, 5),
        "source_failures": failures,
    }


def startup_diagnostic(body):
    """Classify only known startup messages. Never expose a raw Host error."""
    raw = body.get("error")
    if not isinstance(raw, str):
        raw = body.get("message")
    if not isinstance(raw, str):
        return {}
    phases = {
        "provider transport readiness": "provider_ready",
        "Host hello": "hello",
        "Host open_session": "session_open",
        "Resident Host connect": "resident_connect",
        "Resident Host open_session": "resident_open",
    }
    for phrase, stage in phases.items():
        prefix = "DCC-CUA task startup timed out during " + phrase + " after "
        if raw.startswith(prefix):
            value, sep, _ = raw[len(prefix):].partition(" ms;")
            if sep and value.isascii() and value.isdecimal() and len(value) <= 6:
                return {"startup_phase": stage, "startup_timeout_ms": int(value)}
        if raw.startswith("DCC-CUA task startup failed during " + phrase + ":"):
            return {"startup_phase": stage}
    return {}


class WindowTask:
    """One binary-verified connection and one immutable task grant."""

    def __init__(
        self,
        binary,
        version,
        pid,
        hwnd,
        label,
        mode="pixels_only",
        *,
        live=False,
        methods=(),
        actions=(),
        timeout=45,
        decision_mode=None,
        diagnostics_dir=None,
        default_route=False,
        local_environment=None,
    ):
        import psutil

        self.binary = Path(binary).resolve(strict=True)
        self.binary_hash = sha256_file(self.binary)
        self.version, self.pid, self.hwnd = version, pid, hwnd
        self.target = psutil.Process(pid)
        self.birth = self.target.create_time()
        self.started = time.perf_counter_ns()
        self.task_id = None
        self.live = False
        self.connected = False
        self.refused = False
        self.cleanup = {}
        self.mode = mode
        self.last_sequence = None
        self.stream_id = None
        self.shape = None
        self.instance = None
        self.mapping = None
        self.last_generation = None
        self.last_observation = None
        self.outcome_tool = False
        self.timeout = timeout
        self.decision_mode = decision_mode
        self.diagnostics_dir = diagnostics_dir
        self.default_route = default_route
        self.local_environment = local_environment
        self.window_queue = None
        self.scope = {
            "application_label": label,
            "surface": "window",
            "target_process_id": pid,
            "target_window_handle": hwnd,
            "observation_mode": mode,
            "allowed_methods": ["snapshot", *methods],
            "allowed_actions": list(actions),
        }
        if live:
            self.scope["allowed_methods"].extend(
                ["live_observation_start", "live_observation_state", "live_observation_stop"]
            )

    def _connect(self):
        env = dict(
            os.environ if self.local_environment is None else self.local_environment,
            DCC_CUA_NO_UPDATE_CHECK="1",
            DCC_MCP_DISABLE_UPDATE_CHECK="1",
            DCC_MCP_CLI_NO_UPDATE_MAINTENANCE="true",
        )
        cli = shutil.which("dccmcp", path=env.get("PATH"))
        require(cli, "dccmcp_unavailable")
        if self.default_route:
            installed = shutil.which("dcc-cua")
            require(
                not env.get("DCC_MCP_CUA_BINARY")
                and installed
                and self.binary.samefile(installed)
                and Path(cli).resolve().parent == self.binary.parent,
                "default_route_changed",
            )
        else:
            env["DCC_MCP_CUA_BINARY"] = str(self.binary)
        command = [cli, "--no-auto-gateway", "--no-update-maintenance", "cua", "--", "mcp-server"]
        if self.local_environment is not None:
            command.extend(["--via", "local"])
        if self.diagnostics_dir is not None:
            require(Path(self.diagnostics_dir).is_absolute(), "absolute_diagnostics_required")
            command.extend(["--diagnostics-dir", str(self.diagnostics_dir)])
        self._open_transport(command,env)

    def _open_transport(self, command, env):
        """Verify the process and tool contract independently of the launcher."""
        import psutil

        self.transport = ProtocolProcess(
            command,
            self.timeout,
            env=env,
            max_response_bytes=128 * 1024 * 1024,
        )
        try:
            self.transport.start_reader()
            hello = self.transport.request(
                "initialize",
                {
                    "protocolVersion": "2025-03-26",
                    "capabilities": {},
                    "clientInfo": {"name": "DCC-CUA window client", "version": "1"},
                },
            )
            require(hello["serverInfo"]["version"] == self.version, "runtime_version_mismatch")
            proc = psutil.Process(self.transport.process.pid)
            owned = [proc, *proc.children(recursive=True)]
            self.runtime_process = next(
                (p for p in owned if p.is_running() and self.binary.samefile(p.exe())), None
            )
            require(self.runtime_process is not None, "forwarded_binary_mismatch")
            self.transport.initialized()
            tools = self.transport.request("tools/list", {})["tools"]
            self.available_tools = {t["name"] for t in tools}
            start_schema = next(
                (t.get("inputSchema", {}) for t in tools if t["name"] == "start_task"), {}
            )
            self.start_fields = frozenset(start_schema.get("properties", {}))
            call_schema = next(
                (t.get("inputSchema", {}) for t in tools if t["name"] == "dcc_cua_task_call"), {}
            )
            self.call_fields = frozenset(call_schema.get("properties", {}))
            self.outcome_tool = "dcc_cua_record_task_outcome" in self.available_tools
            self.connected = True
        except BaseException:
            self.transport.close()
            raise

    def _start(self):
        if self.decision_mode is not None and "decision_mode" in self.start_fields:
            self.scope["decision_mode"] = self.decision_mode
        started = self.tool("start_task", self.scope)["structuredContent"]
        self.window_queue = started.get("window_queue")
        self.task_id = started.get("task_id")
        check_binding(started.get("target"), self.pid, self.hwnd)
        require(
            started.get("status") == "started"
            and started.get("provider") == "dcc-cua"
            and started.get("runtime_version") == self.version
            and self.task_id,
            "start_refused",
        )
        print(
            f"provider=dcc-cua runtime={self.version} pid={self.pid} hwnd={self.hwnd} "
            f"sha256={self.binary_hash[:12]}",
            flush=True,
        )
        self.startup_ms = elapsed_ms(self.started)
        return self

    def __enter__(self):
        self._connect()
        try:
            return self._start()
        except BaseException as error:
            self.__exit__(type(error), error, error.__traceback__)
            raise

    def tool(self, name, args):
        result = self.transport.request("tools/call", {"name": name, "arguments": args})
        body = result.get("structuredContent") or {}
        if result.get("isError") or body.get("ok") is False or body.get("type") == "error":
            code = body.get("error_code") or body.get("code") or "tool_refused"
            details = body.get("details") or {}
            evidence = {
                k: details[k]
                for k in (
                    "phase",
                    "input_sent",
                    "action_attempted",
                    "completion",
                    "reason",
                    "fresh_observation_required",
                )
                if k in details
            }
            if name == "start_task":
                evidence.update(startup_diagnostic(body))
            # Keep layout diagnostics for the current window only. Do not
            # echo foreign window names, text, URLs or error payloads.
            message = body.get("message")
            if isinstance(message, str):
                reason = message.rsplit(": ", 1)[-1]
                if reason in {
                    "TargetOccluded",
                    "TargetOutsideDesktop",
                    "TargetNotForeground",
                    "TargetMinimized",
                    "TargetHidden",
                    "TargetUnavailable",
                    "InstanceChanged",
                    "DpiChanged",
                    "BoundsChanged",
                    "Interrupted",
                    "PointOutsideTarget",
                }:
                    evidence["native_reason"] = reason
            blocked = details.get("capture") or {}
            if blocked.get("reason") == "root_overlap":
                for field in ("blocker_process_id", "blocker_window_handle"):
                    if type(blocked.get(field)) is int:
                        evidence[field] = blocked[field]
                for key in ("target_bounds", "blocker_bounds"):
                    box = blocked.get(key)
                    if isinstance(box, list) and len(box) == 4 and all(type(v) is int for v in box):
                        evidence[key] = box
            self.refused = True
            error = Refusal(f"{name}: {code} {evidence}")
            error.code = code
            error.evidence = evidence
            raise error
        return result

    def call(self, method, params=None, *, control_names=None, pixel_probes=None):
        require(
            self.target.is_running() and self.target.create_time() == self.birth, "process_changed"
        )
        args = {"task_id": self.task_id, "method": method, "params": params or {}}
        if method == "accessibility_snapshot" and "compact_text" in self.call_fields:
            # This client consumes structuredContent. Avoid serializing a second
            # copy of the tree as a text block on every read.
            args["compact_text"] = True
        if control_names is not None:
            require(method == "accessibility_snapshot", "invalid_control_projection")
            require("control_names" in self.call_fields, "unsupported_control_projection")
            require(isinstance(control_names, (list, tuple)) and control_names, "missing_names")
            args["control_names"] = list(control_names)
        if pixel_probes is not None:
            require(method in ("snapshot", "execute_action"), "invalid_pixel_projection")
            require("pixel_probes" in self.call_fields, "unsupported_pixel_projection")
            args.update(response_projection="structured_only", pixel_probes=pixel_probes)
        result = self.tool("dcc_cua_task_call", args)
        ctx = result["structuredContent"]["task_context"]
        require(
            ctx["provider"] == "dcc-cua"
            and ctx["runtime_version"] == self.version
            and ctx["task_id"] == self.task_id,
            "task_context_changed",
        )
        check_binding(ctx["target"], self.pid, self.hwnd)
        if control_names is not None:
            root = result["structuredContent"].get("root") or {}
            require(root.get("projection") == "control_names", "unsupported_control_projection")
        return result

    def start_live(self, fps, limit):
        start = time.perf_counter_ns()
        body = self.call(
            "live_observation_start", {"request": {"fps": fps, "max_dimension": limit}}
        )["structuredContent"]
        self.live = True
        state = state_sample(body, time.perf_counter_ns())
        self.stream_id = state["stream_id"]
        return {"startup_ms": elapsed_ms(start), "state": state}

    def state(self):
        start = time.perf_counter_ns()
        body = self.call("live_observation_state")["structuredContent"]
        return state_sample(body, (time.perf_counter_ns() + start) // 2)

    def activate(self):
        self.frame()
        state = self.call("get_window_state")["structuredContent"]["state"]
        if not state["foreground"]:
            self.call("change_window_state", {"operation": "activate"})
            self.require_foreground()

    def require_foreground(self):
        state = self.call("get_window_state")["structuredContent"]["state"]
        require(
            state.get("foreground") is True and not state.get("minimized"),
            "foreground_not_confirmed",
        )

    def frame(self, action=None, preview=None, *, pixel_probes=None):
        if pixel_probes is not None:
            require(
                self.mode == "pixels_only"
                and self.live
                and self.last_sequence
                and self.shape
                and not preview,
                "probes_require_an_initial_full_live_frame",
            )
        if action is None:
            method, params = "snapshot", {"activate_before": False}
        else:
            require(self.last_observation, "fresh_observation_required")
            method, params = (
                "execute_action",
                {
                    "observation_id": self.last_observation,
                    "action": action,
                    "capture_after": True,
                    "post_snapshot_delay_ms": 0,
                },
            )
        self.last_observation = None
        start = time.perf_counter_ns()
        reply = self.call(method, params, pixel_probes=pixel_probes)
        rpc_ms = elapsed_ms(start)
        body = reply["structuredContent"]
        if action is not None:
            if self.local_environment is not None:
                require_x11_delivery(body, self.pid, self.hwnd)
            require(
                body.get("success") is True
                and body.get("status") != "pending"
                and body.get("post_snapshot", {}).get("success") is True,
                "unverified_action",
            )
            body = body["post_snapshot"]
        observation = body.get("observation", body)
        proof = observation.get("capture_provenance") or body.get("capture_provenance")
        if not proof:
            raise Refusal(f"missing_provenance: {sorted(body.keys())}")
        check_binding(proof, self.pid, self.hwnd)
        require(
            proof.get("whole_desktop_capture") is False and proof.get("scope") == "window",
            "non_window_capture",
        )
        images = [part for part in reply["content"] if part.get("type") == "image"]
        if pixel_probes is None:
            require(
                len(images) == 1 and images[0]["mimeType"] == "image/png",
                "expected_exactly_one_png",
            )
            png = base64.b64decode(images[0]["data"], validate=True)
            from PIL import Image

            with Image.open(io.BytesIO(png), formats=["PNG"]) as decoded:
                image = decoded.convert("RGB")
            shape = list(image.size)
        else:
            require(not images, "unexpected_image_with_probes")
            receipt = reply["structuredContent"].get("pixel_probes") or {}
            shape = [receipt.get("width"), receipt.get("height")]
            image = validated_samples(receipt, pixel_probes, proof, observation, body)
        now = time.perf_counter_ns()
        require(self.shape in (None, shape), "capture_resized")
        self.shape = shape
        source_rect = observation.get("source_rect") or body.get("coordinate_space", {}).get(
            "source_rect"
        )
        if self.mode == "pixels_only":
            mapping = pixel_mapping(platform.system(), proof, source_rect, shape)
            require(self.mapping in (None, mapping), "coordinate_mapping_changed")
            self.mapping = mapping
            instance = native_key(proof, platform.system())
            generation = proof.get("capture_generation")
            if platform.system() == "Darwin" or proof.get("backend") == "x11-get-image-exact":
                require(
                    type(generation) is int and generation > (self.last_generation or 0),
                    "stale_native_generation",
                )
                self.last_generation = generation
        else:
            instance = proof.get("native_instance")
        if self.instance is not None:
            require(instance == self.instance, "native_instance_changed")
        self.instance = instance
        seq = proof.get("live_frame_sequence")
        require(seq is not None or self.last_sequence is None, "lost_live_sequence")
        if seq is not None:
            require(
                self.live
                and proof["live_stream_id"] == self.stream_id
                and (self.last_sequence is None or seq > self.last_sequence),
                "stale_sequence",
            )
            self.last_sequence = seq
        self.last_observation = observation.get("observation_id") or body.get("observation_id")
        require(self.last_observation, "missing_observation_id")
        sample = {
            "rpc_ms": rpc_ms,
            "ready_ms": round((now - start) / 1e6, 4),
            "ready_ns": now,
            "sequence": seq,
            "backend": proof.get("backend"),
            "frame_age_ms": proof.get("frame_age_ms"),
            "timing_us": proof.get("live_snapshot_timing_us"),
            "publication_us": proof.get("live_publication_timing_us"),
            "native_us": proof.get("live_native_timing_us"),
        }
        if pixel_probes is None:
            sample.update(
                rgb_sha256=hashlib.sha256(image.tobytes()).hexdigest(), png_bytes=len(png)
            )
        else:
            sample["probe_count"] = len(image)
        if preview:
            with Path(preview).open("xb") as output:
                output.write(png)
        return sample, image

    def _stop(self, succeeded):
        try:
            if self.task_id:
                try:
                    if self.live:
                        stopped = self.call("live_observation_stop")["structuredContent"]["result"]
                        self.cleanup["producer"] = (
                            stopped["cleanup_complete"] and not stopped["active"]
                        )
                finally:
                    status = self.tool("stop_task", {"task_id": self.task_id})["structuredContent"][
                        "status"
                    ]
                    self.cleanup["task"] = status == "stopped"
                    self.task_id = None
        finally:
            if self.outcome_tool and self.connected:
                self.tool(
                    "dcc_cua_record_task_outcome",
                    {
                        "success": bool(succeeded and all(self.cleanup.values())),
                        "elapsed_ms": int(elapsed_ms(self.started)),
                    },
                )

    def close(self, succeeded):
        try:
            self._stop(succeeded)
        finally:
            clean, _, _, _ = self.transport.close()
            self.cleanup["connection"] = clean

    def __exit__(self, kind, error, tb):
        try:
            self.close(kind is None)
        except Exception as cleanup_error:
            if error is None:
                raise
            error.add_note(f"cleanup: {type(cleanup_error).__name__}")
        if error is None:
            require(all(self.cleanup.values()), "cleanup_incomplete")
