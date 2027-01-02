import assert from "node:assert/strict";
import test from "node:test";

import {
  CAPABILITY_CDP_ENHANCED,
  createCdpEnhancedController,
  normalizeEnhancedLease,
  pruneAccessibilityTree,
  shouldPreservePairingOnNavigation,
} from "../cdp-enhanced.ts";

function createFakeCdpBrowser(options: {
  debuggerGranted: boolean;
  grantedOrigin?: string;
  onAttach?: () => void;
  failCommandMethod?: string;
}) {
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
        options.onAttach?.();
      },
      async detach(target: { tabId: number }) {
        detached.push(target.tabId);
      },
      async sendCommand(target: { tabId: number }, method: string, params?: Record<string, unknown>) {
        commands.push({ tabId: target.tabId, method, params });
        if (options.failCommandMethod && method === options.failCommandMethod) {
          throw Object.assign(new Error(`injected failure on ${method}`), { code: "cdp_failed" });
        }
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
  assert.deepEqual(fake.removedPermissions(), []);

  const chooserCalls = fake.commands.filter((c) => c.method === "Page.setInterceptFileChooserDialog");
  assert.deepEqual(
    chooserCalls.map((c) => c.params?.enabled),
    [true, false],
    "chooser interception must be disabled after file assignment",
  );
});

test("CDP chooser interception restores on failure and defaults off when omitted", async () => {
  const failing = createFakeCdpBrowser({
    debuggerGranted: true,
    grantedOrigin: "https://studio.example.com",
    failCommandMethod: "DOM.setFileInputFiles",
  });
  const cdpFail = createCdpEnhancedController(failing.api);
  await cdpFail.setLease({ enabled: true, origins: ["https://studio.example.com"] });

  await assert.rejects(() =>
    cdpFail.setFileInputFiles({
      tabId: 12,
      origin: "https://studio.example.com",
      files: ["C:/tmp/a.png"],
      backendNodeId: 7,
      interceptChooser: true,
    }),
  );
  assert.deepEqual(
    failing.commands
      .filter((c) => c.method === "Page.setInterceptFileChooserDialog")
      .map((c) => c.params?.enabled),
    [true, false],
  );

  const quiet = createFakeCdpBrowser({
    debuggerGranted: true,
    grantedOrigin: "https://studio.example.com",
  });
  const cdpQuiet = createCdpEnhancedController(quiet.api);
  await cdpQuiet.setLease({ enabled: true, origins: ["https://studio.example.com"] });
  const upload = await cdpQuiet.setFileInputFiles({
    tabId: 12,
    origin: "https://studio.example.com",
    files: ["C:/tmp/a.png"],
    backendNodeId: 7,
  });
  assert.equal(upload.intercepted_chooser, false);
  assert.equal(
    quiet.commands.some((c) => c.method === "Page.setInterceptFileChooserDialog"),
    false,
  );
});

test("attach that loses pairing mid-await detaches immediately and checks active CDP origin", async () => {
  let paired = true;
  const race = createFakeCdpBrowser({
    debuggerGranted: true,
    grantedOrigin: "https://studio.example.com",
    onAttach: () => {
      paired = false;
    },
  });
  const cdp = createCdpEnhancedController(race.api);
  await cdp.setLease({ enabled: true, origins: ["https://studio.example.com"] });
  assert.equal(await cdp.hasActiveCdpForOrigin("https://studio.example.com"), true);
  assert.equal(await cdp.hasActiveCdpForOrigin("https://other.example.com"), false);

  await assert.rejects(
    () =>
      cdp.setFocusEmulation({
        tabId: 9,
        origin: "https://studio.example.com",
        enabled: true,
        assertSessionActive: async () => {
          if (!paired) {
            throw Object.assign(new Error("unpaired mid-attach"), { code: "pairing_mismatch" });
          }
        },
      }),
    (err: unknown) => (err as { code?: string }).code === "pairing_mismatch",
  );
  assert.deepEqual(race.attached, [9]);
  assert.deepEqual(race.detached, [9]);
  assert.equal(
    race.commands.some((c) => c.method === "Emulation.setFocusEmulationEnabled"),
    false,
  );
});

test("pruneAccessibilityTree drops ignored nodes, normalizes strict booleans, redacts protected values, and caps output deterministically", () => {
  const raw = Array.from({ length: 10 }, (_, index) => ({
    nodeId: `n-${index}`,
    ignored: index % 2 === 0,
    role: { value: "button" },
    name: { value: `Btn ${index}` },
  }));
  const pruned = pruneAccessibilityTree(raw, 3);
  assert.equal(pruned.nodes.length, 3);
  assert.equal(pruned.truncated, true);

  const strictCheck = pruneAccessibilityTree([
    {
      nodeId: "p-1",
      ignored: false,
      role: { value: "textbox" },
      name: { value: "Passcode" },
      value: { value: "top-secret" },
      backendDOMNodeId: 99,
      properties: [
        { name: "focused", value: { value: "false" } },
        { name: "disabled", value: { value: "false" } },
        { name: "protected", value: { value: "true" } },
      ],
    },
    {
      nodeId: "p-2",
      ignored: false,
      role: { value: "button" },
      name: { value: "Continue" },
      backendDOMNodeId: 100,
      properties: [{ name: "focused", value: { value: "true" } }],
    },
  ]);
  assert.equal(strictCheck.nodes[0]?.focused, false, "string 'false' must normalize to false");
  assert.equal(strictCheck.nodes[0]?.disabled, false, "string 'false' must normalize to false");
  assert.equal(strictCheck.nodes[0]?.value, null, "protected values must be redacted");
  assert.equal(strictCheck.nodes[1]?.focused, true, "string 'true' normalizes to true");
});

test("CDP captureAxSnapshot computes consecutive structural diffs and resets baseline on detach", async () => {
  let step = 0;
  const api = {
    permissions: { contains: async () => true },
    debugger: {
      attach: async () => {},
      detach: async () => {},
      sendCommand: async (_target: { tabId: number }, method: string) => {
        if (method !== "Accessibility.getFullAXTree") return {};
        step += 1;
        if (step === 1) {
          return {
            nodes: [
              {
                nodeId: "1",
                ignored: false,
                role: { value: "button" },
                name: { value: "Publish" },
                backendDOMNodeId: 42,
                properties: [{ name: "focused", value: { value: false } }],
              },
            ],
          };
        }
        return {
          nodes: [
            {
              nodeId: "1",
              ignored: false,
              role: { value: "button" },
              name: { value: "Publish" },
              backendDOMNodeId: 42,
              properties: [{ name: "focused", value: { value: true } }],
            },
            {
              nodeId: "2",
              ignored: false,
              role: { value: "button" },
              name: { value: "Confirm" },
              backendDOMNodeId: 43,
              properties: [],
            },
          ],
        };
      },
    },
    storage: { local: { get: async () => ({}), set: async () => {} } },
  };
  const cdp = createCdpEnhancedController(api);
  await cdp.setLease({ enabled: true, origins: ["https://studio.example.com"] });

  const first = await cdp.captureAxSnapshot({ tabId: 8, origin: "https://studio.example.com" });
  assert.equal(first.diff, undefined);

  const second = await cdp.captureAxSnapshot({ tabId: 8, origin: "https://studio.example.com" });
  assert.ok(second.diff);
  assert.equal(second.diff.added.length, 1);
  assert.equal(second.diff.added[0]?.name, "Confirm");
  assert.equal(second.diff.changed.length, 1);
  assert.deepEqual(second.diff.changed[0]?.changes, ["focused=false->true"]);

  await cdp.detachTab(8);
  const afterDetach = await cdp.captureAxSnapshot({ tabId: 8, origin: "https://studio.example.com" });
  assert.equal(afterDetach.diff, undefined, "detach must reset diff baseline");
});
