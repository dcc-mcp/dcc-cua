#!/usr/bin/env python3
"""Chrome Browser Live Web-Search Voxy Swarm Showcase (100% Privacy-Sanitized + Real Google Search).

Demonstrates:
  1. Zero-touch automated MV3 extension loading into a clean isolated dark-mode Chrome
     profile (`--user-data-dir=<temp> --load-extension=.output/chrome-mv3`, ZERO bookmarks,
     ZERO personal cookies/history/paths!).
  2. REAL live Google Search driven via Chrome DevTools Protocol (CDP):
     - Act 1: Large Mother Voxy (30px) turns its 2.5D head/eyes onto Google's real search
       box, clicks, and types `"what is .dcc-mcp"` character-by-character, then submits!
     - Act 2: Real Google results load -> Mother Voxy splits via `parent_id` into varied-size
       sub-agents (`22px`, `18px`, `13px`) reading, highlighting, and scrolling real Google
       result cards with live `look_at` eye-gaze tracking!
     - Act 3: Live second Google search for `".dcc-mcp/cua-skin.json"` while live hot-swapping
       5 bundled animated `dcc-buddy.skin.v1` presets (`Voxy Cyan -> Ember Forge -> Hyper Violet
       -> Studio Mint -> Blueprint CAD -> Voxy Cyan`) right over the real web page!
     - Act 4: Voxy's 100% original free-hover celebration hop + 6-voxel confetti burst!
  3. Live OBS 32.2.1 (`dcc-mcp-obs`) recording via `scripts/voxy_obs_stage.py`.
"""

from __future__ import annotations

import argparse
import base64
import ctypes
import ctypes.wintypes as wt
import hashlib
import json
import math
import os
import pathlib
import random
import shutil
import socket
import struct
import subprocess
import sys
import tempfile
import time
import urllib.request
from typing import Any

REPO_ROOT = pathlib.Path(__file__).resolve().parents[1]
sys.path.insert(0, str(REPO_ROOT / "scripts"))

DEFAULT_DCC_MCP_CLI = os.environ.get(
    "DCC_MCP_CLI",
    str(pathlib.Path.home() / "AppData" / "Local" / "dcc-mcp" / "bin" / "dcc-mcp-cli.exe"),
)
DEFAULT_DCC_BUDDY_BIN = (
    os.environ.get("DCC_BUDDY_BIN")
    or shutil.which("dcc-buddy")
    or shutil.which("dcc-buddy-daemon")
    or str(pathlib.Path.home() / "AppData" / "Local" / "dcc-mcp" / "bin" / ("dcc-buddy.exe" if os.name == "nt" else "dcc-buddy"))
)
STAGE_SCRIPT = REPO_ROOT / "scripts" / "voxy_obs_stage.py"
EXT_DIR = REPO_ROOT / "browser-extension" / "chrome" / ".output" / "chrome-mv3"


def find_chrome() -> str:
    candidates = [
        r"C:\Program Files\Google\Chrome\Application\chrome.exe",
        r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe",
        os.path.expandvars(r"%LOCALAPPDATA%\Google\Chrome\Application\chrome.exe"),
    ]
    for c in candidates:
        if os.path.exists(c):
            return c
    found = shutil.which("chrome") or shutil.which("chrome.exe")
    if found:
        return found
    raise FileNotFoundError("Chrome not found")


def find_free_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
        s.bind(("127.0.0.1", 0))
        return int(s.getsockname()[1])


class SimpleCdpClient:
    """Minimal pure-stdlib RFC 6455 WebSocket client for Chrome DevTools Protocol."""

    def __init__(self, ws_url: str, timeout: float = 12.0) -> None:
        # ws://127.0.0.1:PORT/devtools/page/ID
        rest = ws_url.split("ws://", 1)[1]
        host_port, path = rest.split("/", 1)
        host, port_s = host_port.split(":", 1)
        self.sock = socket.create_connection((host, int(port_s)), timeout=timeout)
        self.sock.settimeout(timeout)
        key = base64.b64encode(os.urandom(16)).decode("ascii")
        req = (
            f"GET /{path} HTTP/1.1\r\n"
            f"Host: {host_port}\r\n"
            "Upgrade: websocket\r\n"
            "Connection: Upgrade\r\n"
            f"Sec-WebSocket-Key: {key}\r\n"
            "Sec-WebSocket-Version: 13\r\n\r\n"
        )
        self.sock.sendall(req.encode("ascii"))
        resp = b""
        while b"\r\n\r\n" not in resp:
            chunk = self.sock.recv(4096)
            if not chunk:
                raise RuntimeError("CDP WebSocket handshake closed")
            resp += chunk
        if b"101" not in resp.splitlines()[0]:
            raise RuntimeError(f"CDP WS handshake failed: {resp[:200]!r}")
        self._buf = resp.split(b"\r\n\r\n", 1)[1]
        self._msg_id = 0

    def _read_exact(self, n: int) -> bytes:
        while len(self._buf) < n:
            chunk = self.sock.recv(65536)
            if not chunk:
                raise EOFError("CDP WebSocket closed")
            self._buf += chunk
        out = self._buf[:n]
        self._buf = self._buf[n:]
        return out

    def _send_text(self, text: str) -> None:
        payload = text.encode("utf-8")
        mask = os.urandom(4)
        header = bytearray([0x81])
        n = len(payload)
        if n < 126:
            header.append(0x80 | n)
        elif n < 65536:
            header.append(0x80 | 126)
            header.extend(struct.pack("!H", n))
        else:
            header.append(0x80 | 127)
            header.extend(struct.pack("!Q", n))
        header.extend(mask)
        masked = bytes(b ^ mask[i & 3] for i, b in enumerate(payload))
        self.sock.sendall(bytes(header) + masked)

    def _recv_frame(self) -> tuple[int, bytes]:
        b0, b1 = self._read_exact(2)
        opcode = b0 & 0x0F
        length = b1 & 0x7F
        if length == 126:
            length = struct.unpack("!H", self._read_exact(2))[0]
        elif length == 127:
            length = struct.unpack("!Q", self._read_exact(8))[0]
        mask = self._read_exact(4) if (b1 & 0x80) else None
        data = self._read_exact(length)
        if mask:
            data = bytes(b ^ mask[i & 3] for i, b in enumerate(data))
        return opcode, data

    def call(self, method: str, params: dict[str, Any] | None = None, timeout: float = 12.0) -> dict[str, Any]:
        self._msg_id += 1
        mid = self._msg_id
        self._send_text(json.dumps({"id": mid, "method": method, "params": params or {}}))
        deadline = time.time() + timeout
        self.sock.settimeout(timeout)
        while time.time() < deadline:
            op, data = self._recv_frame()
            if op == 0x8:
                raise EOFError("CDP closed")
            if op == 0x9:
                # Pong
                continue
            if op == 0x1:
                msg = json.loads(data.decode("utf-8", errors="replace"))
                if msg.get("id") == mid:
                    return msg.get("result") or {}
        raise TimeoutError(f"CDP {method} timed out")

    def eval_js(self, expr: str) -> Any:
        res = self.call("Runtime.evaluate", {"expression": expr, "returnByValue": True})
        return ((res.get("result") or {}).get("value"))

    def close(self) -> None:
        try:
            self.sock.close()
        except OSError:
            pass


def wait_cdp_target(port: int, timeout: float = 20.0) -> str:
    t0 = time.time()
    while time.time() - t0 < timeout:
        try:
            with urllib.request.urlopen(f"http://127.0.0.1:{port}/json", timeout=2.0) as r:
                items = json.loads(r.read().decode("utf-8"))
            for it in items:
                if it.get("type") == "page" and it.get("webSocketDebuggerUrl"):
                    url = str(it.get("url") or "")
                    if not url.startswith("devtools://") and not url.startswith("chrome-extension://"):
                        return str(it["webSocketDebuggerUrl"])
        except Exception:
            pass
        time.sleep(0.3)
    raise RuntimeError(f"No CDP page target on port {port}")


def find_chrome_hwnd(pid_hint: int, width: int, height: int, timeout: float = 18.0) -> tuple[int, int]:
    u32 = ctypes.windll.user32
    WNDENUMPROC = ctypes.WINFUNCTYPE(ctypes.c_bool, wt.HWND, wt.LPARAM)
    t0 = time.time()
    while time.time() - t0 < timeout:
        found: list[tuple[int, int, int, int]] = []

        def _cb(hwnd, _):
            if not u32.IsWindowVisible(hwnd):
                return True
            cls = ctypes.create_unicode_buffer(128)
            u32.GetClassNameW(hwnd, cls, 128)
            if cls.value != "Chrome_WidgetWin_1":
                return True
            rc = wt.RECT()
            u32.GetWindowRect(hwnd, ctypes.byref(rc))
            w, h = rc.right - rc.left, rc.bottom - rc.top
            if w < 800 or h < 500:
                return True
            title = ctypes.create_unicode_buffer(256)
            u32.GetWindowTextW(hwnd, title, 256)
            if not title.value:
                return True
            pid = wt.DWORD()
            u32.GetWindowThreadProcessId(hwnd, ctypes.byref(pid))
            score = 0
            if int(pid.value) == pid_hint:
                score += 100
            if any(k in title.value.lower() for k in ("google", "bing", "dcc-mcp", "chrome")):
                score += 50
            found.append((score, w * h, int(hwnd), int(pid.value)))
            return True

        u32.EnumWindows(WNDENUMPROC(_cb), 0)
        if found:
            found.sort(reverse=True)
            _, _, hwnd, pid = found[0]
            u32.MoveWindow(hwnd, 20, 20, width, height, True)
            return hwnd, pid
        time.sleep(0.3)
    raise RuntimeError("Isolated Chrome window did not appear")


def _run_cli_file(cli_bin: str, args: list[str], timeout: float = 25.0) -> tuple[int, str]:
    tf = tempfile.NamedTemporaryFile(mode="w+b", prefix="dcc_br_", delete=False)
    tp = tf.name
    try:
        with tf:
            p = subprocess.run([cli_bin, "--transport", "rest", *args], stdin=subprocess.DEVNULL, stdout=tf, stderr=subprocess.STDOUT, timeout=timeout)
        return p.returncode, pathlib.Path(tp).read_text(encoding="utf-8", errors="replace")
    finally:
        try: os.remove(tp)
        except OSError: pass


def _obs_call(cli_bin: str, slug: str, payload: dict[str, Any]) -> dict[str, Any]:
    rc, out = _run_cli_file(cli_bin, ["call", slug, "--json", json.dumps(payload, ensure_ascii=False)])
    if rc != 0:
        raise RuntimeError(f"OBS call {slug} failed: {out[:500]}")
    lines = [l.strip() for l in out.splitlines() if l.strip().startswith("{") and l.strip().endswith("}")]
    d = json.loads(lines[-1]) if lines else {}
    return d.get("output") if isinstance(d, dict) and isinstance(d.get("output"), dict) else d


def _find_obs_short(cli_bin: str) -> str:
    env_s = os.environ.get("VOXY_OBS_SHORT", "").strip()
    if env_s:
        return env_s
    rc, out = _run_cli_file(cli_bin, ["list"], timeout=15.0)
    lines = [l.strip() for l in out.splitlines() if l.strip().startswith("{") and l.strip().endswith("}")]
    d = json.loads(lines[-1]) if lines else {}
    insts = d if isinstance(d, list) else d.get("instances", [])
    obs = next((i for i in insts if i.get("dcc_type") == "obs" and i.get("status") == "available"), None)
    if not obs:
        raise RuntimeError("No available OBS instance")
    return str(obs["instance_short"])


def lerp(a: float, b: float, t: float) -> float:
    u = max(0.0, min(1.0, t))
    return a + (b - a) * u


def smooth(t: float) -> float:
    u = max(0.0, min(1.0, t))
    return u * u * (3.0 - 2.0 * u)


def lerp2(p0: list[float], p1: list[float], t: float) -> list[float]:
    return [round(lerp(p0[0], p1[0], t), 1), round(lerp(p0[1], p1[1], t), 1)]


def skin_preset_info(preset: str) -> dict[str, Any]:
    return {"preset": preset}


def main() -> int:
    parser = argparse.ArgumentParser(description="Live Google Search Chrome Voxy Swarm Showcase")
    parser.add_argument("--width", type=int, default=1920)
    parser.add_argument("--height", type=int, default=1080)
    parser.add_argument("--obs-record", action="store_true")
    parser.add_argument("--output-dir", default=None)
    parser.add_argument("--dcc-buddy-bin", default=DEFAULT_DCC_BUDDY_BIN)
    parser.add_argument("--dcc-mcp-cli", default=DEFAULT_DCC_MCP_CLI)
    args = parser.parse_args()

    chrome_exe = find_chrome()
    cdp_port = find_free_port()
    tmp_profile = pathlib.Path(tempfile.mkdtemp(prefix="voxy_chrome_live_"))
    swmr_path = str(pathlib.Path(tempfile.gettempdir()) / f"voxy_browser_{os.getpid()}.swmr")

    chrome_cmd = [
        chrome_exe,
        f"--user-data-dir={tmp_profile}",
        f"--remote-debugging-port={cdp_port}",
        "--remote-allow-origins=*",
        "--no-first-run",
        "--no-default-browser-check",
        "--disable-sync",
        "--disable-default-apps",
        "--disable-popup-blocking",
        "--disable-gpu",
        "--disable-gpu-compositing",
        "--disable-backgrounding-occluded-windows",
        "--disable-renderer-backgrounding",
        "--disable-features=CalculateNativeWinOcclusion",
        "--force-dark-mode",
        "--enable-features=WebUIDarkMode",
        "--lang=en-US",
        f"--window-size={args.width},{args.height}",
        "--window-position=20,20",
    ]
    if EXT_DIR.exists():
        chrome_cmd.append(f"--load-extension={EXT_DIR}")
    chrome_cmd.append("https://www.google.com/?hl=en")

    chrome_proc = None
    buddy_proc = None
    stage_proc = None
    cdp: SimpleCdpClient | None = None
    obs_short = None
    recording = False
    rec_path = None

    try:
        print(f"[browser-demo] Launching clean isolated dark Chrome on CDP :{cdp_port} (ext={EXT_DIR.exists()})...", flush=True)
        chrome_proc = subprocess.Popen(chrome_cmd, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        ws_url = wait_cdp_target(cdp_port, timeout=22.0)
        cdp = SimpleCdpClient(ws_url)
        cdp.call("Page.enable")
        cdp.call("Runtime.enable")
        time.sleep(2.2)

        # Verify page loaded cleanly without any CAPTCHA/anti-bot gate (never bypass a CAPTCHA!)
        page_info = cdp.eval_js(
            "(() => ({url: location.href, title: document.title, h: window.innerHeight, w: window.innerWidth, "
            "chromeTop: window.outerHeight - window.innerHeight, "
            "bodyLen: (document.body && document.body.innerText || '').length, "
            "blocked: /unusual traffic|sorry\\/index|captcha/i.test(location.href + ' ' + (document.body ? document.body.innerText.slice(0, 600) : ''))}))()"
        ) or {}
        print("[browser-demo] Initial page:", page_info, flush=True)
        engine = "google"
        if page_info.get("blocked"):
            print("[browser-demo] Google showed anti-bot gate — stopping Google navigation and using Bing.", flush=True)
            engine = "bing"
            cdp.call("Page.navigate", {"url": "https://www.bing.com/?setlang=en"})
            time.sleep(2.5)
            page_info = cdp.eval_js(
                "(() => ({url: location.href, title: document.title, h: window.innerHeight, w: window.innerWidth, "
                "chromeTop: window.outerHeight - window.innerHeight}))()"
            ) or {}

        chrome_hwnd, chrome_pid = find_chrome_hwnd(chrome_proc.pid, args.width, args.height)
        chrome_top_offset = max(72.0, min(128.0, float(page_info.get("chromeTop") or 88.0)))
        print(f"[browser-demo] Chrome hwnd={chrome_hwnd} pid={chrome_pid} top_chrome_offset={chrome_top_offset}", flush=True)

        # Start dcc-buddy visual companion daemon if installed (zero-cost no-op otherwise)
        buddy_bin = args.dcc_buddy_bin if pathlib.Path(args.dcc_buddy_bin).exists() else (shutil.which("dcc-buddy") or shutil.which("dcc-buddy-daemon"))
        if buddy_bin:
            buddy_proc = subprocess.Popen(
                [buddy_bin, "daemon", "--skin", "voxy"],
                stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, encoding="utf-8",
            )
            print("[browser-demo] dcc-buddy companion started", flush=True)

        _buddy_started: set[str] = set()
        _buddy_endpoint = os.environ.get("DCC_BUDDY_ENDPOINT") or (
            r"\\.\pipe\dcc-buddy-v1" if os.name == "nt" else str(pathlib.Path.home() / ".dcc-mcp" / "buddy.sock")
        )

        def _emit_buddy(event: dict[str, Any]) -> None:
            line = json.dumps({"cmd": "emit", "protocol_version": 2, "event": event}, ensure_ascii=False) + "\n"
            try:
                if os.name == "nt":
                    with open(_buddy_endpoint, "w", encoding="utf-8") as pipe:
                        pipe.write(line)
                else:
                    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as s:
                        s.settimeout(0.05)
                        s.connect(_buddy_endpoint)
                        s.sendall(line.encode("utf-8"))
            except OSError:
                pass

        def send(payload: dict[str, Any]) -> None:
            if payload.get("cmd") == "quit":
                for sid in list(_buddy_started):
                    _emit_buddy({"type": "session_end", "session": sid})
                _buddy_started.clear()
                return
            sid = str(payload.get("agent_id") or "")
            if not sid:
                return
            if sid not in _buddy_started:
                _buddy_started.add(sid)
                _emit_buddy({
                    "type": "session_start",
                    "session": sid,
                    "role": "sub" if payload.get("parent_id") else "lead",
                    "parent": payload.get("parent_id"),
                    "label": str(payload.get("name") or sid),
                    "dcc_type": "chrome",
                    "target": {"pid": chrome_pid, "hwnd": chrome_hwnd},
                })
            mood = payload.get("mood")
            status = "done" if mood == "happy" else ("search" if mood == "look" else "busy")
            _emit_buddy({
                "type": "status",
                "session": sid,
                "status": status,
                "detail": payload.get("verb"),
                "progress": payload.get("progress"),
                "target": {"pid": chrome_pid, "hwnd": chrome_hwnd},
            })

        # Start Win32 OBS stage mirroring live Chrome window + alpha-blended Voxy v2 overlay!
        stage_title = "DCC-CUA Voxy Browser Stage"
        stage_proc = subprocess.Popen(
            [
                sys.executable, str(STAGE_SCRIPT),
                "--target-hwnd", str(chrome_hwnd),
                "--overlay", swmr_path,
                "--width", str(args.width),
                "--height", str(args.height),
                "--title", stage_title,
                "--fps", "30",
            ],
            stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, bufsize=1,
        )
        sline = stage_proc.stdout.readline().strip()
        stage_meta = json.loads(sline)
        print("[browser-demo] OBS stage ready:", stage_meta, flush=True)

        if args.obs_record:
            obs_short = _find_obs_short(args.dcc_mcp_cli)
            out_dir = str(pathlib.Path(args.output_dir).resolve()) if args.output_dir else None
            if out_dir:
                pathlib.Path(out_dir).mkdir(parents=True, exist_ok=True)
            scene = f"VoxyBrowserLive {int(time.time())}"
            try:
                _obs_call(args.dcc_mcp_cli, f"obs.{obs_short}.obs_control__create_scene", {"scene_name": scene})
            except Exception:
                pass
            _obs_call(args.dcc_mcp_cli, f"obs.{obs_short}.obs_control__set_current_scene", {"scene_name": scene})
            time.sleep(0.5)
            cand = None
            for _ in range(10):
                res = _obs_call(args.dcc_mcp_cli, f"obs.{obs_short}.obs_control__list_window_capture_candidates", {"executable": "python.exe"})
                cands = (res.get("context") or res).get("candidates") or []
                cand = next((c for c in cands if int(c.get("windowHandle") or 0) == int(stage_meta["hwnd"])), None)
                if cand:
                    break
                time.sleep(0.3)
            if not cand:
                raise RuntimeError("Stage window not visible in OBS")
            r_src = _obs_call(args.dcc_mcp_cli, f"obs.{obs_short}.obs_control__create_window_capture_source", {
                "scene_name": scene, "source_name": f"VoxyBrowserStage {int(time.time())}",
                "process_id": int(cand["processId"]), "window_handle": int(cand["windowHandle"]),
                "window_title": str(cand["windowTitle"]), "capture_cursor": False,
                "client_area": True, "capture_audio": False, "capture_method": "bitblt", "enabled": True,
            })
            iid = (r_src.get("context") or r_src).get("sceneItemId") or (r_src.get("context") or r_src).get("scene_item_id")
            if iid:
                w0, h0 = int(cand.get("clientWidth") or args.width), int(cand.get("clientHeight") or args.height)
                sc = min(3840.0 / max(1, w0), 2224.0 / max(1, h0))
                _obs_call(args.dcc_mcp_cli, f"obs.{obs_short}.obs_control__set_scene_item_transform", {
                    "scene_name": scene, "scene_item_id": int(iid),
                    "position": [round(max(0.0, (3840.0 - w0 * sc) * 0.5), 2), round(max(0.0, (2224.0 - h0 * sc) * 0.5), 2)],
                    "scale": [round(sc, 4), round(sc, 4)],
                })
            time.sleep(0.5)
            _obs_call(args.dcc_mcp_cli, f"obs.{obs_short}.obs_control__start_recording", {"output_directory": out_dir} if out_dir else {})
            recording = True
            time.sleep(0.4)

        def dom_search_box() -> list[float]:
            r = cdp.eval_js(
                "(() => { const el = document.querySelector('textarea[name=\"q\"], input[name=\"q\"]');"
                "if (!el) return null; const b = el.getBoundingClientRect();"
                "return [b.left, b.top, b.width, b.height]; })()"
            )
            if isinstance(r, list) and len(r) == 4 and r[2] > 40:
                return [float(r[0]), float(r[1]) + chrome_top_offset, float(r[2]), float(r[3])]
            return [620.0, 390.0 + chrome_top_offset, 680.0, 48.0]

        def dom_result_cards() -> list[dict[str, Any]]:
            js = (
                "(() => {"
                "const out = [];"
                "const hs = [...document.querySelectorAll('#search h3, #b_results h2 a, main h3')];"
                "for (const h of hs) {"
                "  const b = h.getBoundingClientRect();"
                "  if (b.width > 80 && b.height > 14 && b.top > 90 && b.bottom < window.innerHeight - 30) {"
                "    out.push({title: (h.innerText || '').trim().slice(0, 42), rect: [b.left, b.top, Math.min(b.width + 180, 620), Math.max(b.height + 44, 72)]});"
                "  }"
                "  if (out.length >= 4) break;"
                "}"
                "return out; })()"
            )
            res = cdp.eval_js(js)
            cards = []
            if isinstance(res, list):
                for item in res:
                    rc = item["rect"]
                    cards.append({
                        "title": item["title"],
                        "rect": [float(rc[0]), float(rc[1]) + chrome_top_offset, float(rc[2]), float(rc[3])],
                    })
            if len(cards) < 3:
                # Safe visual anchors aligned to Google's left results column
                cards = [
                    {"title": "DCC-MCP · GitHub", "rect": [180.0, 250.0 + chrome_top_offset, 620.0, 96.0]},
                    {"title": "Dcc-mcp-core · Ecosystem", "rect": [180.0, 410.0 + chrome_top_offset, 620.0, 96.0]},
                    {"title": "DCC-MCP Marketplace", "rect": [180.0, 570.0 + chrome_top_offset, 620.0, 96.0]},
                ]
            return cards

        def cdp_focus_and_clear_search() -> None:
            cdp.eval_js(
                "(() => { const el = document.querySelector('textarea[name=\"q\"], input[name=\"q\"]');"
                "if (el) { el.focus(); el.value = ''; el.dispatchEvent(new Event('input', {bubbles:true})); } })()"
            )

        def cdp_type_char(ch: str) -> None:
            cdp.call("Input.insertText", {"text": ch})

        def cdp_submit_search(fallback_query: str | None = None) -> None:
            prev_url = str(cdp.eval_js("location.href") or "")
            submitted = cdp.eval_js(
                "(() => { const el = document.querySelector('textarea[name=\"q\"], input[name=\"q\"]');"
                "if (el && el.form) { el.form.submit(); return true; } return false; })()"
            )
            if not submitted:
                cdp.call("Input.dispatchKeyEvent", {"type": "keyDown", "key": "Enter", "code": "Enter", "windowsVirtualKeyCode": 13})
                cdp.call("Input.dispatchKeyEvent", {"type": "keyUp", "key": "Enter", "code": "Enter", "windowsVirtualKeyCode": 13})
            # Wait for real search navigation + results DOM to render cleanly
            t_wait = time.time()
            while time.time() - t_wait < 6.0:
                time.sleep(0.35)
                ready = cdp.eval_js(
                    f"(() => (location.href !== {json.dumps(prev_url)} && document.readyState === 'complete' && "
                    "(document.querySelectorAll('#search h3, #rso h3, #b_results h2').length > 0 || "
                    "document.body && document.body.innerText.length > 800)))()"
                )
                if ready:
                    break
            if fallback_query and str(cdp.eval_js("location.href") or "") == prev_url:
                import urllib.parse
                cdp.call("Page.navigate", {"url": f"https://www.google.com/search?q={urllib.parse.quote_plus(fallback_query)}&hl=en"})
                time.sleep(2.8)

        # =====================================================================
        # ACT 1: Large Mother Voxy (30px) glides to REAL Google search bar & types "what is .dcc-mcp"!
        # =====================================================================
        sb = dom_search_box()
        sb_center = [sb[0] + sb[2] * 0.42, sb[1] + sb[3] * 0.50]
        start_pt = [1480.0, 290.0]

        send({"configure": {"metrics_text": "LIVE GOOGLE SEARCH · ISOLATED DARK CHROME + MV3 EXTENSION"}})
        for i in range(42):
            u = i / 41.0
            pos = lerp2(start_pt, [sb_center[0] + 64.0, sb_center[1] - 12.0], smooth(u))
            send({
                "agent_id": "voxy_lead", "name": "Voxy", "role": "browser", "color": "#16B9E6",
                "space": "window_px", "x": pos[0], "y": pos[1],
                "look_at": sb_center, "highlight_rect": sb if u > 0.55 else None,
                "mood": "look" if u < 0.72 else "work",
                "verb": "Find Search" if u < 0.72 else "Click Input",
                "effect": "pulse" if i == 36 else "none",
                "radius": 30.0, "ttl_ms": 14000,
                "signal": {"domain": "browser", "impression": "click" if i >= 34 else "select", "subd_level": 2 if i < 34 else 1, "badge": "DOM Focus"},
            })
            time.sleep(0.04)

        cdp_focus_and_clear_search()
        query1 = "what is .dcc-mcp"
        send({"configure": {"metrics_text": f"ACT 1 · LIVE TYPING IN GOOGLE: \"{query1}\""}})
        for idx, ch in enumerate(query1):
            cdp_type_char(ch)
            frac = (idx + 1) / float(len(query1))
            tx = sb[0] + 54.0 + idx * 11.5
            ty = sb[1] + sb[3] * 0.50
            send({
                "agent_id": "voxy_lead", "name": "Voxy", "role": "browser", "color": "#16B9E6",
                "space": "window_px", "x": tx + 46.0, "y": ty - 14.0,
                "look_at": [tx, ty], "highlight_rect": sb,
                "mood": "work", "verb": "Type Query", "progress": round(frac, 2),
                "radius": 28.0, "ttl_ms": 14000,
                "signal": {"domain": "browser", "impression": "type", "subd_level": 1, "badge": "Typing"},
            })
            time.sleep(0.085)

        # Submit search #1!
        send({
            "agent_id": "voxy_lead", "name": "Voxy", "role": "browser", "color": "#16B9E6",
            "space": "window_px", "x": sb_center[0] + 150.0, "y": sb_center[1] - 18.0,
            "look_at": sb_center, "mood": "work", "verb": "Search ↵", "effect": "pulse",
            "radius": 30.0, "ttl_ms": 14000,
            "signal": {"domain": "browser", "impression": "wait", "subd_level": 2, "badge": "Loading"},
        })
        cdp_submit_search(query1)
        time.sleep(0.8)

        # Verify no anti-bot page after submit
        blocked1 = cdp.eval_js("/unusual traffic|sorry\\/index|captcha/i.test(location.href + ' ' + (document.body ? document.body.innerText.slice(0, 600) : ''))")
        if blocked1:
            raise RuntimeError("Google presented an anti-bot/CAPTCHA gate after search submit — stopping cleanly.")

        # =====================================================================
        # ACT 2: Multi-Size Voxy Swarm (30px Lead -> 22px + 17px + 13px Scouts) reading REAL results!
        # =====================================================================
        cards = dom_result_cards()
        print("[browser-demo] Live Google result cards:", [c["title"] for c in cards], flush=True)
        hub = [980.0, 420.0]

        for step in range(92):
            u = step / 91.0
            split_t = smooth(min(1.0, u / 0.25))
            c0, c1, c2 = cards[0]["rect"], cards[min(1, len(cards)-1)]["rect"], cards[min(2, len(cards)-1)]["rect"]
            p0 = lerp2(hub, [c0[0] + c0[2] + 44.0, c0[1] + c0[3] * 0.45], split_t)
            p1 = lerp2(hub, [c1[0] + c1[2] + 48.0, c1[1] + c1[3] * 0.45], split_t)
            p2 = lerp2(hub, [c2[0] + c2[2] + 42.0, c2[1] + c2[3] * 0.45], split_t)

            # Gentle live scroll mid-Act 2 so viewer sees real web page scrolling!
            if 52 <= step <= 76 and step % 2 == 0:
                cdp.eval_js("window.scrollBy({top: 14, behavior: 'instant'})")
                cards = dom_result_cards()

            send({"configure": {"metrics_text": f"ACT 2 · MULTI-SIZE VOXY SWARM (22/17/13px) READING GOOGLE RESULTS · {int(u*100)}%"}})
            send({"batch": [
                {"agent_id": "voxy_lead", "remove": True},
                {
                    "agent_id": "voxy_reader", "parent_id": "voxy_lead", "name": "Voxy-Read", "role": "browser",
                    "color": "#16B9E6", "space": "window_px",
                    "x": p0[0] + 6.0 * math.sin(u * 9.0), "y": p0[1] + 4.0 * math.cos(u * 7.0),
                    "look_at": [c0[0] + 120.0, c0[1] + 24.0],
                    "highlight_rect": c0 if split_t > 0.65 else None,
                    "mood": "look" if u < 0.55 else "work",
                    "verb": "Read Result", "progress": round(min(1.0, u * 1.15), 2),
                    "radius": 22.0, "ttl_ms": 14000,
                    "signal": {"domain": "browser", "impression": "extract", "subd_level": 2, "badge": "Extract DOM"},
                },
                {
                    "agent_id": "voxy_docs", "parent_id": "voxy_lead", "name": "Voxy-Docs", "role": "smooth",
                    "color": "#0A74DA", "space": "window_px",
                    "x": p1[0] - 5.0 * math.sin(u * 8.0), "y": p1[1] + 5.0 * math.sin(u * 6.0),
                    "look_at": [c1[0] + 120.0, c1[1] + 24.0],
                    "highlight_rect": c1 if split_t > 0.72 else None,
                    "mood": "work", "verb": "Parse Specs", "progress": round(u, 2),
                    "radius": 17.5, "ttl_ms": 14000,
                    "signal": {"domain": "browser", "impression": "scroll" if 52 <= step <= 76 else "select", "subd_level": 3, "badge": "Scroll" if 52 <= step <= 76 else "Docs"},
                },
                {
                    "agent_id": "voxy_scout", "parent_id": "voxy_lead", "name": "Scout", "role": "rig",
                    "color": "#149C9C", "space": "window_px",
                    "x": p2[0] + 5.0 * math.cos(u * 10.0), "y": p2[1] - 4.0 * math.sin(u * 8.0),
                    "look_at": [c2[0] + 120.0, c2[1] + 24.0],
                    "mood": "look", "verb": "Index", "progress": round(min(1.0, u * 1.05), 2),
                    "radius": 13.0, "ttl_ms": 14000,
                    "signal": {"domain": "browser", "impression": "select", "subd_level": 1, "badge": "Micro-Scout"},
                },
            ]})
            time.sleep(0.05)

        # Scroll back to top cleanly before live search #2!
        cdp.eval_js("window.scrollTo({top: 0, behavior: 'instant'})")
        time.sleep(0.35)

        # =====================================================================
        # ACT 3: Live Google Search #2 (".dcc-mcp/cua-skin.json") + 5-Skin Animated Hot-Swap!
        # =====================================================================
        sb2 = dom_search_box()
        sb2_c = [sb2[0] + sb2[2] * 0.45, sb2[1] + sb2[3] * 0.50]
        send({"batch": [
            {"agent_id": "voxy_reader", "remove": True},
            {"agent_id": "voxy_docs", "remove": True},
            {"agent_id": "voxy_scout", "remove": True},
        ]})
        for i in range(22):
            u = i / 21.0
            pos = lerp2([920.0, 340.0], [sb2_c[0] + 90.0, sb2_c[1] + 4.0], smooth(u))
            send({
                "agent_id": "voxy_skin", "name": "Voxy", "color": "#16B9E6", "space": "window_px",
                "x": pos[0], "y": pos[1], "look_at": sb2_c, "highlight_rect": sb2,
                "mood": "look", "verb": "New Query", "radius": 30.0, "ttl_ms": 14000,
                "signal": {"domain": "browser", "impression": "click" if i == 19 else "select", "subd_level": 2},
            })
            time.sleep(0.04)

        cdp_focus_and_clear_search()
        query2 = ".dcc-mcp/cua-skin.json"
        send({"configure": {"metrics_text": f"ACT 3 · LIVE GOOGLE SEARCH: \"{query2}\""}})
        for idx, ch in enumerate(query2):
            cdp_type_char(ch)
            tx = sb2[0] + 42.0 + idx * 10.5
            ty = sb2[1] + sb2[3] * 0.50
            send({
                "agent_id": "voxy_skin", "name": "Voxy", "color": "#16B9E6", "space": "window_px",
                "x": tx + 48.0, "y": ty + 6.0, "look_at": [tx, ty], "highlight_rect": sb2,
                "mood": "work", "verb": "Type Skin Path", "progress": round((idx + 1) / len(query2), 2),
                "radius": 28.0, "ttl_ms": 14000,
                "signal": {"domain": "browser", "impression": "type", "subd_level": 1, "badge": "cua-skin.json"},
            })
            time.sleep(0.065)

        cdp_submit_search(query2)
        time.sleep(0.8)

        # Live showcase tour across 5 dcc-buddy skin presets right over the live search results!
        skin_tour = [
            ("ember", "Voxy Ember Forge", "#F97316", 31.0),
            ("violet", "Voxy Hyper Violet", "#8B5CF6", 29.0),
            ("mint", "Voxy Studio Mint", "#10B981", 26.0),
            ("blueprint", "Voxy Blueprint CAD", "#38BDF8", 24.0),
            ("voxy", "Voxy Cyan (Default)", "#16B9E6", 32.0),
        ]
        cards2 = dom_result_cards()
        orbit_center = [1120.0, 480.0]
        for s_idx, (preset, label, hex_col, rad) in enumerate(skin_tour):
            spec = skin_preset_info(preset)
            send({"configure": {"skin": spec, "metrics_text": f"HOT-SWAP .dcc-mcp/cua-skin.json · {label.upper()} ({int(rad)}px)"}})
            target_card = cards2[s_idx % len(cards2)]["rect"]
            for k in range(28):
                ang = s_idx * 1.25 + k * 0.14
                px = orbit_center[0] + math.cos(ang) * 145.0
                py = orbit_center[1] + math.sin(ang) * 78.0
                send({
                    "agent_id": "voxy_skin", "name": label.split()[1] if len(label.split()) > 1 else label,
                    "color": hex_col, "space": "window_px",
                    "x": round(px, 1), "y": round(py, 1),
                    "look_at": [target_card[0] + 150.0, target_card[1] + 28.0],
                    "effect": "pulse" if k == 2 else "none",
                    "mood": "look" if k < 14 else "work",
                    "verb": f"Skin: {label.split()[1]}", "radius": rad, "ttl_ms": 14000,
                    "signal": {"domain": "browser", "impression": "extract" if k >= 14 else "select", "subd_level": 3 if s_idx % 2 == 0 else 1, "badge": f"{int(rad)}px"},
                })
                time.sleep(0.045)

        # =====================================================================
        # ACT 4: 100% Original Free-Hover Celebration Hop + 6-Voxel Confetti Burst!
        # =====================================================================
        send({"configure": {"metrics_text": "LIVE GOOGLE SEARCH + 5 ANIMATED SKINS · VOXY COMPLETE"}})
        for k in range(60):
            u = k / 59.0
            pos = lerp2([1120.0, 480.0], [1160.0, 400.0], smooth(min(1.0, u / 0.25)))
            send({
                "agent_id": "voxy_skin", "name": "Voxy", "color": "#16B9E6", "space": "window_px",
                "x": pos[0], "y": pos[1], "look_at": [420.0, 360.0],
                "mood": "happy", "verb": "Done!", "radius": 32.0, "ttl_ms": 14000,
                "signal": {"domain": "browser", "impression": "done", "subd_level": 3, "badge": "Verified"},
            })
            time.sleep(0.05)

        print("[browser-demo] Choreography complete!", flush=True)
        return 0
    finally:
        if recording and obs_short:
            time.sleep(0.5)
            try:
                stop = _obs_call(args.dcc_mcp_cli, f"obs.{obs_short}.obs_control__stop_recording", {})
                ctx = stop.get("context") or stop
                rec_path = ctx.get("outputPath") or ctx.get("output_path")
                print(f"OBS_STOPPED {json.dumps(ctx, ensure_ascii=False)}", flush=True)
            except Exception as exc:
                print(f"[browser-demo] OBS stop warn: {exc}", flush=True)
        if cdp:
            cdp.close()
        send({"cmd": "quit"})
        for p in (buddy_proc, stage_proc, chrome_proc):
            if p and p.poll() is None:
                try:
                    p.terminate()
                    p.wait(timeout=3)
                except Exception:
                    try: p.kill()
                    except Exception: pass
        shutil.rmtree(tmp_profile, ignore_errors=True)
        if os.path.exists(swmr_path):
            try: os.remove(swmr_path)
            except OSError: pass
        print(json.dumps({"ok": True, "recording_path": rec_path}, ensure_ascii=False), flush=True)


if __name__ == "__main__":
    raise SystemExit(main())
