import assert from "node:assert/strict";
import test from "node:test";

import {
  PROTOCOL_SCHEMA,
  buildHello,
  validateNativeRequest,
} from "../protocol.ts";
import {
  VIRTUAL_TAB_GROUPS_STORAGE_KEY,
  createTabGroupsController,
  normalizeGroupKey,
  urlMatchesOriginPattern,
  validateHttpUrlHint,
  validateOriginPattern,
  type BrowserTabLike,
  type NativeTabGroupLike,
  type TabGroupColor,
  type TabGroupsBrowserApi,
  type VirtualTabGroupRecord,
} from "../tab-groups.ts";

function createMockStorage() {
  const data: Record<string, unknown> = {};
  return {
    data,
    local: {
      async get(key: string): Promise<Record<string, unknown>> {
        return { [key]: data[key] };
      },
      async set(items: Record<string, unknown>): Promise<void> {
        Object.assign(data, items);
      },
    },
  };
}

function createNativeHarness(options?: {
  permissionGranted?: boolean;
  permissionThrows?: boolean;
  initialTabs?: BrowserTabLike[];
  initialGroups?: NativeTabGroupLike[];
}) {
  let clock = 1_765_000_000_000;
  let nextGroupId = 100;
  let nextTabId = 500;
  const storage = createMockStorage();
  const tabs: BrowserTabLike[] = (options?.initialTabs ?? []).map((t) => ({ ...t }));
  const groups: NativeTabGroupLike[] = (options?.initialGroups ?? []).map((g) => ({ ...g }));

  const api: TabGroupsBrowserApi = {
    now: () => {
      clock += 10;
      return clock;
    },
    storage: { local: storage.local },
    permissions: {
      async contains() {
        if (options?.permissionThrows) throw new Error("permissions unavailable");
        return options?.permissionGranted ?? true;
      },
    },
    tabGroups: {
      async query() {
        return groups.map((g) => ({ ...g }));
      },
      async update(groupId, props) {
        const target = groups.find((g) => g.id === groupId);
        if (!target) throw new Error(`missing group ${groupId}`);
        if (props.title !== undefined) target.title = props.title;
        if (props.color !== undefined) target.color = props.color;
        if (props.collapsed !== undefined) target.collapsed = props.collapsed;
        return { ...target };
      },
    },
    tabs: {
      async query() {
        return tabs.map((t) => ({ ...t }));
      },
      async get(tabId) {
        const found = tabs.find((t) => t.id === tabId);
        if (!found) throw new Error(`missing tab ${tabId}`);
        return { ...found };
      },
      async group({ tabIds, groupId }) {
        const ids = Array.isArray(tabIds) ? tabIds : [tabIds];
        let resolvedGroupId = groupId;
        if (resolvedGroupId === undefined) {
          resolvedGroupId = nextGroupId++;
          const firstTab = tabs.find((t) => t.id === ids[0]);
          groups.push({
            id: resolvedGroupId,
            title: "",
            color: "grey",
            collapsed: false,
            windowId: firstTab?.windowId ?? 1,
          });
        }
        for (const id of ids) {
          const tab = tabs.find((t) => t.id === id);
          if (tab) tab.groupId = resolvedGroupId;
        }
        return resolvedGroupId;
      },
      async create({ url, active }) {
        const tab: BrowserTabLike = {
          id: nextTabId++,
          windowId: 1,
          groupId: -1,
          url,
          title: `Tab for ${url}`,
          active: active ?? false,
        };
        tabs.push(tab);
        return { ...tab };
      },
    },
  };

  return {
    api,
    tabs,
    groups,
    storage,
    controller: createTabGroupsController(api),
  };
}

test("normalizeGroupKey produces deterministic bounded slugs and rejects invalid names", () => {
  assert.equal(normalizeGroupKey("Orange CI"), "orange-ci");
  assert.equal(normalizeGroupKey("  LB-549  Markdown  "), "lb-549-markdown");
  assert.equal(normalizeGroupKey("PyPI Release"), "pypi-release");
  assert.throws(() => normalizeGroupKey("   "));
  assert.throws(() => normalizeGroupKey("bad\u0000name"));
  assert.throws(() => normalizeGroupKey("x".repeat(129)));
});

test("validateHttpUrlHint accepts http(s) URLs and rejects unsafe schemes or credentials", () => {
  assert.equal(validateHttpUrlHint("https://ci.example.test/runs"), "https://ci.example.test/runs");
  assert.equal(validateHttpUrlHint("http://localhost:8080/status"), "http://localhost:8080/status");
  assert.throws(() => validateHttpUrlHint("file:///etc/passwd"));
  assert.throws(() => validateHttpUrlHint("javascript:alert(1)"));
  assert.throws(() => validateHttpUrlHint("https://user:pass@ci.example.test/runs"));
});

test("native track uses tabGroups API when optional permission is granted", async () => {
  const harness = createNativeHarness({
    permissionGranted: true,
    initialTabs: [
      { id: 10, windowId: 1, groupId: -1, url: "https://ci.example.test/build/1", title: "Orange CI Build #1", active: true },
      { id: 11, windowId: 1, groupId: -1, url: "https://pypi.org/project/dcc-cua/", title: "PyPI dcc-cua", active: false },
    ],
  });

  assert.equal(await harness.controller.detectTrack(), "native");

  const assigned = await harness.controller.assignTabToGroup({
    tab_id: 10,
    group: "Orange CI",
    color: "orange",
    is_paired: true,
  });
  assert.equal(assigned.track, "native");
  assert.equal(assigned.group.group_key, "orange-ci");
  assert.equal(assigned.group.title, "Orange CI");
  assert.equal(assigned.group.color, "orange");
  assert.ok(assigned.group.native_group_id !== null);
  assert.deepEqual(assigned.group.tab_ids, [10]);
  assert.deepEqual(assigned.group.paired_tab_ids, [10]);

  const listed = await harness.controller.listGroups();
  assert.equal(listed.track, "native");
  assert.equal(listed.groups.length, 1);
  assert.equal(listed.groups[0]!.title, "Orange CI");
  assert.deepEqual(listed.groups[0]!.origin_patterns, ["https://ci.example.test"]);

  // Assigning a second tab to the same group reuses the existing native group.
  const second = await harness.controller.assignTabToGroup({
    tab_id: 11,
    group: "Orange CI",
    is_paired: false,
  });
  assert.equal(second.group.native_group_id, assigned.group.native_group_id);
  assert.deepEqual(second.group.tab_ids, [10, 11]);
  assert.deepEqual(second.group.paired_tab_ids, [10]);
});

test("virtual fallback track activates when tabGroups permission is denied or API is absent", async () => {
  const denied = createNativeHarness({
    permissionGranted: false,
    initialTabs: [
      { id: 20, windowId: 1, url: "https://docs.example.test/lb-549", title: "LB-549 Markdown", active: true },
    ],
  });
  assert.equal(await denied.controller.detectTrack(), "virtual");

  const ensured = await denied.controller.ensureGroup({
    title: "LB-549 Markdown",
    color: "blue",
    origin_patterns: ["https://docs.example.test"],
  });
  assert.equal(ensured.track, "virtual");
  assert.equal(ensured.created, true);
  assert.equal(ensured.group.native_group_id, null);

  const assigned = await denied.controller.assignTabToGroup({
    tab_id: 20,
    group: "LB-549 Markdown",
    is_paired: true,
  });
  assert.equal(assigned.track, "virtual");
  assert.deepEqual(assigned.group.paired_tab_ids, [20]);

  const stored = denied.storage.data[VIRTUAL_TAB_GROUPS_STORAGE_KEY] as Record<
    string,
    VirtualTabGroupRecord
  >;
  assert.ok(stored["lb-549-markdown"]);
  assert.equal(stored["lb-549-markdown"]!.title, "LB-549 Markdown");
  assert.equal(stored["lb-549-markdown"]!.color, "blue");
  assert.deepEqual(stored["lb-549-markdown"]!.origin_patterns, ["https://docs.example.test"]);
  assert.deepEqual(stored["lb-549-markdown"]!.paired_tab_ids, [20]);
  assert.ok(stored["lb-549-markdown"]!.updated_at > 0);

  // Removing a closed tab cleans up paired_tab_ids in storage.local.
  await denied.controller.removeTabFromVirtualGroups(20);
  const afterRemove = denied.storage.data[VIRTUAL_TAB_GROUPS_STORAGE_KEY] as Record<
    string,
    VirtualTabGroupRecord
  >;
  assert.deepEqual(afterRemove["lb-549-markdown"]!.paired_tab_ids, []);

  // Also verify fallback when tabGroups API is completely missing (e.g. older browser).
  const apiLess = createTabGroupsController({ storage: { local: createMockStorage().local } });
  assert.equal(await apiLess.detectTrack(), "virtual");

  // And when permissions.contains throws.
  const throwing = createNativeHarness({ permissionThrows: true });
  assert.equal(await throwing.controller.detectTrack(), "virtual");
});

test("group-first lookup order: paired tab -> origin_hint -> title_hint -> group_tab -> created_tab", async () => {
  const harness = createNativeHarness({
    permissionGranted: true,
    initialTabs: [
      { id: 30, windowId: 1, groupId: -1, url: "https://ci.example.test/overview", title: "Orange CI Overview", active: false },
      { id: 31, windowId: 1, groupId: -1, url: "https://ci.example.test/runs/99", title: "Orange CI Run 99", active: true },
      { id: 32, windowId: 1, groupId: -1, url: "https://other.example.test/noise", title: "Unrelated Tab", active: false },
    ],
  });

  await harness.controller.assignTabToGroup({ tab_id: 30, group: "Orange CI", color: "orange", is_paired: true });
  await harness.controller.assignTabToGroup({ tab_id: 31, group: "Orange CI", is_paired: false });

  // 1. Paired tab in matching group wins immediately with requires_explicit_pairing = false.
  const pairedHit = await harness.controller.resolveTabInGroup({
    group: "Orange CI",
    paired_tab_id: 30,
    url_hint: "https://ci.example.test/runs/99",
  });
  assert.equal(pairedHit.matched_by, "paired_tab");
  assert.equal(pairedHit.tab_id, 30);
  assert.equal(pairedHit.requires_explicit_pairing, false);
  assert.equal(pairedHit.created, false);

  // 2. When paired tab is outside the group (id 32), origin_hint picks the best matching tab in the group
  //    and ALWAYS marks requires_explicit_pairing = true.
  const originHit = await harness.controller.resolveTabInGroup({
    group: "Orange CI",
    paired_tab_id: 32,
    url_hint: "https://ci.example.test/runs/99",
  });
  assert.equal(originHit.matched_by, "origin_hint");
  assert.equal(originHit.tab_id, 31);
  assert.equal(originHit.requires_explicit_pairing, true);
  assert.equal(originHit.created, false);

  // 3. Matching by title_hint inside the group.
  const titleHit = await harness.controller.resolveTabInGroup({
    group: "Orange CI",
    paired_tab_id: 32,
    title_hint: "overview",
  });
  assert.equal(titleHit.matched_by, "title_hint");
  assert.equal(titleHit.tab_id, 30);
  assert.equal(titleHit.requires_explicit_pairing, true);

  // 4. No hint falls back to active/first tab inside the group.
  const groupTabHit = await harness.controller.resolveTabInGroup({
    group: "Orange CI",
    paired_tab_id: 32,
  });
  assert.equal(groupTabHit.matched_by, "group_tab");
  assert.equal(groupTabHit.tab_id, 31);
  assert.equal(groupTabHit.requires_explicit_pairing, true);

  // 5. Missing match with create_if_missing = false returns none without spawning an orphan tab.
  const miss = await harness.controller.resolveTabInGroup({
    group: "PyPI Release",
    paired_tab_id: 32,
    url_hint: "https://pypi.org/project/dcc-cua/",
    create_if_missing: false,
  });
  assert.equal(miss.matched_by, "none");
  assert.equal(miss.tab_id, null);
  assert.equal(miss.created, false);
  assert.equal(miss.requires_explicit_pairing, true);

  // 6. Missing match with create_if_missing = true creates and assigns a tab inside the group,
  //    while still requiring explicit pairing before DOM control.
  const created = await harness.controller.resolveTabInGroup({
    group: "PyPI Release",
    paired_tab_id: 32,
    url_hint: "https://pypi.org/project/dcc-cua/",
    create_if_missing: true,
    color: "green" as TabGroupColor,
  });
  assert.equal(created.matched_by, "created_tab");
  assert.equal(created.created, true);
  assert.ok(created.tab_id !== null && created.tab_id >= 500);
  assert.equal(created.requires_explicit_pairing, true);
  assert.equal(created.group.group_key, "pypi-release");
  assert.ok(created.group.tab_ids.includes(created.tab_id));
});

test("protocol validation enforces pairing and fail-closed bounds on tab group methods", () => {
  const hello = buildHello(
    {
      session_nonce: "nonce-1",
      tab_id: 42,
      window_id: 7,
      origin: "https://ci.example.test",
      document_id: "doc-1",
    },
    { id: "ext-1", version: "0.4.2" },
  );
  assert.ok(hello.capabilities.includes("semantic_tab_groups_v1"));

  const base = {
    schema: PROTOCOL_SCHEMA,
    request_id: "req-1",
    session_nonce: "nonce-1",
    tab_id: 42,
  };

  assert.equal(validateNativeRequest({ ...base, method: "list_tab_groups" }).method, "list_tab_groups");
  assert.equal(
    validateNativeRequest({
      ...base,
      method: "ensure_tab_group",
      title: "Orange CI",
      color: "orange",
      origin_patterns: ["https://ci.example.test"],
    }).method,
    "ensure_tab_group",
  );
  assert.equal(
    validateNativeRequest({
      ...base,
      method: "assign_tab_to_group",
      group: "Orange CI",
      target_tab_id: 42,
    }).method,
    "assign_tab_to_group",
  );
  assert.equal(
    validateNativeRequest({
      ...base,
      method: "resolve_tab_in_group",
      group: "Orange CI",
      url_hint: "https://ci.example.test/runs",
      create_if_missing: false,
    }).method,
    "resolve_tab_in_group",
  );

  // Unpaired requests must fail closed.
  assert.throws(() =>
    validateNativeRequest({
      schema: PROTOCOL_SCHEMA,
      request_id: "unpaired-1",
      method: "list_tab_groups",
    }),
  );
  // Invalid color and unsafe URL hint must fail closed.
  assert.throws(() =>
    validateNativeRequest({
      ...base,
      method: "ensure_tab_group",
      title: "Orange CI",
      color: "neon",
    }),
  );
  assert.throws(() =>
    validateNativeRequest({
      ...base,
      method: "resolve_tab_in_group",
      group: "Orange CI",
      url_hint: "file:///etc/passwd",
    }),
  );
  // Unexpected fields cannot widen the protocol.
  assert.throws(() =>
    validateNativeRequest({
      ...base,
      method: "list_tab_groups",
      bypass_pairing: true,
    }),
  );
  // Credential-bearing origin patterns must fail closed before storage.
  assert.throws(() =>
    validateNativeRequest({
      ...base,
      method: "ensure_tab_group",
      title: "Orange CI",
      origin_patterns: ["https://user:secret@ci.example.test"],
    }),
  );
  assert.throws(() =>
    validateNativeRequest({
      ...base,
      method: "assign_tab_to_group",
      group: "Orange CI",
      origin_pattern: "https://user:secret@ci.example.test",
    }),
  );
});

test("regression: strict origin pattern matching and prototype-safe native metadata lookup", async () => {
  assert.equal(validateOriginPattern("https://ci.example.test/"), "https://ci.example.test");
  assert.throws(() => validateOriginPattern("https://user:pass@ci.example.test"));
  assert.equal(urlMatchesOriginPattern("https://ci.example.test/runs/1", "https://ci.example.test"), true);
  assert.equal(urlMatchesOriginPattern("https://ci.example.test.evil.com/runs/1", "https://ci.example.test"), false);
  assert.equal(urlMatchesOriginPattern("https://ci.example.test/runs2", "https://ci.example.test/runs"), false);
  assert.equal(urlMatchesOriginPattern("https://ci.example.test/runs/2", "https://ci.example.test/runs"), true);

  // Native group named "Constructor" must not hit Object.prototype.constructor.
  const harness = createNativeHarness({
    permissionGranted: true,
    initialGroups: [{ id: 1, title: "Constructor", color: "purple", windowId: 1, collapsed: false }],
    initialTabs: [{ id: 10, windowId: 1, groupId: 1, url: "https://example.test", title: "Ctor", active: true }],
  });
  const listed = await harness.controller.listGroups();
  assert.equal(listed.groups.length, 1);
  assert.equal(listed.groups[0]!.group_key, "constructor");
  assert.deepEqual(listed.groups[0]!.origin_patterns, []);
});

test("regression: metadata-only groups in native mode are discoverable and idempotent", async () => {
  const harness = createNativeHarness({ permissionGranted: true });
  const first = await harness.controller.ensureGroup({ title: "Pending Group", color: "cyan" });
  assert.equal(first.track, "native");
  assert.equal(first.created, true);
  assert.equal(first.group.native_group_id, null);
  assert.equal(first.group.color, "cyan");

  const listed = await harness.controller.listGroups();
  assert.equal(listed.groups.length, 1);
  assert.equal(listed.groups[0]!.group_key, "pending-group");
  assert.equal(listed.groups[0]!.native_group_id, null);
  assert.equal(listed.groups[0]!.color, "cyan");

  const second = await harness.controller.ensureGroup({ title: "Pending Group" });
  assert.equal(second.created, false);
  assert.equal(second.group.color, "cyan");
});

test("regression: virtual member_tab_ids persist separately from pairing and missing tabs reject", async () => {
  const harness = createNativeHarness({
    permissionGranted: false,
    initialTabs: [
      { id: 70, windowId: 1, active: false }, // live tab without readable url/title under activeTab
    ],
  });

  // Non-existent target tab must be rejected before writing metadata.
  await assert.rejects(
    () => harness.controller.assignTabToGroup({ tab_id: 999, group: "Ghost Group", is_paired: false }),
    (err: unknown) => (err as { code?: string }).code === "tab_not_found",
  );
  assert.equal((await harness.controller.listGroups()).groups.length, 0);

  // Live unpaired tab without URL metadata remains assignable and discoverable,
  // while still requiring explicit pairing.
  await harness.controller.assignTabToGroup({ tab_id: 70, group: "Silent Group", is_paired: false });
  const listed = await harness.controller.listGroups();
  assert.equal(listed.groups.length, 1);
  assert.deepEqual(listed.groups[0]!.tab_ids, [70]);
  assert.deepEqual(listed.groups[0]!.paired_tab_ids, []);

  // Unreadable tab metadata under activeTab sets metadata_unavailable and does NOT spawn a duplicate.
  const unresolved = await harness.controller.resolveTabInGroup({
    group: "Silent Group",
    paired_tab_id: 1,
    url_hint: "https://ci.example.test/runs",
    create_if_missing: true,
  });
  assert.equal(unresolved.matched_by, "none");
  assert.equal(unresolved.created, false);
  assert.equal(unresolved.metadata_unavailable, true);
  assert.equal(harness.tabs.length, 1);

  // Removal prunes member_tab_ids too.
  await harness.controller.removeTabFromVirtualGroups(70);
  const stored = harness.storage.data[VIRTUAL_TAB_GROUPS_STORAGE_KEY] as Record<
    string,
    VirtualTabGroupRecord
  >;
  assert.deepEqual(stored["silent-group"]!.member_tab_ids, []);
});

test("regression: assertAuthorized aborts mutations after unpair and create_if_missing rolls back ungrouped tabs", async () => {
  const removedTabs: number[] = [];
  const harness = createNativeHarness({ permissionGranted: true });
  harness.api.tabs!.remove = async (tabId: number) => {
    removedTabs.push(tabId);
    const idx = harness.tabs.findIndex((t) => t.id === tabId);
    if (idx >= 0) harness.tabs.splice(idx, 1);
  };

  // Pairing revoked before mutation aborts ensureGroup without writing storage.
  await assert.rejects(
    () =>
      harness.controller.ensureGroup({
        title: "Revoked Group",
        assertAuthorized: async () => {
          throw Object.assign(new Error("unpaired"), { code: "pairing_mismatch" });
        },
      }),
    (err: unknown) => (err as { code?: string }).code === "pairing_mismatch",
  );
  assert.equal((await harness.controller.listGroups()).groups.length, 0);

  // If tabs.group rejects after tabs.create, the newly created ungrouped tab is closed.
  harness.api.tabs!.group = async () => {
    throw new Error("group rejected");
  };
  await assert.rejects(() =>
    harness.controller.resolveTabInGroup({
      group: "Rollback Group",
      paired_tab_id: 1,
      url_hint: "https://ci.example.test/new",
      create_if_missing: true,
    }),
  );
  assert.equal(removedTabs.length, 1);
  assert.equal(harness.tabs.length, 0);
});

test("regression: virtual store read-modify-write operations are serialized and recover from write failures", async () => {
  const data: Record<string, unknown> = {};
  let failNextSet = false;
  let pauseNextGet = false;
  let releasePausedGet: (() => void) | null = null;

  const controller = createTabGroupsController({
    storage: {
      local: {
        async get(key: string) {
          // Capture snapshot BEFORE awaiting so an unserialized concurrent write would be clobbered.
          const snapshot = structuredClone(data[key]);
          if (pauseNextGet) {
            pauseNextGet = false;
            await new Promise<void>((resolve) => {
              releasePausedGet = resolve;
            });
          }
          return { [key]: snapshot };
        },
        async set(items: Record<string, unknown>) {
          if (failNextSet) {
            failNextSet = false;
            throw new Error("transient storage error");
          }
          Object.assign(data, structuredClone(items));
        },
      },
    },
    tabs: {
      async query() {
        return [{ id: 10, url: "https://ci.example.test", title: "CI", active: true }];
      },
      async get(id) {
        return { id, url: "https://ci.example.test", title: "CI", active: true };
      },
    },
  });

  await controller.assignTabToGroup({ tab_id: 10, group: "Group A", is_paired: true });

  // Start ensureGroup (which pauses inside storage.local.get) and concurrently start
  // removeTabFromVirtualGroups(10); serialization ensures neither clobbers the other.
  pauseNextGet = true;
  const p1 = controller.ensureGroup({ title: "Group X" });
  await new Promise((r) => setImmediate(r));
  const p2 = controller.removeTabFromVirtualGroups(10);
  await new Promise((r) => setImmediate(r));
  releasePausedGet!();
  await Promise.all([p1, p2]);

  const stored = data[VIRTUAL_TAB_GROUPS_STORAGE_KEY] as Record<string, VirtualTabGroupRecord>;
  assert.ok(stored["group-x"]);
  assert.deepEqual(stored["group-a"]!.paired_tab_ids, []);
  assert.deepEqual(stored["group-a"]!.member_tab_ids, []);

  // A failed write does not poison the queue.
  failNextSet = true;
  await assert.rejects(() => controller.ensureGroup({ title: "Group B" }));
  const afterRecovery = await controller.ensureGroup({ title: "Group C" });
  assert.equal(afterRecovery.group.group_key, "group-c");
});

test("regression: pairing revoked during async storage read or native group call aborts the metadata write", async () => {
  // Virtual track: authorization is revoked while storage.local.get is in flight.
  // The post-read re-check inside the store lock must prevent any write.
  const data: Record<string, unknown> = {};
  let releaseRead: (() => void) | null = null;
  let authorized = true;
  const virtual = createTabGroupsController({
    storage: {
      local: {
        async get(key: string) {
          await new Promise<void>((resolve) => {
            releaseRead = resolve;
          });
          return { [key]: structuredClone(data[key]) };
        },
        async set(items: Record<string, unknown>) {
          Object.assign(data, structuredClone(items));
        },
      },
    },
    tabs: {
      async query() {
        return [{ id: 10, url: "https://ci.example.test", title: "CI", active: true }];
      },
    },
  });

  const pending = virtual.ensureGroup({
    title: "Revoked During Read",
    assertAuthorized: async () => {
      if (!authorized) throw Object.assign(new Error("unpaired"), { code: "pairing_mismatch" });
    },
  });
  await new Promise((r) => setImmediate(r));
  authorized = false; // revoke while storage read is paused
  releaseRead!();
  await assert.rejects(
    () => pending,
    (err: unknown) => (err as { code?: string }).code === "pairing_mismatch",
  );
  assert.equal(data[VIRTUAL_TAB_GROUPS_STORAGE_KEY], undefined);

  // Native track: authorization is revoked while tabs.group is in flight. The
  // metadata upsert re-checks inside its lock before persisting, so no record
  // survives even though the browser tab-group call already completed.
  const harness = createNativeHarness({
    permissionGranted: true,
    initialTabs: [{ id: 20, windowId: 1, groupId: -1, url: "https://ci.example.test", title: "CI" }],
  });
  let groupCalls = 0;
  harness.api.tabs!.group = async ({ tabIds }) => {
    groupCalls += 1;
    const ids = Array.isArray(tabIds) ? tabIds : [tabIds];
    const groupId = 200;
    harness.groups.push({ id: groupId, title: "", color: "grey", windowId: 1 });
    for (const id of ids) {
      const tab = harness.tabs.find((t) => t.id === id);
      if (tab) tab.groupId = groupId;
    }
    return groupId;
  };
  let nativeAuthorized = true;
  await assert.rejects(
    () =>
      harness.controller.assignTabToGroup({
        tab_id: 20,
        group: "Revoked During Group",
        is_paired: true,
        assertAuthorized: async () => {
          if (!nativeAuthorized) throw Object.assign(new Error("unpaired"), { code: "pairing_mismatch" });
          // First call is before tabs.group; revoke once grouping has completed.
          if (groupCalls > 0) nativeAuthorized = false;
        },
      }),
    (err: unknown) => (err as { code?: string }).code === "pairing_mismatch",
  );
  const stored = harness.storage.data[VIRTUAL_TAB_GROUPS_STORAGE_KEY] as
    | Record<string, VirtualTabGroupRecord>
    | undefined;
  assert.equal(stored?.["revoked-during-group"], undefined);
});

test("regression: unreadable-tab origin inference does not create a duplicate tab under create_if_missing", async () => {
  const harness = createNativeHarness({
    permissionGranted: false,
    initialTabs: [
      // Live member with URL unreadable under activeTab (default permission).
      { id: 70, windowId: 1, url: undefined, title: undefined, active: false },
    ],
  });

  await harness.controller.ensureGroup({
    title: "Origin Inferred",
    color: "blue",
    origin_patterns: ["https://ci.example.test"],
  });

  const resolved = await harness.controller.resolveTabInGroup({
    group: "Origin Inferred",
    paired_tab_id: 1,
    url_hint: "https://ci.example.test/runs",
    create_if_missing: true,
  });

  // The unreadable tab is excluded from origin-inferred membership, so without
  // the uncertainty guard the resolver would treat it as a miss and open a new
  // tab at the same URL. No duplicate may be created.
  assert.equal(resolved.matched_by, "none");
  assert.equal(resolved.created, false);
  assert.equal(resolved.metadata_unavailable, true);
  assert.equal(harness.tabs.length, 1, "no duplicate tab may be created");
});

test("regression round 2: query failure blocks creation, duplicate native titles disambiguate, and virtual members survive upgrade", async () => {
  // 1. tabs.query failure propagates and never triggers create_if_missing.
  const queryFail = createNativeHarness({ permissionGranted: true });
  let createCalled = false;
  queryFail.api.tabs!.query = async () => {
    throw new Error("tabs query unavailable");
  };
  queryFail.api.tabs!.create = async () => {
    createCalled = true;
    return { id: 999 };
  };
  await assert.rejects(
    () =>
      queryFail.controller.resolveTabInGroup({
        group: "Orange CI",
        paired_tab_id: 1,
        url_hint: "https://ci.example.test/runs",
        create_if_missing: true,
      }),
    (err: unknown) => (err as { code?: string }).code === "tab_query_failed",
  );
  assert.equal(createCalled, false);

  // 2. Duplicate native group titles produce unique addressable keys and reject ambiguous bare title.
  const dup = createNativeHarness({
    permissionGranted: true,
    initialGroups: [
      { id: 10, title: "Release", color: "green", windowId: 1, collapsed: false },
      { id: 20, title: "Release", color: "blue", windowId: 1, collapsed: false },
    ],
    initialTabs: [
      { id: 1, windowId: 1, groupId: 10, url: "https://pypi.org/a", title: "Release A", active: false },
      { id: 2, windowId: 1, groupId: 20, url: "https://pypi.org/b", title: "Release B", active: true },
    ],
  });
  const dupListed = await dup.controller.listGroups();
  assert.deepEqual(
    dupListed.groups.map((g) => g.group_key),
    ["release#10", "release#20"],
  );
  await assert.rejects(
    () => dup.controller.resolveTabInGroup({ group: "Release", paired_tab_id: 99 }),
    (err: unknown) => (err as { code?: string }).code === "ambiguous_tab_group",
  );
  const second = await dup.controller.resolveTabInGroup({ group: "release#20", paired_tab_id: 99 });
  assert.equal(second.tab_id, 2);

  // 3. Granting tabGroups preserves previously assigned unpaired virtual members.
  let permissionGranted = false;
  const upgrade = createNativeHarness({
    permissionGranted: false,
    initialGroups: [{ id: 50, title: "Orange CI", color: "orange", windowId: 1, collapsed: false }],
    initialTabs: [
      { id: 5, windowId: 1, groupId: 50, url: "https://ci.example.test/1", title: "Native Tab", active: true },
      { id: 6, windowId: 1, groupId: -1, url: "https://ci.example.test/2", title: "Virtual Member", active: false },
    ],
  });
  upgrade.api.permissions!.contains = async () => permissionGranted;
  await upgrade.controller.assignTabToGroup({
    tab_id: 6,
    group: "Orange CI",
    origin_pattern: "https://ci.example.test/runs",
    is_paired: false,
  });
  // Explicit path pattern must NOT be widened with bare origin.
  const virtualListed = await upgrade.controller.listGroups();
  assert.deepEqual(virtualListed.groups[0]!.origin_patterns, ["https://ci.example.test/runs"]);

  permissionGranted = true;
  const nativeListed = await upgrade.controller.listGroups();
  assert.equal(nativeListed.track, "native");
  assert.deepEqual(nativeListed.groups[0]!.tab_ids, [5, 6]);

  // 4. Rollback created tab when tabGroups.update fails on a newly created native group.
  const updateFail = createNativeHarness({ permissionGranted: true });
  const closed: number[] = [];
  updateFail.api.tabs!.remove = async (id: number) => {
    closed.push(id);
  };
  updateFail.api.tabGroups!.update = async () => {
    throw new Error("rename failed");
  };
  await assert.rejects(() =>
    updateFail.controller.resolveTabInGroup({
      group: "New Group",
      paired_tab_id: 1,
      url_hint: "https://ci.example.test/new",
      create_if_missing: true,
    }),
  );
  assert.equal(closed.length, 1);

  // 5. Code-point length alignment (65 emoji = 65 code points <= 128) & serialized URL bound.
  const emojiTitle = "🔥".repeat(65);
  assert.equal(
    validateNativeRequest({
      schema: PROTOCOL_SCHEMA,
      request_id: "req-emoji",
      method: "ensure_tab_group",
      session_nonce: "nonce-1",
      tab_id: 1,
      title: emojiTitle,
    }).method,
    "ensure_tab_group",
  );
  assert.throws(() => validateHttpUrlHint(`https://ci.example.test/${"中".repeat(300)}`));
});

test("regression round 3: native rename after tabs.group re-checks pairing", async () => {
  const harness = createNativeHarness({
    permissionGranted: true,
    initialGroups: [{ id: 10, title: "Release", color: "green", windowId: 1, collapsed: false }],
    initialTabs: [{ id: 1, windowId: 1, groupId: -1, url: "https://pypi.org/a", title: "A", active: true }],
  });
  let authorized = true;
  const updateCalls: number[] = [];
  harness.api.tabGroups!.update = async (groupId, props) => {
    updateCalls.push(groupId);
    const target = harness.groups.find((g) => g.id === groupId)!;
    if (props.title !== undefined) target.title = props.title;
    if (props.color !== undefined) target.color = props.color;
    return { ...target };
  };
  // Revoke pairing while tabs.group is in flight. The follow-up tabGroups.update
  // must be blocked by a post-group authorization re-check.
  harness.api.tabs!.group = async () => {
    authorized = false;
    return 10;
  };

  await assert.rejects(
    () =>
      harness.controller.assignTabToGroup({
        tab_id: 1,
        group: "Release",
        color: "blue",
        is_paired: true,
        assertAuthorized: async () => {
          if (!authorized) throw Object.assign(new Error("unpaired"), { code: "pairing_mismatch" });
        },
      }),
    (err: unknown) => (err as { code?: string }).code === "pairing_mismatch",
  );
  assert.deepEqual(updateCalls, [], "no native rename/recolor after pairing revocation");
});

test("regression round 3: disambiguated native group key survives storage round-trip", async () => {
  const harness = createNativeHarness({
    permissionGranted: true,
    initialGroups: [
      { id: 10, title: "Release", color: "green", windowId: 1, collapsed: false },
      { id: 20, title: "Release", color: "blue", windowId: 1, collapsed: false },
    ],
    initialTabs: [
      { id: 1, windowId: 1, groupId: 10, url: "https://pypi.org/a", title: "A", active: false },
      { id: 2, windowId: 1, groupId: 20, url: "https://pypi.org/b", title: "B", active: true },
    ],
  });

  // Assigning by the exact disambiguated key persists metadata under that key.
  await harness.controller.assignTabToGroup({
    tab_id: 2,
    group: "release#20",
    origin_pattern: "https://pypi.org/b",
    is_paired: true,
  });

  const stored = harness.storage.data[VIRTUAL_TAB_GROUPS_STORAGE_KEY] as Record<string, VirtualTabGroupRecord>;
  assert.ok(stored["release#20"], "disambiguated key is preserved");
  assert.equal(stored["release-20"], undefined, "key is not rewritten to the base slug");
  assert.deepEqual(stored["release#20"]!.origin_patterns, ["https://pypi.org/b"]);

  // Listing exposes exactly two native groups, metadata attached, no phantom.
  const listed = await harness.controller.listGroups();
  assert.deepEqual(
    listed.groups.map((g) => g.group_key),
    ["release#10", "release#20"],
  );
  const group20 = listed.groups.find((g) => g.group_key === "release#20")!;
  assert.deepEqual(group20.origin_patterns, ["https://pypi.org/b"]);
  assert.deepEqual(group20.paired_tab_ids, [2]);
});

test("task lookup uses the exact URL and paired window without changing browser groups", async () => {
  const harness = createNativeHarness({
    initialTabs: [
      { id: 4, windowId: 1, groupId: 10, url: "https://ci.example.test/runs/1", active: true },
      { id: 5, windowId: 1, groupId: 10, url: "https://ci.example.test/runs/2" },
      { id: 6, windowId: 1, groupId: 10 },
      { id: 7, windowId: 2, groupId: 20, url: "https://ci.example.test/runs/3" },
    ],
    initialGroups: [
      { id: 10, windowId: 1, title: "Orange CI" },
      { id: 20, windowId: 2, title: "Orange CI" },
    ],
  });
  const lookup = (group: string, path: string) => harness.controller.resolveExistingTaskTab({
    group, window_id: 1, paired_tab_id: 4, url_hint: "https://ci.example.test" + path,
  });

  const listed = await harness.controller.listTaskGroups(1);
  assert.deepEqual(listed.groups.map((group) => group.group_key), ["orange-ci#10"]);
  const paired = await lookup("Orange CI", "/runs/1");
  assert.equal(paired.tab_id, 4);
  assert.equal(paired.requires_explicit_pairing, false);
  const existing = await lookup("Orange CI", "/runs/2");
  assert.equal(existing.tab_id, 5);
  assert.equal(existing.requires_explicit_pairing, true);
  const outside = await lookup("Orange CI", "/runs/3");
  assert.equal(outside.tab_id, null);
  assert.equal(outside.metadata_unavailable, true);
  const missing = await lookup("Unlisted workspace", "/runs/1");
  assert.equal(missing.group, null);
  assert.equal(missing.tab_id, null);
  assert.equal(harness.tabs.length, 4);
  assert.deepEqual(harness.storage.data, {});

  const get = harness.api.tabs!.get!;
  harness.api.tabs!.get = async (id) => ({ ...await get(id), url: "https://ci.example.test/changed" });
  assert.equal((await lookup("Orange CI", "/runs/2")).tab_id, null);
});

test("task lookup wire request is read-only and advertises independent capability", () => {
  const pairing = { session_nonce: "nonce", tab_id: 4, window_id: 1, origin: "https://ci.example.test", document_id: "doc" };
  const request = {
    schema: PROTOCOL_SCHEMA, request_id: "lookup", session_nonce: "nonce", tab_id: 4,
    method: "resolve_existing_task_tab", group: "Orange CI", url_hint: "https://ci.example.test/runs/2",
  };
  assert.equal(validateNativeRequest(request).method, "resolve_existing_task_tab");
  assert.throws(() => validateNativeRequest({ ...request, create_if_missing: true }));
  assert.throws(() => validateNativeRequest({ ...request, window_id: 2 }));
  assert.throws(() => validateNativeRequest({ ...request, url_hint: "https://user:secret@ci.example.test/" }));
  assert.ok(buildHello(pairing, { id: "extension", version: "0.5.1" }).capabilities.includes("task_tab_group_lookup_v1"));
});
