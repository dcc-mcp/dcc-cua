"""Smoke & live micro-benchmark tests for the dcc-cua Python SDK (ctypes C ABI v1.1)."""

from __future__ import annotations

import os
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

import dcc_cua_sdk as cua


def test_abi_and_window_listing() -> None:
    ver = cua.abi_version()
    assert ver[0] == 1 and ver[1] >= 1, f"unexpected ABI version: {ver}"

    t0 = time.perf_counter()
    wins = cua.list_windows()
    dt_ms = (time.perf_counter() - t0) * 1000
    print(f"[python-sdk] abi={ver} | list_windows={dt_ms:.2f}ms ({len(wins)} windows)")
    assert dt_ms < 200.0, f"list_windows too slow: {dt_ms:.1f}ms"


def test_invalid_session_fails_closed() -> None:
    try:
        cua.NativeSession(0, 0)
    except cua.DccCuaError as err:
        print(f"[python-sdk] invalid session rejected cleanly: {err}")
        return
    raise AssertionError("expected DccCuaError for (0, 0)")


def benchmark_live_window(app_substring: str = "chrome") -> None:
    wins = [w for w in cua.list_windows() if app_substring in w.app_name.lower()]
    if not wins:
        print(f"[python-sdk] no live `{app_substring}` window found; skipping live benchmark")
        return
    target = wins[0]
    cua.activate_window(target.pid, target.window_id)
    time.sleep(0.15)

    t_open = time.perf_counter()
    with cua.NativeSession(target.pid, target.window_id, pacing="fast") as sess:
        open_ms = (time.perf_counter() - t_open) * 1000
        f_bgra = sess.grab_frame(timeout_ms=250, jpeg_quality=0.0)
        f_bgra2 = sess.grab_frame(timeout_ms=100, jpeg_quality=0.0)
        f_jpeg = sess.grab_frame(timeout_ms=100, jpeg_quality=0.75)
        print(
            f"[python-sdk] open={open_ms:.1f}ms | "
            f"bgra#1={f_bgra.capture_ms}ms ({f_bgra.width}x{f_bgra.height}, {len(f_bgra.data)//1024}KB) | "
            f"bgra#2={f_bgra2.capture_ms}ms (cached={f_bgra2.reused_cached}) | "
            f"wic_jpeg={f_jpeg.capture_ms}ms ({len(f_jpeg.data)//1024}KB)"
        )
        assert f_jpeg.data[:2] == b"\xff\xd8", "invalid WIC JPEG SOI"

        events = []
        res_click = sess.click(500, 380, space="normalized1000", on_trajectory=events.append)
        print(f"[python-sdk] click={res_click.elapsed_ms}ms events={res_click.events_sent} cb_samples={len(events)}")

        drag_events = []
        res_drag = sess.drag(
            (420, 420), (600, 430),
            space="normalized1000", duration_ms=260, on_trajectory=drag_events.append
        )
        print(f"[python-sdk] drag(260ms)={res_drag.elapsed_ms}ms events={res_drag.events_sent} cb_samples={len(drag_events)}")

        stroke_events = []
        res_stroke = sess.stroke(
            [(360, 440), (460, 490), (580, 480), (680, 420)],
            space="normalized1000", duration_ms=360, on_trajectory=stroke_events.append
        )
        print(f"[python-sdk] stroke(360ms,Hermite)={res_stroke.elapsed_ms}ms events={res_stroke.events_sent} cb_samples={len(stroke_events)}")

        res_key = sess.keypress(["Shift"])
        print(f"[python-sdk] keypress(Shift)={res_key.elapsed_ms}ms events={res_key.events_sent}")


if __name__ == "__main__":
    test_abi_and_window_listing()
    test_invalid_session_fails_closed()
    if os.environ.get("DCC_CUA_LIVE_BENCH") == "1":
        benchmark_live_window()
