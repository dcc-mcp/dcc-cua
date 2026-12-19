import type { OpenTabsBrowserTabLike } from "./open-tabs.ts";

export type TabOrigin = "task" | "page_from_task_tab" | "user_or_unknown";
export type TabOwner = { session_nonce: string; task_scope?: string };
export const MAX_TASK_TABS = 128;
type Record = { owner: string; windowId: number; url: string; origin: TabOrigin; initial: boolean };
export type CloseTabReceipt = {
  closed: number; kept: number; refused: number;
  reason: "closed" | "tab_not_owned" | "tab_identity_changed" | "tab_close_failed";
};

// Deliberately memory-only: a worker restart loses proof, never user tabs.
export function createTaskTabs() {
  const records = new Map<number, Record>();
  let action: { owner: TabOwner; opener: number; children: number[] } | undefined;
  const ownerKey = (owner: TabOwner) => owner.task_scope
    ? JSON.stringify([owner.session_nonce, owner.task_scope]) : undefined;
  const matches = (record: Record, tab: OpenTabsBrowserTabLike) =>
    tab.windowId === record.windowId && tab.url === record.url && !tab.pendingUrl;

  function record(tab: OpenTabsBrowserTabLike, owner: TabOwner, origin: TabOrigin) {
    const key = ownerKey(owner);
    if (!key || !Number.isSafeInteger(tab.id) || (tab.id ?? 0) <= 0 ||
        !Number.isSafeInteger(tab.windowId) || !(tab.pendingUrl || tab.url)) return;
    // Refuse to overwrite an existing identity; never infer ownership by URL.
    if (records.has(tab.id!)) return;
    if (records.size >= MAX_TASK_TABS) records.delete(records.keys().next().value!);
    records.set(tab.id!, { owner: key, windowId: tab.windowId!, url: tab.pendingUrl || tab.url!,
      origin, initial: Boolean(tab.pendingUrl) || tab.status === "loading" });
  }

  return {
    recordCreated(tab: OpenTabsBrowserTabLike, owner: TabOwner) { record(tab, owner, "task"); },
    openedBy(tab: OpenTabsBrowserTabLike, owner: TabOwner): TabOrigin {
      const entry = records.get(tab.id!);
      return entry && entry.owner === ownerKey(owner) && matches(entry, tab)
        ? entry.origin : "user_or_unknown";
    },
    // Only an authorized dispatch may start an opener attribution interval.
    beginClick(owner: TabOwner, opener: number) {
      action = { owner, opener, children: [] };
      return action;
    },
    endClick(token: NonNullable<typeof action>, succeeded: boolean) {
      if (action !== token) return;
      if (!succeeded) for (const id of token.children) records.delete(id);
      action = undefined;
    },
    humanActivity() {
      // A real user gesture makes overlapping opener attribution ambiguous.
      action = undefined;
      for (const [id, entry] of records) {
        if (entry.origin === "page_from_task_tab") records.delete(id);
      }
    },
    onCreated(tab: OpenTabsBrowserTabLike) {
      // A creation notification also invalidates proof for any reused ID.
      records.delete(tab.id!);
      if (action && tab.openerTabId === action.opener) {
        record(tab, action.owner, "page_from_task_tab");
        if (action.children.length === MAX_TASK_TABS) action.children.shift();
        action.children.push(tab.id!);
      }
    },
    invalidate(tabId: number) { records.delete(tabId); },
    onUpdated(tabId: number, change: { url?: string; status?: string }) {
      const entry = records.get(tabId);
      if (!entry) return;
      if ((change.url !== undefined && change.url !== entry.url) ||
          (!entry.initial && (change.url !== undefined || change.status === "loading"))) {
        records.delete(tabId);
      } else if (change.status === "complete") entry.initial = false;
    },
    clear() { records.clear(); action = undefined; },
    async close(input: {
      owner: TabOwner; tabId: number;
      get: (id: number) => Promise<OpenTabsBrowserTabLike | undefined>;
      remove: (id: number) => Promise<void>;
      assertAuthorized: () => Promise<void>;
      isCurrent?: () => boolean;
    }): Promise<CloseTabReceipt> {
      const receipt = (reason: CloseTabReceipt["reason"]): CloseTabReceipt => ({
        closed: reason === "closed" ? 1 : 0,
        kept: reason === "closed" ? 0 : 1,
        refused: reason === "closed" ? 0 : 1, reason,
      });
      await input.assertAuthorized();
      const entry = records.get(input.tabId);
      if (!entry || entry.owner !== ownerKey(input.owner)) return receipt("tab_not_owned");
      let tab: OpenTabsBrowserTabLike | undefined;
      try { tab = await input.get(input.tabId); }
      catch { records.delete(input.tabId); return receipt("tab_identity_changed"); }
      if (!tab || records.get(input.tabId) !== entry || tab.id !== input.tabId ||
          input.isCurrent?.() === false || !matches(entry, tab)) {
        records.delete(input.tabId);
        return receipt("tab_identity_changed");
      }
      // No async work between identity validation and issuing the removal.
      try { await input.remove(input.tabId); }
      catch { records.delete(input.tabId); return receipt("tab_close_failed"); }
      records.delete(input.tabId);
      return receipt("closed");
    },
  };
}
