import assert from "node:assert/strict";
import test from "node:test";

import {
  BrowserSwarmOverlay,
  VOXY_DEFAULT_SKIN,
  createFrameTierController,
  isSafeSpriteDataUri,
  normalizeCustomElement,
  normalizeDynamicsConfig,
  resolveEffectiveFpsCap,
  resolvePresetSkin,
  stepCriticallyDampedSpring,
  type SwarmSkinSpec,
} from "../swarm-overlay.ts";

test("isSafeSpriteDataUri accepts strict base64 png/webp and rejects attribute breakout payloads", () => {
  assert.equal(isSafeSpriteDataUri("data:image/png;base64,iVBORw0KGgo="), true);
  assert.equal(isSafeSpriteDataUri("data:image/webp;base64,UklGRh4AAABXRUJQ"), true);
  assert.equal(isSafeSpriteDataUri("data:image/png;base64,abc'\" style=x"), false);
  assert.equal(isSafeSpriteDataUri("data:image/png;base64,abc);background:url(https://evil.example)"), false);
  assert.equal(isSafeSpriteDataUri("data:image/svg+xml;base64,PHN2Zz4="), false);
  assert.equal(isSafeSpriteDataUri("https://example.com/pet.png"), false);
});

test("configure normalizes partial skins and strips non-hex palette values", () => {
  const overlay = new BrowserSwarmOverlay();
  overlay.configure({
    skin: {
      schema: "dcc-cua.skin.v1",
      id: "partial.test",
      name: "Partial",
      body_shape: "voxy_subd",
      // Intentionally omit palette to verify upload-chunk stability and color sanitization.
    } as unknown as SwarmSkinSpec,
  });
  const afterPartial = overlay.getActiveSkin();
  assert.equal(afterPartial.palette.primary, "#16B9E6");
  assert.equal(afterPartial.palette.secondary, "#0A74DA");

  overlay.configure({
    skin: {
      schema: "dcc-cua.skin.v1",
      id: "untrusted.test",
      name: "Untrusted",
      body_shape: "orb_bot",
      palette: {
        primary: '#112233" onload="alert(1)',
        secondary: "#0A74DA",
        eye: "javascript:alert(1)",
      },
    } as unknown as SwarmSkinSpec,
  });
  const sanitized = overlay.getActiveSkin();
  assert.equal(sanitized.palette.primary, "#16B9E6");
  assert.equal(sanitized.palette.secondary, "#0A74DA");
  assert.equal(sanitized.palette.eye, "#E9F6FB");
});

test("push accepts rich action telemetry fields cleanly without DOM", () => {
  const overlay = new BrowserSwarmOverlay();
  // Headless Node environment has no document; push must cleanly accept all new event
  // fields (click_ray_target, hold_progress, thought, portal_from, new impressions) and no-op.
  assert.doesNotThrow(() => {
    overlay.push({
      agent_id: "voxy-browser",
      color: "#A855F7",
      space: "window_px",
      x: 120,
      y: 90,
      look_at: [180, 120],
      click_ray_target: [180, 120],
      hold_progress: 0.72,
      safe_zone_patrol: true,
      thought: "Locked on!",
      portal_from: [0.0, 0.5],
      signal: { domain: "browser", impression: "hold" },
    });
    overlay.push({
      agent_id: "voxy-browser",
      x: 200,
      y: 120,
      tool: "type",
      thought: "Typing away…",
      signal: { domain: "browser", impression: "web" },
    });
    for (const imp of ["rig", "render", "sim", "uv", "shader", "keyframe", "liquify", "explode", "permission", "glitch"] as const) {
      overlay.push({
        agent_id: "voxy-browser",
        x: 220,
        y: 140,
        thought: `Testing ${imp}`,
        signal: { domain: "dcc", impression: imp },
        custom_fx: [
          {
            shape: "diamond",
            motion: "orbit",
            layer: "foreground",
            color: "#38BDF8",
            count: 3,
          },
        ],
      });
    }
    overlay.clear();
  });
});

test("declarative dynamics and custom FX layers clamp bounds and strip untrusted values", () => {
  const dyn = normalizeDynamicsConfig({
    enter_style: "liquify_rise",
    exit_style: "explode_out",
    squash_intensity: 99,
    squash_stiffness: Number.NaN,
    squash_damping: -5,
    recoil_intensity: 3.5,
    vfx_scale: -1,
    braking_wobble: false,
  });
  assert.equal(dyn.enter_style, "liquify_rise");
  assert.equal(dyn.exit_style, "explode_out");
  assert.equal(dyn.squash_intensity, 2.0);
  assert.equal(dyn.squash_stiffness, 210.0);
  assert.equal(dyn.squash_damping, 6.0);
  assert.equal(dyn.recoil_intensity, 2.0);
  assert.equal(dyn.vfx_scale, 0.0);
  assert.equal(dyn.braking_wobble, false);

  const el = normalizeCustomElement({
    shape: "star",
    motion: "rise",
    layer: "background",
    color: 'url("javascript:alert(1)")',
    radius_ratio: 10,
    speed: 99,
    count: 100,
    opacity: 0.001,
    offset: [25, -25],
  });
  assert.equal(el.shape, "star");
  assert.equal(el.motion, "rise");
  assert.equal(el.layer, "background");
  assert.equal(el.color, undefined);
  assert.equal(el.radius_ratio, 3.2);
  assert.equal(el.speed, 8.0);
  assert.equal(el.count, 16);
  assert.equal(el.opacity, 0.05);
  assert.deepEqual(el.offset, [4.0, -4.0]);

  const overlay = new BrowserSwarmOverlay();
  overlay.configure({
    skin: {
      schema: "dcc-cua.skin.v1",
      id: "studio.ext",
      name: "Studio Ext",
      body_shape: "voxy_subd",
      palette: { primary: "#16B9E6", secondary: "#0A74DA", eye: "#E9F6FB" },
      dynamics: { enter_style: "portal_warp", exit_style: "melt_away", squash_intensity: 1.4 },
      fx_layers: Array.from({ length: 12 }, () => ({
        when_impressions: ["render"],
        element: { shape: "halo", motion: "pulse", color: "#34D399" },
      })),
    },
  });
  const active = overlay.getActiveSkin();
  assert.equal(active.dynamics?.enter_style, "portal_warp");
  assert.equal(active.dynamics?.exit_style, "melt_away");
  assert.equal(active.fx_layers?.length, 8);
  assert.equal(resolvePresetSkin("prism")?.fx_layers?.length, 1);
  assert.equal(resolvePresetSkin("ember")?.dynamics?.exit_style, "explode_out");
  assert.equal(resolvePresetSkin("blueprint")?.dynamics?.enter_style, "pop_in");
});

test("stepCriticallyDampedSpring stays time-true at low FPS without slow-motion desync", () => {
  const omega = 24;
  // Simulate 3 frames at ~10fps (dt=0.1s -> 0.3s total elapsed) vs 18 frames at 60fps.
  let lowFpsPos = 0;
  let lowFpsVel = 0;
  for (let i = 0; i < 3; i += 1) {
    const res = stepCriticallyDampedSpring(lowFpsPos, 400, lowFpsVel, omega, 0.1);
    lowFpsPos = res.pos;
    lowFpsVel = res.vel;
  }

  let highFpsPos = 0;
  let highFpsVel = 0;
  for (let i = 0; i < 18; i += 1) {
    const res = stepCriticallyDampedSpring(highFpsPos, 400, highFpsVel, omega, 1 / 60);
    highFpsPos = res.pos;
    highFpsVel = res.vel;
  }

  assert.ok(Math.abs(lowFpsPos - highFpsPos) < 1.0, `expected converged match: ${lowFpsPos} vs ${highFpsPos}`);
  assert.ok(lowFpsPos > 395);

  // Stall >= 0.25s snaps directly to target to avoid rubber-band catch-up glitches.
  const snapped = stepCriticallyDampedSpring(10, 500, 120, omega, 0.3);
  assert.equal(snapped.pos, 500);
  assert.equal(snapped.vel, 0);
  assert.equal(snapped.settled, true);
});

test("createFrameTierController downgrades under sustained stutter, resists single spikes, and upgrades slowly", () => {
  const ctrl = createFrameTierController();
  assert.equal(ctrl.getState().resolved, "full");
  assert.equal(ctrl.getState().targetFps, 60);

  // A single 200ms frame spike must not downgrade tier prematurely.
  ctrl.recordFrame(200);
  assert.equal(ctrl.getState().resolved, "full");

  // Sustained 55ms frames (~18fps) should step down from full -> balanced -> lite cleanly.
  for (let i = 0; i < 25; i += 1) ctrl.recordFrame(55);
  assert.ok(
    ctrl.getState().resolved === "balanced" || ctrl.getState().resolved === "lite",
    `expected downgraded tier, got ${ctrl.getState().resolved}`,
  );

  // Sustained 120ms frames should reach reduced tier (15fps cap).
  for (let i = 0; i < 30; i += 1) ctrl.recordFrame(120);
  assert.equal(ctrl.getState().resolved, "reduced");
  assert.equal(ctrl.getState().targetFps, 15);

  // Brief smooth recovery (<3000ms) must NOT upgrade immediately (hysteresis).
  for (let i = 0; i < 30; i += 1) ctrl.recordFrame(16);
  assert.equal(ctrl.getState().resolved, "reduced");

  // Sustained smooth 16ms frames (>=3s per step) climb back gradually.
  for (let i = 0; i < 650; i += 1) ctrl.recordFrame(16);
  assert.equal(ctrl.getState().resolved, "full");
});

test("performance_tier and prefersReducedMotion clamp FPS and respect overrides", () => {
  const reducedAuto = createFrameTierController({ prefersReducedMotion: true });
  assert.equal(reducedAuto.getState().resolved, "reduced");
  assert.equal(reducedAuto.getState().targetFps, 15);

  // Manual override pins the tier and clamps max_fps into [10, 120].
  assert.equal(resolveEffectiveFpsCap("full", 240), 60);
  assert.equal(resolveEffectiveFpsCap("balanced", 24), 24);
  assert.equal(resolveEffectiveFpsCap("lite", 4), 10);

  const overlay = new BrowserSwarmOverlay();
  overlay.configure({ performance_tier: "lite", max_fps: 24 });
  assert.equal(overlay.getPerformanceState().configured, "lite");
  assert.equal(overlay.getPerformanceState().resolved, "lite");
  assert.equal(overlay.getPerformanceState().targetFps, 24);
});

test("auto tier restores from reduced motion when preference clears and handles sustained 300ms RAF stalls", () => {
  const ctrl = createFrameTierController({ prefersReducedMotion: true });
  assert.equal(ctrl.getState().resolved, "reduced");

  // Leaving OS reduced-motion restores previous auto tier instead of staying stuck in reduced.
  ctrl.configure({ prefersReducedMotion: false });
  assert.equal(ctrl.getState().resolved, "full");

  // Sustained 300ms RAF stalls (~3.3fps) still count toward auto downgrade hysteresis.
  for (let i = 0; i < 30; i += 1) ctrl.recordFrame(300);
  assert.notEqual(ctrl.getState().resolved, "full");

  // Explicit tier remains pinned across prefersReducedMotion toggles.
  ctrl.configure({ configured: "balanced", prefersReducedMotion: true });
  assert.equal(ctrl.getState().resolved, "balanced");
});

test("SwarmOverlaySettings configure payload forwards lite tier and 12 FPS cleanly", () => {
  const wireConfigure = JSON.parse(
    JSON.stringify({ performance_tier: "lite", max_fps: 12 }),
  );
  const overlay = new BrowserSwarmOverlay();
  overlay.configure(wireConfigure);
  assert.equal(overlay.getPerformanceState().configured, "lite");
  assert.equal(overlay.getPerformanceState().resolved, "lite");
  assert.equal(overlay.getPerformanceState().targetFps, 12);
});

class FakeStyle {
  cssText = "";
  display = "";
  transform = "";
  width = "";
  height = "";
  background = "";
  opacity = "";
  backgroundImage = "";
  backgroundSize = "";
  backgroundPosition = "";
  private props = new Map<string, string>();
  setProperty(name: string, value: string): void {
    this.props.set(name, value);
  }
  getPropertyValue(name: string): string {
    return this.props.get(name) ?? "";
  }
}

class FakeNode {
  tagName: string;
  id = "";
  className = "";
  textContent = "";
  src = "";
  dataset: Record<string, string> = {};
  style = new FakeStyle();
  children: FakeNode[] = [];
  parentNode: FakeNode | null = null;
  shadowRoot: FakeNode | null = null;
  clientWidth = 0;
  clientHeight = 0;
  clientLeft = 0;
  clientTop = 0;
  connectedRoot = false;
  private attrs = new Map<string, string>();
  private _innerHTML = "";
  private rect = { width: 0, height: 0, left: 0, top: 0, right: 0, bottom: 0, x: 0, y: 0 };

  constructor(tagName: string) {
    this.tagName = tagName.toUpperCase();
    this.connectedRoot = this.tagName === "HTML" || this.tagName === "BODY" || this.tagName === "ROOT-CONTAINER";
  }

  get isConnected(): boolean {
    if (this.connectedRoot) {
      return true;
    }
    return this.parentNode ? this.parentNode.isConnected : false;
  }

  get childElementCount(): number {
    return this.children.length;
  }

  setBounds(width: number, height: number, left = 0, top = 0): void {
    this.clientWidth = width;
    this.clientHeight = height;
    this.rect = {
      width,
      height,
      left,
      top,
      right: left + width,
      bottom: top + height,
      x: left,
      y: top,
    };
  }

  getBoundingClientRect() {
    return { ...this.rect, toJSON: () => ({}) };
  }

  setAttribute(name: string, value: string): void {
    this.attrs.set(name, value);
    if (name === "class") this.className = value;
    if (name === "id") this.id = value;
  }

  getAttribute(name: string): string | null {
    if (name === "class") return this.className || this.attrs.get(name) || null;
    if (name === "id") return this.id || this.attrs.get(name) || null;
    return this.attrs.get(name) ?? null;
  }

  appendChild<T extends FakeNode>(child: T): T {
    child.parentNode = this;
    this.children.push(child);
    return child;
  }

  append(...nodes: FakeNode[]): void {
    for (const node of nodes) {
      this.appendChild(node);
    }
  }

  replaceChildren(...nodes: FakeNode[]): void {
    for (const child of this.children) {
      child.parentNode = null;
    }
    this.children = [];
    for (const node of nodes) {
      this.appendChild(node);
    }
  }

  remove(): void {
    if (!this.parentNode) return;
    const idx = this.parentNode.children.indexOf(this);
    if (idx >= 0) this.parentNode.children.splice(idx, 1);
    this.parentNode = null;
  }

  attachShadow(_init: { mode: string }): FakeNode {
    const root = new FakeNode("#shadow-root");
    root.parentNode = this;
    this.shadowRoot = root;
    return root;
  }

  addEventListener(): void {}
  removeEventListener(): void {}

  get innerHTML(): string {
    return this._innerHTML;
  }

  set innerHTML(html: string) {
    this._innerHTML = html;
    this.replaceChildren();
    // Parse opening tags with their literal attributes so querySelector and getAttribute inspect real markup.
    const tagRe = /<([a-zA-Z][\w-]*)([^>]*)>/g;
    let match: RegExpExecArray | null;
    while ((match = tagRe.exec(html)) !== null) {
      const tag = match[1];
      if (!tag) continue;
      const attrText = match[2] ?? "";
      const el = new FakeNode(tag);
      const attrRe = /([a-zA-Z_:][\w:.-]*)="([^"]*)"/g;
      let am: RegExpExecArray | null;
      while ((am = attrRe.exec(attrText)) !== null) {
        const attrName = am[1];
        if (attrName) el.setAttribute(attrName, am[2] ?? "");
      }
      this.appendChild(el);
    }
  }

  querySelector<T = FakeNode>(selector: string): T | null {
    return (this.querySelectorAll<T>(selector)[0] ?? null);
  }

  querySelectorAll<T = FakeNode>(selector: string): T[] {
    const wantedClass = selector.startsWith(".") ? selector.slice(1) : null;
    const wantedTag = !wantedClass ? selector.toUpperCase() : null;
    const matches: FakeNode[] = [];
    const visit = (node: FakeNode): void => {
      for (const child of node.children) {
        if (wantedClass) {
          const classes = child.className.split(/\s+/).filter(Boolean);
          if (classes.includes(wantedClass)) matches.push(child);
        } else if (wantedTag && child.tagName === wantedTag) {
          matches.push(child);
        }
        visit(child);
      }
    };
    visit(this);
    return matches as T[];
  }
}

function withFakeDom(
  fn: (env: {
    docRoot: FakeNode;
    createContainer: (
      width: number,
      height: number,
      opts?: { connected?: boolean; left?: number; top?: number },
    ) => FakeNode;
    windowListeners: Map<string, Set<(...args: unknown[]) => void>>;
    docListeners: Map<string, Set<(...args: unknown[]) => void>>;
    mqlListeners: Set<(...args: unknown[]) => void>;
    pendingRafs: Map<number, (now: number) => void>;
    flushRaf: (now?: number) => void;
    observers: Array<{
      target: unknown;
      options: ResizeObserverOptions | undefined;
      disconnected: boolean;
      trigger: () => void;
    }>;
    setWindowMetrics: (width: number, height: number, dpr?: number) => void;
  }) => void,
): void {
  const prevDocument = Object.getOwnPropertyDescriptor(globalThis, "document");
  const prevWindow = Object.getOwnPropertyDescriptor(globalThis, "window");
  const prevResizeObserver = Object.getOwnPropertyDescriptor(globalThis, "ResizeObserver");
  const prevRaf = Object.getOwnPropertyDescriptor(globalThis, "requestAnimationFrame");
  const prevCancelRaf = Object.getOwnPropertyDescriptor(globalThis, "cancelAnimationFrame");

  const docRoot = new FakeNode("HTML");
  const windowListeners = new Map<string, Set<(...args: unknown[]) => void>>();
  const docListeners = new Map<string, Set<(...args: unknown[]) => void>>();
  const mqlListeners = new Set<(...args: unknown[]) => void>();
  const pendingRafs = new Map<number, (now: number) => void>();
  let nextRafId = 1;
  const observers: Array<{
    target: unknown;
    options: ResizeObserverOptions | undefined;
    disconnected: boolean;
    trigger: () => void;
  }> = [];

  const fakeWindow = {
    innerWidth: 1920,
    innerHeight: 1080,
    devicePixelRatio: 1,
    addEventListener(type: string, cb: (...args: unknown[]) => void) {
      if (!windowListeners.has(type)) windowListeners.set(type, new Set());
      windowListeners.get(type)!.add(cb);
    },
    removeEventListener(type: string, cb: (...args: unknown[]) => void) {
      windowListeners.get(type)?.delete(cb);
    },
    matchMedia: () => ({
      matches: false,
      addEventListener(_type: string, cb: (...args: unknown[]) => void) {
        mqlListeners.add(cb);
      },
      removeEventListener(_type: string, cb: (...args: unknown[]) => void) {
        mqlListeners.delete(cb);
      },
    }),
  };

  const fakeDocument = {
    hidden: false,
    documentElement: docRoot,
    body: docRoot,
    createElement: (tag: string) => new FakeNode(tag),
    createElementNS: (_ns: string, tag: string) => new FakeNode(tag),
    createDocumentFragment: () => new FakeNode("#fragment"),
    addEventListener(type: string, cb: (...args: unknown[]) => void) {
      if (!docListeners.has(type)) docListeners.set(type, new Set());
      docListeners.get(type)!.add(cb);
    },
    removeEventListener(type: string, cb: (...args: unknown[]) => void) {
      docListeners.get(type)?.delete(cb);
    },
  };

  class FakeResizeObserver {
    private cb: () => void;
    private record: {
      target: unknown;
      options: ResizeObserverOptions | undefined;
      disconnected: boolean;
      trigger: () => void;
    };
    constructor(cb: () => void) {
      this.cb = cb;
      this.record = {
        target: null,
        options: undefined,
        disconnected: false,
        trigger: () => {
          if (!this.record.disconnected) this.cb();
        },
      };
      observers.push(this.record);
    }
    observe(target: unknown, options?: ResizeObserverOptions): void {
      this.record.target = target;
      this.record.options = options;
    }
    disconnect(): void {
      this.record.disconnected = true;
    }
  }

  Object.defineProperty(globalThis, "document", { configurable: true, value: fakeDocument });
  Object.defineProperty(globalThis, "window", { configurable: true, value: fakeWindow });
  Object.defineProperty(globalThis, "ResizeObserver", { configurable: true, value: FakeResizeObserver });
  Object.defineProperty(globalThis, "requestAnimationFrame", {
    configurable: true,
    value: (cb: (now: number) => void) => {
      const id = nextRafId++;
      pendingRafs.set(id, cb);
      return id;
    },
  });
  Object.defineProperty(globalThis, "cancelAnimationFrame", {
    configurable: true,
    value: (id: number) => {
      pendingRafs.delete(id);
    },
  });

  try {
    fn({
      docRoot,
      createContainer(width: number, height: number, opts?: { connected?: boolean; left?: number; top?: number }) {
        const container = new FakeNode("ROOT-CONTAINER");
        container.connectedRoot = opts?.connected ?? true;
        container.setBounds(width, height, opts?.left ?? 0, opts?.top ?? 0);
        return container;
      },
      windowListeners,
      docListeners,
      mqlListeners,
      pendingRafs,
      flushRaf(now?: number) {
        const batch = [...pendingRafs.entries()];
        pendingRafs.clear();
        const ts = now ?? performance.now() + 16;
        for (const [, cb] of batch) cb(ts);
      },
      observers,
      setWindowMetrics(width: number, height: number, dpr = 1) {
        fakeWindow.innerWidth = width;
        fakeWindow.innerHeight = height;
        fakeWindow.devicePixelRatio = dpr;
      },
    });
  } finally {
    if (prevDocument) Object.defineProperty(globalThis, "document", prevDocument);
    else delete (globalThis as Record<string, unknown>).document;
    if (prevWindow) Object.defineProperty(globalThis, "window", prevWindow);
    else delete (globalThis as Record<string, unknown>).window;
    if (prevResizeObserver) Object.defineProperty(globalThis, "ResizeObserver", prevResizeObserver);
    else delete (globalThis as Record<string, unknown>).ResizeObserver;
    if (prevRaf) Object.defineProperty(globalThis, "requestAnimationFrame", prevRaf);
    else delete (globalThis as Record<string, unknown>).requestAnimationFrame;
    if (prevCancelRaf) Object.defineProperty(globalThis, "cancelAnimationFrame", prevCancelRaf);
    else delete (globalThis as Record<string, unknown>).cancelAnimationFrame;
  }
}

test("BrowserSwarmOverlayOptions container + useLightDom mounts .dcc-swarm-light-host without Shadow DOM and cleans up on destroy", () => {
  withFakeDom(({ docRoot, createContainer, windowListeners, docListeners, mqlListeners, pendingRafs, observers }) => {
    const container = createContainer(640, 360);
    const overlay = new BrowserSwarmOverlay({
      container: container as unknown as HTMLElement,
      useLightDom: true,
    });
    overlay.configure({ performance_tier: "reduced" });
    overlay.push({
      agent_id: "buddy-viewport",
      space: "window_normalized",
      x: 0.5,
      y: 0.5,
      effect: "none",
    });

    // Mounted inside container (not documentElement) in light DOM without shadowRoot or inline <style>.
    assert.equal(docRoot.children.length, 0);
    assert.equal(container.children.length, 1);
    const host = container.children[0]!;
    assert.equal(host.id, "dcc-cua-viewport-swarm-overlay");
    assert.equal(host.className, "dcc-swarm-light-host");
    assert.equal(host.shadowRoot, null);
    assert.equal(host.querySelector("style"), null);
    assert.ok(host.querySelector(".stage"));
    assert.ok(host.querySelector(".svg-layer"));
    assert.equal(observers.length, 1);
    assert.equal(observers[0]!.target, container);
    assert.equal(observers[0]!.options?.box, "border-box");
    assert.equal(observers[0]!.disconnected, false);
    assert.equal(windowListeners.get("resize")?.size, 1);
    assert.equal(docListeners.get("visibilitychange")?.size, 1);
    assert.equal(mqlListeners.size, 1);
    assert.ok(pendingRafs.size > 0, "expected a queued animation frame before destroy()");

    // destroy() removes host, disconnects ResizeObserver, cancels queued RAF, and unbinds all lifecycle listeners.
    overlay.destroy();
    assert.equal(container.children.length, 0);
    assert.equal(host.isConnected, false);
    assert.equal(observers[0]!.disconnected, true);
    assert.equal(windowListeners.get("resize")?.size ?? 0, 0);
    assert.equal(docListeners.get("visibilitychange")?.size ?? 0, 0);
    assert.equal(mqlListeners.size, 0);
    assert.equal(pendingRafs.size, 0);

    // Default (no options) preserves Shadow DOM mounting with injected <style> for browser extensions.
    const defaultOverlay = new BrowserSwarmOverlay();
    defaultOverlay.configure({ performance_tier: "reduced" });
    defaultOverlay.push({
      agent_id: "ext-cursor",
      space: "window_px",
      x: 120,
      y: 80,
      effect: "none",
    });
    assert.equal(docRoot.children.length, 1);
    const extHost = docRoot.children[0]!;
    assert.equal(extHost.id, "dcc-cua-swarm-overlay");
    assert.equal(extHost.className, "");
    assert.ok(extHost.shadowRoot);
    assert.ok(extHost.shadowRoot.querySelector("style"));
    defaultOverlay.destroy();
    assert.equal(docRoot.children.length, 0);
  });
});

test("computeAdaptiveScales produces compact scale for small tiles and bounded scale on 2x DPR", () => {
  withFakeDom(({ createContainer, setWindowMetrics }) => {
    // Dense 16-up / 24-up monitor wall tile (minDim < 320): smoothly shrinks down toward 0.36x.
    setWindowMetrics(1920, 1080, 1.0);
    const tinyTile = createContainer(240, 140);
    const tileOverlay = new BrowserSwarmOverlay({
      container: tinyTile as unknown as HTMLElement,
      useLightDom: true,
    });
    tileOverlay.configure({ adaptive_resolution: true, reference_height: 820 });
    const defaultTiny = tileOverlay.computeAdaptiveScales();
    assert.ok(defaultTiny.cursorScale >= 0.36 && defaultTiny.cursorScale <= 0.45, `got ${defaultTiny.cursorScale}`);

    tileOverlay.configure({ cursor_scale: 0.52, font_scale: 0.72, adaptive_resolution: true, reference_height: 820 });
    const scaledTiny = tileOverlay.computeAdaptiveScales();
    assert.ok(scaledTiny.cursorScale >= 0.34 && scaledTiny.cursorScale <= 0.55, `got ${scaledTiny.cursorScale}`);

    // 4K high-DPI pane (dpr = 2.0): gently damped vs dpr = 1.0 and bounded cleanly.
    const uhdStage = createContainer(1800, 1100);
    const uhdOverlay = new BrowserSwarmOverlay({
      container: uhdStage as unknown as HTMLElement,
      useLightDom: true,
    });
    uhdOverlay.configure({ cursor_scale: 0.88, font_scale: 0.92, adaptive_resolution: true, reference_height: 820 });
    setWindowMetrics(3840, 2160, 1.0);
    const dpr1 = uhdOverlay.computeAdaptiveScales();
    setWindowMetrics(3840, 2160, 2.0);
    const dpr2 = uhdOverlay.computeAdaptiveScales();
    assert.ok(dpr2.cursorScale < dpr1.cursorScale, `expected 2x DPR damping: ${dpr2.cursorScale} < ${dpr1.cursorScale}`);
    assert.ok(dpr2.cursorScale > 0.7 && dpr2.cursorScale <= 1.1, `got ${dpr2.cursorScale}`);
    assert.ok(dpr2.fontScale <= 1.1, `got ${dpr2.fontScale}`);

    // Full-window Chrome extension at 4K 2x DPR stays bounded at default user scale and preserves explicit user scaling.
    const fullWindowOverlay = new BrowserSwarmOverlay();
    const fullDefault = fullWindowOverlay.computeAdaptiveScales();
    assert.ok(fullDefault.cursorScale <= 1.12, `got ${fullDefault.cursorScale}`);
    assert.ok(fullDefault.fontScale <= 1.12, `got ${fullDefault.fontScale}`);
    fullWindowOverlay.configure({ cursor_scale: 2.0 });
    const fullZoomed = fullWindowOverlay.computeAdaptiveScales();
    assert.ok(fullZoomed.cursorScale > 1.5 && fullZoomed.cursorScale <= 2.5, `got ${fullZoomed.cursorScale}`);
  });
});

test("ResizeObserver re-projects normalized coordinates on container resize", () => {
  withFakeDom(({ createContainer, observers }) => {
    const container = createContainer(400, 200);
    const overlay = new BrowserSwarmOverlay({
      container: container as unknown as HTMLElement,
      useLightDom: true,
    });
    overlay.configure({ performance_tier: "reduced" });
    overlay.push({
      agent_id: "voxy-resize",
      space: "window_normalized",
      x: 0.5,
      y: 0.25,
      highlight_rect: [0.25, 0.5, 0.5, 0.25],
      effect: "none",
    });

    const host = container.children[0]!;
    const cursorEl = host.querySelector(".cursor")!;
    const highlightEl = host.querySelector(".highlight")!;
    assert.equal(cursorEl.style.transform, "translate3d(200.0px, 50.0px, 0) rotate(0.0deg)");
    assert.equal(highlightEl.style.transform, "translate3d(96.0px, 96.0px, 0)");
    assert.equal(highlightEl.style.width, "208px");
    assert.equal(highlightEl.style.height, "58px");

    // Resize container to 800x400 and notify ResizeObserver.
    container.setBounds(800, 400);
    assert.equal(observers.length, 1);
    observers[0]!.trigger();

    assert.equal(cursorEl.style.transform, "translate3d(400.0px, 100.0px, 0) rotate(0.0deg)");
    assert.equal(highlightEl.style.transform, "translate3d(196.0px, 196.0px, 0)");
    assert.equal(highlightEl.style.width, "408px");
    assert.equal(highlightEl.style.height, "108px");

    overlay.destroy();
  });
});

test("inline mascot and FX SVGs carry explicit width and height attributes", () => {
  withFakeDom(({ createContainer }) => {
    const container = createContainer(800, 600);
    const overlay = new BrowserSwarmOverlay({
      container: container as unknown as HTMLElement,
      useLightDom: true,
    });
    overlay.configure({ skin_name: "voxy", performance_tier: "reduced" });
    overlay.push({
      agent_id: "voxy-svg-check",
      space: "window_normalized",
      x: 0.5,
      y: 0.5,
      effect: "none",
    });

    const host = container.children[0]!;
    const voxySvg = host.querySelector(".voxy-svg");
    const fxBgSvg = host.querySelector(".custom-fx-bg");
    const fxFgSvg = host.querySelector(".custom-fx-fg");
    const svgLayer = host.querySelector(".svg-layer");
    assert.ok(voxySvg, "expected .voxy-svg");
    assert.equal(voxySvg.getAttribute("width"), "54");
    assert.equal(voxySvg.getAttribute("height"), "54");
    assert.ok(fxBgSvg, "expected .custom-fx-bg");
    assert.equal(fxBgSvg.getAttribute("width"), "180");
    assert.equal(fxBgSvg.getAttribute("height"), "180");
    assert.ok(fxFgSvg, "expected .custom-fx-fg");
    assert.equal(fxFgSvg.getAttribute("width"), "180");
    assert.equal(fxFgSvg.getAttribute("height"), "180");
    assert.ok(svgLayer, "expected .svg-layer");
    assert.equal(svgLayer.getAttribute("width"), "100%");
    assert.equal(svgLayer.getAttribute("height"), "100%");

    // Verify Fold Dango mascot SVG also carries explicit intrinsic dimensions.
    overlay.configure({ skin_name: "fold_dango", performance_tier: "reduced" });
    overlay.push({
      agent_id: "dango-svg-check",
      space: "window_normalized",
      x: 0.5,
      y: 0.5,
      effect: "none",
    });
    const dangoSvg = host.querySelector(".dango-svg");
    assert.ok(dangoSvg, "expected .dango-svg");
    assert.equal(dangoSvg.getAttribute("width"), "58");
    assert.equal(dangoSvg.getAttribute("height"), "58");

    overlay.destroy();
  });
});

test("configure preserves live cursors across HUD/scale updates and recreates stage only when mount changes", () => {
  withFakeDom(({ createContainer }) => {
    const containerA = createContainer(640, 360);
    const containerB = createContainer(800, 450);
    const overlay = new BrowserSwarmOverlay({
      container: containerA as unknown as HTMLElement,
      useLightDom: true,
    });
    overlay.configure({
      skin: VOXY_DEFAULT_SKIN,
      dock: "hud",
      hud_title: "MCP · MAYA",
      metrics_text: "20%",
      cursor_scale: 0.88,
      font_scale: 0.92,
      performance_tier: "reduced",
    });
    overlay.push({
      agent_id: "buddy:maya:model",
      space: "window_normalized",
      x: 0.4,
      y: 0.6,
      effect: "none",
    });

    const initialHost = containerA.children[0]!;
    const initialCursor = initialHost.querySelector(".cursor")!;
    assert.ok(initialCursor);

    // Repeated telemetry/scale/same-mount configure calls must preserve both the host and live cursor node.
    overlay.configure({
      container: containerA as unknown as HTMLElement,
      useLightDom: true,
      skin: VOXY_DEFAULT_SKIN,
      dock: "hud",
      hud_title: "MCP · MAYA",
      metrics_text: "75%",
      cursor_scale: 0.72,
      font_scale: 0.84,
    });
    assert.equal(containerA.children[0], initialHost);
    assert.equal(initialHost.querySelector(".cursor"), initialCursor);
    assert.equal(initialHost.querySelector(".hud-text")?.textContent, "MCP · MAYA · 75%");

    // Changing container recreates the stage cleanly in the new container.
    overlay.configure({
      container: containerB as unknown as HTMLElement,
      useLightDom: true,
    });
    assert.equal(containerA.children.length, 0);
    overlay.push({
      agent_id: "buddy:maya:model",
      space: "window_normalized",
      x: 0.5,
      y: 0.5,
      effect: "none",
    });
    assert.equal(containerB.children.length, 1);
    const lightHostB = containerB.children[0]!;
    assert.equal(lightHostB.className, "dcc-swarm-light-host");
    assert.equal(lightHostB.shadowRoot, null);

    // Changing useLightDom recreates the stage in Shadow DOM mode.
    overlay.configure({ useLightDom: false });
    assert.equal(containerB.children.length, 0);
    overlay.push({
      agent_id: "buddy:maya:model",
      space: "window_normalized",
      x: 0.5,
      y: 0.5,
      effect: "none",
    });
    assert.equal(containerB.children.length, 1);
    assert.ok(containerB.children[0]!.shadowRoot);

    overlay.destroy();
    assert.equal(containerB.children.length, 0);
  });
});

test("destroy resets transient burst pool and handles detached containers and humanYieldActive remounts", () => {
  withFakeDom(({ createContainer }) => {
    // 1. Saturate full-tier burst pool (cap 16), call destroy(), then push immediately.
    const burstContainer = createContainer(640, 360);
    const burstOverlay = new BrowserSwarmOverlay({
      container: burstContainer as unknown as HTMLElement,
      useLightDom: true,
    });
    burstOverlay.configure({ performance_tier: "full" });
    for (let i = 0; i < 16; i += 1) {
      burstOverlay.push({
        agent_id: `burst-${i}`,
        space: "window_px",
        x: 50 + i * 10,
        y: 60,
        effect: "pulse",
      });
    }
    const oldStage = burstContainer.children[0]!.querySelector(".stage")!;
    assert.equal(oldStage.querySelectorAll(".voxel-burst").length, 16);

    burstOverlay.destroy();
    burstOverlay.push({
      agent_id: "post-destroy-cursor",
      space: "window_px",
      x: 120,
      y: 90,
      effect: "none",
    });
    const newStage = burstContainer.children[0]!.querySelector(".stage")!;
    const spawnRings = newStage
      .querySelectorAll(".voxel-burst")
      .filter((el) => el.dataset.kind === "rings");
    assert.equal(spawnRings.length, 1, "expected fresh spawn ring immediately after destroy()");
    burstOverlay.destroy();

    // 2. Detached scoped container: reuse existing host on repeated pushes and remove it on destroy().
    const detachedContainer = createContainer(500, 300, { connected: false });
    assert.equal(detachedContainer.isConnected, false);
    const detachedOverlay = new BrowserSwarmOverlay({
      container: detachedContainer as unknown as HTMLElement,
      useLightDom: true,
    });
    detachedOverlay.configure({ performance_tier: "reduced" });
    detachedOverlay.push({
      agent_id: "detached-agent",
      space: "window_normalized",
      x: 0.2,
      y: 0.3,
      effect: "none",
    });
    const firstDetachedHost = detachedContainer.children[0]!;
    detachedOverlay.push({
      agent_id: "detached-agent",
      space: "window_normalized",
      x: 0.6,
      y: 0.7,
      effect: "none",
    });
    assert.equal(detachedContainer.children.length, 1);
    assert.equal(detachedContainer.children[0], firstDetachedHost);

    detachedOverlay.destroy();
    assert.equal(detachedContainer.children.length, 0);

    // 3. humanYieldActive persists onto replacement stages after destroy() + remount.
    const yieldContainer = createContainer(640, 360);
    const yieldOverlay = new BrowserSwarmOverlay({
      container: yieldContainer as unknown as HTMLElement,
      useLightDom: true,
    });
    yieldOverlay.configure({ performance_tier: "reduced" });
    yieldOverlay.setHumanYield(true);
    yieldOverlay.push({
      agent_id: "yield-agent",
      space: "window_normalized",
      x: 0.5,
      y: 0.5,
      effect: "none",
    });
    assert.equal(yieldContainer.children[0]!.querySelector(".stage")?.dataset.humanYield, "true");

    yieldOverlay.destroy();
    yieldOverlay.push({
      agent_id: "yield-agent",
      space: "window_normalized",
      x: 0.5,
      y: 0.5,
      effect: "none",
    });
    assert.equal(yieldContainer.children[0]!.querySelector(".stage")?.dataset.humanYield, "true");
    yieldOverlay.destroy();
  });
});

test("scoped window_px translates by container origin and retains gazeSpace across mixed-space resizes", () => {
  withFakeDom(({ docRoot, createContainer, observers, flushRaf }) => {
    const container = createContainer(400, 200, { left: 100, top: 50 });
    const overlay = new BrowserSwarmOverlay({
      container: container as unknown as HTMLElement,
      useLightDom: true,
    });
    overlay.configure({ performance_tier: "full" });
    overlay.push({
      agent_id: "scoped-px",
      space: "window_px",
      x: 260,
      y: 130,
      look_at: [140, 100],
      highlight_rect: [220, 110, 80, 40],
      effect: "none",
    });

    const host = container.children[0]!;
    const cursorEl = host.querySelector(".cursor")!;
    const highlightEl = host.querySelector(".highlight")!;
    assert.equal(observers[0]!.options?.box, "border-box");
    assert.equal(cursorEl.style.transform, "translate3d(160.0px, 80.0px, 0) rotate(0.0deg)");
    assert.equal(highlightEl.style.transform, "translate3d(116.0px, 56.0px, 0)");
    assert.equal(highlightEl.style.width, "88px");
    assert.equal(highlightEl.style.height, "48px");

    // Follow-up normalized position update omits look_at; retained window_px gaze must keep its space.
    overlay.push({
      agent_id: "scoped-px",
      space: "window_normalized",
      x: 0.5,
      y: 0.5,
      effect: "none",
    });

    // Resize & shift container to origin (40, 20) and size 800x400.
    container.setBounds(800, 400, 40, 20);
    observers[0]!.trigger();
    assert.equal(cursorEl.style.transform, "translate3d(400.0px, 200.0px, 0) rotate(0.0deg)");

    // Advance one animation frame so eye gaze updates from re-projected lookAt = (140 - 40, 100 - 20) = (100, 80).
    // Since (100, 80) is left and up from cursor (400, 200), both gaze X and Y translations must be negative.
    flushRaf(performance.now() + 32);
    const eyesOpen = cursorEl.querySelector(".eyes-open");
    const eyeTransform = eyesOpen?.getAttribute("transform") ?? "";
    const eyeMatch = /^translate\((-?\d+(?:\.\d+)?),\s*(-?\d+(?:\.\d+)?)\)$/.exec(eyeTransform);
    assert.ok(eyeMatch, `expected eyes-open translate transform, got: ${eyeTransform}`);
    const gazeX = Number(eyeMatch[1]);
    const gazeY = Number(eyeMatch[2]);
    assert.ok(gazeX < 0, `expected negative gazeX looking left toward (100, 80), got ${gazeX}`);
    assert.ok(gazeY < 0, `expected negative gazeY looking up toward (100, 80), got ${gazeY}`);

    overlay.destroy();

    // Full-window mount (or document.body mount) must NOT offset window_px coordinates.
    docRoot.setBounds(1920, 1080, 100, 50);
    const fullOverlay = new BrowserSwarmOverlay({
      container: docRoot as unknown as HTMLElement,
      useLightDom: true,
    });
    fullOverlay.configure({ performance_tier: "reduced" });
    fullOverlay.push({
      agent_id: "doc-px",
      space: "window_px",
      x: 260,
      y: 130,
      effect: "none",
    });
    const fullCursor = docRoot.children[0]!.querySelector(".cursor")!;
    assert.equal(fullCursor.style.transform, "translate3d(260.0px, 130.0px, 0) rotate(0.0deg)");
    fullOverlay.destroy();
  });
});
