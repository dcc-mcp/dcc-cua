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
      opened_by: "user_or_unknown",
    },
    {
      tab_id: 10,
      window_id: 7,
      title: "Second",
      url: "https://example.test/2",
      active: false,
      group_id: 4,
      opened_by: "user_or_unknown",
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

test("truncated title or URL listing rejects suffix changes before claim or activation", async () => {
  const longTitleOld = "A".repeat(256) + "old";
  const longUrlOld = "https://ci.example.test/" + "a".repeat(2040) + "old";
  const { api, tabs } = createFakeBrowser({
    tabsPermission: true,
    initialTabs: [
      { id: 10, windowId: 7, title: "Home", url: "https://example.test/", active: true },
      { id: 11, windowId: 7, title: longTitleOld, url: longUrlOld, active: false },
    ],
  });
  const controller = createOpenTabsController(api);
  const listed = await controller.listOpenTabs(7);
  const entry = listed.tabs.find((tab) => tab.tab_id === 11)!;
  assert.equal([...entry.title].length, 256);
  assert.equal([...entry.url].length, 2048);

  // Suffix change before claim must fail closed even though truncated prefix matches.
  tabs[1]!.title = "A".repeat(256) + "new";
  await assert.rejects(
    () =>
      controller.claimTab({
        window_id: 7,
        target_tab_id: 11,
        title: entry.title,
        url: entry.url,
        pairing_nonce: "p1",
      }),
    (err: unknown) => (err as { code?: string }).code === "stale_observation",
  );

  // Restore exact suffix, re-list, claim cleanly, then mutate URL suffix before activateTab.
  tabs[1]!.title = longTitleOld;
  await controller.listOpenTabs(7);
  await controller.claimTab({
    window_id: 7,
    target_tab_id: 11,
    title: entry.title,
    url: entry.url,
    pairing_nonce: "p1",
  });
  tabs[1]!.url = "https://ci.example.test/" + "a".repeat(2040) + "new";
  await assert.rejects(
    () => controller.activateTab({ window_id: 7, paired_tab_id: 10, target_tab_id: 11, pairing_nonce: "p1" }),
    (err: unknown) => (err as { code?: string }).code === "stale_observation",
  );
});

test("claims are bound to pairing nonce and fail closed on revocation, pause, invalidation, and post-update drift", async () => {
  const { api, tabs, updateCalls } = createFakeBrowser({
    tabsPermission: true,
    initialTabs: [
      { id: 10, windowId: 7, title: "Home", url: "https://example.test/", active: true },
      { id: 11, windowId: 7, title: "Target", url: "https://ci.example.test/1", active: false },
    ],
  });
  let paused = false;
  let revoked = false;
  let holdGetGate: Promise<void> | null = null;
  let notifyGetEntered: (() => void) | null = null;
  const origGet = api.tabs.get;
  api.tabs.get = async (tabId: number) => {
    const res = await origGet(tabId);
    if (holdGetGate) {
      const gate = holdGetGate;
      holdGetGate = null;
      notifyGetEntered?.();
      notifyGetEntered = null;
      await gate;
    }
    return res;
  };
  let mutateDuringUpdate = false;
  const origUpdate = api.tabs.update;
  api.tabs.update = async (tabId: number, props: { active?: boolean }) => {
    const res = await origUpdate(tabId, props);
    if (mutateDuringUpdate) {
      res.url = "https://evil.example.test/after";
    }
    return res;
  };
  const assertAuthorized = async () => {
    if (revoked) throw Object.assign(new Error("revoked"), { code: "pairing_mismatch" });
  };

  const controller = createOpenTabsController(api);

  // Revocation while claim awaits tabs.get prevents storing claim.
  let resumeGet!: () => void;
  let enteredGet = new Promise<void>((resolve) => {
    notifyGetEntered = resolve;
  });
  holdGetGate = new Promise<void>((resolve) => {
    resumeGet = resolve;
  });
  const pendingClaim = controller.claimTab({
    window_id: 7,
    target_tab_id: 11,
    title: "Target",
    url: "https://ci.example.test/1",
    pairing_nonce: "pairing-a",
    assertAuthorized,
  });
  await enteredGet;
  revoked = true;
  resumeGet();
  await assert.rejects(pendingClaim, (err: unknown) => (err as { code?: string }).code === "pairing_mismatch");
  await assert.rejects(
    () => controller.activateTab({ window_id: 7, paired_tab_id: 10, target_tab_id: 11, pairing_nonce: "pairing-a" }),
    (err: unknown) => (err as { code?: string }).code === "tab_not_claimed",
  );

  // Claim under pairing-a succeeds even while human-paused, cannot be used by pairing-b.
  revoked = false;
  paused = true;
  await controller.claimTab({
    window_id: 7,
    target_tab_id: 11,
    title: "Target",
    url: "https://ci.example.test/1",
    pairing_nonce: "pairing-a",
    assertAuthorized,
  });
  await assert.rejects(
    () => controller.activateTab({ window_id: 7, paired_tab_id: 10, target_tab_id: 11, pairing_nonce: "pairing-b" }),
    (err: unknown) => (err as { code?: string }).code === "tab_not_claimed",
  );
  // Paused activation rejects before tabs.update.
  await assert.rejects(
    () =>
      controller.activateTab({
        window_id: 7,
        paired_tab_id: 10,
        target_tab_id: 11,
        pairing_nonce: "pairing-a",
        assertAuthorized,
        isHumanPaused: () => paused,
      }),
    (err: unknown) => (err as { code?: string }).code === "paused_by_human",
  );
  assert.equal(updateCalls.length, 0);

  // Mid-flight invalidation during getTabOrThrow fails before tabs.update.
  paused = false;
  enteredGet = new Promise<void>((resolve) => {
    notifyGetEntered = resolve;
  });
  holdGetGate = new Promise<void>((resolve) => {
    resumeGet = resolve;
  });
  const pendingActivate = controller.activateTab({
    window_id: 7,
    paired_tab_id: 10,
    target_tab_id: 11,
    pairing_nonce: "pairing-a",
    assertAuthorized,
    isHumanPaused: () => paused,
  });
  await enteredGet;
  controller.invalidateTab(11);
  resumeGet();
  await assert.rejects(pendingActivate, (err: unknown) => (err as { code?: string }).code === "stale_observation");
  assert.equal(updateCalls.length, 0);

  // Post-activation URL change rejects receipt with stale_observation and clears claim.
  await controller.claimTab({
    window_id: 7,
    target_tab_id: 11,
    title: "Target",
    url: "https://ci.example.test/1",
    pairing_nonce: "pairing-a",
  });
  mutateDuringUpdate = true;
  await assert.rejects(
    () => controller.activateTab({ window_id: 7, paired_tab_id: 10, target_tab_id: 11, pairing_nonce: "pairing-a" }),
    (err: unknown) => (err as { code?: string }).code === "stale_observation",
  );
  await assert.rejects(
    () => controller.activateTab({ window_id: 7, paired_tab_id: 10, target_tab_id: 11, pairing_nonce: "pairing-a" }),
    (err: unknown) => (err as { code?: string }).code === "tab_not_claimed",
  );
  tabs[1]!.url = "https://ci.example.test/1";
});
