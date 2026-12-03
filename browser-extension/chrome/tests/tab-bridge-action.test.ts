import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { stripTypeScriptTypes } from "node:module";
import { runInNewContext } from "node:vm";
import { randomUUID } from "node:crypto";
import { test } from "node:test";
import { validateContentCommand } from "../content-protocol.ts";
import { isObject } from "../protocol.ts";
import { snapshotElementName } from "../snapshot-name.ts";
import {
  BrowserSwarmOverlay,
  VOXY_DEFAULT_SKIN,
  isSafeSpriteDataUri,
  resolvePresetSkin,
} from "../swarm-overlay.ts";

function fixture() {
  let listener: (message: unknown, sender: unknown, response: (value: any) => void) => boolean;
  class Element {
    tagName = "BUTTON"; type = "button"; hidden = false; isConnected = true; tabIndex = 0;
    textContent = "Continue"; innerText = "Continue"; isContentEditable = false;
    disabled = false; clicks = 0;
    getAttribute(name: string) { return name === "role" ? "button" : null; }
    getBoundingClientRect() { return { top: 1, left: 1, bottom: 20, right: 30, width: 29, height: 19 }; }
    matches(selector: string) { return selector === ":disabled" ? this.disabled : true; }
    hasAttribute() { return false; }
    click() { this.clicks += 1; }
  }
  const element = new Element();
  let source = readFileSync(new URL("../entrypoints/tab-bridge.ts", import.meta.url), "utf8")
    .replace(/^import[\s\S]*?;\r?\n/gm, "")
    .replace("export default defineUnlistedScript", "defineUnlistedScript");
  runInNewContext(stripTypeScriptTypes(source), {
    browser: { runtime: { onMessage: { addListener(value: typeof listener) { listener = value; } } } },
    defineUnlistedScript: (run: () => void) => run(),
    validateContentCommand, isObject, snapshotElementName, BrowserSwarmOverlay,
    document: { title: "fixture", querySelectorAll: () => [element] },
    location: { origin: "https://example.com", href: "https://example.com/account" },
    window: { innerWidth: 800, innerHeight: 600 }, crypto: { randomUUID },
    HTMLElement: Element, HTMLInputElement: Element, HTMLTextAreaElement: class {},
    getComputedStyle: () => ({ display: "block", visibility: "visible", opacity: "1" }),
  });
  function command(data: Record<string, unknown>) {
    let result: any;
    listener({ type: "dcc_cua_command", command: { schema: "dcc-cua.browser-extension.v1", session_nonce: "pair-1", ...data } }, {}, value => { result = value; });
    return result;
  }
  assert.equal(command({ method: "pair" }).ok, true);
  return { element, command };
}

test("real tab bridge consumes one observed click and rejects changed controls", () => {
  for (const change of ["disabled", "name", "replay"] as const) {
    const { element, command } = fixture();
    const snapshot = command({ method: "snapshot", max_nodes: 10 }).result;
    const action = { method: "click", snapshot_id: snapshot.snapshot_id, ref: snapshot.refs[0].ref };
    if (change === "disabled") element.disabled = true;
    if (change === "name") element.textContent = "Delete account";
    if (change === "replay") assert.equal(command(action).ok, true);
    assert.equal(command(action).error.code, "stale_observation");
    assert.equal(element.clicks, change === "replay" ? 1 : 0);
  }
});

test("tab bridge declares password controls sensitive without reading their value", () => {
  const { element, command } = fixture();
  element.type = "password";
  Object.defineProperty(element, "value", { get() { throw new Error("must never read credentials"); } });
  const snapshot = command({ method: "snapshot", max_nodes: 10 });
  assert.equal(snapshot.ok, true);
  assert.equal(snapshot.result.refs[0].states.sensitive, true);
});

test("navigation preparation revokes nonce, document and all old snapshot refs", () => {
  const { command } = fixture();
  const snapshot = command({ method: "snapshot", max_nodes: 10 }).result;
  assert.equal(command({ method: "prepare_navigation", snapshot_id: "old" }).error.code, "stale_observation");
  assert.equal(command({ method: "prepare_navigation", snapshot_id: snapshot.snapshot_id }).result.invalidated, true);
  assert.equal(command({ method: "snapshot", max_nodes: 10 }).error.code, "pairing_mismatch");
  assert.equal(command({ method: "click", snapshot_id: snapshot.snapshot_id, ref: snapshot.refs[0].ref }).error.code, "pairing_mismatch");
  assert.equal(command({ method: "pair" }).ok, true);
  assert.notEqual(command({ method: "snapshot", max_nodes: 10 }).result.snapshot_id, snapshot.snapshot_id);
});

test("browser swarm overlay defaults to Voxy skin and honors runtime skin injection", () => {
  const overlay = new BrowserSwarmOverlay();
  assert.equal(overlay.getCursorStyle(), "voxy");
  assert.equal(overlay.getActiveSkin().id, VOXY_DEFAULT_SKIN.id);
  assert.equal(overlay.getActiveSkin().body_shape, "voxy_subd");

  const hexie = resolvePresetSkin("hexie");
  assert.ok(hexie);
  overlay.configure({ skin: hexie });
  assert.equal(overlay.getCursorStyle(), "hexie");
  assert.equal(overlay.getActiveSkin().body_shape, "hexie_protocol");

  // Open presets & declarative custom_sprite skin pack
  const orb = resolvePresetSkin("orb");
  assert.ok(orb);
  assert.equal(orb.body_shape, "orb_bot");
  assert.equal(orb.motion?.idle_animation, "figure8_float");
  assert.equal(orb.effects?.click_burst, "rings");

  const prism = resolvePresetSkin("prism");
  assert.ok(prism);
  assert.equal(prism.body_shape, "diamond_prism");

  overlay.configure({
    skin: {
      schema: "dcc-cua.skin.v1",
      id: "community.my-agent",
      name: "My Custom Agent",
      body_shape: "custom_sprite",
      palette: { primary: "#FF4D8D", secondary: "#9D174D", eye: "#FFFFFF" },
      motion: { idle_animation: "bouncy_hop", celebrate_animation: "sparkle_rise", spring_omega: 30 },
      effects: {
        click_burst: "stars",
        done_badge: "star_orb",
        aura_style: "ring",
        impression_overrides: { click: { color: "#FACC15", badge: "Tap!" } },
      },
      sprites: {
        idle: "data:image/png;base64,iVBORw0KGgo=",
        flip_with_gaze: true,
        accent_ring: true,
        scale: 1.25,
      },
    },
  });
  assert.equal(overlay.getActiveSkin().body_shape, "custom_sprite");
  assert.equal(overlay.getActiveSkin().effects?.click_burst, "stars");
  assert.equal(isSafeSpriteDataUri("data:image/png;base64,iVBORw0KGgo="), true);
  assert.equal(isSafeSpriteDataUri("https://evil.example/agent.png"), false);
  assert.equal(isSafeSpriteDataUri("javascript:alert(1)"), false);

  // Codex Pet v1/v2 multi-frame SpriteAtlas hot-swap
  overlay.configure({
    skin: {
      schema: "dcc-cua.skin.v1",
      id: "codex.boba",
      name: "Boba (Codex Pet)",
      body_shape: "sprite_atlas",
      palette: { primary: "#C68B59", secondary: "#8F633F", eye: "#F8FAFC" },
      sprite_atlas: {
        format: "codex_v1",
        image: "data:image/webp;base64,UklGRh4AAABXRUJQVlA4",
        cols: 8,
        rows: 9,
        fps: 9,
        scale: 1.45,
      },
    },
  });
  assert.equal(overlay.getActiveSkin().body_shape, "sprite_atlas");
  assert.equal(overlay.getActiveSkin().sprite_atlas?.format, "codex_v1");
});
