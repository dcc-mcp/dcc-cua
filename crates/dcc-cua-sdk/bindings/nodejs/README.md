# `@dcc-cua/sdk` (Node.js / TypeScript)

Zero-sidecar in-process Node.js / TypeScript SDK backed by `dcc_cua_sdk.dll` (`ABI v1.1+`).

## Quick Start

```ts
import { listWindows, activateWindow, NativeSession } from "@dcc-cua/sdk";

const chrome = listWindows().find((w) => w.app_name.toLowerCase().includes("chrome"));
if (!chrome) throw new Error("Chrome window not found");

activateWindow(chrome.pid, chrome.window_id);

using session = new NativeSession(chrome.pid, chrome.window_id, {
  pacing: "balanced",
  enable_human_takeover_hook: true,
  enable_persistent_wgc: true,
});

// Zero-copy WGC frame -> hardware SIMD WIC JPEG (~5–15 ms)
const frame = session.grabFrame(120, 0.78);
console.log(`Captured ${frame.width}x${frame.height} JPEG (${frame.data.length} bytes) in ${frame.capture_ms}ms`);

// Smooth cubic Hermite stroke with live trajectory events (for GuideKit / custom overlays)
session.stroke(
  [
    [350, 420],
    [470, 480],
    [600, 460],
    [710, 390],
  ],
  {
    space: "normalized1000",
    duration_ms: 380,
    onTrajectory: (ev) => {
      // Feed directly to 60fps overlay
      console.log(ev.phase, ev.x, ev.y, ev.button_down);
    },
  }
);
```

Set `DCC_CUA_SDK_LIB=/path/to/dcc_cua_sdk.dll` if the library is not adjacent to the package.
