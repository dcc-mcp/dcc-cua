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
  validateHttpUrlHint,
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
});
