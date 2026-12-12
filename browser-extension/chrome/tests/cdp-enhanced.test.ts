import assert from "node:assert/strict";
import test from "node:test";

import {
  CAPABILITY_CDP_ENHANCED,
  createCdpEnhancedController,
  normalizeEnhancedLease,
  pruneAccessibilityTree,
  shouldPreservePairingOnNavigation,
} from "../cdp-enhanced.ts";

function createFakeCdpBrowser(options: { debuggerGranted: boolean; grantedOrigin?: string }) {
  const attached: number[] = [];
  const detached: number[] = [];
  const commands: Array<{ tabId: number; method: string; params?: Record<string, unknown> }> = [];
  let stored: Record<string, unknown> = {};
  let removedPermissions: string[] = [];

  const api = {
    permissions: {
      async contains(query: { permissions?: string[]; origins?: string[] }) {
        if (!options.debuggerGranted) return false;
        if (query.permissions && !query.permissions.includes("debugger")) return false;
        if (query.origins && options.grantedOrigin) {
          return query.origins.every((origin) => origin.startsWith(options.grantedOrigin!));
        }
        return true;
      },
      async remove(query: { permissions?: string[] }) {
        removedPermissions = query.permissions ?? [];
        return true;
      },
    },
    debugger: {
      async attach(target: { tabId: number }) {
        attached.push(target.tabId);
      },
      async detach(target: { tabId: number }) {
        detached.push(target.tabId);
      },
      async sendCommand(target: { tabId: number }, method: string, params?: Record<string, unknown>) {
        commands.push({ tabId: target.tabId, method, params });
        if (method === "Accessibility.getFullAXTree") {
          return {
            nodes: [
              { nodeId: "1", ignored: true, role: { value: "none" }, name: { value: "" } },
              { nodeId: "2", ignored: false, role: { value: "InlineTextBox" }, name: { value: "" } },
              {
                nodeId: "3",
                ignored: false,
                role: { value: "button" },
                name: { value: "Publish" },
                backendDOMNodeId: 42,
                properties: [{ name: "focused", value: { value: true } }],
              },
              {
                nodeId: "4",
                ignored: false,
                role: { value: "textbox" },
                name: { value: "Title" },
                value: { value: "Release Notes" },
                backendDOMNodeId: 43,
              },
            ],
          };
        }
        return {};
      },
    },
    storage: {
      local: {
        async get(key: string) {
          return key in stored ? { [key]: stored[key] } : {};
        },
        async set(items: Record<string, unknown>) {
          stored = { ...stored, ...items };
        },
      },
    },
  };
  return {
    api,
    attached,
    detached,
    commands,
    removedPermissions: () => removedPermissions,
  };
}

test("CDP enhanced mode fails closed by default when debugger permission or lease is missing", async () => {
  const { api } = createFakeCdpBrowser({ debuggerGranted: false });
  const cdp = createCdpEnhancedController(api);

  await assert.rejects(
    () => cdp.setFocusEmulation({ tabId: 5, origin: "https://studio.example.com", enabled: true }),
    (err: unknown) => (err as { code?: string }).code === "enhanced_mode_not_enabled",
  );

  await cdp.setLease({ enabled: true, origins: ["https://studio.example.com"] });
  await assert.rejects(
    () => cdp.setFocusEmulation({ tabId: 5, origin: "https://studio.example.com", enabled: true }),
    (err: unknown) => (err as { code?: string }).code === "cdp_permission_required",
  );
});

test("same-origin navigation preserves pairing only with an active origin lease", () => {
  const pairing = {
    session_nonce: "nonce",
    tab_id: 7,
    window_id: 2,
    origin: "https://studio.example.com",
    document_id: "doc-1",
  };
  const disabled = normalizeEnhancedLease(null);
  assert.equal(
    shouldPreservePairingOnNavigation({
      pairing,
      nextUrl: "https://studio.example.com/step-2",
      lease: disabled,
    }),
    false,
  );

  const optedIn = normalizeEnhancedLease({
    enabled: true,
    origins: ["https://studio.example.com/ignored-path"],
  });
  assert.deepEqual(optedIn.origins, ["https://studio.example.com"]);
  assert.equal(
    shouldPreservePairingOnNavigation({
      pairing,
      nextUrl: "https://studio.example.com/step-2",
      lease: optedIn,
    }),
    true,
  );
  assert.equal(
    shouldPreservePairingOnNavigation({
      pairing,
      nextUrl: "https://evil.example.net/phish",
      lease: optedIn,
    }),
    false,
  );
});

test("opted-in CDP controller supports focus emulation, file upload interception, pruned AX snapshot, and one-click revoke", async () => {
  assert.equal(CAPABILITY_CDP_ENHANCED, "cdp_enhanced_opt_in_v1");
  const fake = createFakeCdpBrowser({
    debuggerGranted: true,
    grantedOrigin: "https://studio.example.com",
  });
  const cdp = createCdpEnhancedController(fake.api);
  await cdp.setLease({ enabled: true, origins: ["https://studio.example.com"] });

  const focus = await cdp.setFocusEmulation({
    tabId: 12,
    origin: "https://studio.example.com",
    enabled: true,
  });
  assert.deepEqual(focus, { tab_id: 12, focus_emulated: true });

  const upload = await cdp.setFileInputFiles({
    tabId: 12,
    origin: "https://studio.example.com",
    files: ["C:/tmp/video.mp4"],
    backendNodeId: 42,
    interceptChooser: true,
  });
  assert.equal(upload.file_count, 1);
  assert.equal(upload.intercepted_chooser, true);

  const ax = await cdp.captureAxSnapshot({
    tabId: 12,
    origin: "https://studio.example.com",
    maxNodes: 10,
  });
  assert.equal(ax.source, "cdp_ax_tree");
  assert.equal(ax.nodes.length, 2);
  assert.equal(ax.nodes[0]?.name, "Publish");
  assert.equal(ax.nodes[0]?.focused, true);

  assert.deepEqual(fake.attached, [12]);
  assert.ok(fake.commands.some((c) => c.method === "Emulation.setFocusEmulationEnabled"));
  assert.ok(fake.commands.some((c) => c.method === "Page.setInterceptFileChooserDialog"));
  assert.ok(fake.commands.some((c) => c.method === "DOM.setFileInputFiles"));
  assert.ok(fake.commands.some((c) => c.method === "Accessibility.getFullAXTree"));

  const revoked = await cdp.revokeAll();
  assert.equal(revoked.enabled, false);
  assert.deepEqual(revoked.origins, []);
  assert.deepEqual(fake.detached, [12]);
  assert.deepEqual(fake.removedPermissions(), ["debugger"]);
});

test("pruneAccessibilityTree drops ignored nodes and caps output deterministically", () => {
  const raw = Array.from({ length: 10 }, (_, index) => ({
    nodeId: `n-${index}`,
    ignored: index % 2 === 0,
    role: { value: "button" },
    name: { value: `Btn ${index}` },
  }));
  const pruned = pruneAccessibilityTree(raw, 3);
  assert.equal(pruned.nodes.length, 3);
  assert.equal(pruned.truncated, true);
});
