import { isObject, type Pairing } from "./protocol.ts";
import {
  computeAxTreeDiff,
  normalizeStrictBoolean,
  type StructuralTreeDiff,
} from "./snapshot-diff.ts";

export const ENHANCED_MODE_STORAGE_KEY = "dcc_cua_enhanced_mode_v1";
export const CAPABILITY_CDP_ENHANCED = "cdp_enhanced_opt_in_v1";
export const MAX_CDP_AX_NODES = 512;
export const MAX_CDP_UPLOAD_FILES = 32;

export type EnhancedOriginLease = {
  enabled: boolean;
  origins: string[];
  updatedAt: number;
};

export const DEFAULT_ENHANCED_LEASE: EnhancedOriginLease = {
  enabled: false,
  origins: [],
  updatedAt: 0,
};

export type PrunedAxNode = {
  node_id: string;
  role: string;
  name: string;
  value: string | null;
  backend_dom_node_id: number | null;
  focused: boolean;
  disabled: boolean;
};

export type CdpBrowserApi = {
  permissions?: {
    contains?: (query: { permissions?: string[]; origins?: string[] }) => Promise<boolean>;
    remove?: (query: { permissions?: string[]; origins?: string[] }) => Promise<boolean>;
  };
  debugger?: {
    attach?: (target: { tabId: number }, requiredVersion: string) => Promise<void>;
    detach?: (target: { tabId: number }) => Promise<void>;
    sendCommand?: (
      target: { tabId: number },
      method: string,
      commandParams?: Record<string, unknown>,
    ) => Promise<unknown>;
    onDetach?: {
      addListener?: (cb: (source: { tabId?: number }, reason: string) => void) => void;
    };
  };
  storage?: {
    local?: {
      get?: (key: string) => Promise<Record<string, unknown>>;
      set?: (items: Record<string, unknown>) => Promise<void>;
    };
  };
};

export type CdpEnhancedController = {
  getLease(): EnhancedOriginLease;
  loadLease(): Promise<EnhancedOriginLease>;
  setLease(next: Partial<EnhancedOriginLease>): Promise<EnhancedOriginLease>;
  revokeAll(): Promise<EnhancedOriginLease>;
  hasActiveCdpForOrigin(origin: string): Promise<boolean>;
  detachTab(tabId: number): Promise<void>;
  setFocusEmulation(input: {
    tabId: number;
    origin: string;
    enabled: boolean;
    assertSessionActive?: () => Promise<void>;
  }): Promise<{ tab_id: number; focus_emulated: boolean }>;
  setFileInputFiles(input: {
    tabId: number;
    origin: string;
    files: string[];
    backendNodeId: number;
    interceptChooser?: boolean;
    assertSessionActive?: () => Promise<void>;
    beforeEffect?: () => void | Promise<void>;
  }): Promise<{ tab_id: number; attached: boolean; file_count: number; intercepted_chooser: boolean }>;
  captureAxSnapshot(input: {
    tabId: number;
    origin: string;
    maxNodes?: number;
    assertSessionActive?: () => Promise<void>;
  }): Promise<{
    source: "cdp_ax_tree";
    tab_id: number;
    origin: string;
    nodes: PrunedAxNode[];
    total_seen: number;
    truncated: boolean;
    diff?: StructuralTreeDiff;
  }>;
};

export function normalizeHttpOrigin(raw: unknown): string | null {
  if (typeof raw !== "string") return null;
  const trimmed = raw.trim();
  if (!trimmed || trimmed.length > 2048) return null;
  try {
    const parsed = new URL(trimmed);
    if (parsed.protocol !== "https:" && parsed.protocol !== "http:") return null;
    if (parsed.username || parsed.password) return null;
    return parsed.origin;
  } catch {
    return null;
  }
}

export function normalizeEnhancedLease(raw: unknown): EnhancedOriginLease {
  if (!isObject(raw)) return { ...DEFAULT_ENHANCED_LEASE };
  const originsSet = new Set<string>();
  if (Array.isArray(raw.origins)) {
    for (const candidate of raw.origins) {
      const origin = normalizeHttpOrigin(candidate);
      if (origin) originsSet.add(origin);
      if (originsSet.size >= 32) break;
    }
  }
  const updatedAt =
    typeof raw.updatedAt === "number" && Number.isFinite(raw.updatedAt) ? raw.updatedAt : 0;
  return {
    enabled: Boolean(raw.enabled),
    origins: Array.from(originsSet),
    updatedAt,
  };
}

export function shouldPreservePairingOnNavigation(input: {
  pairing: Pairing;
  nextUrl: string | undefined;
  lease: EnhancedOriginLease;
}): boolean {
  if (!input.lease.enabled || !input.nextUrl) return false;
  if (!input.lease.origins.includes(input.pairing.origin)) return false;
  const nextOrigin = normalizeHttpOrigin(input.nextUrl);
  return nextOrigin !== null && nextOrigin === input.pairing.origin;
}

export function pruneAccessibilityTree(
  rawNodes: unknown[],
  maxNodes = MAX_CDP_AX_NODES,
): { nodes: PrunedAxNode[]; total_seen: number; truncated: boolean } {
  const cap = Math.max(1, Math.min(MAX_CDP_AX_NODES, Math.trunc(maxNodes)));
  const nodes: PrunedAxNode[] = [];
  let truncated = false;
  let totalSeen = 0;

  for (const item of rawNodes) {
    if (!isObject(item)) continue;
    totalSeen += 1;
    if (item.ignored === true) continue;
    const role = isObject(item.role) && typeof item.role.value === "string" ? item.role.value : "";
    const name = isObject(item.name) && typeof item.name.value === "string" ? item.name.value : "";
    const value =
      isObject(item.value) && typeof item.value.value === "string" ? item.value.value : null;
    if (!role || (role === "InlineTextBox" && !name) || (role === "StaticText" && !name)) {
      continue;
    }
    if (nodes.length >= cap) {
      truncated = true;
      break;
    }
    const props = Array.isArray(item.properties) ? item.properties : [];
    let focused = false;
    let disabled = false;
    let isProtected = false;
    for (const prop of props) {
      if (!isObject(prop) || !isObject(prop.value)) continue;
      if (prop.name === "focused") focused = normalizeStrictBoolean(prop.value.value);
      if (prop.name === "disabled") disabled = normalizeStrictBoolean(prop.value.value);
      if (prop.name === "protected") isProtected = normalizeStrictBoolean(prop.value.value);
    }
    const backendDomNodeId =
      typeof item.backendDOMNodeId === "number" && Number.isSafeInteger(item.backendDOMNodeId)
        ? item.backendDOMNodeId
        : null;
    nodes.push({
      node_id: typeof item.nodeId === "string" ? item.nodeId.slice(0, 128) : String(totalSeen),
      role: role.slice(0, 64),
      name: name.slice(0, 256),
      value: isProtected ? null : value !== null ? value.slice(0, 256) : null,
      backend_dom_node_id: backendDomNodeId,
      focused,
      disabled,
    });
  }

  return { nodes, total_seen: totalSeen, truncated };
}

export function createCdpEnhancedController(api: CdpBrowserApi): CdpEnhancedController {
  let lease: EnhancedOriginLease = { ...DEFAULT_ENHANCED_LEASE };
  const attachedTabs = new Set<number>();
  const lastAxSnapshots = new Map<number, { origin: string; nodes: PrunedAxNode[] }>();

  if (typeof api.debugger?.onDetach?.addListener === "function") {
    api.debugger.onDetach.addListener((source) => {
      if (typeof source.tabId === "number") {
        attachedTabs.delete(source.tabId);
        lastAxSnapshots.delete(source.tabId);
      }
    });
  }

  async function saveLease(next: EnhancedOriginLease): Promise<EnhancedOriginLease> {
    lease = next;
    if (typeof api.storage?.local?.set === "function") {
      await api.storage.local.set({ [ENHANCED_MODE_STORAGE_KEY]: lease });
    }
    return lease;
  }

  async function hasDebuggerPermission(origin: string): Promise<boolean> {
    if (typeof api.permissions?.contains !== "function" || typeof api.debugger?.attach !== "function") {
      return false;
    }
    try {
      return (
        (await api.permissions.contains({
          permissions: ["debugger"],
          origins: [`${origin}/*`],
        })) === true
      );
    } catch {
      return false;
    }
  }

  async function requireOptedIn(origin: string): Promise<void> {
    if (!lease.enabled || !lease.origins.includes(origin)) {
      throw Object.assign(
        new Error("enhanced same-origin lease is not enabled for this origin"),
        { code: "enhanced_mode_not_enabled" },
      );
    }
    if (typeof api.permissions?.contains !== "function" || typeof api.debugger?.attach !== "function") {
      throw Object.assign(
        new Error("CDP enhanced mode requires the CDP-capable extension build and origin site permission"),
        { code: "cdp_permission_required" },
      );
    }
    const granted = await api.permissions.contains({
      permissions: ["debugger"],
      origins: [`${origin}/*`],
    });
    if (granted !== true) {
      throw Object.assign(
        new Error("CDP debugger permission for this origin is required; enable it in the CDP-capable extension build options"),
        { code: "cdp_permission_required" },
      );
    }
  }

  async function ensureAttached(
    tabId: number,
    origin: string,
    assertSessionActive?: () => Promise<void>,
  ): Promise<void> {
    await requireOptedIn(origin);
    await assertSessionActive?.();
    if (attachedTabs.has(tabId)) return;
    await api.debugger!.attach!({ tabId }, "1.3");
    try {
      await requireOptedIn(origin);
      await assertSessionActive?.();
    } catch (error) {
      if (typeof api.debugger?.detach === "function") {
        await api.debugger.detach({ tabId }).catch(() => {});
      }
      throw error;
    }
    attachedTabs.add(tabId);
  }

  async function sendCdp<T = Record<string, unknown>>(
    tabId: number,
    method: string,
    params?: Record<string, unknown>,
  ): Promise<T> {
    if (typeof api.debugger?.sendCommand !== "function") {
      throw Object.assign(new Error("CDP debugger sendCommand unavailable"), {
        code: "cdp_permission_required",
      });
    }
    return (await api.debugger.sendCommand({ tabId }, method, params)) as T;
  }

  async function detachTab(tabId: number): Promise<void> {
    lastAxSnapshots.delete(tabId);
    if (!attachedTabs.has(tabId)) return;
    attachedTabs.delete(tabId);
    if (typeof api.debugger?.detach === "function") {
      await api.debugger.detach({ tabId }).catch(() => {});
    }
  }

  return {
    getLease() {
      return lease;
    },

    async loadLease() {
      if (typeof api.storage?.local?.get !== "function") return lease;
      try {
        const stored = await api.storage.local.get(ENHANCED_MODE_STORAGE_KEY);
        lease = normalizeEnhancedLease(stored?.[ENHANCED_MODE_STORAGE_KEY]);
      } catch {
        lease = { ...DEFAULT_ENHANCED_LEASE };
      }
      return lease;
    },

    async setLease(next) {
      const normalized = normalizeEnhancedLease({
        enabled: next.enabled ?? lease.enabled,
        origins: next.origins ?? lease.origins,
        updatedAt: Date.now(),
      });
      if (!normalized.enabled) {
        for (const tabId of Array.from(attachedTabs)) {
          await detachTab(tabId);
        }
      }
      return await saveLease(normalized);
    },

    async revokeAll() {
      for (const tabId of Array.from(attachedTabs)) {
        await detachTab(tabId);
      }
      return await saveLease({ ...DEFAULT_ENHANCED_LEASE, updatedAt: Date.now() });
    },

    async hasActiveCdpForOrigin(origin: string) {
      if (!lease.enabled || !lease.origins.includes(origin)) {
        return false;
      }
      return await hasDebuggerPermission(origin);
    },

    detachTab,

    async setFocusEmulation(input) {
      await ensureAttached(input.tabId, input.origin, input.assertSessionActive);
      await input.assertSessionActive?.();
      await sendCdp(input.tabId, "Emulation.setFocusEmulationEnabled", {
        enabled: input.enabled,
      });
      return { tab_id: input.tabId, focus_emulated: input.enabled };
    },

    async setFileInputFiles(input) {
      if (!Array.isArray(input.files) || input.files.length === 0 || input.files.length > MAX_CDP_UPLOAD_FILES) {
        throw Object.assign(new Error("files must contain between 1 and 32 paths"), {
          code: "invalid_request",
        });
      }
      if (
        typeof input.backendNodeId !== "number" ||
        !Number.isSafeInteger(input.backendNodeId) ||
        input.backendNodeId <= 0
      ) {
        throw Object.assign(new Error("backend_node_id is required for cdp_set_file_input_files"), {
          code: "invalid_request",
        });
      }
      await ensureAttached(input.tabId, input.origin, input.assertSessionActive);
      const interceptChooser = input.interceptChooser === true;
      let chooserInterceptEnabled = false;
      try {
        if (interceptChooser) {
          await sendCdp(input.tabId, "Page.enable");
          await sendCdp(input.tabId, "Page.setInterceptFileChooserDialog", { enabled: true });
          chooserInterceptEnabled = true;
        }
        await sendCdp(input.tabId, "DOM.enable");
        await input.assertSessionActive?.();
        await input.beforeEffect?.();
        await sendCdp(input.tabId, "DOM.setFileInputFiles", {
          files: input.files,
          backendNodeId: input.backendNodeId,
        });
      } finally {
        if (chooserInterceptEnabled) {
          await sendCdp(input.tabId, "Page.setInterceptFileChooserDialog", { enabled: false }).catch(
            () => {},
          );
        }
      }
      return {
        tab_id: input.tabId,
        attached: true,
        file_count: input.files.length,
        intercepted_chooser: interceptChooser,
      };
    },

    async captureAxSnapshot(input) {
      await ensureAttached(input.tabId, input.origin, input.assertSessionActive);
      await input.assertSessionActive?.();
      await sendCdp(input.tabId, "Accessibility.enable");
      const raw = await sendCdp<{ nodes?: unknown[] }>(input.tabId, "Accessibility.getFullAXTree", {
        depth: 16,
      });
      const pruned = pruneAccessibilityTree(
        Array.isArray(raw?.nodes) ? raw.nodes : [],
        input.maxNodes ?? MAX_CDP_AX_NODES,
      );
      const previous = lastAxSnapshots.get(input.tabId);
      const diff =
        previous && previous.origin === input.origin
          ? computeAxTreeDiff(previous.nodes, pruned.nodes)
          : undefined;
      lastAxSnapshots.set(input.tabId, { origin: input.origin, nodes: pruned.nodes });
      return {
        source: "cdp_ax_tree",
        tab_id: input.tabId,
        origin: input.origin,
        ...pruned,
        ...(diff ? { diff } : {}),
      };
    },
  };
}
