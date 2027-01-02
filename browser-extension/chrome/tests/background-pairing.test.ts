import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { stripTypeScriptTypes } from "node:module";
import { runInNewContext } from "node:vm";
import { randomUUID } from "node:crypto";
import { test } from "node:test";
import * as protocol from "../protocol.ts";
import * as content from "../content-protocol.ts";
import { PairingLifecycle } from "../pairing.ts";
import { navigatePairedTab } from "../navigation.ts";
import { createTabGroupsController } from "../tab-groups.ts";
import { createOpenTabsController, type OpenTabsBrowserApi } from "../open-tabs.ts";
import { createTaskTabs } from "../task-tabs.ts";
import {
  createCdpEnhancedController,
  normalizeHttpOrigin,
  shouldPreservePairingOnNavigation,
} from "../cdp-enhanced.ts";

const flush = () => new Promise(resolve => setImmediate(resolve));
function event() {
  let listener: (...args: any[]) => void = () => {};
  return { addListener(value: typeof listener) { listener = value; }, fire(...args: any[]) { listener(...args); } };
}
function fixture() {
  const clicked = event();
  const onUpdateAvailable = event();
  const timers: (() => void)[] = [];
  let reloads = 0;
  const ports: any[] = [];
  const responses: any[] = [];
  let focused = true;
  let commands = 0;
  const navigations: string[] = [];
  let fireLoadingOnUpdate = false;
  let navigationGate: Promise<void> | null = null;
  let badge = "";
  let title = "";
  let nextRemove: Promise<void> | null = null;
  let nextSet: Promise<void> | null = null;
  let stored: unknown = { session_nonce: "stale", tab_id: 1, window_id: 2, origin: "https://example.com", document_id: "old" };
  function pauseStorage(kind: "remove" | "set") {
    let resume!: () => void;
    const gate = new Promise<void>(resolve => { resume = resolve; });
    if (kind === "remove") nextRemove = gate;
    else nextSet = gate;
    return resume;
  }
  const onMessage = event();
  const browser = {
    action: { onClicked: clicked, setBadgeText: async ({ text }: { text: string }) => { badge = text; }, setBadgeBackgroundColor: async () => {}, setTitle: async (value: { title: string }) => { title = value.title; } },
    runtime: {
      id: "published-extension", lastError: null, getManifest: () => ({ version: "0.3.1" }),
      getURL: (path: string) => `chrome-extension://published-extension/${path}`,
      onMessage,
      onUpdateAvailable, reload: () => { reloads += 1; },
      connectNative: () => {
        const port = {
          onDisconnect: event(), onMessage: event(), disconnected: false,
          postMessage(value: unknown) { if (this.disconnected) throw new Error("disconnected port"); responses.push(value); },
          // Chrome fires onDisconnect at the other end, never at this local caller.
          disconnect() { this.disconnected = true; },
        };
        ports.push(port); return port;
      },
    },
    storage: { session: {
      get: async () => ({ dcc_cua_pairing_v1: stored }),
      remove: async () => { const gate = nextRemove; nextRemove = null; if (gate) await gate; stored = undefined; },
      set: async (value: any) => { const gate = nextSet; nextSet = null; if (gate) await gate; stored = value.dcc_cua_pairing_v1; },
    }, onChanged: event() },
    scripting: { executeScript: async () => {} },
    windows: { get: async () => ({ focused }) },
    tabs: { get: async () => ({ active: true, windowId: 2 }), update: async (tab: number, value: { url: string }) => { navigations.push(value.url); if (fireLoadingOnUpdate) browser.tabs.onUpdated.fire(tab, { status: "loading" }); const gate = navigationGate; navigationGate = null; if (gate) await gate; }, onUpdated: event(), onRemoved: event(), onCreated: event(), onDetached: event(), onReplaced: event(), sendMessage: async (_tab: number, value: any) => { commands += 1; return { ok: true, result: value.command.method === "prepare_navigation" ? { invalidated: true } : { document: { origin: "https://example.com", id: "doc" } } }; } },
  };
  const source = readFileSync(new URL("../entrypoints/background.ts", import.meta.url), "utf8")
    .replace(/^import[\s\S]*?;\r?\n/gm, "").replace(/export default /g, "").replace(/export /g, "");
  runInNewContext(stripTypeScriptTypes(source), { ...protocol, ...content, PairingLifecycle, navigatePairedTab, createTabGroupsController, createOpenTabsController, createTaskTabs, createCdpEnhancedController, normalizeHttpOrigin, shouldPreservePairingOnNavigation, browser, defineBackground: (run: () => void) => run(), crypto: { randomUUID }, URL,
    setTimeout: (callback: () => void) => timers.push(callback),
  });
  return {
    browser,
    sendOptionsMessage(message: unknown) {
      return new Promise<any>((resolve) => {
        onMessage.fire(
          message,
          { id: "published-extension", url: "chrome-extension://published-extension/options.html" },
          resolve,
        );
      });
    },
    onUpdateAvailable, reloads: () => reloads,
    runTimers() { const due = timers.splice(0); for (const callback of due) callback(); return due.length; },
    ports, responses, navigations, tabs: browser.tabs, emitLoadingOnUpdate() { fireLoadingOnUpdate = true; }, pauseNavigation() { let resume!: () => void; navigationGate = new Promise<void>(resolve => { resume = resolve; }); return resume; }, badge: () => badge, title: () => title, disconnectError(message: string, source: "runtime" | "port") { if (source === "port") { ports.at(-1).error = { message }; (browser.runtime as any).lastError = { message: "different runtime error" }; } else { (browser.runtime as any).lastError = { message }; } }, pauseClear: () => pauseStorage("remove"), pauseSave: () => pauseStorage("set"), loseFocus: () => { focused = false; }, commands: () => commands, stored: () => stored, async pair() { clicked.fire({ id: 1, windowId: 2, url: "https://example.com" }); await flush(); } };
}

for (const [name, clearTab] of [
  ["navigation", (f: ReturnType<typeof fixture>, tab: number) => f.tabs.onUpdated.fire(tab, { status: "loading" })],
  ["removal", (f: ReturnType<typeof fixture>, tab: number) => f.tabs.onRemoved.fire(tab)],
] as const) {
  test(`${name} of the paired tab applies a deferred update only once`, async () => {
    const f = fixture(); await flush(); await f.pair();
    f.onUpdateAvailable.fire(); clearTab(f, 99); await flush(); f.runTimers();
    assert.equal(f.reloads(), 0);
    clearTab(f, 1); await flush();
    f.ports[0].onDisconnect.fire(); f.runTimers();
    assert.equal(f.reloads(), 1);
  });

  test(`${name} fences a late native hello acknowledgement`, async () => {
    const f = fixture(); await flush(); await f.pair();
    const port = f.ports[0];
    const resume = f.pauseClear();
    clearTab(f, 1); await flush();
    port.onMessage.fire({ schema: protocol.PROTOCOL_SCHEMA, type: "hello_ack", protocol: 1, capabilities: ["task_owned_pairing_v1"] });
    await flush();
    assert.notEqual(f.badge(), "LINK");
    resume(); await flush();
    assert.equal(port.disconnected, true);
    assert.equal(f.stored(), undefined);
    assert.match(f.title(), /unpaired/);
  });

  test(`${name} of another tab leaves the paired native port intact`, async () => {
    const f = fixture(); await flush(); await f.pair();
    clearTab(f, 99); await flush();
    const port = f.ports[0];
    port.onMessage.fire({ schema: protocol.PROTOCOL_SCHEMA, type: "hello_ack", protocol: 1, capabilities: ["task_owned_pairing_v1"] });
    await flush();
    assert.equal(port.disconnected, false);
    assert.equal(f.badge(), "LINK");
    assert.ok(f.stored());
  });

  test(`${name} cleanup cannot remove a subsequent pairing`, async () => {
    const f = fixture(); await flush(); await f.pair();
    const oldPort = f.ports[0];
    const resume = f.pauseClear();
    clearTab(f, 1); await flush();
    await f.pair();
    resume(); await flush(); await flush();
    assert.equal(f.ports.length, 2);
    const replacement = f.stored();
    assert.ok(replacement);
    oldPort.onDisconnect.fire();
    oldPort.onMessage.fire({ schema: protocol.PROTOCOL_SCHEMA, type: "hello_ack", protocol: 1, capabilities: ["task_owned_pairing_v1"] });
    await flush();
    assert.equal(f.stored(), replacement);
    assert.equal(f.ports[1].disconnected, false);
    f.ports[1].onMessage.fire({ schema: protocol.PROTOCOL_SCHEMA, type: "hello_ack", protocol: 1, capabilities: ["task_owned_pairing_v1"] });
    await flush();
    assert.equal(f.badge(), "LINK");
  });

  test(`${name} invalidates a pairing saved while cleanup waits`, async () => {
    const f = fixture(); await flush();
    const resume = f.pauseSave();
    await f.pair();
    clearTab(f, 1);
    resume(); await flush(); await flush();
    assert.equal(f.ports.length, 1);
    const port = f.ports[0];
    assert.equal(port.disconnected, true);
    assert.equal(f.stored(), undefined);
    port.onMessage.fire({ schema: protocol.PROTOCOL_SCHEMA, type: "hello_ack", protocol: 1, capabilities: ["task_owned_pairing_v1"] });
    await flush();
    assert.notEqual(f.badge(), "LINK");
  });
}

test("background clears restored pairing and requires explicit pairing after disconnect", async () => {
  const f = fixture(); await flush();
  assert.equal(f.stored(), undefined); assert.equal(f.ports.length, 0);
  await f.pair(); assert.equal(f.ports.length, 1); assert.ok(f.stored());
  f.ports[0].onDisconnect.fire(); await flush();
  assert.equal(f.stored(), undefined); assert.equal(f.ports.length, 1);
});

test("an idle store update reloads immediately and only once", async () => {
  const f = fixture(); await flush();
  f.onUpdateAvailable.fire(); f.onUpdateAvailable.fire();
  assert.equal(f.reloads(), 1);
  assert.equal(f.runTimers(), 0);
});

test("a store update waits for the current native host to disconnect", async () => {
  const f = fixture(); await flush(); await f.pair();
  f.onUpdateAvailable.fire(); f.runTimers();
  assert.equal(f.reloads(), 0);
  f.ports[0].onDisconnect.fire(); await flush(); f.runTimers();
  assert.equal(f.reloads(), 1);
});

test("a deferred update never interrupts replacement pairing before or after it connects", async () => {
  const f = fixture(); await flush(); await f.pair();
  const old = f.ports[0]; f.onUpdateAvailable.fire();
  old.onDisconnect.fire(); await flush();
  const resume = f.pauseSave(); await f.pair();
  f.onUpdateAvailable.fire(); f.runTimers(); assert.equal(f.reloads(), 0);
  resume(); await flush();
  old.onDisconnect.fire(); await flush(); f.runTimers(); assert.equal(f.reloads(), 0);
  f.ports[1].onDisconnect.fire(); await flush(); f.runTimers(); assert.equal(f.reloads(), 1);
});

for (const method of ["unpair", "reload_extension"]) {
  test(`${method} replies before one reload even if another update or disconnect arrives`, async () => {
    const f = fixture(); await flush(); await f.pair();
    const port = f.ports[0];
    port.onMessage.fire({ schema: protocol.PROTOCOL_SCHEMA, type: "hello_ack", protocol: 1, capabilities: ["task_owned_pairing_v1"] });
    await flush(); f.onUpdateAvailable.fire();
    port.onMessage.fire({ schema: protocol.PROTOCOL_SCHEMA, request_id: method, method, session_nonce: (f.stored() as any).session_nonce, tab_id: 1 });
    await flush(); assert.equal(f.responses.at(-1).ok, true);
    port.onDisconnect.fire(); await flush(); f.onUpdateAvailable.fire();
    assert.equal(f.reloads(), 0);
    assert.equal(f.runTimers(), 1); assert.equal(f.reloads(), 1);
  });
}

test("old native port cannot clear a replacement pairing and old hosts fail closed", async () => {
  const f = fixture(); await flush(); await f.pair(); await f.pair();
  assert.equal(f.ports.length, 2); assert.ok(f.stored());
  f.ports[0].onDisconnect.fire(); await flush(); assert.ok(f.stored());
  f.ports[1].onMessage.fire({ schema: protocol.PROTOCOL_SCHEMA, type: "hello_ack", protocol: 1, capabilities: ["native_host_bridge_v1"] });
  await flush(); assert.equal(f.stored(), undefined);
});

test("a locally rejected native host clears pairing and badge without an onDisconnect event", async () => {
  const f = fixture(); await flush(); await f.pair();
  const port = f.ports[0];
  port.onMessage.fire({ schema: protocol.PROTOCOL_SCHEMA, type: "hello_ack", protocol: 1, capabilities: ["native_host_bridge_v1"] });
  await flush();
  assert.equal(port.disconnected, true);
  assert.equal(f.stored(), undefined);
  assert.equal(f.badge(), "!");
  const responses = f.responses.length;
  port.onMessage.fire({ schema: protocol.PROTOCOL_SCHEMA, type: "hello_ack", protocol: 1, capabilities: ["task_owned_pairing_v1"] });
  await flush();
  assert.equal(f.badge(), "!");
  assert.equal(f.responses.length, responses);
});

test("a pending failure clear cannot remove a replacement pairing", async () => {
  const f = fixture(); await flush(); await f.pair();
  const previous = f.ports[0];
  const oldPairing = f.stored() as any;
  const resume = f.pauseClear();
  previous.onDisconnect.fire(); await flush();
  await f.pair();
  resume(); await flush();
  assert.equal(f.ports.length, 2);
  assert.ok(f.stored());
  assert.notEqual((f.stored() as any).session_nonce, oldPairing.session_nonce);
  const replacement = f.ports[1];
  replacement.onMessage.fire({ schema: protocol.PROTOCOL_SCHEMA, type: "hello_ack", protocol: 1, capabilities: ["task_owned_pairing_v1"] });
  await flush(); previous.onDisconnect.fire(); await flush();
  assert.ok(f.stored());
  assert.equal(f.badge(), "LINK");
  assert.match(f.title(), /native_compatible/);
});

test("failure during a replacement save cannot clear the replacement generation", async () => {
  const f = fixture(); await flush(); await f.pair();
  const previous = f.ports[0];
  const oldPairing = f.stored() as any;
  const resume = f.pauseSave();
  await f.pair();
  previous.onDisconnect.fire(); await flush();
  resume(); await flush();
  assert.equal(f.ports.length, 2);
  assert.notEqual((f.stored() as any).session_nonce, oldPairing.session_nonce);
  f.ports[1].onMessage.fire({ schema: protocol.PROTOCOL_SCHEMA, type: "hello_ack", protocol: 1, capabilities: ["task_owned_pairing_v1"] });
  await flush(); previous.onDisconnect.fire(); await flush();
  assert.ok(f.stored());
  assert.equal(f.badge(), "LINK");
  assert.match(f.title(), /native_compatible/);
});


for (const emulated of [false, true]) {
  test(`inactive paired tab allows a snapshot but refuses mutations with focus emulation=${emulated}`, async () => {
    const f = fixture();
    await flush();
    await f.pair();
    const port = f.ports[0];
    port.onMessage.fire({ schema: protocol.PROTOCOL_SCHEMA, type: "hello_ack", protocol: 1, capabilities: ["task_owned_pairing_v1"] });
    await flush();
    const binding = { schema: protocol.PROTOCOL_SCHEMA, session_nonce: (f.stored() as any).session_nonce, tab_id: 1 };
    const calls: string[] = [];
    f.tabs.get = async () => ({ active: false, windowId: 2 });
    Object.assign(f.browser, {
      permissions: { contains: async () => true },
      debugger: {
        attach: async () => {},
        sendCommand: async (target: {tabId: number}, method: string, params: {enabled: boolean}) => {
          assert.equal(target.tabId, 1);
          assert.equal(params.enabled, true);
          calls.push(method);
          return {};
        },
      },
    });
    if (emulated) {
      const grant = await f.sendOptionsMessage({
        type: "dcc_cua_update_enhanced_mode", enabled: true, origins: ["https://example.com"],
      });
      assert.equal(grant.ok, true);
      port.onMessage.fire({ ...binding, request_id: "focus", method: "cdp_set_focus_emulation", enabled: true });
      await flush();
      assert.equal(f.responses.at(-1).result.focus_emulated, true);
    }
    const before = f.commands();
    port.onMessage.fire({ ...binding, request_id: "read", method: "snapshot", max_nodes: 20 });
    await flush();
    assert.equal(f.responses.at(-1).request_id, "read");
    assert.equal(f.responses.at(-1).result.document.id, "doc");
    assert.equal(f.commands(), before + 1);
    const mutations = [
      { method: "click", ref: "control" },
      { method: "type", ref: "control", text: "sample", replace: true },
      { method: "navigate", url: "https://example.com/next", deadline_unix_ms: Date.now() + 10_000 },
      {
        method: "set_input_files", ref: "p1:1", upload_id: "u-1",
        files: [{ name: "a.txt", mime_type: "text/plain", size: 5, sha256: "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824" }],
      },
    ];
    for (const mutation of mutations) {
      port.onMessage.fire({ ...binding, ...mutation, request_id: mutation.method, snapshot_id: "fresh" });
      await flush();
      assert.equal(f.responses.at(-1).request_id, mutation.method);
      assert.equal(f.responses.at(-1).error.code, "target_not_foreground");
    }
    assert.equal(f.commands(), before + 1);
    assert.deepEqual(f.navigations, []);
    assert.deepEqual(calls, emulated ? ["Emulation.setFocusEmulationEnabled"] : []);
  });
}

test("background denies extension input after the paired window loses focus", async () => {
  const f = fixture(); await flush(); await f.pair();
  const port = f.ports[0];
  port.onMessage.fire({ schema: protocol.PROTOCOL_SCHEMA, type: "hello_ack", protocol: 1, capabilities: ["task_owned_pairing_v1"] });
  await flush(); f.loseFocus();
  const pairing = f.stored() as any;
  port.onMessage.fire({ schema: protocol.PROTOCOL_SCHEMA, request_id: "input", method: "click", session_nonce: pairing.session_nonce, tab_id: 1, snapshot_id: "fresh", ref: "control" });
  await flush();
  assert.equal(f.responses.at(-1).error.code, "target_not_foreground");
  port.onMessage.fire({
    schema: protocol.PROTOCOL_SCHEMA,
    request_id: "upload-blur",
    method: "set_input_files",
    session_nonce: pairing.session_nonce,
    tab_id: 1,
    snapshot_id: "fresh",
    ref: "p1:1",
    upload_id: "u-1",
    files: [{ name: "a.mp4", mime_type: "video/mp4", size: 5, sha256: "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824" }],
  });
  await flush();
  assert.equal(f.responses.at(-1).error.code, "target_not_foreground");
  assert.equal(f.commands(), 1);
});

test("real background navigates only its paired tab and consumes pairing before replay", async () => {
  const f = fixture(); await flush(); await f.pair();
  f.emitLoadingOnUpdate();
  const port = f.ports[0];
  port.onMessage.fire({ schema: protocol.PROTOCOL_SCHEMA, type: "hello_ack", protocol: 1, capabilities: ["task_owned_pairing_v1"] });
  await flush();
  const pairing = f.stored() as any;
  const request = { schema: protocol.PROTOCOL_SCHEMA, request_id: "navigate-1", method: "navigate",
    session_nonce: pairing.session_nonce, tab_id: 1, snapshot_id: "fresh", url: "https://example.com/next", deadline_unix_ms: Date.now() + 10000 };
  const resume = f.pauseNavigation(); port.onMessage.fire(request); await flush();
  assert.deepEqual(f.navigations, [request.url]);
  f.onUpdateAvailable.fire(); f.runTimers(); assert.equal(f.reloads(), 0);
  resume(); await flush();
  assert.equal(f.stored(), undefined);
  assert.equal(f.badge(), "");
  assert.match(f.title(), /unpaired/);
  assert.equal(f.responses.at(-1).result.completion_known, false);
  port.onMessage.fire(request); await flush();
  assert.equal(f.responses.at(-1).ok, false);
  assert.equal(f.navigations.length, 1);
  await f.pair();
  const replacement = f.stored();
  port.onDisconnect.fire(); await flush();
  assert.equal(f.runTimers(), 1, "the navigation response scheduled the pending update");
  assert.equal(f.reloads(), 0); assert.equal(f.stored(), replacement);
  f.ports[1].onDisconnect.fire(); await flush(); f.runTimers(); assert.equal(f.reloads(), 1);
});

test("late navigation completion cannot clear or report success for a replacement pairing", async () => {
  const f = fixture(); await flush(); await f.pair();
  const port = f.ports[0];
  port.onMessage.fire({ schema: protocol.PROTOCOL_SCHEMA, type: "hello_ack", protocol: 1, capabilities: ["task_owned_pairing_v1"] });
  await flush();
  const pairing = f.stored() as any;
  const resume = f.pauseNavigation();
  port.onMessage.fire({ schema: protocol.PROTOCOL_SCHEMA, request_id: "old-navigation", method: "navigate",
    session_nonce: pairing.session_nonce, tab_id: 1, snapshot_id: "fresh", url: "https://example.com/next", deadline_unix_ms: Date.now() + 10000 });
  await flush(); assert.equal(f.navigations.length, 1);
  await f.pair(); const replacement = f.stored();
  resume(); await flush();
  assert.equal(f.stored(), replacement);
  assert.equal(f.responses.some((value: any) => value.request_id === "old-navigation" && value.ok), false);
});

test("compatible native handshake reports transport only, never task readiness", async () => {
  const f = fixture(); await flush(); await f.pair();
  assert.match(f.title(), /native_connecting/);
  const commands = f.commands();
  f.ports[0].onMessage.fire({ schema: protocol.PROTOCOL_SCHEMA, type: "hello_ack", protocol: 1, capabilities: ["task_owned_pairing_v1"] });
  await flush();
  assert.equal(f.badge(), "LINK");
  assert.match(f.title(), /native_compatible.*task binding not verified/i);
  assert.equal(f.commands(), commands);
});

test("legacy native handshake exposes a bounded compatibility reason and fails closed", async () => {
  const f = fixture(); await flush(); await f.pair();
  const port = f.ports[0];
  port.onMessage.fire({ schema: protocol.PROTOCOL_SCHEMA, type: "hello_ack", protocol: 1, capabilities: ["native_host_bridge_v1"] });
  await flush();
  assert.match(f.title(), /native_incompatible/);
  assert.equal(port.disconnected, true);
  assert.equal(f.stored(), undefined);
});

for (const [message, code] of [
  ["Specified native messaging host not found.", "native_host_unavailable"],
  ["Access to the specified native messaging host is forbidden.", "native_host_forbidden"],
  ["PRIVATE_SENTINEL https://example.test/?token=secret", "native_disconnected"],
] as const) {
  for (const source of ["runtime", "port"] as const) {
    test(`native disconnect reports ${code} from ${source} without reflecting browser error text`, async () => {
      const f = fixture(); await flush(); await f.pair();
      f.disconnectError(message, source);
      f.ports[0].onDisconnect.fire(); await flush();
      assert.match(f.title(), new RegExp(code));
      assert.doesNotMatch(f.title(), /PRIVATE_SENTINEL|example\.test|token=|secret/);
      assert.equal(f.stored(), undefined);
      assert.equal(f.badge(), "!");
    });
  }
}

test("same-origin reload rebinds content session before dispatching next snapshot", async () => {
  const f = fixture();
  await flush();
  await f.pair();
  const port = f.ports[0];
  port.onMessage.fire({ schema: protocol.PROTOCOL_SCHEMA, type: "hello_ack", protocol: 1, capabilities: ["task_owned_pairing_v1"] });
  await flush();
  const pairing = f.stored() as any;

  // Enable same-origin lease on example.com without debugger API.
  const ack = await f.sendOptionsMessage({
    type: "dcc_cua_update_enhanced_mode",
    enabled: true,
    origins: ["https://example.com"],
  });
  assert.equal(ack.ok, true);
  assert.equal(ack.lease.enabled, true);
  assert.equal(f.badge(), "LINK", "badge remains LINK when debugger capability is absent");
  assert.match(f.title(), /Same-origin lease active/);

  const sentCommands: Array<{ method: string; session_nonce?: string }> = [];
  const origSend = f.tabs.sendMessage;
  f.tabs.sendMessage = async (tab: number, value: any) => {
    sentCommands.push(value.command);
    if (value.command.method === "pair") {
      return { ok: true, result: { document: { origin: "https://example.com", id: "doc-reloaded" } } };
    }
    return await origSend(tab, value);
  };

  // Trigger loading navigation on same origin, then dispatch snapshot before complete arrives.
  f.tabs.onUpdated.fire(1, { status: "loading", url: "https://example.com/step-2" }, { url: "https://example.com/step-2" });
  await flush();
  assert.ok(f.stored(), "same-origin lease keeps pairing across loading transition");

  port.onMessage.fire({
    schema: protocol.PROTOCOL_SCHEMA,
    request_id: "snap-after-reload",
    method: "snapshot",
    session_nonce: pairing.session_nonce,
    tab_id: 1,
    max_nodes: 64,
  });
  await flush();
  assert.equal(sentCommands[0]?.method, "pair");
  assert.equal(sentCommands[0]?.session_nonce, pairing.session_nonce);
  assert.equal(sentCommands[1]?.method, "snapshot");
  assert.equal((f.stored() as any).document_id, "doc-reloaded");
  assert.equal(f.responses.at(-1).request_id, "snap-after-reload");
  assert.equal(f.responses.at(-1).ok, true);

  // Also verify human pause rejects cdp_set_file_input_files with paused_by_human.
  const pauseAck = await f.sendOptionsMessage({ type: "dcc_cua_set_paused", paused: true });
  assert.equal(pauseAck.paused, true);
  port.onMessage.fire({
    schema: protocol.PROTOCOL_SCHEMA,
    request_id: "cdp-files-paused",
    method: "cdp_set_file_input_files",
    session_nonce: pairing.session_nonce,
    tab_id: 1,
    files: ["/tmp/a.png"],
    backend_node_id: 42,
  });
  await flush();
  assert.equal(f.responses.at(-1).request_id, "cdp-files-paused");
  assert.equal(f.responses.at(-1).ok, false);
  assert.equal(f.responses.at(-1).error.code, "paused_by_human");
});


test("native task cleanup tracks creation and click children while keeping claimed and user tabs", async () => {
  const f = fixture();
  await flush();
  await f.pair();
  const port = f.ports[0];
  port.onMessage.fire({ schema: protocol.PROTOCOL_SCHEMA, type: "hello_ack", protocol: 1, capabilities: ["task_owned_pairing_v1"] });
  await flush();
  const pairing = f.stored() as protocol.Pairing;
  const api = f.browser as any;
  const liveTabs = new Map<number, any>([
    [1, { id: 1, windowId: 2, url: "https://example.com/", title: "User", active: true }],
  ]);
  const local: Record<string, unknown> = {};
  const removed: number[] = [];
  api.permissions = { contains: async ({ permissions }: { permissions: string[] }) => permissions[0] === "tabs" };
  api.storage.local = { get: async () => local, set: async (items: object) => Object.assign(local, items) };
  api.tabs.query = async () => [...liveTabs.values()];
  api.tabs.get = async (id: number) => liveTabs.get(id);
  api.tabs.create = async ({ url }: { url: string }) => {
    const created = { id: 12, windowId: 2, url, title: "Created", active: false };
    liveTabs.set(12, created);
    api.tabs.onCreated.fire(created);
    return created;
  };
  api.tabs.remove = async (id: number) => {
    removed.push(id);
    liveTabs.delete(id);
    api.tabs.onRemoved.fire(id);
  };
  async function call(method: string, params: object = {}, task_scope = "owner-a") {
    port.onMessage.fire({ schema: protocol.PROTOCOL_SCHEMA, request_id: method,
      session_nonce: pairing.session_nonce, tab_id: 1, task_scope, method, ...params });
    await flush();
    const reply = f.responses.at(-1);
    assert.equal(reply.ok, true, JSON.stringify(reply));
    return reply.result;
  }
  const created = await call("resolve_tab_in_group", {
    group: "Workspace", url_hint: "https://example.com/result", create_if_missing: true,
  });
  assert.equal(created.created, true);
  let listing = await call("list_open_tabs");
  assert.equal(listing.tabs.find((tab: any) => tab.tab_id === 12).opened_by, "task");
  listing = await call("list_open_tabs", {}, "owner-b");
  assert.equal(listing.tabs.find((tab: any) => tab.tab_id === 12).opened_by, "user_or_unknown");
  assert.equal((await call("close_tab", { target_tab_id: 12 }, "owner-b")).reason, "tab_not_owned");
  await call("claim_tab", { target_tab_id: 1, title: "User", url: "https://example.com/" });
  assert.equal((await call("close_tab", { target_tab_id: 1 })).reason, "tab_not_owned");
  const send = api.tabs.sendMessage;
  api.tabs.sendMessage = async (id: number, message: any) => {
    if (message.command.method === "click") {
      const child = { id: 13, windowId: 2, openerTabId: 1, url: "https://example.com/popup" };
      liveTabs.set(13, child);
      api.tabs.onCreated.fire(child);
    }
    return await send(id, message);
  };
  await call("click", { snapshot_id: "fresh", ref: "link" });
  const userChild = { id: 14, windowId: 2, openerTabId: 1, url: "https://example.com/user" };
  liveTabs.set(14, userChild);
  api.tabs.onCreated.fire(userChild);
  listing = await call("list_open_tabs");
  assert.equal(listing.tabs.find((tab: any) => tab.tab_id === 13).opened_by, "page_from_task_tab");
  assert.equal(listing.tabs.find((tab: any) => tab.tab_id === 14).opened_by, "user_or_unknown");
  assert.equal((await call("close_tab", { target_tab_id: 12 })).reason, "closed");
  await call("unpair");
  assert.deepEqual(removed, [12]);
  assert.ok(liveTabs.has(1));
  assert.ok(liveTabs.has(13), "unpair must not auto-close a task child");
  assert.ok(liveTabs.has(14));
});

test("replaced port's in-flight click cannot clear the current click interval", async () => {
  for (const oldSucceeded of [true, false]) {
    const f = fixture();
    await flush(); await f.pair();
    const oldPort = f.ports[0];
    const acknowledge = (port: any) => port.onMessage.fire({ schema: protocol.PROTOCOL_SCHEMA,
      type: "hello_ack", protocol: 1, capabilities: ["task_owned_pairing_v1"] });
    acknowledge(oldPort); await flush();
    const oldPairing = f.stored() as protocol.Pairing;
    const api = f.browser as any;
    const child = { id: 12, windowId: 2, openerTabId: 1, url: "https://example.com/child" };
    api.permissions = { contains: async () => true };
    api.tabs.query = async () => [child];
    const completions: Array<() => void> = [];
    const send = api.tabs.sendMessage;
    api.tabs.sendMessage = async (id: number, message: any) => {
      if (message.command.method === "click") {
        await new Promise<void>((resolve, reject) => {
          const old = completions.length === 0;
          completions.push(() => old && !oldSucceeded ? reject(new Error("old click failed")) : resolve());
        });
      }
      return send(id, message);
    };
    const click = (port: any, pairing: protocol.Pairing, request_id: string) => port.onMessage.fire({
      schema: protocol.PROTOCOL_SCHEMA, method: "click", request_id,
      session_nonce: pairing.session_nonce, tab_id: 1, task_scope: "owner-a", snapshot_id: "fresh", ref: "link",
    });
    click(oldPort, oldPairing, "old-click"); await flush();
    assert.equal(completions.length, 1);
    await f.pair();
    const port = f.ports[1];
    acknowledge(port); await flush();
    const pairing = f.stored() as protocol.Pairing;
    click(port, pairing, "current-click"); await flush();
    assert.equal(completions.length, 2);
    completions[0]!(); await flush();
    api.tabs.onCreated.fire(child);
    completions[1]!(); await flush();
    port.onMessage.fire({ schema: protocol.PROTOCOL_SCHEMA, method: "list_open_tabs", request_id: "list",
      session_nonce: pairing.session_nonce, tab_id: 1, task_scope: "owner-a" });
    await flush();
    const reply = f.responses.at(-1);
    assert.equal(reply.request_id, "list");
    assert.equal(reply.ok, true);
    assert.equal(reply.result.tabs[0].opened_by, "page_from_task_tab");
  }
});

test("background rejects untrusted extension, subframe, and non-paired tab runtime messages", async () => {
  const f = fixture();
  await flush();
  await f.pair();
  const port = f.ports[0];
  port.onMessage.fire({
    schema: protocol.PROTOCOL_SCHEMA,
    type: "hello_ack",
    protocol: 1,
    capabilities: ["task_owned_pairing_v1"],
  });
  await flush();
  let openedOptions = 0;
  (f.browser.runtime as any).openOptionsPage = () => {
    openedOptions += 1;
  };
  const sendFrom = (message: unknown, sender: Record<string, unknown>) =>
    new Promise<any>((resolve) => {
      (f.browser.runtime as any).onMessage.fire(message, sender, resolve);
    });

  // Cross-extension sender, subframe sender (frameId=1), and unrelated tab must all be refused.
  for (const untrusted of [
    { id: "other-extension", tab: { id: 1 }, frameId: 0 },
    { id: "published-extension", tab: { id: 1 }, frameId: 1 },
    { id: "published-extension", tab: { id: 99 }, frameId: 0 },
  ]) {
    assert.equal((await sendFrom({ type: "dcc_cua_open_panel" }, untrusted)).ok, false);
    assert.equal((await sendFrom({ type: "dcc_cua_tab_pause_changed", paused: true }, untrusted)).ok, false);
    assert.equal((await sendFrom({ type: "dcc_cua_tab_human_activity" }, untrusted)).ok, false);
    assert.equal((await sendFrom({ type: "dcc_cua_user_unpair" }, untrusted)).ok, false);
  }
  assert.equal(openedOptions, 0);
  assert.equal(f.badge(), "LINK");
  assert.ok(f.stored(), "untrusted unpair must not revoke active pairing");

  // Legitimate paired top-frame sender succeeds.
  const trustedTab = { id: "published-extension", tab: { id: 1 }, frameId: 0 };
  assert.equal((await sendFrom({ type: "dcc_cua_open_panel" }, trustedTab)).ok, true);
  assert.equal(openedOptions, 1);
  assert.equal((await sendFrom({ type: "dcc_cua_tab_pause_changed", paused: true }, trustedTab)).paused, true);
  assert.equal((await sendFrom({ type: "dcc_cua_user_unpair" }, trustedTab)).ok, true);
  await flush();
  assert.equal(f.stored(), undefined);
});
