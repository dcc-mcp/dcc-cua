import assert from "node:assert/strict";
import { randomUUID } from "node:crypto";
import { readFileSync } from "node:fs";
import { stripTypeScriptTypes } from "node:module";
import { test } from "node:test";
import { runInNewContext } from "node:vm";
import { validateContentCommand } from "../content-protocol.ts";
import { isObject } from "../protocol.ts";
import { snapshotElementName } from "../snapshot-name.ts";
import {
  computeSemanticSnapshotDiff,
  matchSelectOption,
  normalizeStrictBoolean,
} from "../snapshot-diff.ts";
import { BrowserSwarmOverlay } from "../swarm-overlay.ts";

const source = stripTypeScriptTypes(readFileSync(new URL("../entrypoints/tab-bridge.ts", import.meta.url), "utf8")
  .replace(/^import[\s\S]*?;\r?\n/gm, "")
  .replace("export default defineUnlistedScript", "defineUnlistedScript"));

type Method = "click" | "type";
function fixture(method: Method) {
  let listener!: (message: unknown, sender: unknown, respond: (value: any) => void) => boolean;
  let dispatchPending: (() => void) | undefined;
  const location = { origin: "https://example.test", href: "https://example.test/form" };
  let hitTest: ((x: number, y: number) => Control[]) | undefined;
  let focused = true;
  const document = {
    title: "Form", visibilityState: "visible", hasFocus: () => focused, querySelectorAll: (selector: string) => selector.startsWith("dialog") || selector === "*" ? [] : [current],
    elementsFromPoint: (x: number, y: number) => hitTest ? hitTest(x, y) : [current],
  };
  class Control {
    tagName = method === "type" ? "INPUT" : "BUTTON";
    type = method === "type" ? "text" : "button";
    role = method === "type" ? "textbox" : "button";
    ariaLabel = "Continue";
    disabled = false;
    isConnected = true;
    ownerDocument = document;
    parentElement: Control | null = null;
    overflowY = "visible";
    clientTop = 0;
    clientHeight = 24;
    tabIndex = 0;
    top = 900;
    scrolls = 0;
    clicks = 0;
    events: string[] = [];
    private text = "original";
    onScroll = () => {};
    set value(text: string) { this.text = text; }
    get value() { return this.text; }
    scrollIntoView() { this.scrolls++; this.onScroll(); }
    getBoundingClientRect() { return { left: 20, right: 120, width: 100, top: this.top, bottom: this.top + 24, height: 24 }; }
    getAttribute(name: string) { return name === "role" ? this.role : name === "aria-label" ? this.ariaLabel : null; }
    hasAttribute() { return false; }
    matches(selector: string) { return selector === ":disabled" ? this.disabled : false; }
    dispatchEvent(event: Event) { this.events.push(event.type); return true; }
    click() { this.clicks++; }
  }
  const target: Control = new Control();
  let current: Control = target;
  runInNewContext(source, {
    browser: { runtime: { onMessage: { addListener(fn: typeof listener) { listener = fn; } } } },
    defineUnlistedScript: (run: () => void) => run(), validateContentCommand, isObject, snapshotElementName,
    computeSemanticSnapshotDiff, matchSelectOption, normalizeStrictBoolean,
    BrowserSwarmOverlay, HTMLElement: Control, HTMLInputElement: Control, HTMLTextAreaElement: class {},
    Event, InputEvent: Event, MouseEvent: Event, document, location,
    window: { innerWidth: 800, innerHeight: 160 }, crypto: { randomUUID },
    getComputedStyle: (node: Control) => ({ display: "block", opacity: "1", visibility: "visible", overflowY: node.overflowY }),
    setTimeout: (f: () => void) => { dispatchPending = f; return 1; },
  });
  function message(data: Record<string, unknown>) {
    return new Promise<any>((resolve) => listener(data, {}, resolve));
  }
  const command = (data: Record<string, unknown>) => message({ type: "dcc_cua_command", command: {
    schema: "dcc-cua.browser-extension.v1", session_nonce: "pair-scroll", ...data,
  } });
  async function observe() {
    const response = await command({ method: "snapshot", max_nodes: 10 });
    assert.equal(response.ok, true);
    const { snapshot_id, refs } = response.result;
    return { snapshot_id, ref: refs[0].ref, method, ...(method === "type" && { text: "edited", replace: true }) };
  }
  return { target, location, message, command, observe, Control,
    setHitTest(fn: (x: number, y: number) => Control[]) { hitTest = fn; },
    loseFocus() { focused = false; },
    rerender() { target.isConnected = false; current = new Control(); return current; },
    finishLeadIn() { assert.ok(dispatchPending); dispatchPending(); },
  };
}

for (const method of ["click", "type"] as const) {
  test(`${method}: an ineffective scroll consumes the ref without sending input`, async () => {
    const { target, command, observe } = fixture(method);
    await command({ method: "pair" });
    const action = await observe();
    const result = await command(action);
    assert.equal(result.error?.code, "stale_observation");
    assert.equal(target.scrolls, 1);
    assert.equal(target.clicks, 0);
    assert.equal(target.value, "original");
    assert.deepEqual(target.events, []);
    target.top = 50;
    assert.equal((await command(action)).error?.code, "stale_observation");
    assert.equal((await command(await observe())).ok, true);
  });
}

for (const method of ["click", "type"] as const) {
  test(`${method}: scroll must reveal the same control, including inside a nested scrollport`, async () => {
    for (const effective of [false, true]) {
      const { target, command, observe, Control } = fixture(method);
      const panel = target.parentElement = new Control();
      panel.top = 50;
      panel.overflowY = "auto";
      target.top = 100; // Inside the document viewport but clipped by the panel's [50,74] range.
      target.onScroll = () => { if (effective) target.top = 55; };
      await command({ method: "pair" });
      const action = await observe();
      const result = await command(action);
      assert.equal(target.scrolls, 1);
      assert.equal(result.ok, effective, JSON.stringify(result));
      assert.equal(target.clicks, effective && method === "click" ? 1 : 0);
      assert.equal(target.value, effective && method === "type" ? "edited" : "original");
      if (!effective) { assert.equal(result.error.code, "stale_observation"); assert.deepEqual(target.events, []); }
      assert.equal((await command(action)).error?.code, "stale_observation");
    }
  });

  test(`${method}: reject changes during scroll without sending events or retargeting`, async () => {
    for (const mutation of ["rerender", "role", "name", "disabled", "url", "snapshot", "pair", "paused", "throw"] as const) {
      const { target, location, command, message, observe, rerender } = fixture(method);
      await command({ method: "pair" });
      const action = await observe();
      let replacement: typeof target | undefined;
      target.onScroll = () => {
        target.top = 32;
        switch (mutation) {
          case "rerender": replacement = rerender(); replacement.top = 32; break;
          case "role": target.role = method === "click" ? "link" : "searchbox"; break;
          case "name": target.ariaLabel = "Cancel"; break;
          case "disabled": target.disabled = true; break;
          case "url": location.href += "?other"; break;
          case "snapshot": void observe(); break;
          case "pair": void command({ method: "pair" }); break;
          case "paused": void message({ type: "dcc_cua_set_paused", paused: true }); break;
          case "throw": throw new Error("could not scroll");
        }
      };
      const result = await command(action);
      const expected = mutation === "pair" ? "pairing_mismatch" : mutation === "paused" ? "paused_by_human" : "stale_observation";
      assert.equal(result.error?.code, expected, mutation);
      assert.equal(target.scrolls, 1);
      assert.equal(target.clicks, 0);
      assert.equal(target.value, "original");
      assert.deepEqual(target.events, []);
      if (replacement) { assert.equal(replacement.clicks, 0); assert.equal(replacement.value, "original"); }
    }
  });

  test(`${method}: delayed dispatch still requires a visible target, current observation, pairing, and foreground focus`, async () => {
    for (const change of ["move", "snapshot", "pair", "blur"] as const) {
      const { target, command, observe, message, finishLeadIn, loseFocus } = fixture(method);
      await command({ method: "pair" });
      await message({ type: "dcc_cua_ux_prefs_update", prefs: { pace: "smooth" } });
      target.onScroll = () => { target.top = 16; };
      const pending = command(await observe());
      assert.equal(target.scrolls, 1);
      if (change === "move") target.top = 210;
      if (change === "snapshot") await observe();
      if (change === "pair") await command({ method: "pair" });
      if (change === "blur") loseFocus();
      finishLeadIn();
      const expected = change === "pair" ? "pairing_mismatch" : change === "blur" ? "target_not_foreground" : "stale_observation";
      assert.equal((await pending).error?.code, expected, change);
      assert.equal(target.clicks, 0);
      assert.equal(target.value, "original");
      assert.deepEqual(target.events, []);
    }
  });
}

test("partly visible target uses its clipped hit point instead of clicking through an overlay", async () => {
  const { target, command, observe, setHitTest, Control } = fixture("click");
  const blocker = new Control();
  setHitTest((x, y) => { assert.equal(x, 70); assert.equal(y, 158); return [blocker, target]; });
  target.top = 156; // Only the top four pixels fit in a short viewport.
  await command({ method: "pair" });
  const action = await observe();
  assert.equal((await command(action)).error?.code, "element_occluded");
  assert.deepEqual(target.events, []);
  assert.equal(target.clicks, 0);
});
