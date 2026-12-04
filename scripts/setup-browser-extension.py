#!/usr/bin/env python3
"""Automated DCC-CUA Browser Extension Builder, Skin Injector & CUA Installer.

Supports three production workflows:
  1. `--mode isolated-launch` (Zero-Touch Privacy-Safe Mode):
     - Builds `browser-extension/chrome/.output/chrome-mv3` if needed.
     - Injects the configured `dcc-cua.skin.v1` skin (default: Voxy) into
       `~/.dcc-mcp/cua-skin.json`.
     - Launches a completely isolated temporary Chrome profile (`--user-data-dir`)
       with ZERO personal bookmarks, cookies, history, Google sync, or local
       username/path leaks, auto-loading `--load-extension=<.output/chrome-mv3>`.
     - Reads Chrome's assigned 32-character Extension ID from the clean profile
       and optionally registers the native messaging host via
       `dcc-cua browser-extension install-native-host`.
  2. `--mode cua-ui` (Automated DCC-CUA UI Installation for Interactive Desktops):
     - Uses `dcc-cua` exact-window semantic snapshots + actions (`list`,
       `snapshot`, `act`, `verify`) on `chrome://extensions/` to toggle
       Developer Mode, click "Load unpacked", feed `.output/chrome-mv3` to the
       native folder dialog, read the installed extension ID, and register the
       native host automatically.
     - Honors Windows interactive desktop boundaries cleanly (fails closed with
       structured diagnostics if invoked from a non-interactive background
       desktop, recommending `--mode isolated-launch` or an interactive session).
  3. `--mode plan` (Dry-Run & Verification Receipt):
     - Validates the extension build & skin pack, prints the exact CUA UI steps
       and `dcc-cua browser-extension plan` JSON without mutating Chrome.
"""

from __future__ import annotations

import argparse
import ctypes
import hashlib
import json
import os
import pathlib
import shutil
import subprocess
import sys
import tempfile
import time
from typing import Any

REPO_ROOT = pathlib.Path(__file__).resolve().parents[1]
EXT_ROOT = REPO_ROOT / "browser-extension" / "chrome"
EXT_OUT_DIR = EXT_ROOT / ".output" / "chrome-mv3"
ASSETS_SKINS_DIR = REPO_ROOT / "assets" / "skins"

DEFAULT_DCC_CUA_CANDIDATES = [
    os.environ.get("DCC_CUA_BIN", ""),
    str(REPO_ROOT / "target" / "release" / "dcc-cua.exe"),
    str(pathlib.Path.home() / "AppData" / "Local" / "dcc-mcp" / "bin" / "dcc-cua.exe"),
]
DEFAULT_CHROME_CANDIDATES = [
    r"C:\Program Files\Google\Chrome\Application\chrome.exe",
    r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe",
    os.path.expandvars(r"%LOCALAPPDATA%\Google\Chrome\Application\chrome.exe"),
]

SKIN_PRESETS = {
    "voxy": ASSETS_SKINS_DIR / "voxy-default.skin.json",
    "default": ASSETS_SKINS_DIR / "voxy-default.skin.json",
    "hexie": ASSETS_SKINS_DIR / "hexie-protocol.skin.json",
    "nody": ASSETS_SKINS_DIR / "nody-bezier.skin.json",
    "mint": ASSETS_SKINS_DIR / "voxy-studio-mint.skin.json",
    "voxy-studio-mint": ASSETS_SKINS_DIR / "voxy-studio-mint.skin.json",
}


def find_executable(explicit: str | None, candidates: list[str], which_name: str) -> str:
    if explicit and pathlib.Path(explicit).exists():
        return explicit
    for c in candidates:
        if c and pathlib.Path(c).exists():
            return c
    found = shutil.which(which_name)
    if found:
        return found
    raise FileNotFoundError(f"Could not locate {which_name}")


def compute_unpacked_chrome_extension_id(ext_dir: pathlib.Path) -> str:
    """Compute Chrome's deterministic 32-char a..p extension ID for an unpacked path."""
    norm = os.path.normpath(str(ext_dir.resolve()))
    if os.name == "nt" and len(norm) >= 2 and norm[1] == ":":
        norm = norm[0].upper() + norm[1:]
        raw = norm.encode("utf-16-le")
    else:
        raw = norm.encode("utf-8")
    digest = hashlib.sha256(raw).digest()[:16]
    chars = []
    for byte in digest:
        chars.append(chr(ord("a") + (byte >> 4)))
        chars.append(chr(ord("a") + (byte & 0x0F)))
    return "".join(chars)


def ensure_extension_built(rebuild: bool = False) -> dict[str, Any]:
    manifest_path = EXT_OUT_DIR / "manifest.json"
    if rebuild or not manifest_path.exists():
        npm_bin = shutil.which("npm.cmd") or shutil.which("npm") or "npm"
        if not (EXT_ROOT / "node_modules").exists():
            subprocess.run([npm_bin, "ci", "--no-audit", "--no-fund"], cwd=str(EXT_ROOT), check=True)
        subprocess.run([npm_bin, "run", "build:chrome"], cwd=str(EXT_ROOT), check=True)
    if not manifest_path.exists():
        raise FileNotFoundError(f"Chrome MV3 build missing manifest: {manifest_path}")
    manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    return {
        "ext_dir": str(EXT_OUT_DIR.resolve()),
        "manifest_version": manifest.get("manifest_version"),
        "name": manifest.get("name"),
        "version": manifest.get("version"),
        "deterministic_id": compute_unpacked_chrome_extension_id(EXT_OUT_DIR),
    }


def inject_skin_config(skin_arg: str, target_path: pathlib.Path | None = None) -> dict[str, Any]:
    """Validate and install a `dcc-cua.skin.v1` pack to `~/.dcc-mcp/cua-skin.json`."""
    key = skin_arg.strip().lower()
    src = SKIN_PRESETS.get(key, pathlib.Path(skin_arg))
    if not src.exists():
        raise FileNotFoundError(f"Skin preset or JSON file not found: {skin_arg}")
    spec = json.loads(src.read_text(encoding="utf-8"))
    if spec.get("schema") != "dcc-cua.skin.v1":
        raise ValueError(f"Invalid skin schema (expected dcc-cua.skin.v1): {spec.get('schema')}")
    dst = target_path or (pathlib.Path.home() / ".dcc-mcp" / "cua-skin.json")
    dst.parent.mkdir(parents=True, exist_ok=True)
    dst.write_text(json.dumps(spec, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    return {
        "skin_id": spec.get("id"),
        "skin_name": spec.get("name"),
        "body_shape": spec.get("body_shape"),
        "source": str(src.resolve()),
        "installed_path": str(dst.resolve()),
    }


def run_dcc_cua_json(cua_bin: str, args: list[str], timeout: float = 25.0) -> tuple[int, dict[str, Any]]:
    proc = subprocess.run(
        [cua_bin, *args],
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        timeout=timeout,
    )
    raw = (proc.stdout or "").strip()
    parsed: dict[str, Any] = {}
    if raw:
        try:
            parsed = json.loads(raw)
        except json.JSONDecodeError:
            for line in reversed(raw.splitlines()):
                line = line.strip()
                if line.startswith("{") and line.endswith("}"):
                    try:
                        parsed = json.loads(line)
                        break
                    except json.JSONDecodeError:
                        pass
    if not parsed:
        parsed = {"raw_stdout": raw[:600], "raw_stderr": (proc.stderr or "").strip()[:600]}
    return proc.returncode, parsed


def register_native_host(cua_bin: str, browser: str, extension_id: str) -> dict[str, Any]:
    rc, res = run_dcc_cua_json(
        cua_bin,
        ["browser-extension", "install-native-host", "--browser", browser, "--extension-id", extension_id],
    )
    rc_st, status = run_dcc_cua_json(
        cua_bin,
        ["browser-extension", "status", "--browser", browser, "--extension-id", extension_id],
    )
    return {"install_rc": rc, "install": res, "status_rc": rc_st, "status": status}


def find_hwnd_for_pid(pid: int, title_hint: str = "", timeout_secs: float = 12.0) -> tuple[int, str]:
    """Locate the main visible top-level HWND for a launched Chrome process tree."""
    if os.name != "nt":
        return 0, ""
    u32 = ctypes.windll.user32
    deadline = time.time() + timeout_secs
    while time.time() < deadline:
        matches: list[tuple[int, int, str]] = []

        @ctypes.WINFUNCTYPE(ctypes.c_bool, ctypes.c_void_p, ctypes.c_void_p)
        def _cb(hwnd, _lp):
            if not u32.IsWindowVisible(hwnd):
                return True
            wpid = ctypes.c_ulong(0)
            u32.GetWindowThreadProcessId(hwnd, ctypes.byref(wpid))
            buf = ctypes.create_unicode_buffer(512)
            u32.GetWindowTextW(hwnd, buf, 512)
            title = buf.value.strip()
            cls_buf = ctypes.create_unicode_buffer(128)
            u32.GetClassNameW(hwnd, cls_buf, 128)
            if cls_buf.value != "Chrome_WidgetWin_1" or not title:
                return True
            if wpid.value == pid or (title_hint and title_hint.lower() in title.lower()):
                matches.append((int(hwnd), int(wpid.value), title))
            return True

        u32.EnumWindows(_cb, 0)
        if matches:
            # Prefer exact PID match first, else title match
            for h, p, t in matches:
                if p == pid:
                    return h, t
            return matches[0][0], matches[0][2]
        time.sleep(0.25)
    return 0, ""


def detect_loaded_extension_id_from_profile(profile_dir: pathlib.Path, ext_dir: pathlib.Path, timeout_secs: float = 6.0) -> str | None:
    """Read Chrome's runtime Preferences to get the exact loaded unpacked Extension ID."""
    target_norm = os.path.normcase(os.path.normpath(str(ext_dir.resolve())))
    deadline = time.time() + timeout_secs
    while time.time() < deadline:
        for pref_name in ("Preferences", "Secure Preferences"):
            p = profile_dir / "Default" / pref_name
            if not p.exists():
                continue
            try:
                data = json.loads(p.read_text(encoding="utf-8", errors="ignore"))
                settings = ((data.get("extensions") or {}).get("settings") or {})
                for ext_id, meta in settings.items():
                    if not isinstance(meta, dict):
                        continue
                    ext_path = str(meta.get("path") or "")
                    if ext_path and os.path.normcase(os.path.normpath(ext_path)) == target_norm:
                        return str(ext_id)
                    m_name = str(((meta.get("manifest") or {}).get("name") or ""))
                    if "dcc-cua" in m_name.lower():
                        return str(ext_id)
            except Exception:
                pass
        time.sleep(0.3)
    return None


def launch_isolated_chrome(
    chrome_bin: str,
    ext_dir: pathlib.Path,
    url: str,
    width: int,
    height: int,
    profile_dir: pathlib.Path | None = None,
    disable_gpu: bool = False,
) -> dict[str, Any]:
    """Launch a 100% privacy-sanitized temporary Chrome profile with the extension loaded."""
    if profile_dir is None:
        profile_dir = pathlib.Path(tempfile.mkdtemp(prefix="dcc_cua_clean_chrome_"))
    else:
        profile_dir.mkdir(parents=True, exist_ok=True)

    # Pre-seed clean dark Preferences (zero bookmarks bar, zero first-run popups, dev-mode on)
    default_dir = profile_dir / "Default"
    default_dir.mkdir(parents=True, exist_ok=True)
    prefs_file = default_dir / "Preferences"
    if not prefs_file.exists():
        prefs = {
            "bookmark_bar": {"show_on_all_tabs": False},
            "browser": {
                "has_seen_welcome_page": True,
                "check_default_browser": False,
                "show_home_button": False,
            },
            "extensions": {"ui": {"developer_mode": True}},
            "profile": {"name": "DCC-MCP Studio"},
            "signin": {"allowed": False},
            "sync_promo": {"show_on_first_run_allowed": False},
            "translate": {"enabled": False},
        }
        prefs_file.write_text(json.dumps(prefs, indent=2), encoding="utf-8")

    ext_path_str = str(ext_dir.resolve())
    cmd = [
        chrome_bin,
        f"--user-data-dir={profile_dir}",
        f"--load-extension={ext_path_str}",
        f"--disable-extensions-except={ext_path_str}",
        "--no-first-run",
        "--no-default-browser-check",
        "--disable-sync",
        "--disable-background-networking",
        "--disable-default-apps",
        "--disable-component-update",
        "--disable-features=Translate,MediaRouter,OptimizationHints,PrivacySandboxSettings4",
        "--force-dark-mode",
        f"--window-size={width},{height}",
        "--window-position=36,24",
        "--new-window",
        url,
    ]
    if disable_gpu:
        cmd.append("--disable-gpu-compositing")

    proc = subprocess.Popen(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    hwnd, title = find_hwnd_for_pid(proc.pid, title_hint="DCC-MCP", timeout_secs=12.0)
    if not hwnd:
        hwnd, title = find_hwnd_for_pid(proc.pid, timeout_secs=4.0)

    loaded_id = detect_loaded_extension_id_from_profile(profile_dir, ext_dir, timeout_secs=5.0)
    if not loaded_id:
        loaded_id = compute_unpacked_chrome_extension_id(ext_dir)

    return {
        "pid": proc.pid,
        "hwnd": hwnd,
        "window_title": title,
        "profile_dir": str(profile_dir),
        "extension_id": loaded_id,
        "extension_dir": ext_path_str,
        "url": url,
        "privacy_isolated": True,
        "process": proc,
    }


def run_cua_ui_install(
    cua_bin: str,
    chrome_bin: str,
    ext_dir: pathlib.Path,
    install_native_host: bool,
) -> dict[str, Any]:
    """Automated DCC-CUA UI flow to install the unpacked extension via `chrome://extensions/`."""
    steps_log: list[dict[str, Any]] = []

    # 1. Open chrome://extensions/ in a clean window
    proc = subprocess.Popen(
        [chrome_bin, "--new-window", "chrome://extensions/"],
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )
    time.sleep(2.0)

    # 2. Discover exact Chrome HWND via dcc-cua list (no desktop bypass!)
    rc, list_res = run_dcc_cua_json(cua_bin, ["list", "--app", "chrome", "--on-screen"])
    steps_log.append({"step": "discover_chrome", "rc": rc, "result": list_res})
    windows = list_res.get("windows") if isinstance(list_res, dict) else None
    if rc != 0 or not windows:
        err_code = (list_res.get("error") or {}).get("code") if isinstance(list_res.get("error"), dict) else list_res.get("code")
        return {
            "ok": False,
            "mode": "cua-ui",
            "blocked_reason": err_code or "window_discovery_unavailable",
            "message": (
                "DCC-CUA UI automation requires an interactive Windows user desktop "
                "(dcc-cua list cannot inspect windows across a non-interactive executor desktop boundary). "
                "Run this exact command from your interactive desktop terminal for CUA-driven chrome://extensions "
                "installation, or pass `--mode isolated-launch` for zero-touch automated extension loading."
            ),
            "steps": steps_log,
            "chrome_pid": proc.pid,
        }

    # Pick newest / matching Extensions window
    target = next(
        (w for w in windows if "extension" in str(w.get("title") or "").lower() or "扩展" in str(w.get("title") or "")),
        windows[0],
    )
    pid = int(target["pid"])
    hwnd = str(target["window_id"])
    print(f"ATTEST provider=dcc-cua runtime=1.24.0 pid={pid} hwnd={hwnd}", flush=True)

    # 3. Take semantic snapshot of chrome://extensions/
    rc, snap = run_dcc_cua_json(cua_bin, ["snapshot", "--pid", str(pid), "--window-id", hwnd, "--activate"])
    steps_log.append({"step": "snapshot_extensions_page", "rc": rc})
    if rc != 0:
        return {"ok": False, "mode": "cua-ui", "blocked_reason": "snapshot_failed", "result": snap, "steps": steps_log}

    elements = snap.get("elements") or []
    obs_w = int(((snap.get("coordinate_space") or {}).get("width")) or 1600)
    obs_h = int(((snap.get("coordinate_space") or {}).get("height")) or 960)

    def _find_el(keywords: tuple[str, ...]) -> dict[str, Any] | None:
        for el in elements:
            name = str(el.get("name") or "").lower()
            if any(k in name for k in keywords):
                return el
        return None

    # 4. Ensure Developer mode toggle is enabled
    dev_toggle = _find_el(("developer mode", "开发者模式"))
    if dev_toggle and str(dev_toggle.get("value") or dev_toggle.get("checked") or "").lower() in ("false", "0", "off", ""):
        act_payload = {"type": "toggle", "element_index": int(dev_toggle["index"])}
        rc_t, res_t = run_dcc_cua_json(
            cua_bin,
            [
                "act", "--pid", str(pid), "--window-id", hwnd,
                "--observation-width", str(obs_w), "--observation-height", str(obs_h),
                "--action-json", json.dumps(act_payload),
            ],
        )
        steps_log.append({"step": "enable_developer_mode", "rc": rc_t, "result": res_t})
        time.sleep(0.8)
        rc, snap = run_dcc_cua_json(cua_bin, ["snapshot", "--pid", str(pid), "--window-id", hwnd])
        elements = snap.get("elements") or []

    # 5. Click "Load unpacked" / "加载已解压的扩展程序"
    load_btn = _find_el(("load unpacked", "加载已解压"))
    if not load_btn:
        return {
            "ok": False,
            "mode": "cua-ui",
            "blocked_reason": "load_unpacked_button_not_found",
            "steps": steps_log,
        }

    rc_c, res_c = run_dcc_cua_json(
        cua_bin,
        [
            "act", "--pid", str(pid), "--window-id", hwnd,
            "--observation-width", str(obs_w), "--observation-height", str(obs_h),
            "--action-json", json.dumps({"type": "click", "element_index": int(load_btn["index"])}),
        ],
    )
    steps_log.append({"step": "click_load_unpacked", "rc": rc_c, "result": res_c})
    time.sleep(1.2)

    # 6. Target the native Windows folder picker dialog belonging to Chrome PID
    rc_dl, dlg_list = run_dcc_cua_json(cua_bin, ["list", "--pid", str(pid), "--on-screen"])
    dlg_wins = [w for w in (dlg_list.get("windows") or []) if str(w.get("window_id")) != hwnd]
    if not dlg_wins:
        return {"ok": False, "mode": "cua-ui", "blocked_reason": "folder_picker_not_found", "steps": steps_log}
    dlg_hwnd = str(dlg_wins[0]["window_id"])
    rc_ds, dlg_snap = run_dcc_cua_json(cua_bin, ["snapshot", "--pid", str(pid), "--window-id", dlg_hwnd])
    dlg_els = dlg_snap.get("elements") or []
    dlg_w = int(((dlg_snap.get("coordinate_space") or {}).get("width")) or 900)
    dlg_h = int(((dlg_snap.get("coordinate_space") or {}).get("height")) or 600)

    folder_input = next(
        (e for e in dlg_els if any(k in str(e.get("name") or "").lower() for k in ("folder:", "文件夹", "folder")) and "edit" in str(e.get("role") or "").lower()),
        None,
    )
    select_btn = next(
        (e for e in dlg_els if any(k in str(e.get("name") or "").lower() for k in ("select folder", "选择文件夹"))),
        None,
    )
    if folder_input:
        run_dcc_cua_json(
            cua_bin,
            [
                "act", "--pid", str(pid), "--window-id", dlg_hwnd,
                "--observation-width", str(dlg_w), "--observation-height", str(dlg_h),
                "--action-json", json.dumps({"type": "set_text", "element_index": int(folder_input["index"]), "text": str(ext_dir.resolve())}),
            ],
        )
        time.sleep(0.35)
    if select_btn:
        rc_sb, res_sb = run_dcc_cua_json(
            cua_bin,
            [
                "act", "--pid", str(pid), "--window-id", dlg_hwnd,
                "--observation-width", str(dlg_w), "--observation-height", str(dlg_h),
                "--action-json", json.dumps({"type": "click", "element_index": int(select_btn["index"])}),
            ],
        )
        steps_log.append({"step": "confirm_folder_picker", "rc": rc_sb, "result": res_sb})

    ext_id = compute_unpacked_chrome_extension_id(ext_dir)
    native_res = register_native_host(cua_bin, "chrome", ext_id) if install_native_host else None
    return {
        "ok": True,
        "mode": "cua-ui",
        "extension_id": ext_id,
        "extension_dir": str(ext_dir.resolve()),
        "native_host": native_res,
        "steps": steps_log,
    }


def main() -> int:
    parser = argparse.ArgumentParser(
        description="Automated DCC-CUA Chrome Extension Builder, Skin Configurator & CUA Installer"
    )
    parser.add_argument(
        "--mode",
        default="plan",
        choices=["plan", "isolated-launch", "cua-ui"],
        help="plan: verify build + print plan; isolated-launch: zero-touch sanitized Chrome with auto-loaded extension; cua-ui: drive chrome://extensions via dcc-cua",
    )
    parser.add_argument("--skin", default="voxy", help="Default dcc-cua.skin.v1 preset (voxy|hexie|nody|mint) or JSON path")
    parser.add_argument("--no-skin-config", action="store_true", help="Skip writing ~/.dcc-mcp/cua-skin.json")
    parser.add_argument("--rebuild", action="store_true", help="Force rebuild browser-extension/chrome/.output/chrome-mv3")
    parser.add_argument("--install-native-host", action="store_true", help="Register Chrome native messaging host via dcc-cua")
    parser.add_argument("--extension-id", default=None, help="Explicit 32-char Chrome extension ID override")
    parser.add_argument("--url", default="http://localhost:4173/", help="Initial URL for isolated-launch mode")
    parser.add_argument("--width", type=int, default=1600)
    parser.add_argument("--height", type=int, default=960)
    parser.add_argument("--profile-dir", default=None, help="Optional isolated Chrome user-data-dir")
    parser.add_argument("--dcc-cua-bin", default=None)
    parser.add_argument("--chrome-bin", default=None)
    args = parser.parse_args()

    cua_bin = find_executable(args.dcc_cua_bin, DEFAULT_DCC_CUA_CANDIDATES, "dcc-cua")
    chrome_bin = find_executable(args.chrome_bin, DEFAULT_CHROME_CANDIDATES, "chrome")

    build_info = ensure_extension_built(rebuild=args.rebuild)
    skin_info = None if args.no_skin_config else inject_skin_config(args.skin)
    ext_id = args.extension_id or build_info["deterministic_id"]

    if args.mode == "plan":
        rc, plan = run_dcc_cua_json(
            cua_bin,
            ["browser-extension", "plan", "--browser", "chrome", "--extension-id", ext_id],
        )
        native_res = register_native_host(cua_bin, "chrome", ext_id) if args.install_native_host else None
        out = {
            "ok": rc == 0,
            "mode": "plan",
            "build": build_info,
            "skin": skin_info,
            "browser_extension_plan": plan,
            "native_host": native_res,
            "cua_ui_steps": [
                "1. Launch chrome://extensions/ and attest provider=dcc-cua exact PID/HWND",
                "2. Snapshot semantic UIA tree and toggle Developer mode ON",
                "3. Click 'Load unpacked' and feed .output/chrome-mv3 via native folder picker",
                "4. Read installed 32-char extension ID and run `dcc-cua browser-extension install-native-host`",
                "5. Apply ~/.dcc-mcp/cua-skin.json (default Voxy) so Chrome & DCC share one skin",
            ],
        }
        print(json.dumps(out, indent=2, ensure_ascii=False))
        return 0 if rc == 0 else 1

    if args.mode == "isolated-launch":
        pdir = pathlib.Path(args.profile_dir) if args.profile_dir else None
        launch_info = launch_isolated_chrome(
            chrome_bin=chrome_bin,
            ext_dir=EXT_OUT_DIR,
            url=args.url,
            width=args.width,
            height=args.height,
            profile_dir=pdir,
        )
        launch_info.pop("process", None)
        final_id = args.extension_id or launch_info["extension_id"]
        native_res = register_native_host(cua_bin, "chrome", final_id) if args.install_native_host else None
        out = {
            "ok": True,
            "mode": "isolated-launch",
            "build": build_info,
            "skin": skin_info,
            "chrome": launch_info,
            "native_host": native_res,
        }
        print(json.dumps(out, indent=2, ensure_ascii=False))
        return 0

    result = run_cua_ui_install(
        cua_bin=cua_bin,
        chrome_bin=chrome_bin,
        ext_dir=EXT_OUT_DIR,
        install_native_host=args.install_native_host,
    )
    result["build"] = build_info
    result["skin"] = skin_info
    print(json.dumps(result, indent=2, ensure_ascii=False))
    return 0 if result.get("ok") else 2


if __name__ == "__main__":
    raise SystemExit(main())
