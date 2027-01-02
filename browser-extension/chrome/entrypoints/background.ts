import {
  PROTOCOL_SCHEMA,
  buildHello,
  errorResponse,
  successResponse,
  validateNativeHelloAck,
  validateNativeRequest,
  type NativeRequest,
  type Pairing,
} from "../protocol.ts";
import {
  buildPairCommand,
  contentCommandFromNative,
  type ContentCommand,
} from "../content-protocol.ts";
import { PairingLifecycle } from "../pairing.ts";
import { navigatePairedTab } from "../navigation.ts";
import { createTabGroupsController, type TabGroupsBrowserApi } from "../tab-groups.ts";
import { createOpenTabsController, type OpenTabsBrowserApi } from "../open-tabs.ts";
import { createTaskTabs } from "../task-tabs.ts";
import {
  createCdpEnhancedController,
  normalizeHttpOrigin,
  shouldPreservePairingOnNavigation,
  type CdpBrowserApi,
} from "../cdp-enhanced.ts";
import { browser, type Browser } from "wxt/browser";
import { defineBackground } from "wxt/utils/define-background";
import type { ExtensionUxPreferences, SessionActionEntry } from "../ux-preferences.ts";

const NATIVE_HOST = "com.dcc_mcp.dcc_cua";
const PAIRING_STORAGE_KEY = "dcc_cua_pairing_v1";

const NATIVE_STATUS = {
  unpaired: ["", "Select the exact tab and click to pair."],
  native_connecting: ["...", "Waiting for the native host handshake."],
  native_compatible: ["LINK", "Native host compatible; task binding not verified."],
  native_incompatible: ["!", "Native host protocol or task-owned pairing capability is incompatible."],
  native_host_unavailable: ["!", "Browser cannot find the registered native host."],
  native_host_forbidden: ["!", "Browser refused native host access for this extension."],
  native_disconnected: ["!", "Native host disconnected; check the task and pair the exact tab again."],
  native_message_rejected: ["!", "Native message rejected; pair the exact tab again."],
  pairing_failed: ["!", "Exact-tab pairing failed; check site access and the selected tab."],
} as const;

type NativeStatus = keyof typeof NATIVE_STATUS;

type TabResponse =
  | { ok: true; result: unknown }
  | { ok: false; error: { code: string; message: string } };

type ContentScriptState = {
  generation: number;
  promise: Promise<void>;
};

export type ContentScriptEnsurer = {
  ensure(tabId: number): Promise<void>;
  invalidate(tabId: number): void;
  remove(tabId: number): void;
};

/**
 * Injects the bridge once per tab document while coalescing concurrent calls.
 * A navigation invalidates the generation before the next command is sent.
 */
export function createContentScriptEnsurer(
  inject: (tabId: number) => Promise<void>,
): ContentScriptEnsurer {
  const generations = new Map<number, number>();
  const states = new Map<number, ContentScriptState>();

  function generationFor(tabId: number): number {
    return generations.get(tabId) ?? 0;
  }

  function invalidate(tabId: number): void {
    generations.set(tabId, generationFor(tabId) + 1);
    states.delete(tabId);
  }

  function remove(tabId: number): void {
    generations.delete(tabId);
    states.delete(tabId);
  }

  async function ensure(tabId: number): Promise<void> {
    const generation = generationFor(tabId);
    const existing = states.get(tabId);
    if (existing?.generation === generation) {
      return existing.promise;
    }

    const promise = Promise.resolve()
      .then(() => inject(tabId))
      .catch((error: unknown) => {
        if (states.get(tabId)?.promise === promise) {
          states.delete(tabId);
        }
        throw error;
      });
    states.set(tabId, { generation, promise });
    return promise;
  }

  return { ensure, invalidate, remove };
}

function isObject(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}

function errorCode(error: unknown, fallback: string): string {
  return isObject(error) && typeof error.code === "string" ? error.code : fallback;
}

function tabResponse(value: unknown): TabResponse {
  if (!isObject(value) || typeof value.ok !== "boolean") {
    throw Object.assign(new Error("paired tab did not return a valid response"), {
      code: "tab_command_failed",
    });
  }
  if (value.ok === true && "result" in value) {
    return { ok: true, result: value.result };
  }
  if (
    value.ok === false &&
    isObject(value.error) &&
    typeof value.error.code === "string" &&
    typeof value.error.message === "string"
  ) {
    return { ok: false, error: { code: value.error.code, message: value.error.message } };
  }
  throw Object.assign(new Error("paired tab returned a malformed response"), {
    code: "tab_command_failed",
  });
}

export default defineBackground(() => {
  const UX_PREFS_STORAGE_KEY = "dcc_cua_ux_prefs_v1";
  let nativePort: Browser.runtime.Port | null = null;
  let nativePortTabId: number | null = null;
  let nativePortGeneration = 0;
  let nativeHandshakeComplete = false;
  let pendingReload = false;
  let reloadScheduled = false;
  let pairingAttempts = 0;
  let nativePortReleased = false; // Pairing revoked and final response posted.
  let currentStatus: NativeStatus = "unpaired";
  let humanPaused = false;
  let actionLog: SessionActionEntry[] = [];
  const pendingSessionRebindTabs = new Map<number, { pairingNonce: string; origin: string }>();
  const rebindInFlight = new Map<number, Promise<Pairing>>();
  let requestQueue: Promise<void> = Promise.resolve();
  let pairingUpdates: Promise<void> = Promise.resolve();

  function recordAction(
    method: string,
    origin: string,
    target: string,
    status: "ok" | "paused" | "error",
  ): void {
    const entry: SessionActionEntry = {
      id: `${Date.now()}-${Math.random().toString(36).slice(2, 7)}`,
      timestampMs: Date.now(),
      method: method.slice(0, 32),
      target: target.replace(/\s+/gu, " ").trim().slice(0, 72),
      origin: origin.slice(0, 128),
      status,
    };
    actionLog = [entry, ...actionLog].slice(0, 24);
  }
  const pairings = new PairingLifecycle({
    async read(): Promise<unknown> {
      const stored = await browser.storage.session.get(PAIRING_STORAGE_KEY);
      return stored[PAIRING_STORAGE_KEY];
    },
    async write(pairing: Pairing | null): Promise<void> {
      if (pairing === null) {
        await browser.storage.session.remove(PAIRING_STORAGE_KEY);
      } else {
        await browser.storage.session.set({ [PAIRING_STORAGE_KEY]: pairing });
      }
    },
  });
  const contentScripts = createContentScriptEnsurer(async (tabId) => {
    await browser.scripting.executeScript({
      target: { tabId },
      files: ["/tab-bridge.js"],
    });
  });
  const tabGroups = createTabGroupsController(browser as unknown as TabGroupsBrowserApi);
  const taskTabs = createTaskTabs();
  const openTabs = createOpenTabsController(browser as unknown as OpenTabsBrowserApi, taskTabs.openedBy);
  const cdpEnhanced = createCdpEnhancedController(browser as unknown as CdpBrowserApi);
  void cdpEnhanced.loadLease().catch(() => {});

  async function setStatus(status: NativeStatus): Promise<void> {
    currentStatus = status;
    if (status !== "native_compatible") {
      humanPaused = false;
    }
    const [text, description] = NATIVE_STATUS[status];
    const activePairing =
      status === "native_compatible" ? await pairings.load().catch(() => null) : null;
    const cdpActive = activePairing
      ? await cdpEnhanced.hasActiveCdpForOrigin(activePairing.origin)
      : false;
    const lease = cdpEnhanced.getLease();
    const sameOriginLeaseActive = Boolean(
      activePairing && !cdpActive && lease.enabled && lease.origins.includes(activePairing.origin),
    );
    // Never reflect page content, browser error text or protocol payloads here.
    await browser.action.setTitle({
      title: cdpActive
        ? `DCC-CUA: ${status} (Enhanced CDP active) — ${description}`
        : sameOriginLeaseActive
          ? `DCC-CUA: ${status} (Same-origin lease active) — ${description}`
          : `DCC-CUA: ${status} — ${description}`,
    });
    await browser.action.setBadgeText({
      text: humanPaused && status === "native_compatible"
        ? "PAUSE"
        : cdpActive
          ? "CDP"
          : text,
    });
    if (humanPaused && status === "native_compatible") {
      await browser.action.setBadgeBackgroundColor({ color: "#d97706" });
    } else if (cdpActive) {
      await browser.action.setBadgeBackgroundColor({ color: "#0d9488" });
    } else if (text) {
      await browser.action.setBadgeBackgroundColor({ color: text === "!" ? "#cf222e" : "#0969da" });
    }
  }

  function updatePairing(update: () => Promise<void>): Promise<void> {
    const next = pairingUpdates.then(update);
    pairingUpdates = next.catch(() => {});
    return next;
  }

  async function ensureContentScript(tabId: number): Promise<void> {
    await contentScripts.ensure(tabId);
  }

  async function sendTabCommand(tabId: number, command: ContentCommand): Promise<unknown> {
    await ensureContentScript(tabId);
    const response = tabResponse(
      await browser.tabs.sendMessage(tabId, { type: "dcc_cua_command", command }),
    );
    if (!response.ok) {
      throw Object.assign(new Error(response.error.message), { code: response.error.code });
    }
    return response.result;
  }

  async function ensureContentSessionRebound(activePairing: Pairing): Promise<Pairing> {
    const pending = pendingSessionRebindTabs.get(activePairing.tab_id);
    if (!pending || pending.pairingNonce !== activePairing.session_nonce) {
      return activePairing;
    }
    const existing = rebindInFlight.get(activePairing.tab_id);
    if (existing) {
      return await existing;
    }
    const task = (async () => {
      const liveTab = await browser.tabs.get(activePairing.tab_id);
      if (typeof liveTab?.url === "string" && liveTab.url.length > 0) {
        const liveOrigin = normalizeHttpOrigin(liveTab.url);
        if (!liveOrigin || liveOrigin !== activePairing.origin) {
          clearTabPairing(activePairing.tab_id);
          throw Object.assign(new Error("paired tab navigated away from paired origin"), {
            code: "pairing_mismatch",
          });
        }
      }
      const rebindResult = await sendTabCommand(
        activePairing.tab_id,
        buildPairCommand(activePairing.session_nonce),
      );
      if (!isObject(rebindResult) || !isObject(rebindResult.document)) {
        throw Object.assign(new Error("reloaded same-origin tab did not return a document identity"), {
          code: "pairing_mismatch",
        });
      }
      const { origin, id } = rebindResult.document;
      if (typeof origin !== "string" || origin !== activePairing.origin || typeof id !== "string") {
        clearTabPairing(activePairing.tab_id);
        throw Object.assign(new Error("reloaded tab origin does not match paired origin"), {
          code: "pairing_mismatch",
        });
      }
      const updatedPairing: Pairing = {
        ...activePairing,
        document_id: id,
      };
      await updatePairing(async () => {
        const current = await pairings.load();
        if (
          current &&
          current.tab_id === updatedPairing.tab_id &&
          current.session_nonce === updatedPairing.session_nonce
        ) {
          await pairings.save(updatedPairing);
        }
      });
      if (humanPaused) {
        await browser.tabs
          .sendMessage(activePairing.tab_id, { type: "dcc_cua_set_paused", paused: true })
          .catch(() => {});
      }
      pendingSessionRebindTabs.delete(activePairing.tab_id);
      return updatedPairing;
    })();
    rebindInFlight.set(activePairing.tab_id, task);
    try {
      return await task;
    } finally {
      if (rebindInFlight.get(activePairing.tab_id) === task) {
        rebindInFlight.delete(activePairing.tab_id);
      }
    }
  }

  async function pairTab(tab: Browser.tabs.Tab): Promise<void> {
    if (!Number.isSafeInteger(tab.id) || !Number.isSafeInteger(tab.windowId)) {
      throw new Error("browser did not provide an exact tab and window identity");
    }
    const tabId = tab.id as number;
    const windowId = tab.windowId as number;
    const url = new URL(tab.url ?? "");
    if (url.protocol !== "https:" && url.protocol !== "http:") {
      throw new Error("only http and https tabs can be paired");
    }
    pendingSessionRebindTabs.delete(tabId);
    const sessionNonce = crypto.randomUUID();
    const result = await sendTabCommand(tabId, buildPairCommand(sessionNonce));
    if (!isObject(result) || !isObject(result.document)) {
      throw new Error("paired tab did not return a document identity");
    }
    const { origin, id } = result.document;
    if (typeof origin !== "string" || typeof id !== "string") {
      throw new Error("paired tab returned a malformed document identity");
    }
    const pairing: Pairing = {
      session_nonce: sessionNonce,
      tab_id: tabId,
      window_id: windowId,
      origin,
      document_id: id,
    };
    await updatePairing(async () => {
      await pairings.save(pairing);
      await setStatus("native_connecting");
      connectNative(pairing);
    });
  }

  function flushPendingReload(immediate = false): void {
    if (!pendingReload || reloadScheduled || pairingAttempts > 0 ||
        (nativePort !== null && !nativePortReleased) || typeof browser.runtime.reload !== "function") return;
    reloadScheduled = true;
    if (immediate) {
      browser.runtime.reload();
    } else {
      // Give the native reply time to leave, then recheck any replacement pairing.
      setTimeout(() => {
        reloadScheduled = false;
        flushPendingReload(true);
      }, 60);
    }
  }

  function failCurrentPort(port: Browser.runtime.Port, reason: NativeStatus): void {
    if (nativePort !== port) return;
    openTabs.clearClaims();
    const generation = nativePortGeneration;
    nativePort = null;
    nativePortTabId = null;
    nativeHandshakeComplete = false;
    void updatePairing(async () => {
      if (nativePortGeneration !== generation) return;
      try {
        await pairings.clear();
      } finally {
        if (nativePortGeneration === generation) await setStatus(reason);
      }
    }).catch(() => {}).finally(flushPendingReload);
  }

  function connectNative(pairing: Pairing): void {
    const previous = nativePort;
    openTabs.clearClaims();
    const port = browser.runtime.connectNative(NATIVE_HOST);
    nativePort = port;
    nativePortReleased = false;
    nativePortTabId = pairing.tab_id;
    nativePortGeneration += 1;
    previous?.disconnect();
    nativeHandshakeComplete = false;
    requestQueue = Promise.resolve();
    port.onMessage.addListener((message: unknown) => {
      if (nativePort !== port) return;
      requestQueue = requestQueue
        .then(async () => {
          if (nativePort !== port) return;
          if (!nativeHandshakeComplete) {
            const ack = validateNativeHelloAck(message);
            if (!ack.capabilities.includes("task_owned_pairing_v1")) {
              throw new Error("native host upgrade required for task-owned pairing");
            }
            await updatePairing(async () => {
              if (nativePort !== port) return;
              nativeHandshakeComplete = true;
              await setStatus("native_compatible");
            });
            return;
          }
          await handleNativeMessage(message, port);
        })
        .catch(() => {
          if (nativePort !== port) return;
          failCurrentPort(port, nativeHandshakeComplete ? "native_message_rejected" : "native_incompatible");
          port.disconnect();
        });
    });
    port.onDisconnect.addListener(() => {
      const portError = "error" in port && isObject(port.error) ? port.error.message : undefined;
      const message = typeof portError === "string" ? portError : browser.runtime.lastError?.message;
      const reason = message === "Specified native messaging host not found."
        ? "native_host_unavailable"
        : message === "Access to the specified native messaging host is forbidden."
          ? "native_host_forbidden"
          : "native_disconnected";
      failCurrentPort(port, reason);
    });
    const manifest = browser.runtime.getManifest();
    port.postMessage(
      buildHello(pairing, { id: browser.runtime.id, version: manifest.version }),
    );
  }

  async function handleNativeMessage(message: unknown, port: Browser.runtime.Port): Promise<void> {
    let requestId: unknown = isObject(message) ? message.request_id : undefined;
    try {
      const request = validateNativeRequest(message);
      requestId = request.request_id;
      if (request.method === "ping") {
        port.postMessage(successResponse(request.request_id, { pong: true }));
        return;
      }
      let pairing = await pairings.requireMatch(request);
      if (request.method !== "unpair" && request.method !== "reload_extension") {
        pairing = await ensureContentSessionRebound(pairing);
      }
      if (request.method === "navigate") {
        const result = await navigatePairedTab(request, pairing, {
          isCurrent: () => nativePort === port && nativeHandshakeComplete,
          now: () => Date.now(),
          async requirePairing() { await pairings.requireMatch(request); },
          async foreground() {
            const [window, tab] = await Promise.all([browser.windows.get(pairing.window_id), browser.tabs.get(pairing.tab_id)]);
            return window.focused === true && tab.active === true && tab.windowId === pairing.window_id;
          },
          async invalidateDocument() {
            const value = await sendTabCommand(pairing.tab_id, contentCommandFromNative(request));
            if (!isObject(value) || value.invalidated !== true) {
              throw Object.assign(new Error("document invalidation was not confirmed"), { code: "stale_observation" });
            }
          },
          async revokePairing() {
            await updatePairing(async () => {
              if (nativePort !== port) throw new Error("pairing replaced");
              await pairings.requireMatch(request);
              await pairings.clear();
              nativePortTabId = null;
              await setStatus("unpaired");
            });
          },
          async updateTab(tabId, url) { await browser.tabs.update(tabId, { url }); },
        });
        port.postMessage(successResponse(request.request_id, result));
        return;
      }
      const dispatchGeneration = nativePortGeneration;
      const assertTabGroupAuthorized = async () => {
        if (nativePort !== port || !nativeHandshakeComplete || nativePortGeneration !== dispatchGeneration) {
          throw Object.assign(new Error("pairing replaced before tab group mutation"), {
            code: "pairing_mismatch",
          });
        }
        await pairings.requireMatch(request);
      };
      if (request.method === "list_task_tab_groups" || request.method === "resolve_existing_task_tab") {
        const result = request.method === "list_task_tab_groups"
          ? await tabGroups.listTaskGroups(pairing.window_id)
          : await tabGroups.resolveExistingTaskTab({
              window_id: pairing.window_id,
              paired_tab_id: pairing.tab_id,
              group: request.group,
              url_hint: request.url_hint,
            });
        await assertTabGroupAuthorized();
        port.postMessage(successResponse(request.request_id, result));
        return;
      }
      if (request.method === "list_tab_groups") {
        const result = await tabGroups.listGroups();
        await assertTabGroupAuthorized();
        recordAction("list_tab_groups", pairing.origin, `${result.track}:${result.groups.length}`, "ok");
        port.postMessage(successResponse(request.request_id, result));
        return;
      }
      if (request.method === "ensure_tab_group") {
        const result = await tabGroups.ensureGroup({
          title: request.title,
          color: request.color,
          origin_patterns: request.origin_patterns,
          assertAuthorized: assertTabGroupAuthorized,
        });
        recordAction("ensure_tab_group", pairing.origin, result.group.title, "ok");
        port.postMessage(successResponse(request.request_id, result));
        return;
      }
      if (request.method === "assign_tab_to_group") {
        const targetTabId = request.target_tab_id ?? pairing.tab_id;
        const result = await tabGroups.assignTabToGroup({
          tab_id: targetTabId,
          group: request.group,
          color: request.color,
          origin_pattern: request.origin_pattern,
          is_paired: targetTabId === pairing.tab_id,
          assertAuthorized: assertTabGroupAuthorized,
        });
        recordAction("assign_tab_to_group", pairing.origin, `${result.group.title}#${targetTabId}`, "ok");
        port.postMessage(successResponse(request.request_id, result));
        return;
      }
      if (request.method === "resolve_tab_in_group") {
        const result = await tabGroups.resolveTabInGroup({
          group: request.group,
          paired_tab_id: pairing.tab_id,
          url_hint: request.url_hint,
          title_hint: request.title_hint,
          create_if_missing: request.create_if_missing,
          onCreated: (tab) => taskTabs.recordCreated(tab, request),
          color: request.color,
          assertAuthorized: assertTabGroupAuthorized,
        });
        await assertTabGroupAuthorized();
        recordAction("resolve_tab_in_group", pairing.origin, `${result.group.title}:${result.matched_by}`, "ok");
        port.postMessage(successResponse(request.request_id, result));
        return;
      }
      if (request.method === "list_open_tabs") {
        const result = await openTabs.listOpenTabs(pairing.window_id, request);
        await assertTabGroupAuthorized();
        recordAction("list_open_tabs", pairing.origin, `tabs:${result.tabs.length}`, "ok");
        port.postMessage(successResponse(request.request_id, result));
        return;
      }
      if (request.method === "close_tab") {
        const result = await taskTabs.close({
          owner: request, tabId: request.target_tab_id,
          isCurrent: () => nativePort === port && nativeHandshakeComplete &&
            nativePortGeneration === dispatchGeneration && !humanPaused,
          get: (id) => browser.tabs.get(id),
          remove: (id) => browser.tabs.remove(id),
          assertAuthorized: async () => {
            await assertTabGroupAuthorized();
            if (humanPaused) throw Object.assign(new Error("automation paused by human"), { code: "paused_by_human" });
            if (!await browser.permissions.contains({ permissions: ["tabs"] })) {
              throw Object.assign(new Error("optional tabs permission required"), { code: "tabs_permission_required" });
            }
            await assertTabGroupAuthorized();
          },
        });
        port.postMessage(successResponse(request.request_id, result));
        return;
      }
      if (request.method === "claim_tab") {
        const result = await openTabs.claimTab({
          window_id: pairing.window_id,
          target_tab_id: request.target_tab_id,
          title: request.title,
          url: request.url,
          pairing_nonce: pairing.session_nonce,
          assertAuthorized: assertTabGroupAuthorized,
        });
        recordAction("claim_tab", pairing.origin, `tab#${result.tab_id}`, "ok");
        port.postMessage(successResponse(request.request_id, result));
        return;
      }
      if (request.method === "activate_tab") {
        const result = await openTabs.activateTab({
          window_id: pairing.window_id,
          paired_tab_id: pairing.tab_id,
          target_tab_id: request.target_tab_id,
          pairing_nonce: pairing.session_nonce,
          assertAuthorized: assertTabGroupAuthorized,
          isHumanPaused: () => humanPaused,
        });
        recordAction("activate_tab", pairing.origin, `tab#${result.tab_id}`, "ok");
        port.postMessage(successResponse(request.request_id, result));
        return;
      }
      if (request.method === "cdp_set_focus_emulation") {
        const result = await cdpEnhanced.setFocusEmulation({
          tabId: pairing.tab_id,
          origin: pairing.origin,
          enabled: request.enabled,
          assertSessionActive: assertTabGroupAuthorized,
        });
        await assertTabGroupAuthorized();
        recordAction("cdp_set_focus_emulation", pairing.origin, `focus:${request.enabled}`, "ok");
        port.postMessage(successResponse(request.request_id, result));
        return;
      }
      if (request.method === "cdp_set_file_input_files") {
        if (humanPaused) {
          throw Object.assign(new Error("automation paused by human"), { code: "paused_by_human" });
        }
        const result = await cdpEnhanced.setFileInputFiles({
          tabId: pairing.tab_id,
          origin: pairing.origin,
          files: request.files,
          backendNodeId: request.backend_node_id,
          interceptChooser: request.intercept_chooser,
          assertSessionActive: assertTabGroupAuthorized,
          beforeEffect: async () => {
            await assertTabGroupAuthorized();
            if (humanPaused) {
              throw Object.assign(new Error("automation paused by human"), {
                code: "paused_by_human",
              });
            }
          },
        });
        await assertTabGroupAuthorized();
        recordAction("cdp_set_file_input_files", pairing.origin, `${result.file_count} file(s)`, "ok");
        port.postMessage(successResponse(request.request_id, result));
        return;
      }
      if (request.method === "cdp_ax_snapshot") {
        const result = await cdpEnhanced.captureAxSnapshot({
          tabId: pairing.tab_id,
          origin: pairing.origin,
          maxNodes: request.max_nodes,
          assertSessionActive: assertTabGroupAuthorized,
        });
        await assertTabGroupAuthorized();
        recordAction("cdp_ax_snapshot", pairing.origin, `${result.nodes.length} nodes`, "ok");
        port.postMessage(successResponse(request.request_id, result));
        return;
      }
      if (request.method === "unpair") {
        openTabs.clearClaims();
        pendingSessionRebindTabs.delete(pairing.tab_id);
        void cdpEnhanced.detachTab(pairing.tab_id).catch(() => {});
        const pairedTabId = pairing.tab_id;
        await pairings.clear();
        humanPaused = false;
        await setStatus("unpaired");
        recordAction("unpair", pairing.origin, "host requested unpair", "ok");
        void browser.tabs.sendMessage(pairedTabId, { type: "dcc_cua_session_unpaired" }).catch(() => {});
        port.postMessage(successResponse(request.request_id, { unpaired: true }));
        if (nativePort === port) nativePortReleased = true;
        return;
      }
      if (request.method === "reload_extension") {
        await pairings.clear();
        await setStatus("unpaired");
        let updateStatus: string | null = null;
        try {
          const checker = (
            browser.runtime as unknown as {
              requestUpdateCheck?: () => Promise<{ status?: string } | [string]>;
            }
          ).requestUpdateCheck;
          if (typeof checker === "function") {
            const checked = await checker();
            updateStatus = Array.isArray(checked)
              ? String(checked[0] ?? "")
              : typeof checked?.status === "string"
                ? checked.status
                : null;
          }
        } catch {
          // Unpacked or unsupported browsers reject requestUpdateCheck; reload still applies disk updates.
        }
        port.postMessage(
          successResponse(request.request_id, {
            reloading: true,
            update_check: updateStatus,
          }),
        );
        if (nativePort === port) {
          nativePortReleased = true;
          pendingReload = true;
        }
        return;
      }
      if (request.method === "click" || request.method === "type" || request.method === "set_input_files") {
        const [window, tab] = await Promise.all([browser.windows.get(pairing.window_id), browser.tabs.get(pairing.tab_id)]);
        if (!window.focused || !tab.active || tab.windowId !== pairing.window_id) {
          throw Object.assign(new Error("paired tab must be active in the focused browser window"), { code: "target_not_foreground" });
        }
      }
      if (nativePort !== port) throw new Error("pairing replaced before dispatch");
      const cmd = contentCommandFromNative(request);
      const clickToken = request.method === "click" ? taskTabs.beginClick(request, pairing.tab_id) : undefined;
      let result: unknown;
      let succeeded = false;
      try {
        result = await sendTabCommand(pairing.tab_id, cmd);
        succeeded = true;
      } finally {
        if (clickToken) taskTabs.endClick(clickToken, succeeded && !humanPaused);
      }
      if (request.method !== "upload_chunk") {
        const targetHint =
          request.method === "click" || request.method === "type" || request.method === "set_input_files"
            ? request.ref
            : request.method === "snapshot"
              ? `max ${request.max_nodes}`
              : "";
        recordAction(request.method, pairing.origin, targetHint, "ok");
      }
      port.postMessage(successResponse(request.request_id, result));
    } catch (error) {
      const code = errorCode(error, "invalid_request");
      if (isObject(message) && typeof message.method === "string" && message.method !== "ping") {
        recordAction(
          message.method,
          "",
          code,
          code === "paused_by_human" ? "paused" : "error",
        );
      }
      port.postMessage(
        errorResponse(
          requestId,
          code,
          error instanceof Error ? error.message : "native request failed",
        ),
      );
    } finally {
      // Navigation also revokes the tab, but the port stays open to report its outcome.
      if (nativePort === port && nativePortTabId === null) nativePortReleased = true;
      flushPendingReload();
    }
  }

  browser.action.onClicked.addListener((tab) => {
    pairingAttempts++;
    void pairTab(tab).catch(() => setStatus("pairing_failed")).finally(() => {
      pairingAttempts--;
      flushPendingReload();
    });
  });

  function invalidateNativePortForTab(tabId: number): void {
    if (nativePortTabId === tabId) {
      openTabs.clearClaims();
      const port = nativePort;
      nativePort = null;
      nativePortTabId = null;
      nativeHandshakeComplete = false;
      nativePortGeneration += 1;
      try {
        port?.disconnect();
      } catch {
        // Pairing cleanup must still run if the native port is already closed.
      }
    }
  }

  function clearTabPairing(tabId: number): void {
    pendingSessionRebindTabs.delete(tabId);
    void cdpEnhanced.detachTab(tabId).catch(() => {});
    invalidateNativePortForTab(tabId);
    void updatePairing(async () => {
      if (await pairings.clearIfTab(tabId)) {
        // A pairing may have been saved while this cleanup was queued.
        invalidateNativePortForTab(tabId);
        await setStatus("unpaired");
      }
    }).catch(() => {}).finally(flushPendingReload);
  }

  browser.tabs.onUpdated.addListener((tabId, changeInfo, tab) => {
    openTabs.onTabUpdated(tabId, changeInfo);
    taskTabs.onUpdated(tabId, changeInfo);
    if (changeInfo.status === "complete") {
      const pending = pendingSessionRebindTabs.get(tabId);
      if (pending && tabId === nativePortTabId) {
        void pairings
          .load()
          .then((activePairing) => {
            if (activePairing && activePairing.tab_id === tabId) {
              return ensureContentSessionRebound(activePairing);
            }
            return undefined;
          })
          .catch(() => {});
      }
      return;
    }
    if (changeInfo.status !== "loading") return;
    contentScripts.invalidate(tabId);
    const lease = cdpEnhanced.getLease();
    const candidateUrl = changeInfo.url ?? tab?.url;
    if (lease.enabled && candidateUrl && tabId === nativePortTabId) {
      void pairings
        .load()
        .then((activePairing) => {
          if (
            activePairing &&
            activePairing.tab_id === tabId &&
            shouldPreservePairingOnNavigation({
              pairing: activePairing,
              nextUrl: candidateUrl,
              lease: cdpEnhanced.getLease(),
            })
          ) {
            pendingSessionRebindTabs.set(tabId, {
              pairingNonce: activePairing.session_nonce,
              origin: activePairing.origin,
            });
            recordAction("enhanced_nav_preserved", activePairing.origin, candidateUrl, "ok");
            return;
          }
          clearTabPairing(tabId);
        })
        .catch(() => clearTabPairing(tabId));
      return;
    }
    clearTabPairing(tabId);
  });

  browser.tabs.onCreated.addListener((tab) => {
    if (humanPaused) taskTabs.invalidate(tab.id!);
    else taskTabs.onCreated(tab);
  });
  browser.tabs.onDetached.addListener((tabId) => taskTabs.invalidate(tabId));
  browser.tabs.onReplaced.addListener((addedTabId, removedTabId) => {
    taskTabs.invalidate(addedTabId);
    taskTabs.invalidate(removedTabId);
  });
  browser.tabs.onRemoved.addListener((tabId) => {
    taskTabs.invalidate(tabId);
    openTabs.invalidateTab(tabId);
    contentScripts.remove(tabId);
    clearTabPairing(tabId);
    void tabGroups.removeTabFromVirtualGroups(tabId).catch(() => {});
  });

  browser.storage.onChanged.addListener((changes, areaName) => {
    if (areaName !== "session") return;
    const change = changes[PAIRING_STORAGE_KEY];
    if (change !== undefined) {
      pairings.updateFromStorage(change.newValue);
    }
  });

  // Trusted UI & Human-in-the-Loop message bridge (Dynamic Island <-> Options Panel).
  const runtimeApi = browser.runtime as {
    id?: string;
    getURL?: (path: string) => string;
    onMessage?: {
      addListener?: (
        fn: (
          message: unknown,
          sender: { id?: string; url?: string; frameId?: number; tab?: { id?: number } },
          sendResponse: (value: unknown) => void,
        ) => boolean | void,
      ) => void;
    };
    openOptionsPage?: () => Promise<void> | void;
  };
  function isTrustedOptionsSender(sender: { id?: string; url?: string }): boolean {
    if (sender.id && runtimeApi.id && sender.id !== runtimeApi.id) return false;
    if (typeof sender.url !== "string" || typeof runtimeApi.getURL !== "function") {
      return false;
    }
    const optionsUrl = runtimeApi.getURL("options.html");
    return sender.url === optionsUrl || sender.url.startsWith(`${optionsUrl}?`) || sender.url.startsWith(`${optionsUrl}#`);
  }
  function isTrustedPairedTabSender(sender: {
    id?: string;
    frameId?: number;
    tab?: { id?: number };
  }): boolean {
    if (sender.id && runtimeApi.id && sender.id !== runtimeApi.id) return false;
    if (typeof sender.frameId === "number" && sender.frameId !== 0) return false;
    return typeof sender.tab?.id === "number" && sender.tab.id === nativePortTabId;
  }
  const runtimeOnMessage = runtimeApi.onMessage;
  if (typeof runtimeOnMessage?.addListener === "function") {
    runtimeOnMessage.addListener((message, sender, sendResponse) => {
      if (!isObject(message) || typeof message.type !== "string") return false;
      if (message.type === "dcc_cua_open_panel") {
        if (!isTrustedOptionsSender(sender) && !isTrustedPairedTabSender(sender)) {
          sendResponse({ ok: false });
          return false;
        }
        if (typeof runtimeApi.openOptionsPage === "function") {
          void Promise.resolve(runtimeApi.openOptionsPage()).catch(() => {});
        }
        sendResponse({ ok: true });
        return false;
      }
      if (message.type === "dcc_cua_user_unpair") {
        const isOptions = isTrustedOptionsSender(sender);
        const isPairedTab = !isOptions && isTrustedPairedTabSender(sender);
        if (!isOptions && !isPairedTab) {
          sendResponse({ ok: false });
          return false;
        }
        const targetTabId = isOptions ? nativePortTabId : sender.tab?.id;
        if (typeof targetTabId === "number" && targetTabId === nativePortTabId) {
          clearTabPairing(targetTabId);
          recordAction("unpair", "", "user disconnected", "ok");
          void browser.tabs.sendMessage(targetTabId, { type: "dcc_cua_session_unpaired" }).catch(() => {});
        }
        sendResponse({ ok: true });
        return false;
      }
      if (message.type === "dcc_cua_tab_human_activity") {
        if (!isTrustedPairedTabSender(sender)) {
          sendResponse({ ok: false });
          return false;
        }
        taskTabs.humanActivity();
        sendResponse({ ok: true });
        return false;
      }
      if (message.type === "dcc_cua_tab_pause_changed") {
        if (!isTrustedPairedTabSender(sender)) {
          sendResponse({ ok: false });
          return false;
        }
        humanPaused = Boolean(message.paused);
        void setStatus(currentStatus).catch(() => {});
        sendResponse({ ok: true, paused: humanPaused });
        return false;
      }
      if (message.type === "dcc_cua_set_paused") {
        if (!isTrustedOptionsSender(sender)) {
          sendResponse({ ok: false });
          return false;
        }
        humanPaused = Boolean(message.paused);
        void setStatus(currentStatus).catch(() => {});
        if (nativePortTabId !== null) {
          void browser.tabs
            .sendMessage(nativePortTabId, { type: "dcc_cua_set_paused", paused: humanPaused })
            .catch(() => {});
        }
        sendResponse({ ok: true, paused: humanPaused });
        return false;
      }
      if (message.type === "dcc_cua_update_prefs") {
        if (!isTrustedOptionsSender(sender)) {
          sendResponse({ ok: false });
          return false;
        }
        const prefs = message.prefs as ExtensionUxPreferences | undefined;
        const localStorage = (
          browser.storage as {
            local?: { set?: (val: Record<string, unknown>) => Promise<void> };
          }
        ).local;
        const save =
          prefs && typeof localStorage?.set === "function"
            ? Promise.resolve(localStorage.set({ [UX_PREFS_STORAGE_KEY]: prefs }))
            : Promise.resolve();
        void save
          .then(() => {
            if (nativePortTabId !== null && prefs) {
              return browser.tabs
                .sendMessage(nativePortTabId, { type: "dcc_cua_ux_prefs_update", prefs })
                .catch(() => {});
            }
          })
          .then(() => sendResponse({ ok: true }))
          .catch(() => sendResponse({ ok: false }));
        return true;
      }
      if (message.type === "dcc_cua_panel_state") {
        if (!isTrustedOptionsSender(sender)) {
          sendResponse({ ok: false });
          return false;
        }
        const localStorage = (
          browser.storage as {
            local?: { get?: (key: string) => Promise<Record<string, unknown>> };
          }
        ).local;
        void Promise.all([
          pairings.load(),
          typeof localStorage?.get === "function"
            ? localStorage.get(UX_PREFS_STORAGE_KEY).catch(() => ({}))
            : Promise.resolve({}),
        ])
          .then(([pairing, stored]) => {
            sendResponse({
              ok: true,
              status: currentStatus,
              paused: humanPaused,
              pairing: pairing
                ? { origin: pairing.origin, tab_id: pairing.tab_id }
                : null,
              prefs: (stored as Record<string, unknown>)[UX_PREFS_STORAGE_KEY] ?? null,
              enhancedLease: cdpEnhanced.getLease(),
              actionLog,
            });
          })
          .catch(() => sendResponse({ ok: false }));
        return true;
      }
      if (message.type === "dcc_cua_update_enhanced_mode") {
        if (!isTrustedOptionsSender(sender)) {
          sendResponse({ ok: false });
          return false;
        }
        void cdpEnhanced
          .setLease({
            enabled: Boolean(message.enabled),
            origins: Array.isArray(message.origins) ? (message.origins as string[]) : undefined,
          })
          .then(async (lease) => {
            await setStatus(currentStatus);
            sendResponse({ ok: true, lease });
          })
          .catch(() => sendResponse({ ok: false }));
        return true;
      }
      if (message.type === "dcc_cua_revoke_enhanced_mode") {
        if (!isTrustedOptionsSender(sender)) {
          sendResponse({ ok: false });
          return false;
        }
        void cdpEnhanced
          .revokeAll()
          .then(async (lease) => {
            await setStatus(currentStatus);
            sendResponse({ ok: true, lease });
          })
          .catch(() => sendResponse({ ok: false }));
        return true;
      }
      if (message.type === "dcc_cua_clear_action_log") {
        if (!isTrustedOptionsSender(sender)) {
          sendResponse({ ok: false });
          return false;
        }
        actionLog = [];
        sendResponse({ ok: true });
        return false;
      }
      return false;
    });
  }

  if (
    browser.runtime.onUpdateAvailable &&
    typeof browser.runtime.onUpdateAvailable.addListener === "function"
  ) {
    browser.runtime.onUpdateAvailable.addListener(() => {
      pendingReload = true;
      flushPendingReload(true);
    });
  }

  void updatePairing(async () => {
    await pairings.clear();
    await setStatus("unpaired");
  }).catch(() => setStatus("pairing_failed"));
});
