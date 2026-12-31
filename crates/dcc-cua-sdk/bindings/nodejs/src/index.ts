import koffi from "koffi";
import path from "node:path";
import fs from "node:fs";
import { fileURLToPath } from "node:url";

export type CoordinateSpace = "window" | "normalized1000" | "screen";
export type PointerPacing = "instant" | "fast" | "balanced" | "deliberate";
export type KeyboardCadence = "instant" | "fast" | "balanced" | "deliberate";
export type PointerButton = "left" | "right" | "middle";

export interface WindowInfo {
  pid: number;
  window_id: number;
  title: string;
  app_name: string;
  class_name: string;
  owner_window_id?: number | null;
  bounds: [number, number, number, number];
  dpi: number;
  is_foreground: boolean;
  minimized: boolean;
  visible: boolean;
}

export interface CapturedFrame {
  width: number;
  height: number;
  bounds: [number, number, number, number];
  dpi: number;
  format: "bgra8" | "jpeg";
  sequence: number;
  capture_ms: number;
  reused_cached: boolean;
  data: Buffer;
}

export interface TrajectoryEvent {
  x: number;
  y: number;
  phase:
    | "approach"
    | "press_down"
    | "drag_move"
    | "release_up"
    | "hover"
    | "scroll"
    | "key_press";
  button_down: boolean;
  elapsed_ms: number;
}

export interface ActionResult {
  ok: boolean;
  elapsed_ms: number;
  events_sent: number;
  final_point: [number, number] | null;
  human_interrupted: boolean;
  focus_lost: boolean;
  error: string | null;
}

export interface NativeSessionOptions {
  pacing?: PointerPacing;
  keyboard_cadence?: KeyboardCadence;
  enable_human_takeover_hook?: boolean;
  enable_persistent_wgc?: boolean;
  trusted_overlay_pids?: number[];
  trusted_overlay_hwnds?: number[];
  libPath?: string;
}

const PHASE_NAMES: TrajectoryEvent["phase"][] = [
  "approach",
  "press_down",
  "drag_move",
  "release_up",
  "hover",
  "scroll",
  "key_press",
];

const DccCuaBuffer = koffi.struct("DccCuaBuffer", {
  data: "void *",
  len: "size_t",
  capacity: "size_t",
});

const DccCuaFrame = koffi.struct("DccCuaFrame", {
  width: "uint32",
  height: "uint32",
  bounds_x: "int32",
  bounds_y: "int32",
  bounds_w: "int32",
  bounds_h: "int32",
  dpi: "uint32",
  format: "uint32",
  sequence: "uint64",
  capture_ms: "uint64",
  reused_cached: "bool",
  data: DccCuaBuffer,
});

const DccCuaTrajectoryEvent = koffi.struct("DccCuaTrajectoryEvent", {
  x: "int32",
  y: "int32",
  phase: "uint32",
  button_down: "uint8",
  elapsed_ms: "uint64",
});

const TrajectoryCallbackProto = koffi.proto(
  "void DccCuaTrajectoryCallbackV1(void *context, const DccCuaTrajectoryEvent *event)"
);

interface NativeBindings {
  bufferFree: (buf: any) => void;
  frameFree: (frame: any) => void;
  listWindows: (pid: number, hwnd: number, outJson: any, outErr: any) => number;
  activateWindow: (pid: number, hwnd: number, outFg: any, outErr: any) => number;
  sessionOpen: (
    pid: number,
    hwnd: number,
    cfg: Buffer | null,
    cfgLen: number,
    outSession: any,
    outErr: any
  ) => number;
  sessionClose: (sessionPtr: any) => void;
  sessionRegisterOverlay: (
    session: any,
    overlayPid: number,
    overlayHwnd: number,
    outErr: any
  ) => number;
  sessionGrabFrame: (
    session: any,
    timeoutMs: number,
    jpegQuality: number,
    outFrame: any,
    outErr: any
  ) => number;
  sessionExecute: (
    session: any,
    action: Buffer,
    actionLen: number,
    cb: any,
    ctx: any,
    outJson: any,
    outErr: any
  ) => number;
  sessionHumanInterrupted: (session: any, outFlag: any, outErr: any) => number;
  sessionResetInterrupt: (session: any, outErr: any) => number;
  listInstalledApps: (useWarmCache: boolean, outJson: any, outErr: any) => number;
  launchApp: (req: Buffer, len: number, outJson: any, outErr: any) => number;
  waitForWindow: (query: Buffer, len: number, outJson: any, outErr: any) => number;
  runtimeCapabilities: (outJson: any, outErr: any) => number;
}

let cachedBindings: NativeBindings | null = null;

function resolveLibPath(explicit?: string): string {
  const libName =
    process.platform === "win32"
      ? "dcc_cua_sdk.dll"
      : process.platform === "darwin"
        ? "libdcc_cua_sdk.dylib"
        : "libdcc_cua_sdk.so";
  const here = path.dirname(fileURLToPath(import.meta.url));
  const candidates = [
    explicit,
    process.env.DCC_CUA_SDK_LIB,
    path.join(here, libName),
    path.resolve(here, "../../../../../target/release", libName),
    path.resolve(here, "../../../../../target/debug", libName),
  ].filter((p): p is string => Boolean(p));
  for (const c of candidates) {
    if (fs.existsSync(c)) {
      return c;
    }
  }
  return libName;
}

function getBindings(libPath?: string): NativeBindings {
  if (!libPath && cachedBindings) {
    return cachedBindings;
  }
  const lib = koffi.load(resolveLibPath(libPath));
  const bindings: NativeBindings = {
    bufferFree: lib.func("void dcc_cua_buffer_free_v1(DccCuaBuffer *buf)"),
    frameFree: lib.func("void dcc_cua_frame_free_v1(DccCuaFrame *frame)"),
    listWindows: lib.func(
      "int32 dcc_cua_list_windows_json_v1(uint32 pid, uint64 hwnd, _Out_ DccCuaBuffer *out, _Out_ DccCuaBuffer *err)"
    ),
    activateWindow: lib.func(
      "int32 dcc_cua_activate_window_v1(uint32 pid, uint64 hwnd, _Out_ bool *fg, _Out_ DccCuaBuffer *err)"
    ),
    sessionOpen: lib.func(
      "int32 dcc_cua_session_open_v1(uint32 pid, uint64 hwnd, const uint8 *cfg, size_t len, _Out_ void **sess, _Out_ DccCuaBuffer *err)"
    ),
    sessionClose: lib.func("void dcc_cua_session_close_v1(void **sess)"),
    sessionRegisterOverlay: lib.func(
      "int32 dcc_cua_session_register_overlay_v1(void *sess, uint32 pid, uint64 hwnd, _Out_ DccCuaBuffer *err)"
    ),
    sessionGrabFrame: lib.func(
      "int32 dcc_cua_session_grab_frame_v1(void *sess, uint32 timeoutMs, float jpegQuality, _Out_ DccCuaFrame *frame, _Out_ DccCuaBuffer *err)"
    ),
    sessionExecute: lib.func(
      "int32 dcc_cua_session_execute_json_v1(void *sess, const uint8 *act, size_t len, DccCuaTrajectoryCallbackV1 *cb, void *ctx, _Out_ DccCuaBuffer *out, _Out_ DccCuaBuffer *err)"
    ),
    sessionHumanInterrupted: lib.func(
      "int32 dcc_cua_session_human_interrupted_v1(void *sess, _Out_ bool *flag, _Out_ DccCuaBuffer *err)"
    ),
    sessionResetInterrupt: lib.func(
      "int32 dcc_cua_session_reset_interrupt_v1(void *sess, _Out_ DccCuaBuffer *err)"
    ),
    listInstalledApps: lib.func(
      "int32 dcc_cua_list_installed_apps_json_v1(bool useWarmCache, _Out_ DccCuaBuffer *out, _Out_ DccCuaBuffer *err)"
    ),
    launchApp: lib.func(
      "int32 dcc_cua_launch_app_json_v1(const uint8 *req, size_t len, _Out_ DccCuaBuffer *out, _Out_ DccCuaBuffer *err)"
    ),
    waitForWindow: lib.func(
      "int32 dcc_cua_wait_for_window_json_v1(const uint8 *query, size_t len, _Out_ DccCuaBuffer *out, _Out_ DccCuaBuffer *err)"
    ),
    runtimeCapabilities: lib.func(
      "int32 dcc_cua_runtime_capabilities_json_v1(_Out_ DccCuaBuffer *out, _Out_ DccCuaBuffer *err)"
    ),
  };
  if (!libPath) {
    cachedBindings = bindings;
  }
  return bindings;
}

function readAndFreeBuffer(b: NativeBindings, buf: any): Buffer {
  try {
    if (!buf.data || buf.len === 0) {
      return Buffer.alloc(0);
    }
    return Buffer.from(koffi.decode(buf.data, "uint8", buf.len));
  } finally {
    b.bufferFree(buf);
  }
}

function checkStatus(b: NativeBindings, status: number, errBuf: any): void {
  const errText = readAndFreeBuffer(b, errBuf).toString("utf8");
  if (status !== 0) {
    throw new Error(errText || `dcc-cua SDK error (status=${status})`);
  }
}

export function listWindows(
  filterPid = 0,
  filterHwnd = 0,
  libPath?: string
): WindowInfo[] {
  const b = getBindings(libPath);
  const out = { data: null, len: 0, capacity: 0 };
  const err = { data: null, len: 0, capacity: 0 };
  const st = b.listWindows(filterPid, filterHwnd, out, err);
  checkStatus(b, st, err);
  const parsed = JSON.parse(readAndFreeBuffer(b, out).toString("utf8"));
  return parsed.windows ?? [];
}

export function activateWindow(
  pid: number,
  hwnd: number,
  libPath?: string
): boolean {
  const b = getBindings(libPath);
  const fg = [false];
  const err = { data: null, len: 0, capacity: 0 };
  const st = b.activateWindow(pid, hwnd, fg, err);
  checkStatus(b, st, err);
  return Boolean(fg[0]);
}

export function listInstalledApps(
  useWarmCache = true,
  libPath?: string
): Record<string, unknown> {
  const b = getBindings(libPath);
  const out = { data: null, len: 0, capacity: 0 };
  const err = { data: null, len: 0, capacity: 0 };
  const st = b.listInstalledApps(useWarmCache, out, err);
  checkStatus(b, st, err);
  return JSON.parse(readAndFreeBuffer(b, out).toString("utf8"));
}

export function launchApp(
  request: Record<string, unknown>,
  libPath?: string
): Record<string, unknown> {
  const b = getBindings(libPath);
  const buf = Buffer.from(JSON.stringify(request), "utf8");
  const out = { data: null, len: 0, capacity: 0 };
  const err = { data: null, len: 0, capacity: 0 };
  const st = b.launchApp(buf, buf.length, out, err);
  checkStatus(b, st, err);
  return JSON.parse(readAndFreeBuffer(b, out).toString("utf8"));
}

export function waitForWindow(
  query: Record<string, unknown>,
  libPath?: string
): Record<string, unknown> {
  const b = getBindings(libPath);
  const buf = Buffer.from(JSON.stringify(query), "utf8");
  const out = { data: null, len: 0, capacity: 0 };
  const err = { data: null, len: 0, capacity: 0 };
  const st = b.waitForWindow(buf, buf.length, out, err);
  checkStatus(b, st, err);
  return JSON.parse(readAndFreeBuffer(b, out).toString("utf8"));
}

export function runtimeCapabilities(libPath?: string): Record<string, unknown> {
  const b = getBindings(libPath);
  const out = { data: null, len: 0, capacity: 0 };
  const err = { data: null, len: 0, capacity: 0 };
  const st = b.runtimeCapabilities(out, err);
  checkStatus(b, st, err);
  return JSON.parse(readAndFreeBuffer(b, out).toString("utf8"));
}

export class NativeSession {
  private b: NativeBindings;
  private handle: [any] = [null];
  private inExecute = 0;
  private closePending = false;

  constructor(pid: number, hwnd: number, options: NativeSessionOptions = {}) {
    this.b = getBindings(options.libPath);
    const { libPath: _, ...cfgObj } = options;
    const cfgBuf = Buffer.from(JSON.stringify(cfgObj), "utf8");
    const err = { data: null, len: 0, capacity: 0 };
    const st = this.b.sessionOpen(pid, hwnd, cfgBuf, cfgBuf.length, this.handle, err);
    checkStatus(this.b, st, err);
  }

  close(): void {
    if (this.inExecute > 0) {
      this.closePending = true;
      return;
    }
    if (this.handle[0]) {
      this.b.sessionClose(this.handle);
      this.handle[0] = null;
    }
  }

  [Symbol.dispose](): void {
    this.close();
  }

  registerOverlay(overlayPid: number, overlayHwnd = 0): void {
    const err = { data: null, len: 0, capacity: 0 };
    const st = this.b.sessionRegisterOverlay(this.handle[0], overlayPid, overlayHwnd, err);
    checkStatus(this.b, st, err);
  }

  grabFrame(timeoutMs = 120, jpegQuality = 0): CapturedFrame {
    const frame: any = {
      width: 0,
      height: 0,
      bounds_x: 0,
      bounds_y: 0,
      bounds_w: 0,
      bounds_h: 0,
      dpi: 96,
      format: 0,
      sequence: 0,
      capture_ms: 0,
      reused_cached: false,
      data: { data: null, len: 0, capacity: 0 },
    };
    const err = { data: null, len: 0, capacity: 0 };
    const st = this.b.sessionGrabFrame(this.handle[0], timeoutMs, jpegQuality, frame, err);
    checkStatus(this.b, st, err);
    try {
      const bytes =
        frame.data.data && frame.data.len > 0
          ? Buffer.from(koffi.decode(frame.data.data, "uint8", frame.data.len))
          : Buffer.alloc(0);
      return {
        width: frame.width,
        height: frame.height,
        bounds: [frame.bounds_x, frame.bounds_y, frame.bounds_w, frame.bounds_h],
        dpi: frame.dpi,
        format: frame.format === 1 ? "jpeg" : "bgra8",
        sequence: Number(frame.sequence),
        capture_ms: Number(frame.capture_ms),
        reused_cached: Boolean(frame.reused_cached),
        data: bytes,
      };
    } finally {
      this.b.frameFree(frame);
    }
  }

  execute(
    action: Record<string, unknown>,
    onTrajectory?: (event: TrajectoryEvent) => void
  ): ActionResult {
    const buf = Buffer.from(JSON.stringify(action), "utf8");
    const out = { data: null, len: 0, capacity: 0 };
    const err = { data: null, len: 0, capacity: 0 };
    const cb = onTrajectory
      ? koffi.register((_ctx: any, evPtr: any) => {
          const ev = koffi.decode(evPtr, DccCuaTrajectoryEvent);
          onTrajectory({
            x: ev.x,
            y: ev.y,
            phase: PHASE_NAMES[ev.phase] ?? "hover",
            button_down: Boolean(ev.button_down),
            elapsed_ms: Number(ev.elapsed_ms),
          });
        }, koffi.pointer(TrajectoryCallbackProto))
      : null;
    this.inExecute += 1;
    try {
      const st = this.b.sessionExecute(this.handle[0], buf, buf.length, cb, null, out, err);
      checkStatus(this.b, st, err);
      return JSON.parse(readAndFreeBuffer(this.b, out).toString("utf8"));
    } finally {
      this.inExecute -= 1;
      if (this.inExecute === 0 && this.closePending) {
        this.closePending = false;
        this.close();
      }
      if (cb) {
        koffi.unregister(cb);
      }
    }
  }

  click(
    x: number,
    y: number,
    opts: {
      space?: CoordinateSpace;
      button?: PointerButton;
      count?: number;
      modifiers?: string[];
      pacing?: PointerPacing;
      onTrajectory?: (event: TrajectoryEvent) => void;
    } = {}
  ): ActionResult {
    const { onTrajectory, ...rest } = opts;
    return this.execute({ action: "click", x, y, ...rest }, onTrajectory);
  }

  drag(
    from: [number, number],
    to: [number, number],
    opts: {
      space?: CoordinateSpace;
      duration_ms?: number;
      button?: PointerButton;
      modifiers?: string[];
      onTrajectory?: (event: TrajectoryEvent) => void;
    } = {}
  ): ActionResult {
    const { onTrajectory, ...rest } = opts;
    return this.execute(
      { action: "drag", from_x: from[0], from_y: from[1], to_x: to[0], to_y: to[1], ...rest },
      onTrajectory
    );
  }

  stroke(
    points: [number, number][],
    opts: {
      space?: CoordinateSpace;
      duration_ms?: number;
      button?: PointerButton;
      onTrajectory?: (event: TrajectoryEvent) => void;
    } = {}
  ): ActionResult {
    const { onTrajectory, ...rest } = opts;
    return this.execute({ action: "stroke", points, ...rest }, onTrajectory);
  }

  keypress(keys: string[], durationMs?: number): ActionResult {
    return this.execute({
      action: "keypress",
      keys,
      ...(durationMs !== undefined ? { duration_ms: durationMs } : {}),
    });
  }

  typeText(text: string, cadence?: KeyboardCadence): ActionResult {
    return this.execute({
      action: "type_text",
      text,
      ...(cadence !== undefined ? { cadence } : {}),
    });
  }

  humanInterrupted(): boolean {
    const flag = [false];
    const err = { data: null, len: 0, capacity: 0 };
    const st = this.b.sessionHumanInterrupted(this.handle[0], flag, err);
    checkStatus(this.b, st, err);
    return Boolean(flag[0]);
  }

  resetHumanInterrupt(): void {
    const err = { data: null, len: 0, capacity: 0 };
    const st = this.b.sessionResetInterrupt(this.handle[0], err);
    checkStatus(this.b, st, err);
  }
}
