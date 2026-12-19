import assert from "node:assert/strict";
import test from "node:test";
import { createTaskTabs, MAX_TASK_TABS } from "../task-tabs.ts";
import { createOpenTabsController } from "../open-tabs.ts";
import { createTabGroupsController } from "../tab-groups.ts";
import { validateNativeRequest, PROTOCOL_SCHEMA } from "../protocol.ts";

const owner = { session_nonce: "session", task_scope: "task-a" };
const foreign = { ...owner, task_scope: "task-b" };
const tab = { id: 12, windowId: 7, url: "https://example.test/result", title: "Result" };
const authorized = async () => {};

function setup() {
  const tracker = createTaskTabs();
  const removed: number[] = [];
  const close = (id = tab.id, caller = owner, get = async () => ({ ...tab })) => tracker.close({
    owner: caller, tabId: id, get,
    remove: async (id) => { removed.push(id); }, assertAuthorized: authorized,
  });
  return { tracker, close, removed };
}

test("creation is scoped by task and session and listing exposes read-only provenance", async () => {
  const { tracker } = setup();
  tracker.recordCreated(tab, owner);
  const listing = createOpenTabsController({
    permissions: { contains: async () => true }, tabs: { query: async () => [tab] },
  }, tracker.openedBy);
  assert.equal((await listing.listOpenTabs(7, owner)).tabs[0]!.opened_by, "task");
  assert.equal((await listing.listOpenTabs(7, foreign)).tabs[0]!.opened_by, "user_or_unknown");
  assert.equal(tracker.openedBy(tab, { ...owner, session_nonce: "other" }), "user_or_unknown");
  assert.equal(tracker.openedBy({ ...tab, windowId: 8 }, owner), "user_or_unknown");
  assert.equal(createTaskTabs().openedBy(tab, owner), "user_or_unknown");
});

test("group creation records provenance at the creation boundary", async () => {
  const { tracker } = setup();
  const groups = createTabGroupsController({
    permissions: { contains: async () => false },
    storage: { local: { get: async () => ({}), set: async () => {} } },
    tabs: { query: async () => [], create: async () => tab },
  });
  const result = await groups.resolveTabInGroup({ group: "Workspace", url_hint: tab.url,
    create_if_missing: true, assertAuthorized: authorized,
    onCreated: (created) => tracker.recordCreated(created, owner) });
  assert.equal(result.created, true);
  assert.equal(tracker.openedBy(tab, owner), "task");
});

test("only children with the authorized opener during a successful click are tracked", () => {
  const { tracker } = setup();
  tracker.onCreated({ ...tab, openerTabId: 4 });
  assert.equal(tracker.openedBy(tab, owner), "user_or_unknown");
  const first = tracker.beginClick(owner, 4);
  tracker.onCreated({ ...tab, id: 13, openerTabId: 99 });
  tracker.onCreated({ ...tab, openerTabId: 4 });
  tracker.endClick(first, true);
  assert.equal(tracker.openedBy(tab, owner), "page_from_task_tab");
  assert.equal(tracker.openedBy({ ...tab, id: 13 }, owner), "user_or_unknown");
  tracker.onCreated({ ...tab, id: 14, openerTabId: 4 });
  assert.equal(tracker.openedBy({ ...tab, id: 14 }, owner), "user_or_unknown");
  const failed = tracker.beginClick(owner, 4);
  tracker.onCreated({ ...tab, id: 15, openerTabId: 4 });
  tracker.endClick(failed, false);
  assert.equal(tracker.openedBy({ ...tab, id: 15 }, owner), "user_or_unknown");
});

test("initial pending navigation may commit exactly once; subsequent navigation loses proof", async () => {
  const { tracker, close, removed } = setup();
  tracker.recordCreated({ ...tab, url: "about:blank", pendingUrl: tab.url, status: "loading" }, owner);
  assert.equal(tracker.openedBy({ ...tab, pendingUrl: tab.url }, owner), "user_or_unknown");
  tracker.onUpdated(tab.id, { status: "loading" });
  tracker.onUpdated(tab.id, { url: tab.url });
  tracker.onUpdated(tab.id, { status: "complete" });
  assert.equal(tracker.openedBy(tab, owner), "task");
  tracker.onUpdated(tab.id, { status: "loading" });
  assert.equal((await close()).reason, "tab_not_owned");
  assert.deepEqual(removed, []);
});

test("real user activity revokes ambiguous opener proof even during dispatch", () => {
  const { tracker } = setup();
  const click = tracker.beginClick(owner, 4);
  tracker.onCreated({ ...tab, openerTabId: 4 });
  tracker.humanActivity();
  tracker.onCreated({ ...tab, id: 13, openerTabId: 4 });
  tracker.endClick(click, true);
  assert.equal(tracker.openedBy(tab, owner), "user_or_unknown");
  assert.equal(tracker.openedBy({ ...tab, id: 13 }, owner), "user_or_unknown");
});

test("late click completion cannot settle a replacement pairing's attribution interval", () => {
  for (const succeeded of [true, false]) {
    const { tracker } = setup();
    const oldClick = tracker.beginClick(owner, 4);
    tracker.onCreated({ ...tab, openerTabId: 4 });
    tracker.clear();
    const replacement = { session_nonce: "replacement", task_scope: "task-c" };
    const currentClick = tracker.beginClick(replacement, 4);
    tracker.onCreated({ ...tab, openerTabId: 4 });
    tracker.endClick(oldClick, succeeded);
    assert.equal(tracker.openedBy(tab, replacement), "page_from_task_tab");
    tracker.onCreated({ ...tab, id: 13, openerTabId: 4 });
    assert.equal(tracker.openedBy({ ...tab, id: 13 }, replacement), "page_from_task_tab");
    tracker.endClick(currentClick, false);
    assert.equal(tracker.openedBy(tab, replacement), "user_or_unknown");
    assert.equal(tracker.openedBy({ ...tab, id: 13 }, replacement), "user_or_unknown");
  }
});

test("close checks pause and tabs permission before ownership or browser access", async () => {
  for (const code of ["paused_by_human", "tabs_permission_required"]) {
    for (const provenance of ["unknown", "foreign", "owned"]) {
      const { tracker } = setup();
      if (provenance !== "unknown") tracker.recordCreated(tab, provenance === "owned" ? owner : foreign);
      let accessed = false;
      await assert.rejects(tracker.close({
        owner, tabId: tab.id,
        get: async () => { accessed = true; return tab; },
        remove: async () => { accessed = true; },
        assertAuthorized: async () => { throw Object.assign(new Error(code), { code }); },
      }), { code });
      assert.equal(accessed, false);
    }
  }
});

test("missing browser tab revokes identity without throwing or removing a tab", async () => {
  const { tracker, removed } = setup();
  tracker.recordCreated(tab, owner);
  const receipt = await tracker.close({
    owner, tabId: tab.id, get: async () => undefined,
    remove: async (id) => { removed.push(id); }, assertAuthorized: authorized,
  });
  assert.equal(receipt.reason, "tab_identity_changed");
  assert.equal(tracker.openedBy(tab, owner), "user_or_unknown");
  assert.deepEqual(removed, []);
});

test("cleanup closes only the same task's created tab with a redacted receipt", async () => {
  const { tracker, close, removed } = setup();
  tracker.recordCreated(tab, owner);
  assert.deepEqual(await close(tab.id, foreign), { closed: 0, kept: 1, refused: 1, reason: "tab_not_owned" });
  const receipt = await close();
  assert.deepEqual(receipt, { closed: 1, kept: 0, refused: 0, reason: "closed" });
  assert.deepEqual(removed, [tab.id]);
  assert.equal(JSON.stringify(receipt).includes(tab.url), false);
  assert.equal((await close()).reason, "tab_not_owned");
});

test("user, claimed and paired tabs never acquire creation ownership", async () => {
  const { tracker, close, removed } = setup();
  const controller = createOpenTabsController({
    permissions: { contains: async () => true }, tabs: { get: async () => tab },
  }, tracker.openedBy);
  await controller.claimTab({ window_id: 7, target_tab_id: tab.id, title: tab.title, url: tab.url });
  assert.equal((await close()).reason, "tab_not_owned");
  assert.deepEqual(removed, []);
});

test("changed URL, pending navigation, moved window and reused ID fail closed", async () => {
  for (const changed of [{ ...tab, url: tab.url + "/changed" },
    { ...tab, pendingUrl: tab.url + "/next" }, { ...tab, windowId: 8 }, { ...tab, id: 99 }]) {
    const { tracker, close, removed } = setup();
    tracker.recordCreated(tab, owner);
    assert.equal((await close(tab.id, owner, async () => changed)).reason, "tab_identity_changed");
    assert.deepEqual(removed, []);
  }
});

test("removal, ID reuse, navigation during identity query and worker restart revoke proof", async () => {
  const { tracker, close, removed } = setup();
  tracker.recordCreated(tab, owner);
  tracker.invalidate(tab.id);
  assert.equal((await close()).reason, "tab_not_owned");
  tracker.recordCreated(tab, owner);
  tracker.onCreated(tab);
  assert.equal((await close()).reason, "tab_not_owned");
  tracker.recordCreated(tab, owner);
  const receipt = await close(tab.id, owner, async () => {
    tracker.invalidate(tab.id);
    tracker.recordCreated(tab, owner);
    return tab;
  });
  assert.equal(receipt.reason, "tab_identity_changed");
  tracker.recordCreated(tab, owner);
  tracker.clear();
  assert.equal((await close()).reason, "tab_not_owned");
  assert.deepEqual(removed, []);
});

test("bounded records evict proof and missing scope never records ownership", () => {
  const { tracker } = setup();
  tracker.recordCreated(tab, { session_nonce: "session" });
  assert.equal(tracker.openedBy(tab, owner), "user_or_unknown");
  for (let id = 1; id <= MAX_TASK_TABS + 1; id++) tracker.recordCreated({ ...tab, id }, owner);
  assert.equal(tracker.openedBy({ ...tab, id: 1 }, owner), "user_or_unknown");
});

test("authorization rejection and browser API failures never expose raw errors", async () => {
  const { tracker, removed } = setup();
  tracker.recordCreated(tab, owner);
  const input = { owner, tabId: tab.id, get: async () => tab,
    remove: async (id: number) => { removed.push(id); }, assertAuthorized: authorized };
  await assert.rejects(tracker.close({ ...input, assertAuthorized: async () => { throw new Error("revoked"); } }));
  assert.deepEqual(removed, []);
  const failed = await tracker.close({ ...input, remove: async () => { throw new Error("private browser details"); } });
  assert.equal(failed.reason, "tab_close_failed");
  assert.equal(JSON.stringify(failed).includes("private"), false);
});

test("close_tab requires explicit target and native owner scope and rejects ownership overrides", () => {
  const request = { schema: PROTOCOL_SCHEMA, request_id: "close", method: "close_tab", tab_id: 4, ...owner, target_tab_id: 12 };
  assert.equal(validateNativeRequest(request).method, "close_tab");
  for (const invalid of [{ ...request, task_scope: undefined }, { ...request, target_tab_id: 0 },
    { ...request, opened_by: "task" }, { ...request, target_tab_id: undefined }]) {
    assert.throws(() => validateNativeRequest(invalid));
  }
});
