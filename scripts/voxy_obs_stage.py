#!/usr/bin/env python3
"""Universal Zero-Dependency Win32 Live Stage Compositor for OBS `bitblt` Recording.

Supports three background capture paths (all composited with hardware-accelerated
Win32 `msimg32.AlphaBlend` over `dcc-cua.exe --export-frame` SWMR BGRA32):
  1. `--bg-bmp <path>`: Reads an uncompressed 24-bit/32-bit BMP written atomically
     by a DCC (e.g. Blender `bpy.ops.screen.screenshot`, 3ds Max `gw.getViewportDib`,
     Houdini Qt/GL grab) and blits it via `gdi32.StretchDIBits` (< 1ms).
  2. `--bg-frame <path>`: Reads a raw `SWMB` (`b"SWMB" + <II w,h + BGRA32`) buffer.
  3. `--target-hwnd <hwnd>`: Captures live HWND via `PrintWindow(..., PW_RENDERFULLCONTENT)`.

Always paints via `WM_PAINT` (`BeginPaint`/`EndPaint`) and keeps the stage
window cleanly `HWND_TOPMOST` (non-activating) during recording so OBS `bitblt`
never captures occluded background windows (zero IDE bleed-through, zero halos).
"""

from __future__ import annotations

import argparse
import ctypes
from ctypes import wintypes
import hashlib
import json
import os
import pathlib
import struct
import time

PW_RENDERFULLCONTENT = 0x00000002
BI_RGB = 0
DIB_RGB_COLORS = 0
SRCCOPY = 0x00CC0020
HALFTONE = 4
AC_SRC_OVER = 0x00
AC_SRC_ALPHA = 0x01
WS_OVERLAPPED = 0x00000000
WS_CAPTION = 0x00C00000
WS_SYSMENU = 0x00080000
WS_MINIMIZEBOX = 0x00020000
WS_VISIBLE = 0x10000000
WS_STAGE_STYLE = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_VISIBLE
WS_EX_APPWINDOW = 0x00040000
WS_EX_TOPMOST = 0x00000008
SW_SHOWNOACTIVATE = 4
PM_REMOVE = 0x0001
WM_CLOSE = 0x0010
WM_DESTROY = 0x0002
WM_PAINT = 0x000F
WM_ERASEBKGND = 0x0014
HWND_TOPMOST = ctypes.c_void_p(-1)
SWP_NOMOVE = 0x0002
SWP_NOSIZE = 0x0001
SWP_NOACTIVATE = 0x0010
SWP_SHOWWINDOW = 0x0040


class RECT(ctypes.Structure):
    _fields_ = [("left", ctypes.c_long), ("top", ctypes.c_long), ("right", ctypes.c_long), ("bottom", ctypes.c_long)]


class PAINTSTRUCT(ctypes.Structure):
    _fields_ = [
        ("hdc", wintypes.HDC),
        ("fErase", wintypes.BOOL),
        ("rcPaint", RECT),
        ("fRestore", wintypes.BOOL),
        ("fIncUpdate", wintypes.BOOL),
        ("rgbReserved", ctypes.c_byte * 32),
    ]


class BITMAPINFOHEADER(ctypes.Structure):
    _fields_ = [
        ("biSize", wintypes.DWORD),
        ("biWidth", wintypes.LONG),
        ("biHeight", wintypes.LONG),
        ("biPlanes", wintypes.WORD),
        ("biBitCount", wintypes.WORD),
        ("biCompression", wintypes.DWORD),
        ("biSizeImage", wintypes.DWORD),
        ("biXPelsPerMeter", wintypes.LONG),
        ("biYPelsPerMeter", wintypes.LONG),
        ("biClrUsed", wintypes.DWORD),
        ("biClrImportant", wintypes.DWORD),
    ]


class BITMAPINFO(ctypes.Structure):
    _fields_ = [("bmiHeader", BITMAPINFOHEADER), ("bmiColors", wintypes.DWORD * 3)]


class BLENDFUNCTION(ctypes.Structure):
    _fields_ = [
        ("BlendOp", ctypes.c_ubyte),
        ("BlendFlags", ctypes.c_ubyte),
        ("SourceConstantAlpha", ctypes.c_ubyte),
        ("AlphaFormat", ctypes.c_ubyte),
    ]


WNDPROCTYPE = ctypes.WINFUNCTYPE(ctypes.c_ssize_t, wintypes.HWND, wintypes.UINT, wintypes.WPARAM, wintypes.LPARAM)


class WNDCLASSEXW(ctypes.Structure):
    _fields_ = [
        ("cbSize", wintypes.UINT),
        ("style", wintypes.UINT),
        ("lpfnWndProc", WNDPROCTYPE),
        ("cbClsExtra", ctypes.c_int),
        ("cbWndExtra", ctypes.c_int),
        ("hInstance", wintypes.HINSTANCE),
        ("hIcon", wintypes.HICON),
        ("hCursor", wintypes.HANDLE),
        ("hbrBackground", wintypes.HBRUSH),
        ("lpszMenuName", wintypes.LPCWSTR),
        ("lpszClassName", wintypes.LPCWSTR),
        ("hIconSm", wintypes.HICON),
    ]


user32 = ctypes.windll.user32
gdi32 = ctypes.windll.gdi32
msimg32 = ctypes.windll.msimg32
kernel32 = ctypes.windll.kernel32

user32.DefWindowProcW.argtypes = [wintypes.HWND, wintypes.UINT, wintypes.WPARAM, wintypes.LPARAM]
user32.DefWindowProcW.restype = ctypes.c_ssize_t
user32.RegisterClassExW.argtypes = [ctypes.POINTER(WNDCLASSEXW)]
user32.RegisterClassExW.restype = wintypes.ATOM
user32.CreateWindowExW.argtypes = [
    wintypes.DWORD, wintypes.LPCWSTR, wintypes.LPCWSTR, wintypes.DWORD,
    ctypes.c_int, ctypes.c_int, ctypes.c_int, ctypes.c_int,
    wintypes.HWND, wintypes.HMENU, wintypes.HINSTANCE, wintypes.LPVOID,
]
user32.CreateWindowExW.restype = wintypes.HWND
user32.AdjustWindowRectEx.argtypes = [ctypes.POINTER(RECT), wintypes.DWORD, wintypes.BOOL, wintypes.DWORD]
user32.AdjustWindowRectEx.restype = wintypes.BOOL
user32.SetWindowPos.argtypes = [wintypes.HWND, wintypes.HWND, ctypes.c_int, ctypes.c_int, ctypes.c_int, ctypes.c_int, wintypes.UINT]
user32.SetWindowPos.restype = wintypes.BOOL
user32.GetDC.argtypes = [wintypes.HWND]
user32.GetDC.restype = wintypes.HDC
user32.ReleaseDC.argtypes = [wintypes.HWND, wintypes.HDC]
user32.ReleaseDC.restype = ctypes.c_int
user32.BeginPaint.argtypes = [wintypes.HWND, ctypes.POINTER(PAINTSTRUCT)]
user32.BeginPaint.restype = wintypes.HDC
user32.EndPaint.argtypes = [wintypes.HWND, ctypes.POINTER(PAINTSTRUCT)]
user32.EndPaint.restype = wintypes.BOOL
user32.InvalidateRect.argtypes = [wintypes.HWND, ctypes.POINTER(RECT), wintypes.BOOL]
user32.InvalidateRect.restype = wintypes.BOOL
user32.PrintWindow.argtypes = [wintypes.HWND, wintypes.HDC, wintypes.UINT]
user32.PrintWindow.restype = wintypes.BOOL
user32.GetWindowRect.argtypes = [wintypes.HWND, ctypes.POINTER(RECT)]
user32.GetWindowRect.restype = wintypes.BOOL
user32.IsWindow.argtypes = [wintypes.HWND]
user32.IsWindow.restype = wintypes.BOOL
user32.PeekMessageW.argtypes = [ctypes.POINTER(wintypes.MSG), wintypes.HWND, wintypes.UINT, wintypes.UINT, wintypes.UINT]
user32.PeekMessageW.restype = wintypes.BOOL
user32.FillRect.argtypes = [wintypes.HDC, ctypes.POINTER(RECT), wintypes.HBRUSH]
user32.FillRect.restype = ctypes.c_int

gdi32.CreateSolidBrush.argtypes = [wintypes.COLORREF]
gdi32.CreateSolidBrush.restype = wintypes.HBRUSH
gdi32.CreateCompatibleDC.argtypes = [wintypes.HDC]
gdi32.CreateCompatibleDC.restype = wintypes.HDC
gdi32.DeleteDC.argtypes = [wintypes.HDC]
gdi32.SelectObject.argtypes = [wintypes.HDC, wintypes.HGDIOBJ]
gdi32.SelectObject.restype = wintypes.HGDIOBJ
gdi32.DeleteObject.argtypes = [wintypes.HGDIOBJ]
gdi32.CreateDIBSection.argtypes = [
    wintypes.HDC, ctypes.POINTER(BITMAPINFO), wintypes.UINT,
    ctypes.POINTER(ctypes.c_void_p), wintypes.HANDLE, wintypes.DWORD,
]
gdi32.CreateDIBSection.restype = wintypes.HBITMAP
gdi32.BitBlt.argtypes = [
    wintypes.HDC, ctypes.c_int, ctypes.c_int, ctypes.c_int, ctypes.c_int,
    wintypes.HDC, ctypes.c_int, ctypes.c_int, wintypes.DWORD,
]
gdi32.StretchBlt.argtypes = [
    wintypes.HDC, ctypes.c_int, ctypes.c_int, ctypes.c_int, ctypes.c_int,
    wintypes.HDC, ctypes.c_int, ctypes.c_int, ctypes.c_int, ctypes.c_int, wintypes.DWORD,
]
gdi32.StretchDIBits.argtypes = [
    wintypes.HDC, ctypes.c_int, ctypes.c_int, ctypes.c_int, ctypes.c_int,
    ctypes.c_int, ctypes.c_int, ctypes.c_int, ctypes.c_int,
    ctypes.c_void_p, ctypes.POINTER(BITMAPINFO), wintypes.UINT, wintypes.DWORD,
]
gdi32.StretchDIBits.restype = ctypes.c_int
gdi32.SetStretchBltMode.argtypes = [wintypes.HDC, ctypes.c_int]
msimg32.AlphaBlend.argtypes = [
    wintypes.HDC, ctypes.c_int, ctypes.c_int, ctypes.c_int, ctypes.c_int,
    wintypes.HDC, ctypes.c_int, ctypes.c_int, ctypes.c_int, ctypes.c_int,
    BLENDFUNCTION,
]
msimg32.AlphaBlend.restype = wintypes.BOOL
kernel32.GetModuleHandleW.argtypes = [wintypes.LPCWSTR]
kernel32.GetModuleHandleW.restype = wintypes.HINSTANCE


class DibSurface:
    def __init__(self, ref_hdc: wintypes.HDC, width: int, height: int) -> None:
        self.width = max(1, int(width))
        self.height = max(1, int(height))
        self.hdc = gdi32.CreateCompatibleDC(ref_hdc)
        bmi = BITMAPINFO()
        bmi.bmiHeader.biSize = ctypes.sizeof(BITMAPINFOHEADER)
        bmi.bmiHeader.biWidth = self.width
        bmi.bmiHeader.biHeight = -self.height  # top-down BGRA32
        bmi.bmiHeader.biPlanes = 1
        bmi.bmiHeader.biBitCount = 32
        bmi.bmiHeader.biCompression = BI_RGB
        self.bits = ctypes.c_void_p()
        self.hbmp = gdi32.CreateDIBSection(ref_hdc, ctypes.byref(bmi), DIB_RGB_COLORS, ctypes.byref(self.bits), None, 0)
        self.old = gdi32.SelectObject(self.hdc, self.hbmp)

    def copy_from_bytes(self, data: bytes) -> None:
        expected = self.width * self.height * 4
        if len(data) >= expected and self.bits.value:
            ctypes.memmove(self.bits.value, data, expected)

    def close(self) -> None:
        if self.hdc:
            if self.old:
                gdi32.SelectObject(self.hdc, self.old)
            if self.hbmp:
                gdi32.DeleteObject(self.hbmp)
            gdi32.DeleteDC(self.hdc)
            self.hdc = 0
            self.hbmp = 0


def blit_bmp_bytes(dst_hdc: wintypes.HDC, dst_w: int, dst_h: int, raw: bytes) -> bool:
    """Blit an uncompressed 24-bit or 32-bit BMP file directly into dst_hdc via StretchDIBits."""
    if len(raw) < 54 or raw[:2] != b"BM":
        return False
    bf_off_bits = struct.unpack_from("<I", raw, 10)[0]
    bi_size, bi_w, bi_h, bi_planes, bi_bpp, bi_comp = struct.unpack_from("<IiiHHI", raw, 14)
    if bi_w <= 0 or bi_h == 0 or bi_bpp not in (24, 32) or bi_comp != BI_RGB:
        return False
    abs_h = abs(bi_h)
    row_stride = ((bi_w * bi_bpp + 31) // 32) * 4
    need = bf_off_bits + row_stride * abs_h
    if len(raw) < need:
        return False
    bmi = BITMAPINFO()
    bmi.bmiHeader.biSize = ctypes.sizeof(BITMAPINFOHEADER)
    bmi.bmiHeader.biWidth = bi_w
    bmi.bmiHeader.biHeight = bi_h
    bmi.bmiHeader.biPlanes = bi_planes
    bmi.bmiHeader.biBitCount = bi_bpp
    bmi.bmiHeader.biCompression = BI_RGB
    pixels = raw[bf_off_bits:need]
    c_buf = ctypes.create_string_buffer(pixels, len(pixels))
    res = gdi32.StretchDIBits(
        dst_hdc, 0, 0, dst_w, dst_h,
        0, 0, bi_w, abs_h,
        ctypes.byref(c_buf), ctypes.byref(bmi), DIB_RGB_COLORS, SRCCOPY,
    )
    return res > 0


def run_stage_mirror(
    target_hwnd: int,
    overlay_path: str | None,
    bg_frame_path: str | None,
    bg_bmp_path: str | None,
    title: str,
    width: int,
    height: int,
    fps: float,
    x: int,
    y: int,
    stop_file: str | None,
    snapshot_bmp: str | None,
    topmost: bool,
    cadence_log_path: str | None = None,
) -> int:
    try:
        ctypes.windll.shcore.SetProcessDpiAwareness(2)
    except Exception:
        try:
            user32.SetProcessDPIAware()
        except Exception:
            pass

    running = [True]
    stage_ref: list[DibSurface | None] = [None]
    dark_brush = gdi32.CreateSolidBrush(0x0020110B)  # BGR for #0B1120

    @WNDPROCTYPE
    def wnd_proc(hwnd, msg, wp, lp):
        if msg in (WM_CLOSE, WM_DESTROY):
            running[0] = False
        elif msg == WM_ERASEBKGND:
            return 1
        elif msg == WM_PAINT:
            ps = PAINTSTRUCT()
            hdc = user32.BeginPaint(hwnd, ctypes.byref(ps))
            surf = stage_ref[0]
            if surf is not None:
                gdi32.BitBlt(hdc, 0, 0, surf.width, surf.height, surf.hdc, 0, 0, SRCCOPY)
            user32.EndPaint(hwnd, ctypes.byref(ps))
            return 0
        return user32.DefWindowProcW(hwnd, msg, wp, lp)

    hinst = kernel32.GetModuleHandleW(None)
    cls_name = f"DccCuaVoxyStage_{os.getpid()}_{int(time.time()*1000)}"
    wc = WNDCLASSEXW()
    wc.cbSize = ctypes.sizeof(WNDCLASSEXW)
    wc.lpfnWndProc = wnd_proc
    wc.hInstance = hinst
    wc.hbrBackground = dark_brush
    wc.lpszClassName = cls_name
    user32.RegisterClassExW(ctypes.byref(wc))

    ex_style = WS_EX_APPWINDOW | (WS_EX_TOPMOST if topmost else 0)
    wrect = RECT(0, 0, width, height)
    user32.AdjustWindowRectEx(ctypes.byref(wrect), WS_STAGE_STYLE, False, ex_style)
    outer_w = wrect.right - wrect.left
    outer_h = wrect.bottom - wrect.top

    stage_hwnd = user32.CreateWindowExW(
        ex_style,
        cls_name,
        title,
        WS_STAGE_STYLE,
        x, y, outer_w, outer_h,
        None, None, hinst, None,
    )
    if not stage_hwnd:
        raise RuntimeError("Failed to create Voxy Stage window")

    user32.ShowWindow(stage_hwnd, SW_SHOWNOACTIVATE)
    if topmost:
        user32.SetWindowPos(stage_hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW)

    win_hdc = user32.GetDC(stage_hwnd)
    stage_surf = DibSurface(win_hdc, width, height)
    stage_ref[0] = stage_surf
    bg_surf: DibSurface | None = None
    ov_surf: DibSurface | None = None
    blend = BLENDFUNCTION(AC_SRC_OVER, 0, 255, AC_SRC_ALPHA)
    gdi32.SetStretchBltMode(stage_surf.hdc, HALFTONE)

    full_rc = RECT(0, 0, width, height)
    user32.FillRect(stage_surf.hdc, ctypes.byref(full_rc), dark_brush)

    ready_payload = {
        "type": "voxy_stage_ready",
        "pid": os.getpid(),
        "hwnd": int(stage_hwnd),
        "title": title,
        "width": width,
        "height": height,
        "target_hwnd": target_hwnd,
    }
    print(json.dumps(ready_payload), flush=True)

    frame_dt = 1.0 / max(5.0, fps)
    msg = wintypes.MSG()
    frame_idx = 0
    saved_snap = False
    last_ov_mtime = 0.0
    last_bg_mtime = 0.0
    last_bmp_mtime = 0.0
    cached_bmp_raw: bytes | None = None
    last_frame_digest: str | None = None
    cadence_file = None
    if cadence_log_path:
        cadence_p = pathlib.Path(cadence_log_path)
        cadence_p.parent.mkdir(parents=True, exist_ok=True)
        cadence_file = open(cadence_p, "a", encoding="utf-8")

    try:
        while running[0]:
            t0 = time.perf_counter()
            while user32.PeekMessageW(ctypes.byref(msg), None, 0, 0, PM_REMOVE):
                user32.TranslateMessage(ctypes.byref(msg))
                user32.DispatchMessageW(ctypes.byref(msg))
            if stop_file and os.path.exists(stop_file):
                break

            bg_drawn = False

            # 1a. Direct BMP frame file (e.g., Blender / 3ds Max / Houdini live viewport+UI grab)
            if bg_bmp_path and os.path.exists(bg_bmp_path):
                try:
                    mt = os.path.getmtime(bg_bmp_path)
                    if mt != last_bmp_mtime or cached_bmp_raw is None:
                        raw = pathlib.Path(bg_bmp_path).read_bytes()
                        if len(raw) > 54 and raw[:2] == b"BM":
                            cached_bmp_raw = raw
                            last_bmp_mtime = mt
                except OSError:
                    pass
                if cached_bmp_raw is not None:
                    bg_drawn = blit_bmp_bytes(stage_surf.hdc, width, height, cached_bmp_raw)

            # 1b. Direct SWMB BGRA32 buffer
            if not bg_drawn and bg_frame_path and os.path.exists(bg_frame_path):
                try:
                    mt = os.path.getmtime(bg_frame_path)
                    if mt != last_bg_mtime or bg_surf is None:
                        blob = open(bg_frame_path, "rb").read()
                        if len(blob) > 12 and blob[:4] in (b"SWMB", b"SWMR"):
                            bw, bh = struct.unpack("<II", blob[4:12])
                            need = 12 + bw * bh * 4
                            if bw > 0 and bh > 0 and len(blob) >= need:
                                if bg_surf is None or bg_surf.width != bw or bg_surf.height != bh:
                                    if bg_surf:
                                        bg_surf.close()
                                    bg_surf = DibSurface(win_hdc, bw, bh)
                                bg_surf.copy_from_bytes(blob[12:need])
                                last_bg_mtime = mt
                    if bg_surf is not None:
                        gdi32.StretchBlt(
                            stage_surf.hdc, 0, 0, width, height,
                            bg_surf.hdc, 0, 0, bg_surf.width, bg_surf.height, SRCCOPY,
                        )
                        bg_drawn = True
                except OSError:
                    pass

            # 1c. Fallback: live PrintWindow(target_hwnd, PW_RENDERFULLCONTENT)
            if not bg_drawn and target_hwnd and user32.IsWindow(target_hwnd):
                rc = RECT()
                if user32.GetWindowRect(target_hwnd, ctypes.byref(rc)):
                    tw = max(1, rc.right - rc.left)
                    th = max(1, rc.bottom - rc.top)
                    if bg_surf is None or bg_surf.width != tw or bg_surf.height != th:
                        if bg_surf:
                            bg_surf.close()
                        bg_surf = DibSurface(win_hdc, tw, th)
                    if user32.PrintWindow(target_hwnd, bg_surf.hdc, PW_RENDERFULLCONTENT):
                        gdi32.StretchBlt(
                            stage_surf.hdc, 0, 0, width, height,
                            bg_surf.hdc, 0, 0, tw, th, SRCCOPY,
                        )
                        bg_drawn = True

            if not bg_drawn:
                user32.FillRect(stage_surf.hdc, ctypes.byref(full_rc), dark_brush)

            # 2. Composite live Voxy SDF overlay (`dcc-cua.exe --export-frame` SWMR BGRA32)
            if overlay_path and os.path.exists(overlay_path):
                try:
                    mt = os.path.getmtime(overlay_path)
                    if mt != last_ov_mtime or ov_surf is None:
                        blob = open(overlay_path, "rb").read()
                        if len(blob) > 12 and blob[:4] == b"SWMR":
                            ow, oh = struct.unpack("<II", blob[4:12])
                            need = 12 + ow * oh * 4
                            if ow > 0 and oh > 0 and len(blob) >= need:
                                if ov_surf is None or ov_surf.width != ow or ov_surf.height != oh:
                                    if ov_surf:
                                        ov_surf.close()
                                    ov_surf = DibSurface(win_hdc, ow, oh)
                                ov_surf.copy_from_bytes(blob[12:need])
                                last_ov_mtime = mt
                    if ov_surf is not None:
                        msimg32.AlphaBlend(
                            stage_surf.hdc, 0, 0, width, height,
                            ov_surf.hdc, 0, 0, ov_surf.width, ov_surf.height,
                            blend,
                        )
                except OSError:
                    pass

            # 3. Present cleanly via BitBlt + InvalidateRect so OBS bitblt always sees fresh frames
            gdi32.BitBlt(win_hdc, 0, 0, width, height, stage_surf.hdc, 0, 0, SRCCOPY)
            user32.InvalidateRect(stage_hwnd, None, False)
            frame_idx += 1

            if cadence_file is not None:
                raw_len = width * height * 4
                raw_buf = ctypes.string_at(stage_surf.bits, raw_len)
                digest = hashlib.sha256(raw_buf).hexdigest()
                if digest != last_frame_digest:
                    last_frame_digest = digest
                    cadence_file.write(
                        json.dumps({
                            "event": "obs_frame_change",
                            "frame_index": frame_idx,
                            "monotonic_ms": int(time.monotonic() * 1000),
                            "unix_ms": int(time.time() * 1000),
                            "frame_sha256": digest,
                        }) + "\n"
                    )
                    cadence_file.flush()

            if snapshot_bmp and not saved_snap and bg_drawn and frame_idx >= 8:
                try:
                    out_p = pathlib.Path(snapshot_bmp)
                    out_p.parent.mkdir(parents=True, exist_ok=True)
                    raw_len = width * height * 4
                    raw_buf = (ctypes.c_ubyte * raw_len).from_address(stage_surf.bits.value)
                    bmp_hdr = struct.pack("<2sIHHI", b"BM", 54 + raw_len, 0, 0, 54)
                    dib_hdr = struct.pack("<IiiHHIIiiII", 40, width, -height, 1, 32, 0, raw_len, 2835, 2835, 0, 0)
                    out_p.write_bytes(bmp_hdr + dib_hdr + bytes(raw_buf))
                    saved_snap = True
                except Exception:
                    pass

            rem = frame_dt - (time.perf_counter() - t0)
            if rem > 0.002:
                time.sleep(rem)
    finally:
        if cadence_file is not None:
            cadence_file.close()
        stage_ref[0] = None
        if ov_surf:
            ov_surf.close()
        if bg_surf:
            bg_surf.close()
        stage_surf.close()
        gdi32.DeleteObject(dark_brush)
        user32.ReleaseDC(stage_hwnd, win_hdc)
        user32.DestroyWindow(stage_hwnd)
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description="Universal Win32 Voxy Live OBS Stage Mirror")
    parser.add_argument("--target-hwnd", type=int, default=0)
    parser.add_argument("--overlay-frame", default=None, help="Path to dcc-cua --export-frame SWMR file")
    parser.add_argument("--bg-frame", default=None, help="Optional direct SWMB BGRA32 background frame file")
    parser.add_argument("--bg-bmp", default=None, help="Optional direct uncompressed BMP background frame file")
    parser.add_argument("--title", default="DCC-CUA Voxy Live Stage")
    parser.add_argument("--width", type=int, default=1920)
    parser.add_argument("--height", type=int, default=1080)
    parser.add_argument("--x", type=int, default=20)
    parser.add_argument("--y", type=int, default=20)
    parser.add_argument("--fps", type=float, default=30.0)
    parser.add_argument("--stop-file", default=None)
    parser.add_argument("--snapshot-bmp", default=None)
    parser.add_argument("--no-topmost", action="store_true")
    parser.add_argument("--cadence-log", default=None, help="Optional JSONL path for OBS frame change clock telemetry")
    args = parser.parse_args()
    return run_stage_mirror(
        target_hwnd=args.target_hwnd,
        overlay_path=args.overlay_frame,
        bg_frame_path=args.bg_frame,
        bg_bmp_path=args.bg_bmp,
        title=args.title,
        width=args.width,
        height=args.height,
        fps=args.fps,
        x=args.x,
        y=args.y,
        stop_file=args.stop_file,
        snapshot_bmp=args.snapshot_bmp,
        topmost=not args.no_topmost,
        cadence_log_path=args.cadence_log,
    )


if __name__ == "__main__":
    raise SystemExit(main())
