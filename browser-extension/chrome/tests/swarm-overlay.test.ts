import assert from "node:assert/strict";
import test from "node:test";

import { BrowserSwarmOverlay, isSafeSpriteDataUri, type SwarmSkinSpec } from "../swarm-overlay.ts";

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
      });
    }
    overlay.clear();
  });
});
