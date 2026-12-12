import assert from "node:assert/strict";
import test from "node:test";

import { createOpenTabsController, type OpenTabsBrowserTabLike } from "../open-tabs.ts";

function createFakeBrowser(options: { tabsPermission: boolean; initialTabs: OpenTabsBrowserTabLike[] }) {
  const tabs = options.initialTabs.map((tab) => ({ ...tab }));
  const updateCalls: Array<{ tabId: number; props: { active?: boolean } }> = [];
  const api = {
    permissions: {
      async contains(query: { permissions: string[] }) {
        return query.permissions.includes("tabs") ? options.tabsPermission : false;
      },
    },
    tabs: {
      async query(queryInfo: Record<string, unknown>) {
        if (typeof queryInfo.windowId === "number") {
          return tabs.filter((tab) => tab.windowId === queryInfo.windowId).map((tab) => ({ ...tab }));
        }
        return tabs.map((tab) => ({ ...tab }));
      },
      async get(tabId: number) {
        const found = tabs.find((tab) => tab.id === tabId);
        if (!found) throw new Error("missing tab");
        return { ...found };
      },
      async update(tabId: number, props: { active?: boolean }) {
        updateCalls.push({ tabId, props });
        const found = tabs.find((tab) => tab.id === tabId);
        if (!found) throw new Error("missing tab");
        if (props.active) {
          for (const candidate of tabs) {
            if (candidate.windowId === found.windowId) {
              candidate.active = candidate.id === tabId;
            }
          }
        }
        return { ...found };
      },
    },
  };
  return { api, tabs, updateCalls };
}

test("list_open_tabs, claim_tab, and activate_tab fail closed without optional tabs permission", async () => {
  const { api } = createFakeBrowser({
    tabsPermission: false,
    initialTabs: [{ id: 10, windowId: 7, title: "Docs", url: "https://example.test/docs", active: true }],
  });
  const controller = createOpenTabsController(api);

  await assert.rejects(
    () => controller.listOpenTabs(7),
    (err: unknown) => (err as { code?: string }).code === "tabs_permission_required",
  );
  await assert.rejects(
    () =>
      controller.claimTab({
        window_id: 7,
        target_tab_id: 10,
        title: "Docs",
        url: "https://example.test/docs",
      }),
    (err: unknown) => (err as { code?: string }).code === "tabs_permission_required",
  );
  await assert.rejects(
    () => controller.activateTab({ window_id: 7, paired_tab_id: 10 }),
    (err: unknown) => (err as { code?: string }).code === "tabs_permission_required",
  );
});

test("list_open_tabs returns bounded window-scoped metadata and normalizes group_id", async () => {
  const { api } = createFakeBrowser({
    tabsPermission: true,
    initialTabs: [
      { id: 10, windowId: 7, index: 1, title: "Second", url: "https://example.test/2", active: false, groupId: 4 },
      { id: 9, windowId: 7, index: 0, title: "First", url: "https://example.test/1", active: true, groupId: -1 },
      { id: 99, windowId: 8, index: 0, title: "Other Window", url: "https://other.test/", active: true },
    ],
  });
  const controller = createOpenTabsController(api);
  const result = await controller.listOpenTabs(7);

  assert.equal(result.window_id, 7);
  assert.equal(result.truncated, false);
  assert.deepEqual(result.tabs, [
    {
      tab_id: 9,
      window_id: 7,
      title: "First",
      url: "https://example.test/1",
      active: true,
      group_id: null,
    },
    {
      tab_id: 10,
      window_id: 7,
      title: "Second",
      url: "https://example.test/2",
      active: false,
      group_id: 4,
    },
  ]);
});

test("claim_tab fails closed on title or URL mismatch and invalidates stale claims before activate_tab", async () => {
  const { api, tabs, updateCalls } = createFakeBrowser({
    tabsPermission: true,
    initialTabs: [
      { id: 10, windowId: 7, title: "Home", url: "https://example.test/", active: true, groupId: -1 },
      { id: 11, windowId: 7, title: "Build Log", url: "https://ci.example.test/jobs/5", active: false, groupId: 2 },
    ],
  });
  const controller = createOpenTabsController(api);

  // Unclaimed non-paired tab cannot be activated directly.
  await assert.rejects(
    () => controller.activateTab({ window_id: 7, paired_tab_id: 10, target_tab_id: 11 }),
    (err: unknown) => (err as { code?: string }).code === "tab_not_claimed",
  );

  // Stale title or URL snapshot fails closed.
  await assert.rejects(
    () =>
      controller.claimTab({
        window_id: 7,
        target_tab_id: 11,
        title: "Wrong Title",
        url: "https://ci.example.test/jobs/5",
      }),
    (err: unknown) => (err as { code?: string }).code === "stale_observation",
  );
  await assert.rejects(
    () =>
      controller.claimTab({
        window_id: 7,
        target_tab_id: 11,
        title: "Build Log",
        url: "https://ci.example.test/jobs/999",
      }),
    (err: unknown) => (err as { code?: string }).code === "stale_observation",
  );

  // Exact match claims cleanly and activates via tabs.update(id, { active: true }).
  const claimed = await controller.claimTab({
    window_id: 7,
    target_tab_id: 11,
    title: "Build Log",
    url: "https://ci.example.test/jobs/5",
  });
  assert.equal(claimed.claimed, true);
  assert.equal(claimed.tab_id, 11);

  const activated = await controller.activateTab({ window_id: 7, paired_tab_id: 10, target_tab_id: 11 });
  assert.equal(activated.activated, true);
  assert.equal(activated.active, true);
  assert.equal(activated.tab_id, 11);
  assert.deepEqual(updateCalls, [{ tabId: 11, props: { active: true } }]);

  // If the tab navigates afterward, activation fails closed and forgets the stale claim.
  tabs[1]!.url = "https://evil.example.test/redirect";
  await assert.rejects(
    () => controller.activateTab({ window_id: 7, paired_tab_id: 10, target_tab_id: 11 }),
    (err: unknown) => (err as { code?: string }).code === "stale_observation",
  );
});
