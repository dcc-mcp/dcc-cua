import { isObject } from "./protocol.ts";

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
  listOpenTabs(windowId: number): Promise<{
    window_id: number;
    tabs: OpenTabSummary[];
    truncated: boolean;
  }>;
  claimTab(input: {
    window_id: number;
    target_tab_id: number;
    title: string;
    url: string;
  }): Promise<ClaimedTabSnapshot & { claimed: true; active: boolean; group_id: number | null }>;
  activateTab(input: {
    window_id: number;
    paired_tab_id: number;
    target_tab_id?: number;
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

function titlesMatchSnapshot(liveTitle: string, expectedTitle: string): boolean {
  if (liveTitle === expectedTitle) return true;
  return (
    [...expectedTitle].length === MAX_TAB_TITLE_CHARS &&
    truncateCodePoints(liveTitle, MAX_TAB_TITLE_CHARS) === expectedTitle
  );
}

function urlsMatchSnapshot(liveUrl: string, expectedUrl: string): boolean {
  if (liveUrl === expectedUrl) return true;
  try {
    return truncateCodePoints(new URL(liveUrl).href, MAX_TAB_URL_CHARS) === expectedUrl;
  } catch {
    return false;
  }
}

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
  };
}

export function createOpenTabsController(api: OpenTabsBrowserApi): OpenTabsController {
  const claimedTabs = new Map<number, ClaimedTabSnapshot>();

  return {
    async listOpenTabs(windowId) {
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
      return {
        window_id: windowId,
        tabs: filtered.slice(0, MAX_OPEN_TABS).map((tab) => toSummary(tab, windowId)),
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
      if (!titlesMatchSnapshot(liveTitle, input.title) || !urlsMatchSnapshot(liveUrl, input.url)) {
        claimedTabs.delete(input.target_tab_id);
        throw Object.assign(
          new Error("target tab title or url no longer matches observed snapshot"),
          { code: "stale_observation" },
        );
      }
      const snapshot: ClaimedTabSnapshot = {
        tab_id: input.target_tab_id,
        window_id: input.window_id,
        title: input.title,
        url: input.url,
      };
      claimedTabs.set(input.target_tab_id, snapshot);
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
      if (!isPaired && !claim) {
        throw Object.assign(new Error("target tab must be claimed via claim_tab before activation"), {
          code: "tab_not_claimed",
        });
      }
      const live = await getTabOrThrow(api, targetTabId);
      if (live.windowId !== input.window_id) {
        claimedTabs.delete(targetTabId);
        throw Object.assign(new Error("target tab belongs to a different browser window"), {
          code: "tab_window_mismatch",
        });
      }
      if (claim) {
        const liveTitle = typeof live.title === "string" ? live.title : "";
        const liveUrl = typeof live.url === "string" ? live.url : "";
        if (!titlesMatchSnapshot(liveTitle, claim.title) || !urlsMatchSnapshot(liveUrl, claim.url)) {
          claimedTabs.delete(targetTabId);
          throw Object.assign(
            new Error("claimed tab title or url changed before activation"),
            { code: "stale_observation" },
          );
        }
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
    },

    invalidateTab(tabId) {
      claimedTabs.delete(tabId);
    },

    onTabUpdated(tabId, changeInfo) {
      if (changeInfo.url !== undefined || changeInfo.title !== undefined || changeInfo.status === "loading") {
        claimedTabs.delete(tabId);
      }
    },
  };
}
