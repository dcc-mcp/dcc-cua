import assert from "node:assert/strict";
import { randomUUID } from "node:crypto";
import { readFileSync } from "node:fs";
import { stripTypeScriptTypes } from "node:module";
import test from "node:test";
import { runInNewContext } from "node:vm";
import { validateContentCommand } from "../content-protocol.ts";
import { isObject, PROTOCOL_SCHEMA } from "../protocol.ts";
import { snapshotElementName } from "../snapshot-name.ts";
import {
  computeSemanticSnapshotDiff,
  matchSelectOption,
  normalizeStrictBoolean,
} from "../snapshot-diff.ts";
import { BrowserSwarmOverlay } from "../swarm-overlay.ts";

const bridge = stripTypeScriptTypes(readFileSync(new URL("../entrypoints/tab-bridge.ts", import.meta.url), "utf8")
  .replace(/^import[\s\S]*?;\r?\n/gm, "")
  .replace("export default defineUnlistedScript", "defineUnlistedScript"));
const requested = "ordinary draft";
const privateValue = "fixture-only private text";

function editor(kind: "input" | "textarea" | "editable" = "input") {
  const document = {
    title: "Editor", body: {}, documentElement: {}, activeElement: null as unknown,
    hasFocus: () => true, visibilityState: "visible",
    querySelectorAll: (_selector: string): unknown[] => [field],
  };
  const events: Event[] = [];
  let currentValue = privateValue;
  let reads = 0;
  let onEvent = (_event: Event) => {};
  class Element extends EventTarget {
    ownerDocument = document;
    tagName = kind === "editable" ? "DIV" : kind.toUpperCase();
    type = "text";
    isConnected = true;
    tabIndex = 0;
    isContentEditable = kind === "editable";
    readOnly = false;
    autocomplete = "";
    textContent = "";
    parentElement = null;
    childElementCount = 0;
    childNodes: unknown[] = [];
    firstElementChild: { tagName: string } | null = null;
    getRootNode() { return document; }
    metadata: Record<string, string> = { "aria-label": "Notes", role: "textbox" };
    getAttribute(name: string) {
      if (Object.hasOwn(this.metadata, name)) return this.metadata[name]!;
      if (name === "autocomplete") return this.autocomplete || null;
      if (name === "contenteditable") return this.isContentEditable ? "true" : null;
      return null;
    }
    hasAttribute(name: string) { return this.getAttribute(name) !== null; }
    matches(selector: string) { return selector.includes("input:not("); }
    querySelector() { return null; }
    getBoundingClientRect() { return { left: 10, top: 10, right: 90, bottom: 40, width: 80, height: 30 }; }
    override dispatchEvent(event: Event) {
      events.push(event);
      onEvent(event);
      return super.dispatchEvent(event);
    }
  }
  class Input extends Element {
    get value() { reads++; return currentValue; }
    set value(value: string) { currentValue = value; }
  }
  class Textarea extends Element {
    get value() { reads++; return currentValue; }
    set value(value: string) { currentValue = value; }
  }
  const field = kind === "input" ? new Input() : kind === "textarea" ? new Textarea() : new Element();
  class InputEvent extends Event {
    data: string | null;
    inputType: string;
    constructor(type: string, init: InputEventInit = {}) {
      super(type, init);
      this.data = init.data ?? null;
      this.inputType = init.inputType ?? "";
    }
  }
  type Listener = (msg: unknown, sender: unknown, sendResponse: (value: any) => void) => void;
  let listener: Listener;
  runInNewContext(bridge, {
    browser: { runtime: { onMessage: { addListener(fn: Listener) { listener = fn; } } } },
    defineUnlistedScript: (fn: () => void) => fn(), validateContentCommand, isObject,
    snapshotElementName, computeSemanticSnapshotDiff, matchSelectOption, normalizeStrictBoolean,
    BrowserSwarmOverlay, Event, InputEvent, document,
    location: { origin: "https://example.test", href: "https://example.test/editor" },
    window: { innerWidth: 800, innerHeight: 600 }, crypto: { randomUUID },
    HTMLElement: Element, HTMLInputElement: Input, HTMLTextAreaElement: Textarea,
    getComputedStyle: () => ({ display: "block", visibility: "visible", opacity: "1" }),
  });
  function call(data: Record<string, unknown>) {
    let reply: any;
    listener!({ type: "dcc_cua_command", command: { schema: PROTOCOL_SCHEMA, session_nonce: "edit-session", ...data } }, {}, (value) => { reply = value; });
    return reply;
  }
  assert.equal(call({ method: "pair" }).ok, true);
  return {
    field, document, events, readCount: () => reads, value: () => currentValue,
    appValue(value: string) { currentValue = value; },
    listen(handler: (event: Event) => void) { onEvent = handler; },
    pause() { listener!({ type: "dcc_cua_set_paused", paused: true }, {}, () => {}); },
    snapshot: () => call({ method: "snapshot", max_nodes: 5 }),
    replace(text = requested) {
      const snapshot = call({ method: "snapshot", max_nodes: 5 }).result;
      return call({ method: "type", snapshot_id: snapshot.snapshot_id, ref: snapshot.refs[0].ref, replace: true, text });
    },
  };
}

for (const kind of ["input", "textarea"] as const) {
  test(`${kind}: report same-turn value match without echoing content or claiming persistence`, () => {
    const page = editor(kind);
    const response = page.replace();
    assert.equal(response.ok, true, JSON.stringify(response));
    assert.equal(page.value(), requested);
    assert.equal(response.result.field_readback, "matched");
    assert.equal(response.result.effect, "unverified");
    assert.equal(response.result.fresh_observation_required, true);
    assert.equal(JSON.stringify(response).includes(requested), false);
  });
}

test("controlled input: compare the native value after all synchronous handlers without returning it", () => {
  const page = editor();
  // Frameworks can wrap the value property. The bridge should not trip an
  // instance setter/value tracker or compare against a page-provided getter.
  Object.defineProperty(page.field, "value", {
    get() { throw new Error(privateValue); }, set() { throw new Error(privateValue); },
  });
  page.listen(event => { if (event.type === "change") page.appValue(privateValue); });
  const response = page.replace();
  assert.equal(response.ok, true);
  assert.equal(response.result.field_readback, "mismatched");
  assert.equal(response.result.effect, "unverified");
  assert.equal(page.value(), privateValue);
  assert.equal(JSON.stringify(response).includes(privateValue), false);
  assert.deepEqual(page.events.map(e => [e.type, e.composed, e.bubbles, e.isTrusted]), [
    ["beforeinput", true, true, false], ["input", true, true, false], ["change", true, true, false],
  ]);
});

test("beforeinput cancellation leaves value unchanged without a fallback write or synthetic change", () => {
  const page = editor();
  page.listen(event => { if (event.type === "beforeinput") event.preventDefault(); });
  const response = page.replace();
  assert.equal(response.ok, false);
  assert.equal(response.error.code, "edit_canceled");
  assert.equal(page.value(), privateValue);
  assert.deepEqual(page.events.map(e => e.type), ["beforeinput"]);
  assert.equal(page.readCount(), 0);
  assert.equal(JSON.stringify(response).includes(privateValue), false);
});

for (const stage of ["input", "change"]) {
  test(`a field detached by its ${stage} handler is not followed or read`, () => {
    const page = editor();
    page.listen(event => { if (event.type === stage) page.field.isConnected = false; });
    const response = page.replace();
    assert.equal(response.result.field_readback, "unavailable");
    assert.equal(response.result.effect, "unverified");
    assert.equal(page.readCount(), 0);
    assert.equal(page.events.at(-1)?.type, stage);
  });
}

test("a beforeinput handler that reclassifies a target as a password blocks mutation", () => {
  const page = editor();
  page.listen(event => { if (event.type === "beforeinput") page.field.type = "password"; });
  const response = page.replace();
  assert.equal(response.error.code, "trusted_human_required");
  assert.equal(page.value(), privateValue);
  assert.equal(page.readCount(), 0);
  assert.deepEqual(page.events.map(e => e.type), ["beforeinput"]);
});

test("takeover during beforeinput blocks mutation; takeover during input blocks further dispatch/readback", () => {
  for (const when of ["beforeinput", "input"] as const) {
    const page = editor();
    page.listen(event => { if (event.type === when) page.pause(); });
    const response = page.replace();
    if (when === "beforeinput") {
      assert.equal(response.error.code, "paused_by_human");
      assert.equal(page.value(), privateValue);
    } else {
      assert.equal(response.result.field_readback, "unavailable");
      assert.equal(page.value(), requested);
    }
    assert.equal(page.readCount(), 0);
    assert.equal(page.events.at(-1)?.type, when);
  }
});

test("input handler changing the target to an OTP field blocks further events and readback", () => {
  const page = editor();
  page.listen(event => { if (event.type === "input") page.field.autocomplete = "section-checkout one-time-code"; });
  const response = page.replace();
  assert.equal(response.result.field_readback, "unavailable");
  assert.deepEqual(page.events.map(e => e.type), ["beforeinput", "input"]);
  assert.equal(page.readCount(), 0);
});

for (const token of ["current-password", "new-password", "username webauthn", "section-pay billing cc-number"]) {
  test(`text controls marked ${token} are never edited or compared`, () => {
    const page = editor();
    page.field.autocomplete = token;
    const response = page.replace();
    assert.equal(response.error.code, "trusted_human_required");
    assert.equal(page.value(), privateValue);
    assert.equal(page.readCount(), 0);
    assert.deepEqual(page.events, []);
  });
}

test("plain contenteditable replacement preserves multiline text without acting on a document selection", () => {
  const page = editor("editable");
  const other = { textContent: "unrelated selection" };
  page.document.activeElement = other;
  const text = "First line\nSecond line";
  let globalCalls = 0;
  Object.assign(page.document, {
    body: { get textContent() { throw new Error("never read body"); } },
    execCommand() { globalCalls++; return true; },
    getSelection() { globalCalls++; throw new Error("never clear an unrelated range"); },
  });
  const response = page.replace(text);
  assert.equal(response.ok, true);
  assert.equal(response.result.field_readback, "matched");
  assert.equal(page.field.textContent, text);
  assert.equal(page.document.activeElement, other);
  assert.equal(globalCalls, 0);
  assert.equal(other.textContent, "unrelated selection");
  assert.equal(JSON.stringify(response).includes("First line"), false);
});

test("body-level and structured contenteditable hosts are refused without destroying descendants", () => {
  for (const boundary of ["body", "rich"] as const) {
    const page = editor("editable");
    if (boundary === "body") page.document.body = page.field;
    else {
      page.field.childElementCount = 1;
      page.field.firstElementChild = { tagName: "STRONG" };
      page.field.childNodes = [page.field.firstElementChild];
    }
    page.field.textContent = privateValue;
    const response = page.replace();
    assert.equal(response.error.code, "unsupported_control");
    assert.equal(page.field.textContent, privateValue);
    assert.deepEqual(page.events, []);
    assert.equal(JSON.stringify(response).includes(privateValue), false);
  }
});

test("readonly inputs are not force-written through the native setter", () => {
  const page = editor();
  page.field.readOnly = true;
  assert.equal(page.replace().error.code, "unsupported_control");
  assert.equal(page.value(), privateValue);
  assert.equal(page.readCount(), 0);
  assert.deepEqual(page.events, []);
});

function forbidTextRead(target: object) {
  for (const key of ["textContent", "innerText"]) {
    Object.defineProperty(target, key, { get() { throw new Error(privateValue); } });
  }
}

test("anonymous plain editor: snapshot, revalidation and overlay naming never inspect the prior draft", () => {
  const page = editor("editable");
  page.field.metadata = {};
  let written: string | undefined;
  Object.defineProperty(page.field, "textContent", {
    get() { assert.notEqual(written, undefined, "prior draft must not be read"); return written; },
    set(newValue: string) { written = newValue; },
  });
  Object.defineProperty(page.field, "innerText", { get() { throw new Error(privateValue); } });
  assert.equal(page.snapshot().result?.refs[0].name, "");
  assert.equal(page.replace().result?.field_readback, "matched");
  assert.equal(written, requested);
});

test("sensitivity in snapshots matches the guard for autocomplete secrets without consulting any field text", () => {
  for (const token of ["section-x one-time-code", "cc-csc", "current-password", "username webauthn"]) {
    const page = editor();
    page.field.metadata = { placeholder: "Enter code" };
    page.field.autocomplete = token;
    forbidTextRead(page.field);
    const snap = page.snapshot();
    assert.equal(snap.result?.refs[0].states.sensitive, true);
    assert.equal(snap.result.refs[0].name, "Enter code");
    assert.equal(page.replace().error?.code, "trusted_human_required");
    assert.equal(page.readCount(), 0);
  }
});

test("a textarea and a custom ARIA textbox without metadata never use their contents as names", () => {
  for (const kind of ["textarea", "editable"] as const) {
    const page = editor(kind);
    page.field.metadata = kind === "editable" ? { role: "textbox" } : {};
    page.field.isContentEditable = false;
    forbidTextRead(page.field);
    assert.equal(page.snapshot().result?.refs[0].name, "");
  }
});

test("label text inside or containing an editor is skipped, leaving safe metadata available", () => {
  for (const relation of ["self", "ancestor", "descendant"] as const) {
    const page = editor("editable");
    page.field.metadata = { "aria-labelledby": "label", placeholder: "Title" };
    const label = relation === "self" ? page.field : {
      tagName: "SPAN", getAttribute: () => null,
      closest: () => relation === "ancestor" ? page.field : null,
      querySelector: () => relation === "descendant" ? page.field : null,
    };
    forbidTextRead(label);
    Object.assign(page.document, { getElementById: () => label });
    assert.equal(page.snapshot().result?.refs[0].name, "Title");
  }
});
