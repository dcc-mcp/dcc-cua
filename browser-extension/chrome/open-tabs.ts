import { isObject } from "./protocol.ts";
import type { TabOrigin, TabOwner } from "./task-tabs.ts";

export const CAPABILITY_AUTONOMOUS_TABS = "autonomous_tab_control_v1";
export const MAX_OPEN_TABS = 128;
export const MAX_TAB_TITLE_CHARS = 256;
export const MAX_TAB_URL_CHARS = 2048;

export type OpenTabSummary = {
  tab_id: number;
  window_id: number;
  title: string;
  url: string;
  active: boolean;
  group_id: number | null;
  opened_by: TabOrigin;
};

export type ClaimedTabSnapshot = {
  tab_id: number;
  window_id: number;
  title: string;
  url: string;
};

export type OpenTabsBrowserTabLike = {
  id?: number;
  windowId?: number;
  groupId?: number;
  index?: number;
  url?: string;
  title?: string;
  active?: boolean;
  pendingUrl?: string;
  openerTabId?: number;
  status?: string;
};

export type OpenTabsBrowserApi = {
  permissions?: {
    contains?: (query: { permissions: string[] }) => Promise<boolean>;
  };
  tabs?: {
    query?: (queryInfo: Record<string, unknown>) => Promise<OpenTabsBrowserTabLike[]>;
    get?: (tabId: number) => Promise<OpenTabsBrowserTabLike>;
    update?: (
      tabId: number,
      updateProperties: { active?: boolean },
    ) => Promise<OpenTabsBrowserTabLike | undefined>;
  };
};

export type OpenTabsController = {
  listOpenTabs(windowId: number, owner?: TabOwner): Promise<{
    window_id: number;
    tabs: OpenTabSummary[];
    truncated: boolean;
  }>;
  claimTab(input: {
    window_id: number;
    target_tab_id: number;
    title: string;
    url: string;
    pairing_nonce?: string;
    assertAuthorized?: () => Promise<void>;
  }): Promise<ClaimedTabSnapshot & { claimed: true; active: boolean; group_id: number | null }>;
  activateTab(input: {
    window_id: number;
    paired_tab_id: number;
    target_tab_id?: number;
    pairing_nonce?: string;
    assertAuthorized?: () => Promise<void>;
    isHumanPaused?: () => boolean;
  }): Promise<{
    activated: true;
    tab_id: number;
    window_id: number;
    title: string;
    url: string;
    active: boolean;
    group_id: number | null;
  }>;
  clearClaims(): void;
  invalidateTab(tabId: number): void;
  onTabUpdated(tabId: number, changeInfo: { url?: string; title?: string; status?: string }): void;
};

function truncateCodePoints(value: string, maximum: number): string {
  const codePoints = [...value];
  if (codePoints.length <= maximum) return value;
  return codePoints.slice(0, maximum).join("");
}

function normalizeGroupId(groupId: unknown): number | null {
  return Number.isSafeInteger(groupId) && (groupId as number) >= 0 ? (groupId as number) : null;
}

function tryNormalizeUrl(raw: string): string | null {
  try {
    return new URL(raw).href;
  } catch {
    return null;
  }
}

type ListedTabIdentity = {
  window_id: number;
  full_title: string;
  truncated_title: string;
  full_url: string;
  truncated_url: string;
};

type ClaimRecord = {
  snapshot: ClaimedTabSnapshot;
  full_title: string;
  full_url: string;
  pairing_nonce: string;
};

async function requireTabsPermission(api: OpenTabsBrowserApi): Promise<void> {
  if (typeof api.permissions?.contains !== "function") {
    throw Object.assign(
      new Error("optional tabs permission must be granted before listing or claiming tabs"),
      { code: "tabs_permission_required" },
    );
  }
  const granted = await api.permissions.contains({ permissions: ["tabs"] });
  if (granted !== true) {
    throw Object.assign(
      new Error("optional tabs permission is required; enable it in extension options"),
      { code: "tabs_permission_required" },
    );
  }
}

async function getTabOrThrow(
  api: OpenTabsBrowserApi,
  tabId: number,
): Promise<OpenTabsBrowserTabLike> {
  if (typeof api.tabs?.get !== "function") {
    throw Object.assign(new Error("browser tabs API is unavailable"), {
      code: "tab_not_found",
    });
  }
  try {
    const tab = await api.tabs.get(tabId);
    if (!tab || !Number.isSafeInteger(tab.id) || tab.id !== tabId) {
      throw Object.assign(new Error(`target tab ${tabId} no longer exists`), {
        code: "tab_not_found",
      });
    }
    return tab;
  } catch (error) {
    if (isObject(error) && typeof error.code === "string") throw error;
    throw Object.assign(new Error(`target tab ${tabId} no longer exists`), {
      code: "tab_not_found",
    });
  }
}

function toSummary(tab: OpenTabsBrowserTabLike, windowId: number): OpenTabSummary {
  return {
    tab_id: tab.id as number,
    window_id: windowId,
    title: truncateCodePoints(typeof tab.title === "string" ? tab.title : "", MAX_TAB_TITLE_CHARS),
    url: truncateCodePoints(typeof tab.url === "string" ? tab.url : "", MAX_TAB_URL_CHARS),
    active: Boolean(tab.active),
    group_id: normalizeGroupId(tab.groupId),
    opened_by: "user_or_unknown",
  };
}

export function createOpenTabsController(
  api: OpenTabsBrowserApi,
  openedBy?: (tab: OpenTabsBrowserTabLike, owner: TabOwner) => TabOrigin,
): OpenTabsController {
  const claimedTabs = new Map<number, ClaimRecord>();
  const listedTabIdentities = new Map<number, ListedTabIdentity>();

  function matchesObservedTitle(
    tabId: number,
    windowId: number,
    liveTitle: string,
    expectedTitle: string,
  ): boolean {
    if ([...liveTitle].length <= MAX_TAB_TITLE_CHARS) {
      return liveTitle === expectedTitle;
    }
    const listed = listedTabIdentities.get(tabId);
    return Boolean(
      listed &&
        listed.window_id === windowId &&
        listed.truncated_title === expectedTitle &&
        listed.full_title === liveTitle,
    );
  }

  function matchesObservedUrl(
    tabId: number,
    windowId: number,
    liveUrl: string,
    expectedUrl: string,
  ): boolean {
    if ([...liveUrl].length <= MAX_TAB_URL_CHARS) {
      return liveUrl === expectedUrl || tryNormalizeUrl(liveUrl) === expectedUrl;
    }
    const listed = listedTabIdentities.get(tabId);
    return Boolean(
      listed &&
        listed.window_id === windowId &&
        listed.truncated_url === expectedUrl &&
        listed.full_url === liveUrl,
    );
  }

  return {
    async listOpenTabs(windowId, owner) {
      await requireTabsPermission(api);
      if (typeof api.tabs?.query !== "function") {
        throw Object.assign(new Error("browser tabs query API is unavailable"), {
          code: "tab_query_failed",
        });
      }
      let queried: OpenTabsBrowserTabLike[];
      try {
        queried = await api.tabs.query({ windowId });
      } catch (error) {
        throw Object.assign(
          new Error(error instanceof Error ? `tab query failed: ${error.message}` : "tab query failed"),
          { code: "tab_query_failed" },
        );
      }
      const filtered = queried
        .filter(
          (tab) =>
            Number.isSafeInteger(tab.id) &&
            (tab.id as number) > 0 &&
            tab.windowId === windowId,
        )
        .sort((left, right) => {
          const leftIndex = Number.isSafeInteger(left.index) ? (left.index as number) : Number.MAX_SAFE_INTEGER;
          const rightIndex = Number.isSafeInteger(right.index) ? (right.index as number) : Number.MAX_SAFE_INTEGER;
          if (leftIndex !== rightIndex) return leftIndex - rightIndex;
          return (left.id as number) - (right.id as number);
        });
      const truncated = filtered.length > MAX_OPEN_TABS;
      const bounded = filtered.slice(0, MAX_OPEN_TABS);
      const summaries = bounded.map((tab) => {
        const fullTitle = typeof tab.title === "string" ? tab.title : "";
        const fullUrl = typeof tab.url === "string" ? tab.url : "";
        const summary = toSummary(tab, windowId);
        if (owner && openedBy) summary.opened_by = openedBy(tab, owner);
        listedTabIdentities.set(summary.tab_id, {
          window_id: windowId,
          full_title: fullTitle,
          truncated_title: summary.title,
          full_url: fullUrl,
          truncated_url: summary.url,
        });
        return summary;
      });
      return {
        window_id: windowId,
        tabs: summaries,
        truncated,
      };
    },

    async claimTab(input) {
      await requireTabsPermission(api);
      const tab = await getTabOrThrow(api, input.target_tab_id);
      if (tab.windowId !== input.window_id) {
        claimedTabs.delete(input.target_tab_id);
        throw Object.assign(new Error("target tab belongs to a different browser window"), {
          code: "tab_window_mismatch",
        });
      }
      const liveTitle = typeof tab.title === "string" ? tab.title : "";
      const liveUrl = typeof tab.url === "string" ? tab.url : "";
      if (
        !matchesObservedTitle(input.target_tab_id, input.window_id, liveTitle, input.title) ||
        !matchesObservedUrl(input.target_tab_id, input.window_id, liveUrl, input.url)
      ) {
        claimedTabs.delete(input.target_tab_id);
        throw Object.assign(
          new Error("target tab title or url no longer matches observed snapshot"),
          { code: "stale_observation" },
        );
      }
      await input.assertAuthorized?.();
      const snapshot: ClaimedTabSnapshot = {
        tab_id: input.target_tab_id,
        window_id: input.window_id,
        title: input.title,
        url: input.url,
      };
      claimedTabs.set(input.target_tab_id, {
        snapshot,
        full_title: liveTitle,
        full_url: liveUrl,
        pairing_nonce: input.pairing_nonce ?? "",
      });
      return {
        claimed: true,
        ...snapshot,
        active: Boolean(tab.active),
        group_id: normalizeGroupId(tab.groupId),
      };
    },

    async activateTab(input) {
      await requireTabsPermission(api);
      const targetTabId = input.target_tab_id ?? input.paired_tab_id;
      const isPaired = targetTabId === input.paired_tab_id;
      const claim = isPaired ? undefined : claimedTabs.get(targetTabId);
      const callerNonce = input.pairing_nonce ?? "";
      if (!isPaired && (!claim || claim.pairing_nonce !== callerNonce)) {
        throw Object.assign(new Error("target tab must be claimed via claim_tab before activation"), {
          code: "tab_not_claimed",
        });
      }
      const live = await getTabOrThrow(api, targetTabId);
      if (claim && claimedTabs.get(targetTabId) !== claim) {
        throw Object.assign(new Error("claimed tab changed before activation"), {
          code: "stale_observation",
        });
      }
      if (live.windowId !== input.window_id) {
        claimedTabs.delete(targetTabId);
        throw Object.assign(new Error("target tab belongs to a different browser window"), {
          code: "tab_window_mismatch",
        });
      }
      if (claim) {
        const liveTitle = typeof live.title === "string" ? live.title : "";
        const liveUrl = typeof live.url === "string" ? live.url : "";
        if (liveTitle !== claim.full_title || liveUrl !== claim.full_url) {
          claimedTabs.delete(targetTabId);
          throw Object.assign(
            new Error("claimed tab title or url changed before activation"),
            { code: "stale_observation" },
          );
        }
      }
      if (input.isHumanPaused?.()) {
        throw Object.assign(new Error("automation is paused by human"), {
          code: "paused_by_human",
        });
      }
      await input.assertAuthorized?.();
      if (input.isHumanPaused?.()) {
        throw Object.assign(new Error("automation is paused by human"), {
          code: "paused_by_human",
        });
      }
      if (claim && claimedTabs.get(targetTabId) !== claim) {
        throw Object.assign(new Error("claimed tab changed before activation"), {
          code: "stale_observation",
        });
      }
      if (typeof api.tabs?.update !== "function") {
        throw Object.assign(new Error("browser tabs update API is unavailable"), {
          code: "tab_activation_unverified",
        });
      }
      const updated = (await api.tabs.update(targetTabId, { active: true })) ??
        (await getTabOrThrow(api, targetTabId));
      if (updated.id !== targetTabId || updated.windowId !== input.window_id || updated.active !== true) {
        throw Object.assign(new Error("browser did not confirm tab activation"), {
          code: "tab_activation_unverified",
        });
      }
      if (claim) {
        const postTitle = typeof updated.title === "string" ? updated.title : (typeof live.title === "string" ? live.title : "");
        const postUrl = typeof updated.url === "string" ? updated.url : (typeof live.url === "string" ? live.url : "");
        if (
          claimedTabs.get(targetTabId) !== claim ||
          postTitle !== claim.full_title ||
          postUrl !== claim.full_url
        ) {
          claimedTabs.delete(targetTabId);
          throw Object.assign(new Error("claimed tab changed during activation"), {
            code: "stale_observation",
          });
        }
      }
      return {
        activated: true,
        tab_id: targetTabId,
        window_id: input.window_id,
        title: truncateCodePoints(
          typeof updated.title === "string" ? updated.title : (typeof live.title === "string" ? live.title : ""),
          MAX_TAB_TITLE_CHARS,
        ),
        url: truncateCodePoints(
          typeof updated.url === "string" ? updated.url : (typeof live.url === "string" ? live.url : ""),
          MAX_TAB_URL_CHARS,
        ),
        active: true,
        group_id: normalizeGroupId(updated.groupId ?? live.groupId),
      };
    },

    clearClaims() {
      claimedTabs.clear();
      listedTabIdentities.clear();
    },

    invalidateTab(tabId) {
      claimedTabs.delete(tabId);
      listedTabIdentities.delete(tabId);
    },

    onTabUpdated(tabId, changeInfo) {
      if (changeInfo.url !== undefined || changeInfo.title !== undefined || changeInfo.status === "loading") {
        claimedTabs.delete(tabId);
        listedTabIdentities.delete(tabId);
      }
    },
  };
}
