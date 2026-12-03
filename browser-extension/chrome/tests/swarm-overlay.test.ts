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
