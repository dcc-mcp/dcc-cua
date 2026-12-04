import assert from "node:assert/strict";
import test from "node:test";

import {
  BrowserSwarmOverlay,
  isSafeSpriteDataUri,
  normalizeCustomElement,
  normalizeDynamicsConfig,
  resolvePresetSkin,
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
