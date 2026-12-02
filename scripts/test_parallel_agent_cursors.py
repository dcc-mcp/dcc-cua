#!/usr/bin/env python3
"""Verify two named task-jsonl workers keep distinct visible cursor identities."""

from __future__ import annotations

import argparse
import json
import os
import subprocess
import sys
import time
from pathlib import Path
from typing import Any


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser()
    parser.add_argument("--binary", required=True, type=Path)
    parser.add_argument("--pid", required=True, type=int)
    parser.add_argument("--window-id", required=True, type=int)
    parser.add_argument("--agent", action="append", default=[])
    parser.add_argument("--report", required=True, type=Path)
    return parser.parse_args()


class TaskConnection:
    def __init__(self, binary: Path, agent_name: str) -> None:
        self.agent_name = agent_name
        self.process = subprocess.Popen(
            [str(binary), "task-jsonl", "--agent-name", agent_name],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            encoding="utf-8",
            errors="replace",
            creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0),
        )
        self.request_id = 0
        self.task_id = ""
        self.binding: dict[str, Any] = {}

    def tool(self, name: str, arguments: dict[str, Any]) -> dict[str, Any]:
        if self.process.stdin is None or self.process.stdout is None:
            raise RuntimeError("task-jsonl pipes are unavailable")
        self.request_id += 1
        request = {"id": self.request_id, "name": name, "arguments": arguments}
        self.process.stdin.write(json.dumps(request, separators=(",", ":")) + "\n")
        self.process.stdin.flush()
        line = self.process.stdout.readline()
        if not line:
            stderr = self.process.stderr.read() if self.process.stderr else ""
            raise RuntimeError(f"task-jsonl closed unexpectedly: {stderr[-2000:]}")
        response = json.loads(line)
        if response.get("id") != self.request_id:
            raise RuntimeError(
                f"response id mismatch: sent {self.request_id}, got {response.get('id')}"
            )
        result = response.get("result") or {}
        if "error" in response or result.get("isError"):
            raise RuntimeError(json.dumps(response, ensure_ascii=False)[:4000])
        return response

    def task_call(
        self,
        method: str,
        params: dict[str, Any] | None = None,
        projection: str | None = None,
    ) -> dict[str, Any]:
        arguments: dict[str, Any] = {
            "task_id": self.task_id,
            "method": method,
            "params": params or {},
        }
        if projection:
            arguments["response_projection"] = projection
        response = self.tool("dcc_cua_task_call", arguments)
        result = response["result"]
        structured = result.get("structuredContent")
        if isinstance(structured, dict):
            return structured
        for item in result.get("content") or []:
            if item.get("type") == "text":
                return json.loads(item["text"])
        return result

    def start(self, pid: int, window_id: int) -> None:
        response = self.tool(
            "start_task",
            {
                "application_label": f"Parallel cursor · {self.agent_name}",
                "target_process_id": pid,
                "target_window_handle": window_id,
                "surface": "window",
                "observation_mode": "semantic",
                "allowed_methods": ["cursor_tool"],
                "allowed_actions": [],
                "ttl_minutes": 5,
            },
        )
        binding = response["result"]["structuredContent"]
        target = binding["target"]
        if target["process_id"] != pid or target["window_handle"] != window_id:
            raise RuntimeError(f"unexpected target binding: {target}")
        self.binding = binding
        self.task_id = binding["task_id"]

    def cursor_state(self) -> dict[str, Any]:
        return self.task_call(
            "cursor_tool",
            {"tool": "get_agent_cursor_state", "arguments": {}},
        )

    def close(self) -> None:
        stop_error: Exception | None = None
        pipe_error: Exception | None = None
        try:
            if self.task_id and self.process.stdin is not None:
                self.tool("stop_task", {"task_id": self.task_id})
        except Exception as error:
            stop_error = error
        finally:
            try:
                if self.process.stdin is not None:
                    self.process.stdin.close()
            except Exception as error:
                pipe_error = error
            try:
                self.process.wait(timeout=30)
            except subprocess.TimeoutExpired:
                self.process.terminate()
                try:
                    self.process.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    self.process.kill()
                    self.process.wait(timeout=10)
            for pipe in (self.process.stdout, self.process.stderr):
                if pipe is not None:
                    pipe.close()
        if stop_error is not None:
            raise stop_error
        if pipe_error is not None:
            raise pipe_error


def main() -> int:
    args = parse_args()
    agents = args.agent or ["Mika", "Lin"]
    if len(agents) < 2:
        raise SystemExit("--agent must be supplied at least twice")
    connections: list[TaskConnection] = []
    report: dict[str, Any] = {
        "schema": "dcc-cua.parallel-cursor-smoke.v1",
        "target": {"process_id": args.pid, "window_handle": args.window_id},
        "workers": [],
    }
    success = False
    try:
        for name in agents:
            connection = TaskConnection(args.binary.resolve(), name)
            connections.append(connection)
            connection.start(args.pid, args.window_id)
        presentations: list[dict[str, Any]] = []
        for index, connection in enumerate(connections):
            slot_width = 0.9 / len(connections)
            presentation = connection.task_call(
                "cursor_tool",
                {
                    "tool": "move_agent_cursor_presentation",
                    "arguments": {
                        "x": 0.05 + index * slot_width,
                        "y": 0.20,
                        "width": min(0.25, slot_width * 0.85),
                        "height": 0.55,
                        "label": "Parallel target A" if index == 0 else "Parallel target B",
                    },
                },
            )
            presentations.append(presentation)
        time.sleep(1.0)
        for connection, presentation in zip(
            connections,
            presentations,
            strict=True,
        ):
            state = connection.cursor_state()
            state_result = state.get("result", state)
            last_presentation = state_result.get("presentation")
            expected = presentation.get("result", presentation)
            if (
                state_result.get("agent_name") != connection.agent_name
                or not isinstance(last_presentation, dict)
                or last_presentation.get("sequence") != expected.get("sequence")
                or last_presentation.get("cursor") != expected.get("cursor")
                or last_presentation.get("highlight", {}).get("kind")
                != ("target_glow" if os.name == "nt" else "none")
                or last_presentation.get("display_label_updated")
                is not (os.name == "nt")
            ):
                raise RuntimeError(
                    "cursor state did not retain the owning agent's visual presentation: "
                    f"{state}"
                )
            report["workers"].append(
                {
                    "agent_name": connection.agent_name,
                    "binding": connection.binding,
                    "presentation": presentation,
                    "cursor_state": state,
                }
            )
        positions = []
        for worker in report["workers"]:
            response = worker["presentation"]
            presentation = response.get("result", response)
            position = presentation.get("cursor")
            if presentation.get("physical_input_sent") is not False or not position:
                raise RuntimeError(
                    f"cursor presentation omitted a visual position for {worker['agent_name']}: {presentation}"
                )
            positions.append((position["x"], position["y"]))
        if len(set(positions)) != len(positions):
            raise RuntimeError(f"parallel cursors collapsed to one position: {positions}")
        report["positions"] = positions
        success = True
    except Exception as error:
        report["error"] = str(error)
    finally:
        cleanup_errors: list[str] = []
        for connection in connections:
            try:
                connection.close()
            except Exception as error:
                cleanup_errors.append(f"{connection.agent_name}: {error}")
        if cleanup_errors:
            success = False
            report["cleanup_errors"] = cleanup_errors
        report["success"] = success
        args.report.parent.mkdir(parents=True, exist_ok=True)
        args.report.write_text(
            json.dumps(report, ensure_ascii=False, indent=2) + "\n",
            encoding="utf-8",
        )
    return 0 if success else 1


if __name__ == "__main__":
    raise SystemExit(main())
