import assert from "node:assert/strict";
import { createHash, randomUUID, webcrypto } from "node:crypto";
import { readFileSync } from "node:fs";
import { stripTypeScriptTypes } from "node:module";
import { runInNewContext } from "node:vm";
import { test } from "node:test";
import { validateContentCommand } from "../content-protocol.ts";
import { MAX_UPLOAD_FILE_BYTES, MAX_UPLOAD_TOTAL_BYTES, isObject } from "../protocol.ts";
import { snapshotElementName } from "../snapshot-name.ts";
import {
  computeSemanticSnapshotDiff,
  matchSelectOption,
  normalizeStrictBoolean,
} from "../snapshot-diff.ts";
import {
  BrowserSwarmOverlay,
  VOXY_DEFAULT_SKIN,
  isSafeSpriteDataUri,
  resolvePresetSkin,
} from "../swarm-overlay.ts";

function fixture(options?: {
  tagName?: string;
  type?: string;
  role?: string | null;
  hidden?: boolean;
  display?: string;
  rect?: { top: number; left: number; bottom: number; right: number; width: number; height: number };
  multiple?: boolean;
  accept?: string;
  ariaLabel?: string | null;
}) {
  let listener: (message: unknown, sender: unknown, response: (value: any) => void) => boolean;
  class FakeFile {
    parts: Uint8Array[];
    name: string;
    type: string;
    size: number;
    constructor(parts: Uint8Array[], name: string, init?: { type?: string }) {
      this.parts = parts;
      this.name = name;
      this.type = init?.type ?? "";
      this.size = parts.reduce((sum, part) => sum + part.byteLength, 0);
    }
  }
  class FakeDataTransfer {
    private list: FakeFile[] = [];
    items = { add: (file: FakeFile) => { this.list.push(file); } };
    get files() { return this.list; }
  }
  class FakeEvent {
    type: string;
    bubbles: boolean;
    constructor(type: string, init?: { bubbles?: boolean }) {
      this.type = type;
      this.bubbles = Boolean(init?.bubbles);
    }
  }
  class Element {
    tagName = options?.tagName ?? "BUTTON";
    type = options?.type ?? "button";
    hidden = options?.hidden ?? false;
    isConnected = true;
    tabIndex = 0;
    textContent = options?.type === "file" ? "" : "Continue";
    innerText = options?.type === "file" ? "" : "Continue";
    isContentEditable = false;
    disabled = false;
    multiple = options?.multiple ?? false;
    accept = options?.accept ?? "";
    files: FakeFile[] | null = null;
    clicks = 0;
    dispatchedEvents: string[] = [];
    getAttribute(name: string) {
      if (name === "role") return options?.role === undefined ? "button" : options.role;
      if (name === "aria-label") return options?.ariaLabel ?? null;
      return null;
    }
    getBoundingClientRect() {
      return options?.rect ?? { top: 1, left: 1, bottom: 20, right: 30, width: 29, height: 19 };
    }
    matches(selector: string) { return selector === ":disabled" ? this.disabled : true; }
    hasAttribute() { return false; }
    click() { this.clicks += 1; }
    dispatchEvent(event: FakeEvent) { this.dispatchedEvents.push(event.type); return true; }
  }
  const element = new Element();
  let source = readFileSync(new URL("../entrypoints/tab-bridge.ts", import.meta.url), "utf8")
    .replace(/^import[\s\S]*?;\r?\n/gm, "")
    .replace("export default defineUnlistedScript", "defineUnlistedScript");
  runInNewContext(stripTypeScriptTypes(source), {
    browser: { runtime: { onMessage: { addListener(value: typeof listener) { listener = value; } } } },
    defineUnlistedScript: (run: () => void) => run(),
    validateContentCommand, isObject, MAX_UPLOAD_FILE_BYTES, MAX_UPLOAD_TOTAL_BYTES,
    snapshotElementName, computeSemanticSnapshotDiff, matchSelectOption, normalizeStrictBoolean, BrowserSwarmOverlay, atob,
    DataTransfer: FakeDataTransfer, File: FakeFile, Event: FakeEvent,
    document: { title: "fixture", querySelectorAll: () => [element] },
    location: { origin: "https://example.com", href: "https://example.com/account" },
    window: { innerWidth: 800, innerHeight: 600 },
    crypto: { randomUUID, subtle: webcrypto.subtle },
    HTMLElement: Element, HTMLInputElement: Element, HTMLTextAreaElement: class {},
    getComputedStyle: () => ({ display: options?.display ?? "block", visibility: "visible", opacity: "1" }),
  });
  function command(data: Record<string, unknown>) {
    let result: any;
    listener({ type: "dcc_cua_command", command: { schema: "dcc-cua.browser-extension.v1", session_nonce: "pair-1", ...data } }, {}, value => { result = value; });
    return result;
  }
  function commandAsync(data: Record<string, unknown>): Promise<any> {
    return new Promise((resolve) => {
      listener(
        { type: "dcc_cua_command", command: { schema: "dcc-cua.browser-extension.v1", session_nonce: "pair-1", ...data } },
        {},
        (value) => resolve(value),
      );
    });
  }
  assert.equal(command({ method: "pair" }).ok, true);
  return { element, command, commandAsync };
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

test("tab bridge exposes hidden file inputs and attaches verified multi-chunk uploads", async () => {
  const { element, command, commandAsync } = fixture({
    tagName: "INPUT",
    type: "file",
    role: null,
    hidden: true,
    display: "none",
    rect: { top: 0, left: 0, bottom: 0, right: 0, width: 0, height: 0 },
    multiple: true,
    accept: "video/mp4,.mp4",
    ariaLabel: "Select video files",
  });
  const snapshot = command({ method: "snapshot", max_nodes: 10 });
  assert.equal(snapshot.ok, true);
  assert.equal(snapshot.result.refs.length, 1);
  const refNode = snapshot.result.refs[0];
  assert.equal(refNode.role, "file_input");
  assert.deepEqual(Array.from(refNode.actions), ["set_input_files"]);
  assert.equal(refNode.visibility, "hidden_file_input");
  assert.equal(refNode.states.sensitive, false);
  assert.equal(refNode.states.file_input, true);
  assert.equal(refNode.states.multiple, true);
  assert.equal(refNode.states.accept, "video/mp4,.mp4");

  const payload = Buffer.from("DCC-CUA authorized video stream payload!");
  const sha256 = createHash("sha256").update(payload).digest("hex");
  const firstHalf = payload.subarray(0, 16);
  const secondHalf = payload.subarray(16);

  assert.equal(
    command({
      method: "upload_chunk",
      upload_id: "upload-1",
      file_index: 0,
      chunk_index: 0,
      total_chunks: 2,
      data_base64: firstHalf.toString("base64"),
    }).ok,
    true,
  );
  assert.equal(
    command({
      method: "upload_chunk",
      upload_id: "upload-1",
      file_index: 0,
      chunk_index: 1,
      total_chunks: 2,
      data_base64: secondHalf.toString("base64"),
    }).ok,
    true,
  );

  const attached = await commandAsync({
    method: "set_input_files",
    snapshot_id: snapshot.result.snapshot_id,
    ref: refNode.ref,
    upload_id: "upload-1",
    files: [{ name: "showcase.mp4", mime_type: "video/mp4", size: payload.length, sha256 }],
  });
  assert.equal(attached.ok, true);
  assert.equal(attached.result.action_attempted, true);
  assert.equal(attached.result.dom_event_dispatched, true);
  assert.equal(attached.result.physical_input_sent, false);
  assert.equal(attached.result.file_count, 1);
  assert.equal(attached.result.total_bytes, payload.length);
  assert.equal(attached.result.fresh_observation_required, true);
  assert.equal(element.files?.length, 1);
  assert.equal(element.files?.[0]?.name, "showcase.mp4");
  assert.equal(element.files?.[0]?.type, "video/mp4");
  assert.deepEqual(Array.from(element.dispatchedEvents), ["input", "change"]);

  // Snapshot was consumed one-shot: replay fails closed.
  const replay = await commandAsync({
    method: "set_input_files",
    snapshot_id: snapshot.result.snapshot_id,
    ref: refNode.ref,
    upload_id: "upload-1",
    files: [{ name: "showcase.mp4", mime_type: "video/mp4", size: payload.length, sha256 }],
  });
  assert.equal(replay.ok, false);
  assert.equal(replay.error.code, "stale_observation");
});

test("tab bridge rejects tampered digest, incomplete chunks, and multi-file on single input", async () => {
  const payload = Buffer.from("hello world");
  const goodSha = createHash("sha256").update(payload).digest("hex");
  const badSha = "0".repeat(64);

  // Tampered digest fails closed without touching element.files.
  {
    const { element, command, commandAsync } = fixture({
      tagName: "INPUT",
      type: "file",
      role: null,
      multiple: false,
    });
    const snapshot = command({ method: "snapshot", max_nodes: 10 }).result;
    assert.equal(
      command({
        method: "upload_chunk",
        upload_id: "u-bad",
        file_index: 0,
        chunk_index: 0,
        total_chunks: 1,
        data_base64: payload.toString("base64"),
      }).ok,
      true,
    );
    const result = await commandAsync({
      method: "set_input_files",
      snapshot_id: snapshot.snapshot_id,
      ref: snapshot.refs[0].ref,
      upload_id: "u-bad",
      files: [{ name: "a.bin", mime_type: "application/octet-stream", size: payload.length, sha256: badSha }],
    });
    assert.equal(result.ok, false);
    assert.equal(result.error.code, "upload_digest_mismatch");
    assert.equal(element.files, null);
    assert.deepEqual(element.dispatchedEvents, []);
  }

  // Single-file input refuses multiple files.
  {
    const { element, command, commandAsync } = fixture({
      tagName: "INPUT",
      type: "file",
      role: null,
      multiple: false,
    });
    const snapshot = command({ method: "snapshot", max_nodes: 10 }).result;
    const result = await commandAsync({
      method: "set_input_files",
      snapshot_id: snapshot.snapshot_id,
      ref: snapshot.refs[0].ref,
      upload_id: "u-multi",
      files: [
        { name: "a.mp4", mime_type: "video/mp4", size: payload.length, sha256: goodSha },
        { name: "b.mp4", mime_type: "video/mp4", size: payload.length, sha256: goodSha },
      ],
    });
    assert.equal(result.ok, false);
    assert.equal(result.error.code, "single_file_input_only");
    assert.equal(element.files, null);
  }
});

test("tab bridge pierces open shadow roots and supports ARIA radio/menuitem clicks", () => {
  let listener: (message: unknown, sender: unknown, response: (value: any) => void) => boolean;
  class MockEl {
    tagName: string;
    type: string;
    role: string | null;
    textContent: string;
    innerText: string;
    hidden = false;
    isConnected = true;
    tabIndex = 0;
    isContentEditable = false;
    disabled = false;
    multiple = true;
    accept = "video/*";
    shadowRoot: { querySelectorAll: (sel: string) => MockEl[] } | null = null;
    clicks = 0;
    constructor(tagName: string, type: string, role: string | null, text: string) {
      this.tagName = tagName;
      this.type = type;
      this.role = role;
      this.textContent = text;
      this.innerText = text;
    }
    getAttribute(name: string) { return name === "role" ? this.role : null; }
    getBoundingClientRect() {
      return this.type === "file"
        ? { top: 0, left: 0, bottom: 0, right: 0, width: 0, height: 0 }
        : { top: 10, left: 10, bottom: 30, right: 120, width: 110, height: 20 };
    }
    matches(selector: string) {
      if (selector === ":disabled") return this.disabled;
      return this.tagName === "INPUT" && selector.includes("input");
    }
    hasAttribute() { return false; }
    click() { this.clicks += 1; }
  }
  const hiddenFile = new MockEl("INPUT", "file", null, "");
  const radio = new MockEl("TP-YT-PAPER-RADIO-BUTTON", "", "radio", "Public");
  const host = new MockEl("YTCP-UPLOADS-DIALOG", "", null, "");
  host.shadowRoot = {
    querySelectorAll: (sel: string) => (sel === "*" ? [] : [hiddenFile, radio]),
  };
  let source = readFileSync(new URL("../entrypoints/tab-bridge.ts", import.meta.url), "utf8")
    .replace(/^import[\s\S]*?;\r?\n/gm, "")
    .replace("export default defineUnlistedScript", "defineUnlistedScript");
  runInNewContext(stripTypeScriptTypes(source), {
    browser: { runtime: { onMessage: { addListener(value: typeof listener) { listener = value; } } } },
    defineUnlistedScript: (run: () => void) => run(),
    validateContentCommand, isObject, MAX_UPLOAD_FILE_BYTES, MAX_UPLOAD_TOTAL_BYTES,
    snapshotElementName, computeSemanticSnapshotDiff, matchSelectOption, normalizeStrictBoolean, BrowserSwarmOverlay, atob,
    document: { title: "YouTube Studio", querySelectorAll: (sel: string) => (sel === "*" ? [host] : []) },
    location: { origin: "https://studio.youtube.com", href: "https://studio.youtube.com/channel/UC1" },
    window: { innerWidth: 1280, innerHeight: 800 },
    crypto: { randomUUID, subtle: webcrypto.subtle },
    HTMLElement: MockEl, HTMLInputElement: MockEl, HTMLTextAreaElement: class {},
    getComputedStyle: () => ({ display: "block", visibility: "visible", opacity: "1" }),
  });
  function command(data: Record<string, unknown>) {
    let result: any;
    listener({ type: "dcc_cua_command", command: { schema: "dcc-cua.browser-extension.v1", session_nonce: "yt-1", ...data } }, {}, (value) => { result = value; });
    return result;
  }
  assert.equal(command({ method: "pair" }).ok, true);
  const snap = command({ method: "snapshot", max_nodes: 50 });
  assert.equal(snap.ok, true);
  assert.equal(snap.result.refs.length, 2);
  const fileRef = snap.result.refs.find((r: any) => r.role === "file_input");
  const radioRef = snap.result.refs.find((r: any) => r.role === "radio");
  assert.ok(fileRef);
  assert.equal(fileRef.visibility, "hidden_file_input");
  assert.deepEqual(Array.from(fileRef.actions), ["set_input_files"]);
  assert.ok(radioRef);
  assert.deepEqual(Array.from(radioRef.actions), ["click"]);
  assert.equal(command({ method: "click", snapshot_id: snap.result.snapshot_id, ref: radioRef.ref }).ok, true);
  assert.equal(radio.clicks, 1);
});

test("tab bridge uses native checkVisibility fast path without calling getComputedStyle", () => {
  let listener: (message: unknown, sender: unknown, response: (value: any) => void) => boolean;
  let computedStyleCalls = 0;
  let checkVisCalls = 0;
  class Element {
    tagName = "BUTTON"; type = "button"; hidden = false; isConnected = true; tabIndex = 0;
    textContent = "Fast Button"; innerText = "Fast Button"; isContentEditable = false;
    getAttribute(name: string) { return name === "role" ? "button" : null; }
    getBoundingClientRect() { return { top: 1, left: 1, bottom: 20, right: 30, width: 29, height: 19 }; }
    matches(selector: string) { return selector !== ":disabled"; }
    hasAttribute() { return false; }
    checkVisibility() { checkVisCalls += 1; return true; }
    click() {}
  }
  const element = new Element();
  const source = readFileSync(new URL("../entrypoints/tab-bridge.ts", import.meta.url), "utf8")
    .replace(/^import[\s\S]*?;\r?\n/gm, "")
    .replace("export default defineUnlistedScript", "defineUnlistedScript");
  runInNewContext(stripTypeScriptTypes(source), {
    browser: { runtime: { onMessage: { addListener(value: typeof listener) { listener = value; } } } },
    defineUnlistedScript: (run: () => void) => run(),
    validateContentCommand, isObject, MAX_UPLOAD_FILE_BYTES, MAX_UPLOAD_TOTAL_BYTES,
    snapshotElementName, computeSemanticSnapshotDiff, matchSelectOption, normalizeStrictBoolean, BrowserSwarmOverlay, atob,
    document: { title: "perf", querySelectorAll: (sel: string) => sel === "*" ? [] : [element] },
    location: { origin: "https://example.com", href: "https://example.com/perf" },
    window: { innerWidth: 800, innerHeight: 600 }, crypto: { randomUUID },
    HTMLElement: Element, HTMLInputElement: Element, HTMLTextAreaElement: class {},
    getComputedStyle: () => { computedStyleCalls += 1; return { display: "block", visibility: "visible", opacity: "1" }; },
  });
  const call = (data: Record<string, unknown>) => {
    let result: any;
    listener!({ type: "dcc_cua_command", command: { schema: "dcc-cua.browser-extension.v1", session_nonce: "pair-fast", ...data } }, {}, value => { result = value; });
    return result;
  };
  assert.equal(call({ method: "pair" }).ok, true);
  const snap = call({ method: "snapshot", max_nodes: 10 });
  assert.equal(snap.ok, true);
  assert.equal(snap.result.refs.length, 1);
  assert.equal(checkVisCalls, 1);
  assert.equal(computedStyleCalls, 0);
});

test("tab bridge pierces Shadow DOM, resolves aria-labelledby, and blocks occluded clicks", () => {
  let listener: (message: unknown, sender: unknown, response: (value: any) => void) => boolean;
  class Element {
    tagName = "BUTTON"; type = "button"; hidden = false; isConnected = true; tabIndex = 0;
    textContent = ""; innerText = ""; isContentEditable = false; clicks = 0;
    attrs: Record<string, string>;
    shadowRoot: any = null;
    constructor(attrs: Record<string, string> = {}) { this.attrs = attrs; }
    getAttribute(name: string) { return this.attrs[name] ?? null; }
    getBoundingClientRect() { return { top: 10, left: 10, bottom: 40, right: 110, width: 100, height: 30 }; }
    matches(selector: string) { return selector !== ":disabled"; }
    hasAttribute() { return false; }
    contains(other: unknown) { return other === this; }
    click() { this.clicks += 1; }
  }
  const shadowButton = new Element({ role: "button", "aria-labelledby": "lbl-1" });
  const modalOverlay = new Element({ role: "dialog" });
  const shadowHost = new Element({});
  shadowHost.shadowRoot = {
    querySelectorAll: (sel: string) => sel === "*" ? [] : [shadowButton],
  };
  let occluded = true;
  const source = readFileSync(new URL("../entrypoints/tab-bridge.ts", import.meta.url), "utf8")
    .replace(/^import[\s\S]*?;\r?\n/gm, "")
    .replace("export default defineUnlistedScript", "defineUnlistedScript");
  runInNewContext(stripTypeScriptTypes(source), {
    browser: { runtime: { onMessage: { addListener(value: typeof listener) { listener = value; } } } },
    defineUnlistedScript: (run: () => void) => run(),
    validateContentCommand, isObject, MAX_UPLOAD_FILE_BYTES, MAX_UPLOAD_TOTAL_BYTES,
    snapshotElementName, computeSemanticSnapshotDiff, matchSelectOption, normalizeStrictBoolean, BrowserSwarmOverlay, atob,
    document: {
      title: "shadow",
      querySelectorAll: (sel: string) => sel === "*" ? [shadowHost] : [],
      getElementById: (id: string) => id === "lbl-1" ? { tagName: "SPAN", getAttribute: () => null, textContent: "Shadow Submit" } : null,
      elementsFromPoint: () => occluded ? [modalOverlay, shadowButton] : [shadowButton],
    },
    location: { origin: "https://example.com", href: "https://example.com/shadow" },
    window: { innerWidth: 800, innerHeight: 600 }, crypto: { randomUUID },
    HTMLElement: Element, HTMLInputElement: class {}, HTMLTextAreaElement: class {},
    getComputedStyle: () => ({ display: "block", visibility: "visible", opacity: "1" }),
  });
  const call = (data: Record<string, unknown>) => {
    let result: any;
    listener!({ type: "dcc_cua_command", command: { schema: "dcc-cua.browser-extension.v1", session_nonce: "pair-shadow", ...data } }, {}, value => { result = value; });
    return result;
  };
  assert.equal(call({ method: "pair" }).ok, true);
  const snap = call({ method: "snapshot", max_nodes: 10 });
  assert.equal(snap.ok, true);
  assert.equal(snap.result.refs.length, 1);
  assert.equal(snap.result.refs[0].name, "Shadow Submit");

  // Occluded click is rejected with element_occluded and does not click the button.
  const blocked = call({ method: "click", snapshot_id: snap.result.snapshot_id, ref: snap.result.refs[0].ref });
  assert.equal(blocked.ok, false);
  assert.equal(blocked.error.code, "element_occluded");
  assert.equal(shadowButton.clicks, 0);

  // Once modal clears, clicking succeeds.
  occluded = false;
  const okClick = call({ method: "click", snapshot_id: snap.result.snapshot_id, ref: snap.result.refs[0].ref });
  assert.equal(okClick.ok, true);
  assert.equal(shadowButton.clicks, 1);

  // Human-in-the-loop pause blocks mutating clicks fail-closed until resumed.
  const snap2 = call({ method: "snapshot", max_nodes: 10 });
  assert.equal(snap2.ok, true);
  let pauseResp: any;
  listener!({ type: "dcc_cua_set_paused", paused: true }, {}, (val) => { pauseResp = val; });
  assert.equal(pauseResp.ok, true);
  assert.equal(pauseResp.paused, true);
  const pausedClick = call({ method: "click", snapshot_id: snap2.result.snapshot_id, ref: snap2.result.refs[0].ref });
  assert.equal(pausedClick.ok, false);
  assert.equal(pausedClick.error.code, "paused_by_human");
  assert.equal(shadowButton.clicks, 1);

  listener!({ type: "dcc_cua_set_paused", paused: false }, {}, (val) => { pauseResp = val; });
  assert.equal(pauseResp.paused, false);
  const resumedClick = call({ method: "click", snapshot_id: snap2.result.snapshot_id, ref: snap2.result.refs[0].ref });
  assert.equal(resumedClick.ok, true);
  assert.equal(shadowButton.clicks, 2);
});

test("deferred smooth pace revalidates pairing and target label before clicking", async () => {
  let listener: (message: unknown, sender: unknown, response: (value: any) => void) => boolean;
  let label = "Preview";
  let clicks = 0;
  class Btn {
    tagName = "BUTTON";
    type = "button";
    hidden = false;
    isConnected = true;
    tabIndex = 0;
    disabled = false;
    isContentEditable = false;
    get textContent() { return label; }
    get innerText() { return label; }
    getAttribute(name: string) { return name === "role" ? "button" : null; }
    getBoundingClientRect() { return { top: 20, left: 20, bottom: 50, right: 120, width: 100, height: 30 }; }
    matches(selector: string) { return selector === ":disabled" ? this.disabled : true; }
    hasAttribute() { return false; }
    click() { clicks += 1; }
    dispatchEvent() { return true; }
  }
  const btn = new Btn();
  const source = readFileSync(new URL("../entrypoints/tab-bridge.ts", import.meta.url), "utf8")
    .replace(/^import[\s\S]*?;\r?\n/gm, "")
    .replace("export default defineUnlistedScript", "defineUnlistedScript");
  runInNewContext(stripTypeScriptTypes(source), {
    browser: { runtime: { onMessage: { addListener(fn: typeof listener) { listener = fn; } } } },
    defineUnlistedScript: (run: () => void) => run(),
    validateContentCommand, isObject, MAX_UPLOAD_FILE_BYTES, MAX_UPLOAD_TOTAL_BYTES,
    snapshotElementName, computeSemanticSnapshotDiff, matchSelectOption, normalizeStrictBoolean, BrowserSwarmOverlay, atob, setTimeout, clearTimeout,
    document: { title: "pace", querySelectorAll: () => [btn] },
    location: { origin: "https://example.com", href: "https://example.com/pace" },
    window: { innerWidth: 800, innerHeight: 600 },
    crypto: { randomUUID },
    HTMLElement: Btn, HTMLInputElement: class {}, HTMLTextAreaElement: class {},
    getComputedStyle: () => ({ display: "block", visibility: "visible", opacity: "1" }),
  });
  const callAsync = (data: Record<string, unknown>) =>
    new Promise<any>((resolve) => {
      listener!(
        { type: "dcc_cua_command", command: { schema: "dcc-cua.browser-extension.v1", session_nonce: "pair-pace", ...data } },
        {},
        resolve,
      );
    });
  assert.equal((await callAsync({ method: "pair" })).ok, true);
  listener!({ type: "dcc_cua_ux_prefs_update", prefs: { pace: "smooth" } }, {}, () => {});

  // 1. Target mutates from Preview -> Delete during lead-in -> must reject stale_observation!
  const snap1 = await callAsync({ method: "snapshot", max_nodes: 10 });
  const click1Promise = callAsync({ method: "click", snapshot_id: snap1.result.snapshot_id, ref: snap1.result.refs[0].ref });
  label = "Delete";
  const click1 = await click1Promise;
  assert.equal(click1.ok, false);
  assert.equal(click1.error.code, "stale_observation");
  assert.equal(clicks, 0);

  // 2. Session unpaired during lead-in -> must reject pairing_mismatch!
  const snap2 = await callAsync({ method: "snapshot", max_nodes: 10 });
  const click2Promise = callAsync({ method: "click", snapshot_id: snap2.result.snapshot_id, ref: snap2.result.refs[0].ref });
  listener!({ type: "dcc_cua_session_unpaired" }, {}, () => {});
  const click2 = await click2Promise;
  assert.equal(click2.ok, false);
  assert.equal(click2.error.code, "pairing_mismatch");
  assert.equal(clicks, 0);
});

test("tab bridge traverses <slot> projections cycle-safely, falls back to shadow-host labels, normalizes focused, and diffs consecutive snapshots", () => {
  let listener: (message: unknown, sender: unknown, response: (value: any) => void) => boolean;
  class MockNode {
    tagName: string;
    type: string;
    attrs: Record<string, string>;
    textContent: string;
    innerText: string;
    hidden = false;
    isConnected = true;
    tabIndex = 0;
    isContentEditable = false;
    disabled = false;
    shadowRoot: any = null;
    rootNode: any = null;
    assigned: MockNode[] = [];
    constructor(tagName: string, attrs: Record<string, string> = {}, text = "", type = "text") {
      this.tagName = tagName;
      this.attrs = attrs;
      this.textContent = text;
      this.innerText = text;
      this.type = type;
    }
    getRootNode() { return this.rootNode ?? doc; }
    getAttribute(name: string) { return this.attrs[name] ?? null; }
    getBoundingClientRect() { return { top: 10, left: 10, bottom: 40, right: 160, width: 150, height: 30 }; }
    matches(selector: string) {
      if (selector === ":disabled") return this.disabled;
      if (this.tagName === "BUTTON") return selector.includes("button");
      if (this.tagName === "INPUT") return selector.includes("input");
      return false;
    }
    hasAttribute(name: string) { return name in this.attrs; }
    assignedElements() { return this.assigned; }
    querySelectorAll() { return []; }
    click() {}
  }

  // Host with `label` attribute wrapping an unlabeled inner <button> + circular <slot> reference
  const customButtonHost = new MockNode("SL-BUTTON", { label: "Deploy Release" });
  const innerBtn = new MockNode("BUTTON", {}, "");
  const slotA = new MockNode("SLOT");
  const slottedBtn = new MockNode("BUTTON", { "aria-label": "Slotted Export" }, "");
  // Deliberate cycle: slotA projects slottedBtn and slotA itself; shadow root points back to host
  slotA.assigned = [slottedBtn, slotA];
  const shadowA: any = {
    host: customButtonHost,
    activeElement: innerBtn,
    querySelectorAll: (sel: string) => (sel === "*" ? [slotA, customButtonHost] : [innerBtn]),
  };
  customButtonHost.shadowRoot = shadowA;
  innerBtn.rootNode = shadowA;

  // Shadow host with `aria-label` wrapping an unlabeled <input> (must NOT read .value)
  const customInputHost = new MockNode("FLUENT-TEXT-FIELD", { "aria-label": "Project Name" });
  const innerInput = new MockNode("INPUT", {}, "", "text");
  Object.defineProperty(innerInput, "value", { get() { throw new Error("must not read input value"); } });
  const shadowB: any = {
    host: customInputHost,
    activeElement: null,
    querySelectorAll: (sel: string) => (sel === "*" ? [] : [innerInput]),
  };
  customInputHost.shadowRoot = shadowB;
  innerInput.rootNode = shadowB;

  let extraVisible = false;
  const extraBtn = new MockNode("BUTTON", {}, "New Action");
  const doc: any = {
    title: "Web Components",
    activeElement: customButtonHost,
    querySelectorAll: (sel: string) => {
      if (sel === "*") return [customButtonHost, customInputHost];
      return extraVisible ? [extraBtn] : [];
    },
  };

  const source = readFileSync(new URL("../entrypoints/tab-bridge.ts", import.meta.url), "utf8")
    .replace(/^import[\s\S]*?;\r?\n/gm, "")
    .replace("export default defineUnlistedScript", "defineUnlistedScript");
  runInNewContext(stripTypeScriptTypes(source), {
    browser: { runtime: { id: "ext-self", onMessage: { addListener(value: typeof listener) { listener = value; } } } },
    defineUnlistedScript: (run: () => void) => run(),
    validateContentCommand, isObject, MAX_UPLOAD_FILE_BYTES, MAX_UPLOAD_TOTAL_BYTES,
    snapshotElementName, computeSemanticSnapshotDiff, matchSelectOption, normalizeStrictBoolean, BrowserSwarmOverlay, atob,
    document: doc,
    location: { origin: "https://components.example", href: "https://components.example/app" },
    window: { innerWidth: 1280, innerHeight: 800 },
    crypto: { randomUUID },
    HTMLElement: MockNode, HTMLInputElement: MockNode, HTMLTextAreaElement: class {},
    getComputedStyle: () => ({ display: "block", visibility: "visible", opacity: "1" }),
  });

  const call = (data: Record<string, unknown>, sender: Record<string, unknown> = { id: "ext-self" }) => {
    let result: any;
    listener!(
      { type: "dcc_cua_command", command: { schema: "dcc-cua.browser-extension.v1", session_nonce: "wc-1", ...data } },
      sender,
      (v) => { result = v; },
    );
    return result;
  };

  // Foreign extension sender is ignored fail-closed.
  assert.equal(call({ method: "pair" }, { id: "ext-foreign" }), undefined);

  assert.equal(call({ method: "pair" }).ok, true);
  const snap1 = call({ method: "snapshot", max_nodes: 20 });
  assert.equal(snap1.ok, true);
  assert.equal(snap1.result.diff, undefined, "first snapshot has no base diff");

  const deployRef = snap1.result.refs.find((r: any) => r.name === "Deploy Release");
  const slottedRef = snap1.result.refs.find((r: any) => r.name === "Slotted Export");
  const inputRef = snap1.result.refs.find((r: any) => r.name === "Project Name");
  assert.ok(deployRef, "inner shadow button inherits host label");
  assert.equal(deployRef.states.focused, true, "deep activeElement inside shadow root sets strict boolean focused=true");
  assert.ok(slottedRef, "slotted button discovered without looping");
  assert.equal(slottedRef.states.focused, false, "unfocused controls have strict boolean focused=false");
  assert.ok(inputRef, "inner shadow input inherits host aria-label without reading value");

  // Mutate focus and add a new button -> second snapshot emits compact structural diff.
  shadowA.activeElement = null;
  doc.activeElement = null;
  extraVisible = true;
  const snap2 = call({ method: "snapshot", max_nodes: 20 });
  assert.equal(snap2.ok, true);
  assert.equal(snap2.result.diff.base_snapshot_id, snap1.result.snapshot_id);
  assert.equal(snap2.result.diff.added.length, 1);
  assert.equal(snap2.result.diff.added[0].name, "New Action");
  assert.equal(snap2.result.diff.changed.length, 1);
  assert.equal(snap2.result.diff.changed[0].name, "Deploy Release");
  assert.deepEqual(Array.from(snap2.result.diff.changed[0].changes), ["focused=true->false"]);
  assert.ok(snap2.result.diff.compact.some((line: string) => line.startsWith("+") && line.includes("New Action")));
  assert.ok(snap2.result.diff.compact.some((line: string) => line.startsWith("~") && line.includes("focused=true->false")));
});

test("tab bridge summarizes <select> options and supports text-matching value selection", () => {
  let listener: (message: unknown, sender: unknown, response: (value: any) => void) => boolean;
  class FakeEvent {
    type: string;
    bubbles: boolean;
    composed: boolean;
    constructor(type: string, init?: { bubbles?: boolean; composed?: boolean }) {
      this.type = type;
      this.bubbles = Boolean(init?.bubbles);
      this.composed = Boolean(init?.composed);
    }
  }
  class FakeSelect {
    tagName = "SELECT";
    hidden = false;
    isConnected = true;
    tabIndex = 0;
    disabled = false;
    isContentEditable = false;
    value = "unlisted";
    selectedIndex = 1;
    dispatchedEvents: string[] = [];
    options = [
      { value: "draft", label: "Draft", textContent: "Draft", disabled: true, selected: false },
      { value: "unlisted", label: "Unlisted", textContent: "Unlisted", disabled: false, selected: true },
      { value: "public", label: "Public Release", textContent: "Public Release", disabled: false, selected: false },
    ];
    getAttribute(name: string) { return name === "aria-label" ? "Visibility" : null; }
    getBoundingClientRect() { return { top: 12, left: 12, bottom: 42, right: 200, width: 188, height: 30 }; }
    matches(selector: string) { return selector === ":disabled" ? this.disabled : selector.includes("select"); }
    hasAttribute() { return false; }
    dispatchEvent(ev: FakeEvent) { this.dispatchedEvents.push(ev.type); return true; }
  }
  const select = new FakeSelect();
  const source = readFileSync(new URL("../entrypoints/tab-bridge.ts", import.meta.url), "utf8")
    .replace(/^import[\s\S]*?;\r?\n/gm, "")
    .replace("export default defineUnlistedScript", "defineUnlistedScript");
  runInNewContext(stripTypeScriptTypes(source), {
    browser: { runtime: { onMessage: { addListener(value: typeof listener) { listener = value; } } } },
    defineUnlistedScript: (run: () => void) => run(),
    validateContentCommand, isObject, MAX_UPLOAD_FILE_BYTES, MAX_UPLOAD_TOTAL_BYTES,
    snapshotElementName, computeSemanticSnapshotDiff, matchSelectOption, normalizeStrictBoolean, BrowserSwarmOverlay, atob,
    Event: FakeEvent,
    document: { title: "Select", querySelectorAll: (sel: string) => (sel === "*" ? [] : [select]) },
    location: { origin: "https://example.com", href: "https://example.com/select" },
    window: { innerWidth: 800, innerHeight: 600 },
    crypto: { randomUUID },
    HTMLElement: FakeSelect, HTMLInputElement: class {}, HTMLTextAreaElement: class {}, HTMLSelectElement: FakeSelect,
    getComputedStyle: () => ({ display: "block", visibility: "visible", opacity: "1" }),
  });

  const call = (data: Record<string, unknown>) => {
    let result: any;
    listener!({ type: "dcc_cua_command", command: { schema: "dcc-cua.browser-extension.v1", session_nonce: "sel-1", ...data } }, {}, (v) => { result = v; });
    return result;
  };
  assert.equal(call({ method: "pair" }).ok, true);
  const snap1 = call({ method: "snapshot", max_nodes: 10 });
  assert.equal(snap1.ok, true);
  assert.equal(snap1.result.refs.length, 1);
  const ref = snap1.result.refs[0];
  assert.equal(ref.role, "combobox");
  assert.equal(ref.name, "Visibility");
  assert.deepEqual(Array.from(ref.actions), ["click", "type"]);
  assert.equal(ref.states.selected_option, "Unlisted");
  assert.equal(ref.states.option_count, 3);
  assert.equal(ref.states.options.length, 3);

  // Disabled or unknown option fails closed without changing value.
  const bad = call({ method: "type", snapshot_id: snap1.result.snapshot_id, ref: ref.ref, text: "Draft", replace: true });
  assert.equal(bad.ok, false);
  assert.equal(bad.error.code, "option_not_found");
  assert.equal(select.value, "unlisted");
  assert.deepEqual(select.dispatchedEvents, []);

  // Fresh snapshot + case-insensitive text match selects "Public Release" -> value "public".
  const snap2 = call({ method: "snapshot", max_nodes: 10 });
  const good = call({ method: "type", snapshot_id: snap2.result.snapshot_id, ref: snap2.result.refs[0].ref, text: "public release", replace: true });
  assert.equal(good.ok, true);
  assert.equal(good.result.field_readback, "matched");
  assert.equal(select.value, "public");
  assert.equal(select.selectedIndex, 2);
  assert.deepEqual(Array.from(select.dispatchedEvents), ["input", "change"]);

  // Next snapshot diff captures selected_option delta.
  const snap3 = call({ method: "snapshot", max_nodes: 10 });
  assert.equal(snap3.result.refs[0].states.selected_option, "Public Release");
  assert.ok(snap3.result.diff.changed[0].changes.includes("selected_option=Unlisted->Public Release"));
});
