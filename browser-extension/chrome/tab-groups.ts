export const VIRTUAL_TAB_GROUPS_STORAGE_KEY = "dcc_cua_virtual_tab_groups_v1";
export const MAX_TAB_GROUP_TITLE_CHARS = 128;
export const MAX_TAB_GROUP_KEY_CHARS = 128;
export const MAX_TAB_GROUP_ORIGIN_PATTERNS = 16;
export const MAX_TAB_GROUP_ORIGIN_PATTERN_CHARS = 256;
export const MAX_TAB_GROUP_URL_HINT_CHARS = 2048;

export const TAB_GROUP_COLORS = [
  "grey",
  "blue",
  "red",
  "yellow",
  "green",
  "pink",
  "purple",
  "cyan",
  "orange",
] as const;

export type TabGroupColor = (typeof TAB_GROUP_COLORS)[number];
export type TabGroupTrack = "native" | "virtual";
export type TabGroupMatchKind =
  | "paired_tab"
  | "origin_hint"
  | "title_hint"
  | "group_tab"
  | "created_tab"
  | "none";

export type VirtualTabGroupRecord = {
  group_key: string;
  title: string;
  color: TabGroupColor;
  origin_patterns: string[];
  paired_tab_ids: number[];
  member_tab_ids: number[];
  updated_at: number;
};

export type SemanticTabGroup = {
  group_key: string;
  title: string;
  color: TabGroupColor;
  track: TabGroupTrack;
  native_group_id: number | null;
  window_id: number | null;
  collapsed: boolean;
  origin_patterns: string[];
  paired_tab_ids: number[];
  tab_ids: number[];
  updated_at: number;
};

export type TabGroupResolution = {
  group: SemanticTabGroup;
  track: TabGroupTrack;
  matched_by: TabGroupMatchKind;
  tab_id: number | null;
  url: string | null;
  title: string | null;
  requires_explicit_pairing: boolean;
  created: boolean;
  metadata_unavailable?: boolean;
};

export type NativeTabGroupLike = {
  id: number;
  title?: string;
  color?: string;
  collapsed?: boolean;
  windowId?: number;
};

export type BrowserTabLike = {
  id?: number;
  windowId?: number;
  groupId?: number;
  url?: string;
  title?: string;
  active?: boolean;
};

export type TabGroupsBrowserApi = {
  permissions?: {
    contains?: (query: { permissions: string[] }) => Promise<boolean>;
    request?: (query: { permissions: string[] }) => Promise<boolean>;
    remove?: (query: { permissions: string[] }) => Promise<boolean>;
  };
  tabGroups?: {
    query?: (queryInfo: Record<string, unknown>) => Promise<NativeTabGroupLike[]>;
    update?: (
      groupId: number,
      updateProperties: { title?: string; color?: TabGroupColor; collapsed?: boolean },
    ) => Promise<NativeTabGroupLike>;
  };
  tabs?: {
    query?: (queryInfo: Record<string, unknown>) => Promise<BrowserTabLike[]>;
    get?: (tabId: number) => Promise<BrowserTabLike>;
    group?: (options: { tabIds: number | number[]; groupId?: number }) => Promise<number>;
    create?: (createProperties: { url: string; active?: boolean }) => Promise<BrowserTabLike>;
    remove?: (tabId: number) => Promise<void>;
  };
  storage?: {
    local?: {
      get?: (key: string) => Promise<Record<string, unknown>>;
      set?: (items: Record<string, unknown>) => Promise<void>;
    };
  };
  now?: () => number;
};

const COLOR_SET = new Set<string>(TAB_GROUP_COLORS);
const CONTROL_CHAR_RE = /[\u0000-\u001f\u007f]/u;

function isObject(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}

export function codePointLength(value: string): number {
  let count = 0;
  for (const _ of value) count += 1;
  return count;
}

export function isTabGroupColor(value: unknown): value is TabGroupColor {
  return typeof value === "string" && COLOR_SET.has(value);
}

export function normalizeTabGroupColor(value: unknown, fallback: TabGroupColor = "grey"): TabGroupColor {
  return isTabGroupColor(value) ? value : fallback;
}

export function normalizeGroupKey(raw: string): string {
  const trimmed = raw.trim();
  if (
    trimmed.length === 0 ||
    codePointLength(trimmed) > MAX_TAB_GROUP_TITLE_CHARS ||
    CONTROL_CHAR_RE.test(trimmed)
  ) {
    throw Object.assign(
      new Error(`tab group name must be 1..${MAX_TAB_GROUP_TITLE_CHARS} printable characters`),
      { code: "invalid_request" },
    );
  }
  const slug = trimmed
    .toLowerCase()
    .replace(/[^a-z0-9\u4e00-\u9fff]+/gu, "-")
    .replace(/^-+|-+$/gu, "");
  const base = slug.length > 0 ? slug : trimmed.toLowerCase();
  return Array.from(base).slice(0, MAX_TAB_GROUP_KEY_CHARS).join("");
}

export function validateHttpUrlHint(raw: string): string {
  if (raw.length === 0 || codePointLength(raw) > MAX_TAB_GROUP_URL_HINT_CHARS) {
    throw Object.assign(new Error("url_hint must be a bounded HTTP(S) URL"), {
      code: "invalid_request",
    });
  }
  let parsed: URL;
  try {
    parsed = new URL(raw);
  } catch {
    throw Object.assign(new Error("url_hint must be a valid HTTP(S) URL"), {
      code: "invalid_request",
    });
  }
  if ((parsed.protocol !== "http:" && parsed.protocol !== "https:") || parsed.username || parsed.password) {
    throw Object.assign(new Error("url_hint requires an HTTP(S) URL without credentials"), {
      code: "invalid_request",
    });
  }
  if (codePointLength(parsed.href) > MAX_TAB_GROUP_URL_HINT_CHARS) {
    throw Object.assign(
      new Error(`url_hint serialized URL exceeds ${MAX_TAB_GROUP_URL_HINT_CHARS} characters`),
      { code: "invalid_request" },
    );
  }
  return parsed.href;
}

export function validateOriginPattern(raw: string): string {
  const trimmed = raw.trim();
  if (
    trimmed.length === 0 ||
    codePointLength(raw) > MAX_TAB_GROUP_ORIGIN_PATTERN_CHARS ||
    CONTROL_CHAR_RE.test(raw)
  ) {
    throw Object.assign(
      new Error(`origin_pattern must be 1..${MAX_TAB_GROUP_ORIGIN_PATTERN_CHARS} printable characters`),
      { code: "invalid_request" },
    );
  }
  let parsed: URL;
  try {
    parsed = new URL(trimmed);
  } catch {
    throw Object.assign(new Error("origin_pattern must be a valid HTTP(S) origin or URL prefix"), {
      code: "invalid_request",
    });
  }
  if ((parsed.protocol !== "http:" && parsed.protocol !== "https:") || parsed.username || parsed.password) {
    throw Object.assign(new Error("origin_pattern requires an HTTP(S) URL without credentials"), {
      code: "invalid_request",
    });
  }
  const normalizedPath = parsed.pathname === "/" ? "" : parsed.pathname.replace(/\/+$/u, "");
  const normalized = `${parsed.origin}${normalizedPath}`;
  if (codePointLength(normalized) > MAX_TAB_GROUP_ORIGIN_PATTERN_CHARS) {
    throw Object.assign(
      new Error(`origin_pattern must be at most ${MAX_TAB_GROUP_ORIGIN_PATTERN_CHARS} characters`),
      { code: "invalid_request" },
    );
  }
  return normalized;
}

function sanitizeOriginPatterns(patterns: unknown): string[] {
  if (!Array.isArray(patterns)) return [];
  const seen = new Set<string>();
  const result: string[] = [];
  for (const entry of patterns) {
    if (typeof entry !== "string") continue;
    let normalized: string;
    try {
      normalized = validateOriginPattern(entry);
    } catch {
      continue;
    }
    if (!seen.has(normalized)) {
      seen.add(normalized);
      result.push(normalized);
    }
    if (result.length >= MAX_TAB_GROUP_ORIGIN_PATTERNS) break;
  }
  return result;
}

function sanitizeTabIds(values: unknown): number[] {
  if (!Array.isArray(values)) return [];
  const seen = new Set<number>();
  const result: number[] = [];
  for (const item of values) {
    if (Number.isSafeInteger(item) && (item as number) > 0 && !seen.has(item as number)) {
      seen.add(item as number);
      result.push(item as number);
    }
  }
  return result;
}

function getOwnRecord(
  store: Record<string, VirtualTabGroupRecord>,
  key: string,
): VirtualTabGroupRecord | undefined {
  return Object.hasOwn(store, key) ? store[key] : undefined;
}

function parseVirtualStore(raw: unknown): Record<string, VirtualTabGroupRecord> {
  const result: Record<string, VirtualTabGroupRecord> = Object.create(null);
  if (!isObject(raw)) return result;
  for (const [key, entry] of Object.entries(raw)) {
    if (!isObject(entry)) continue;
    if (typeof entry.title !== "string" || entry.title.trim().length === 0) continue;
    // Disambiguated native keys (e.g. "release#20") must survive a storage
    // round-trip unchanged; normalizing them would collapse distinct native
    // groups into one base key and drop their saved metadata. The suffix is
    // always "#<native group id>" so detect it structurally for any base name.
    const rawKey = typeof entry.group_key === "string" ? entry.group_key : key;
    let storedKey: string;
    if (/#\d+$/u.test(rawKey) && !CONTROL_CHAR_RE.test(rawKey)) {
      storedKey = rawKey;
    } else {
      try {
        storedKey = normalizeGroupKey(rawKey);
      } catch {
        continue;
      }
    }
    const pairedIds = sanitizeTabIds(entry.paired_tab_ids);
    const memberIds = sanitizeTabIds([
      ...pairedIds,
      ...(Array.isArray(entry.member_tab_ids) ? entry.member_tab_ids : []),
    ]);
    result[storedKey] = {
      group_key: storedKey,
      title: Array.from(entry.title.trim()).slice(0, MAX_TAB_GROUP_TITLE_CHARS).join(""),
      color: normalizeTabGroupColor(entry.color),
      origin_patterns: sanitizeOriginPatterns(entry.origin_patterns),
      paired_tab_ids: pairedIds,
      member_tab_ids: memberIds,
      updated_at:
        Number.isSafeInteger(entry.updated_at) && (entry.updated_at as number) >= 0
          ? (entry.updated_at as number)
          : 0,
    };
  }
  return result;
}

function originFromUrl(raw: string | undefined): string | null {
  if (!raw) return null;
  try {
    const parsed = new URL(raw);
    if (parsed.protocol !== "http:" && parsed.protocol !== "https:") return null;
    return parsed.origin;
  } catch {
    return null;
  }
}

export function urlMatchesOriginPattern(tabUrl: string | undefined, pattern: string): boolean {
  if (!tabUrl) return false;
  try {
    const candidate = new URL(tabUrl);
    const target = new URL(pattern);
    if (candidate.protocol !== "http:" && candidate.protocol !== "https:") return false;
    if (candidate.origin !== target.origin) return false;
    const targetPath = target.pathname === "/" ? "" : target.pathname.replace(/\/+$/u, "");
    if (targetPath === "") return true;
    return candidate.pathname === targetPath || candidate.pathname.startsWith(`${targetPath}/`);
  } catch {
    return false;
  }
}

function mergeUniqueStrings(base: string[], extra: string[]): string[] {
  return sanitizeOriginPatterns([...base, ...extra]);
}

function mergeUniqueTabIds(base: number[], extra: number[]): number[] {
  return sanitizeTabIds([...base, ...extra]);
}

function urlMatchesHint(tabUrl: string | undefined, urlHint: string): number {
  if (!tabUrl) return 0;
  try {
    const candidate = new URL(tabUrl);
    const hint = new URL(urlHint);
    if (candidate.href === hint.href) return 3;
    if (candidate.origin !== hint.origin) return 0;
    const hintPath = hint.pathname === "/" ? "" : hint.pathname.replace(/\/+$/u, "");
    if (hintPath !== "" && (candidate.pathname === hintPath || candidate.pathname.startsWith(`${hintPath}/`))) {
      return 2;
    }
    return 1;
  } catch {
    return 0;
  }
}

function selectGroupBySelector(
  groups: SemanticTabGroup[],
  rawSelector: string,
  normalizedKey: string,
): SemanticTabGroup | null {
  const trimmedLower = rawSelector.trim().toLowerCase();
  // Exact disambiguated key match (e.g. "release#2") always wins uniquely.
  const exactKeyMatch = groups.find((candidate) => candidate.group_key === trimmedLower);
  if (exactKeyMatch) return exactKeyMatch;

  const matches = groups.filter(
    (candidate) =>
      candidate.group_key === normalizedKey ||
      candidate.title.toLowerCase() === trimmedLower ||
      candidate.group_key.startsWith(`${normalizedKey}#`),
  );
  if (matches.length === 0) return null;
  if (matches.length > 1) {
    throw Object.assign(
      new Error(
        `ambiguous tab group "${rawSelector.trim()}": specify an exact disambiguated group_key (${matches.map((m) => m.group_key).join(", ")})`,
      ),
      { code: "ambiguous_tab_group" },
    );
  }
  return matches[0]!;
}

type TaskTabGroup = Pick<SemanticTabGroup, "group_key" | "title" | "color" | "collapsed"> & {
  tab_count: number;
};

type ExistingTaskTab = {
  group: TaskTabGroup | null;
  track: TabGroupTrack;
  window_id: number;
  tab_id: number | null;
  url: string | null;
  title: string | null;
  requires_explicit_pairing: boolean;
  metadata_unavailable: boolean;
};

export type TabGroupsController = {
  detectTrack(): Promise<TabGroupTrack>;
  listGroups(): Promise<{ track: TabGroupTrack; groups: SemanticTabGroup[] }>;
  listTaskGroups(windowId: number): Promise<{
    track: TabGroupTrack; window_id: number; groups: TaskTabGroup[]; truncated: boolean;
  }>;
  resolveExistingTaskTab(input: {
    window_id: number; paired_tab_id: number; group: string; url_hint: string;
  }): Promise<ExistingTaskTab>;
  ensureGroup(input: {
    title: string;
    color?: TabGroupColor;
    origin_patterns?: string[];
    tab_id?: number;
    assertAuthorized?: () => Promise<void>;
  }): Promise<{ track: TabGroupTrack; group: SemanticTabGroup; created: boolean }>;
  assignTabToGroup(input: {
    tab_id: number;
    group: string;
    color?: TabGroupColor;
    origin_pattern?: string;
    is_paired?: boolean;
    assertAuthorized?: () => Promise<void>;
  }): Promise<{ track: TabGroupTrack; group: SemanticTabGroup; tab_id: number }>;
  resolveTabInGroup(input: {
    group: string;
    paired_tab_id?: number | null;
    url_hint?: string;
    title_hint?: string;
    create_if_missing?: boolean;
    color?: TabGroupColor;
    onCreated?: (tab: BrowserTabLike) => void;
    assertAuthorized?: () => Promise<void>;
  }): Promise<TabGroupResolution>;
  removeTabFromVirtualGroups(tabId: number): Promise<void>;
};

export function createTabGroupsController(api: TabGroupsBrowserApi): TabGroupsController {
  const now = api.now ?? (() => Date.now());
  let storeQueue: Promise<void> = Promise.resolve();

  function withStoreLock<T>(operation: () => Promise<T>): Promise<T> {
    const next = storeQueue.then(operation);
    storeQueue = next.then(
      () => undefined,
      () => undefined,
    );
    return next;
  }

  async function detectTrack(): Promise<TabGroupTrack> {
    if (
      typeof api.tabGroups?.query !== "function" ||
      typeof api.tabGroups?.update !== "function" ||
      typeof api.tabs?.group !== "function"
    ) {
      return "virtual";
    }
    if (typeof api.permissions?.contains === "function") {
      try {
        const granted = await api.permissions.contains({ permissions: ["tabGroups"] });
        return granted ? "native" : "virtual";
      } catch {
        return "virtual";
      }
    }
    return "native";
  }

  async function readVirtualStore(): Promise<Record<string, VirtualTabGroupRecord>> {
    if (typeof api.storage?.local?.get !== "function") return Object.create(null);
    const stored = await api.storage.local.get(VIRTUAL_TAB_GROUPS_STORAGE_KEY);
    return parseVirtualStore(stored?.[VIRTUAL_TAB_GROUPS_STORAGE_KEY]);
  }

  async function writeVirtualStore(store: Record<string, VirtualTabGroupRecord>): Promise<void> {
    if (typeof api.storage?.local?.set !== "function") return;
    const plain: Record<string, VirtualTabGroupRecord> = {};
    for (const [key, value] of Object.entries(store)) {
      plain[key] = value;
    }
    await api.storage.local.set({ [VIRTUAL_TAB_GROUPS_STORAGE_KEY]: plain });
  }

  async function queryAllTabsOrThrow(windowId?: number): Promise<BrowserTabLike[]> {
    if (typeof api.tabs?.query !== "function") return [];
    try {
      return await api.tabs.query(windowId === undefined ? {} : { windowId });
    } catch (error) {
      throw Object.assign(
        new Error(error instanceof Error ? `tab query failed: ${error.message}` : "tab query failed"),
        { code: "tab_query_failed" },
      );
    }
  }

  async function getTabOrThrow(tabId: number): Promise<BrowserTabLike | null> {
    if (typeof api.tabs?.get !== "function") return null;
    try {
      const tab = await api.tabs.get(tabId);
      if (!tab || !Number.isSafeInteger(tab.id)) {
        throw Object.assign(new Error(`target tab ${tabId} no longer exists`), {
          code: "tab_not_found",
        });
      }
      return tab;
    } catch (error) {
      if (isObject(error) && error.code === "tab_not_found") throw error;
      throw Object.assign(new Error(`target tab ${tabId} no longer exists`), {
        code: "tab_not_found",
      });
    }
  }

  async function getTabSafe(tabId: number): Promise<BrowserTabLike | null> {
    if (typeof api.tabs?.get !== "function") return null;
    try {
      return await api.tabs.get(tabId);
    } catch {
      return null;
    }
  }

  function toVirtualSemanticGroup(
    record: VirtualTabGroupRecord,
    knownTabs: BrowserTabLike[],
    track: TabGroupTrack = "virtual",
  ): SemanticTabGroup {
    const liveTabIds = new Set<number>();
    for (const tab of knownTabs) {
      if (Number.isSafeInteger(tab.id) && (tab.id as number) > 0) {
        liveTabIds.add(tab.id as number);
      }
    }
    const filterLive = (ids: number[]) =>
      typeof api.tabs?.query === "function" ? ids.filter((id) => liveTabIds.has(id)) : [...ids];

    const pairedTabIds = filterLive(record.paired_tab_ids);
    const tabIds = new Set<number>([...pairedTabIds, ...filterLive(record.member_tab_ids)]);
    for (const tab of knownTabs) {
      if (!Number.isSafeInteger(tab.id) || (tab.id as number) <= 0) continue;
      if (record.origin_patterns.some((pattern) => urlMatchesOriginPattern(tab.url, pattern))) {
        tabIds.add(tab.id as number);
      }
    }
    return {
      group_key: record.group_key,
      title: record.title,
      color: record.color,
      track,
      native_group_id: null,
      window_id: null,
      collapsed: false,
      origin_patterns: [...record.origin_patterns],
      paired_tab_ids: pairedTabIds,
      tab_ids: [...tabIds],
      updated_at: record.updated_at,
    };
  }

  async function listNativeGroupsWithTabs(tabs: BrowserTabLike[]): Promise<SemanticTabGroup[]> {
    const [nativeGroups, virtualStore] = await Promise.all([
      api.tabGroups!.query!({}),
      readVirtualStore(),
    ]);
    const liveTabIds = new Set<number>();
    const tabsByGroup = new Map<number, number[]>();
    for (const tab of tabs) {
      if (Number.isSafeInteger(tab.id) && (tab.id as number) > 0) {
        liveTabIds.add(tab.id as number);
        if (Number.isSafeInteger(tab.groupId) && (tab.groupId as number) >= 0) {
          const list = tabsByGroup.get(tab.groupId as number) ?? [];
          list.push(tab.id as number);
          tabsByGroup.set(tab.groupId as number, list);
        }
      }
    }

    // Detect duplicate normalized keys across native groups so every listed
    // native group gets a unique, addressable group_key.
    const baseKeys = nativeGroups.map((nativeGroup) => {
      const title = (nativeGroup.title ?? "").trim() || `group-${nativeGroup.id}`;
      try {
        return { nativeGroup, title, baseKey: normalizeGroupKey(title) };
      } catch {
        return { nativeGroup, title, baseKey: `group-${nativeGroup.id}` };
      }
    });
    const keyCounts = new Map<string, number>();
    for (const item of baseKeys) {
      keyCounts.set(item.baseKey, (keyCounts.get(item.baseKey) ?? 0) + 1);
    }

    const groups: SemanticTabGroup[] = [];
    const seenBaseKeys = new Set<string>();
    const seenNativeKeys = new Set<string>();
    for (const { nativeGroup, title, baseKey } of baseKeys) {
      const isDuplicate = (keyCounts.get(baseKey) ?? 0) > 1;
      const groupKey = isDuplicate ? `${baseKey}#${nativeGroup.id}` : baseKey;
      seenBaseKeys.add(baseKey);
      // A disambiguated key such as "release#20" is an actual native group key,
      // not a phantom metadata-only group to be listed separately.
      seenNativeKeys.add(groupKey);
      const meta = getOwnRecord(virtualStore, groupKey) ?? (!isDuplicate ? getOwnRecord(virtualStore, baseKey) : undefined);
      const nativeTabIds = tabsByGroup.get(nativeGroup.id) ?? [];
      const liveVirtualMembers = (meta?.member_tab_ids ?? []).filter(
        (id) => typeof api.tabs?.query !== "function" || liveTabIds.has(id),
      );
      const mergedTabIds = mergeUniqueTabIds(nativeTabIds, liveVirtualMembers);
      const pairedTabIds = (meta?.paired_tab_ids ?? []).filter((id) => mergedTabIds.includes(id));
      groups.push({
        group_key: groupKey,
        title,
        color: normalizeTabGroupColor(nativeGroup.color),
        track: "native",
        native_group_id: nativeGroup.id,
        window_id: Number.isSafeInteger(nativeGroup.windowId) ? (nativeGroup.windowId as number) : null,
        collapsed: Boolean(nativeGroup.collapsed),
        origin_patterns: meta ? [...meta.origin_patterns] : [],
        paired_tab_ids: pairedTabIds,
        tab_ids: mergedTabIds,
        updated_at: meta?.updated_at ?? now(),
      });
    }
    // Include pending metadata-only logical groups (native_group_id: null) so
    // ensure_tab_group -> list_tab_groups is consistent in native mode too.
    for (const record of Object.values(virtualStore).sort((a, b) => a.group_key.localeCompare(b.group_key))) {
      if (seenBaseKeys.has(record.group_key) || seenNativeKeys.has(record.group_key)) continue;
      groups.push(toVirtualSemanticGroup(record, tabs, "native"));
    }
    return groups;
  }

  async function listGroupsWithTabs(
    tabs: BrowserTabLike[],
  ): Promise<{ track: TabGroupTrack; groups: SemanticTabGroup[] }> {
    const track = await detectTrack();
    if (track === "native") {
      return { track, groups: await listNativeGroupsWithTabs(tabs) };
    }
    const store = await readVirtualStore();
    const groups = Object.values(store)
      .sort((a, b) => a.group_key.localeCompare(b.group_key))
      .map((record) => toVirtualSemanticGroup(record, tabs, "virtual"));
    return { track, groups };
  }

  async function listGroups(): Promise<{ track: TabGroupTrack; groups: SemanticTabGroup[] }> {
    const tabs = await queryAllTabsOrThrow();
    return listGroupsWithTabs(tabs);
  }

  async function groupsInWindow(windowId: number) {
    const tabs = (await queryAllTabsOrThrow(windowId)).filter((tab) => tab.windowId === windowId);
    const { track, groups } = await listGroupsWithTabs(tabs);
    const scoped: SemanticTabGroup[] = [];
    for (const group of groups) {
      if (group.native_group_id !== null && group.window_id !== windowId) continue;
      const candidates = tabs.filter((tab) =>
        tab.id !== undefined && group.tab_ids.includes(tab.id) &&
        (group.native_group_id === null || tab.groupId === group.native_group_id));
      if (candidates.length) {
        scoped.push({ ...group, tab_ids: candidates.map((tab) => tab.id!) });
      }
    }
    return { track, groups: scoped, tabs };
  }

  function taskGroupSummary(group: SemanticTabGroup): TaskTabGroup {
    return {
      group_key: group.group_key, title: group.title, color: group.color,
      collapsed: group.collapsed, tab_count: group.tab_ids.length,
    };
  }

  async function listTaskGroups(windowId: number) {
    const { track, groups } = await groupsInWindow(windowId);
    return {
      track, window_id: windowId, groups: groups.slice(0, 128).map(taskGroupSummary),
      truncated: groups.length > 128,
    };
  }

  async function resolveExistingTaskTab(input: {
    window_id: number; paired_tab_id: number; group: string; url_hint: string;
  }): Promise<ExistingTaskTab> {
    const url = validateHttpUrlHint(input.url_hint);
    const { track, groups, tabs } = await groupsInWindow(input.window_id);
    const group = selectGroupBySelector(groups, input.group, normalizeGroupKey(input.group));
    const candidates = tabs.filter((tab) => tab.id !== undefined && group?.tab_ids.includes(tab.id));
    const matchesUrl = (tab: BrowserTabLike): boolean => {
      if (!tab.url) return false;
      try {
        return validateHttpUrlHint(tab.url) === url;
      } catch {
        return false;
      }
    };
    const matches = candidates.filter(matchesUrl);
    const preferred = matches.find((tab) => tab.id === input.paired_tab_id) ??
      matches.find((tab) => tab.active);
    if (!preferred && matches.length > 1) {
      throw Object.assign(new Error("multiple existing tabs in the group match the exact URL"), {
        code: "ambiguous_tab_group_match",
      });
    }
    const selected = preferred ?? matches[0];
    const live = selected?.id === undefined ? null : await getTabSafe(selected.id);
    const target = live && live.id === selected?.id && live.windowId === input.window_id &&
      (group?.native_group_id == null || live.groupId === group.native_group_id) &&
      matchesUrl(live) ? live : undefined;
    return {
      group: group ? taskGroupSummary(group) : null,
      track,
      window_id: input.window_id,
      tab_id: target?.id ?? null,
      url: target ? url : null,
      title: target?.title ? Array.from(target.title).slice(0, 512).join("") : null,
      requires_explicit_pairing: target !== undefined && target.id !== input.paired_tab_id,
      metadata_unavailable: !target && (group ? candidates : tabs).some((tab) => !tab.url),
    };
  }

  function upsertVirtualMetadata(input: {
    groupKey: string;
    title: string;
    color?: TabGroupColor;
    originPatterns?: string[];
    pairedTabId?: number;
    memberTabId?: number;
    assertAuthorized?: () => Promise<void>;
    verifyBeforeWrite?: () => Promise<void>;
  }): Promise<{ record: VirtualTabGroupRecord; created: boolean }> {
    return withStoreLock(async () => {
      if (input.assertAuthorized) await input.assertAuthorized();
      if (input.verifyBeforeWrite) await input.verifyBeforeWrite();
      const store = await readVirtualStore();
      // Pairing may be revoked while the asynchronous storage read is in flight.
      // Re-check immediately before persisting so a revoked pairing cannot write.
      if (input.assertAuthorized) await input.assertAuthorized();
      const existing = getOwnRecord(store, input.groupKey);
      const timestamp = now();
      const pairedTabIds =
        input.pairedTabId !== undefined
          ? mergeUniqueTabIds(existing?.paired_tab_ids ?? [], [input.pairedTabId])
          : [...(existing?.paired_tab_ids ?? [])];
      const extraMembers = [
        ...(input.pairedTabId !== undefined ? [input.pairedTabId] : []),
        ...(input.memberTabId !== undefined ? [input.memberTabId] : []),
      ];
      const memberTabIds =
        extraMembers.length > 0
          ? mergeUniqueTabIds(existing?.member_tab_ids ?? [], extraMembers)
          : [...(existing?.member_tab_ids ?? [])];
      const record: VirtualTabGroupRecord = {
        group_key: input.groupKey,
        title: Array.from(input.title.trim()).slice(0, MAX_TAB_GROUP_TITLE_CHARS).join(""),
        color: input.color ?? existing?.color ?? "grey",
        origin_patterns: mergeUniqueStrings(existing?.origin_patterns ?? [], input.originPatterns ?? []),
        paired_tab_ids: pairedTabIds,
        member_tab_ids: memberTabIds,
        updated_at: timestamp,
      };
      store[input.groupKey] = record;
      await writeVirtualStore(store);
      return { record, created: existing === undefined };
    });
  }

  async function ensureGroup(input: {
    title: string;
    color?: TabGroupColor;
    origin_patterns?: string[];
    tab_id?: number;
    assertAuthorized?: () => Promise<void>;
  }): Promise<{ track: TabGroupTrack; group: SemanticTabGroup; created: boolean }> {
    const title = input.title.trim();
    const groupKey = normalizeGroupKey(title);
    const color = input.color !== undefined ? normalizeTabGroupColor(input.color) : undefined;
    const originPatterns = (input.origin_patterns ?? []).map(validateOriginPattern);
    const track = await detectTrack();

    if (track === "native") {
      const tabs = await queryAllTabsOrThrow();
      const existingGroups = await listNativeGroupsWithTabs(tabs);
      const matched = selectGroupBySelector(existingGroups, title, groupKey);
      if (matched && matched.native_group_id !== null) {
        if (color !== undefined && color !== matched.color) {
          if (input.assertAuthorized) await input.assertAuthorized();
          await api.tabGroups!.update!(matched.native_group_id, { title: matched.title, color });
          matched.color = color;
        }
        const { record } = await upsertVirtualMetadata({
          groupKey: matched.group_key,
          title: matched.title,
          color: matched.color,
          originPatterns,
          assertAuthorized: input.assertAuthorized,
        });
        matched.origin_patterns = [...record.origin_patterns];
        matched.updated_at = record.updated_at;
        return { track: "native", group: matched, created: false };
      }

      const { record, created } = await upsertVirtualMetadata({
        groupKey,
        title: matched?.title ?? title,
        color,
        originPatterns,
        assertAuthorized: input.assertAuthorized,
      });

      if (Number.isSafeInteger(input.tab_id) && (input.tab_id as number) > 0) {
        if (input.assertAuthorized) await input.assertAuthorized();
        const nativeGroupId = await api.tabs!.group!({ tabIds: [input.tab_id as number] });
        const updated = await api.tabGroups!.update!(nativeGroupId, {
          title: record.title,
          color: record.color,
        });
        const group: SemanticTabGroup = {
          group_key: groupKey,
          title: updated.title ?? record.title,
          color: normalizeTabGroupColor(updated.color, record.color),
          track: "native",
          native_group_id: nativeGroupId,
          window_id: Number.isSafeInteger(updated.windowId) ? (updated.windowId as number) : null,
          collapsed: Boolean(updated.collapsed),
          origin_patterns: [...record.origin_patterns],
          paired_tab_ids: [...record.paired_tab_ids],
          tab_ids: [input.tab_id as number],
          updated_at: record.updated_at,
        };
        return { track: "native", group, created };
      }

      return {
        track: "native",
        group: toVirtualSemanticGroup(record, tabs, "native"),
        created,
      };
    }

    const { record, created } = await upsertVirtualMetadata({
      groupKey,
      title,
      color,
      originPatterns,
      assertAuthorized: input.assertAuthorized,
    });
    const tabs = await queryAllTabsOrThrow();
    return {
      track: "virtual",
      group: toVirtualSemanticGroup(record, tabs, "virtual"),
      created,
    };
  }

  async function assignTabToGroupInternal(input: {
    tab_id: number;
    group: string;
    color?: TabGroupColor;
    origin_pattern?: string;
    is_paired?: boolean;
    assertAuthorized?: () => Promise<void>;
    onBrowserGrouped?: () => void;
  }): Promise<{ track: TabGroupTrack; group: SemanticTabGroup; tab_id: number }> {
    if (!Number.isSafeInteger(input.tab_id) || input.tab_id <= 0) {
      throw Object.assign(new Error("tab_id must be a positive safe integer"), {
        code: "invalid_request",
      });
    }
    const groupTitle = input.group.trim();
    const groupKey = normalizeGroupKey(groupTitle);
    const validatedPattern =
      input.origin_pattern !== undefined ? validateOriginPattern(input.origin_pattern) : undefined;
    const tab = await getTabOrThrow(input.tab_id);
    const derivedOrigin = originFromUrl(tab?.url);
    // Use the caller's explicit path/origin pattern when supplied; only derive
    // a bare origin when no explicit pattern was given.
    const originPatterns = sanitizeOriginPatterns(
      validatedPattern ? [validatedPattern] : derivedOrigin ? [derivedOrigin] : [],
    );
    const track = await detectTrack();

    if (track === "native") {
      const initialTabs = await queryAllTabsOrThrow();
      const existingGroups = await listNativeGroupsWithTabs(initialTabs);
      const matched = selectGroupBySelector(existingGroups, groupTitle, groupKey);
      if (input.assertAuthorized) await input.assertAuthorized();
      let nativeGroupId: number;
      if (matched && matched.native_group_id !== null) {
        nativeGroupId = await api.tabs!.group!({
          tabIds: [input.tab_id],
          groupId: matched.native_group_id,
        });
        // Tab is now in an already-named discoverable native group.
        input.onBrowserGrouped?.();
        if (input.color !== undefined && input.color !== matched.color) {
          // tabs.group is async; pairing may have been revoked while it ran.
          if (input.assertAuthorized) await input.assertAuthorized();
          await api.tabGroups!.update!(nativeGroupId, {
            title: matched.title,
            color: normalizeTabGroupColor(input.color),
          });
        }
      } else {
        nativeGroupId = await api.tabs!.group!({ tabIds: [input.tab_id] });
        // tabs.group is async; re-check pairing before the follow-up rename.
        if (input.assertAuthorized) await input.assertAuthorized();
        await api.tabGroups!.update!(nativeGroupId, {
          title: matched?.title ?? groupTitle,
          color: normalizeTabGroupColor(input.color ?? matched?.color),
        });
        // Mark retained only AFTER naming the newly created native group succeeds,
        // so a failed update allows rollback of an unaddressable unnamed group.
        input.onBrowserGrouped?.();
      }

      // The browser tab-group calls above are asynchronous; pairing may have been
      // revoked while they were in flight. upsertVirtualMetadata re-checks inside
      // its lock before writing, so pass the guard through here as well.
      const targetKey = matched?.group_key ?? groupKey;
      const { record } = await upsertVirtualMetadata({
        groupKey: targetKey,
        title: matched?.title ?? groupTitle,
        color: input.color ?? matched?.color,
        originPatterns,
        pairedTabId: input.is_paired ? input.tab_id : undefined,
        memberTabId: input.tab_id,
        assertAuthorized: input.assertAuthorized,
      });

      const refreshedTabs = await queryAllTabsOrThrow();
      const refreshed = await listNativeGroupsWithTabs(refreshedTabs);
      const finalGroup =
        refreshed.find((candidate) => candidate.native_group_id === nativeGroupId) ?? {
          group_key: targetKey,
          title: record.title,
          color: record.color,
          track: "native" as const,
          native_group_id: nativeGroupId,
          window_id: Number.isSafeInteger(tab?.windowId) ? (tab!.windowId as number) : null,
          collapsed: false,
          origin_patterns: [...record.origin_patterns],
          paired_tab_ids: [...record.paired_tab_ids],
          tab_ids: [input.tab_id],
          updated_at: record.updated_at,
        };
      return { track: "native", group: finalGroup, tab_id: input.tab_id };
    }

    const { record } = await upsertVirtualMetadata({
      groupKey,
      title: groupTitle,
      color: input.color,
      originPatterns,
      pairedTabId: input.is_paired ? input.tab_id : undefined,
      memberTabId: input.tab_id,
      assertAuthorized: input.assertAuthorized,
      verifyBeforeWrite: async () => {
        await getTabOrThrow(input.tab_id);
      },
    });
    input.onBrowserGrouped?.();
    const tabs = await queryAllTabsOrThrow();
    const semanticGroup = toVirtualSemanticGroup(record, tabs, "virtual");
    return { track: "virtual", group: semanticGroup, tab_id: input.tab_id };
  }

  function assignTabToGroup(input: {
    tab_id: number;
    group: string;
    color?: TabGroupColor;
    origin_pattern?: string;
    is_paired?: boolean;
    assertAuthorized?: () => Promise<void>;
  }): Promise<{ track: TabGroupTrack; group: SemanticTabGroup; tab_id: number }> {
    return assignTabToGroupInternal(input);
  }

  async function resolveTabInGroup(input: {
    group: string;
    paired_tab_id?: number | null;
    url_hint?: string;
    title_hint?: string;
    create_if_missing?: boolean;
    color?: TabGroupColor;
    onCreated?: (tab: BrowserTabLike) => void;
    assertAuthorized?: () => Promise<void>;
  }): Promise<TabGroupResolution> {
    const groupTitle = input.group.trim();
    const groupKey = normalizeGroupKey(groupTitle);
    const validatedUrlHint = input.url_hint !== undefined ? validateHttpUrlHint(input.url_hint) : undefined;
    const normalizedTitleHint = input.title_hint?.trim().toLowerCase() || undefined;
    // A find-or-create request is for a destination, unlike exploratory
    // lookup where a nearby page may still be useful. A paired tab at a
    // different URL must not shadow an exact match or a missing destination.
    const exactDestination = input.create_if_missing === true && validatedUrlHint !== undefined;
    const pairedTabId =
      Number.isSafeInteger(input.paired_tab_id) && (input.paired_tab_id as number) > 0
        ? (input.paired_tab_id as number)
        : null;

    // Single consistent tab snapshot used for BOTH group membership and candidate matching.
    // Fails closed if tabs.query({}) rejects so create_if_missing never spawns duplicates.
    const allTabs = await queryAllTabsOrThrow();
    const { track, groups } = await listGroupsWithTabs(allTabs);
    // Virtual/origin-inferred membership skips tabs whose URL is unreadable under
    // activeTab, so those tabs never enter groupTabs and cannot set metadataUnavailable
    // in the hint loop below. Treat them as uncertain members to avoid creating a
    // duplicate tab when create_if_missing is explicitly allowed.
    const originInferenceUncertain = (group: SemanticTabGroup | null): boolean =>
      group !== null &&
      group.native_group_id === null &&
      group.origin_patterns.length > 0 &&
      allTabs.some((tab) => typeof tab.url !== "string" || tab.url.length === 0);
    let group = selectGroupBySelector(groups, groupTitle, groupKey);

    const tabsById = new Map<number, BrowserTabLike>();
    for (const tab of allTabs) {
      if (Number.isSafeInteger(tab.id) && (tab.id as number) > 0) {
        tabsById.set(tab.id as number, tab);
      }
    }

    let metadataUnavailable = originInferenceUncertain(group);

    if (group !== null) {
      // Priority 1: currently paired tab in matching group (exact_tab_binding preserved).
      if (
        pairedTabId !== null &&
        (group.paired_tab_ids.includes(pairedTabId) || group.tab_ids.includes(pairedTabId))
      ) {
        const pairedTab = tabsById.get(pairedTabId) ?? (allTabs.length === 0 ? await getTabSafe(pairedTabId) : null);
        if (pairedTab !== null && (!exactDestination || urlMatchesHint(pairedTab.url, validatedUrlHint!) === 3)) {
          return {
            group,
            track,
            matched_by: "paired_tab",
            tab_id: pairedTabId,
            url: pairedTab.url ?? null,
            title: pairedTab.title ?? null,
            requires_explicit_pairing: false,
            created: false,
          };
        }
      }

      // Gather live candidate tabs inside the matching group from the same snapshot.
      const groupTabs: BrowserTabLike[] = [];
      for (const tabId of group.tab_ids) {
        const candidate = tabsById.get(tabId);
        if (candidate) groupTabs.push(candidate);
      }

      // Priority 2: matching origin / URL hint within the group.
      if (validatedUrlHint !== undefined && groupTabs.length > 0) {
        let bestTab: BrowserTabLike | null = null;
        let bestScore = 0;
        for (const tab of groupTabs) {
          if (typeof tab.url !== "string" || tab.url.length === 0) {
            metadataUnavailable = true;
            continue;
          }
          if (exactDestination && (tab.url === "about:blank" || tab.url.startsWith("chrome://newtab"))) {
            // A just-created tab may not have committed its navigation yet.
            metadataUnavailable = true;
            continue;
          }
          const score = urlMatchesHint(tab.url, validatedUrlHint);
          if (exactDestination && score !== 3) continue;
          if (score > bestScore || (score === bestScore && score > 0 && tab.active && !bestTab?.active)) {
            bestScore = score;
            bestTab = tab;
          }
        }
        if (bestTab && Number.isSafeInteger(bestTab.id)) {
          const resolvedId = bestTab.id as number;
          return {
            group,
            track,
            matched_by: "origin_hint",
            tab_id: resolvedId,
            url: bestTab.url ?? null,
            title: bestTab.title ?? null,
            requires_explicit_pairing: resolvedId !== pairedTabId,
            created: false,
          };
        }
      }

      // Priority 3: matching title hint within the group.
      if (!exactDestination && normalizedTitleHint !== undefined && groupTabs.length > 0) {
        let sawUnreadableTitle = false;
        const matchingTabs: BrowserTabLike[] = [];
        for (const tab of groupTabs) {
          if (typeof tab.title !== "string" || tab.title.length === 0) {
            sawUnreadableTitle = true;
            continue;
          }
          if (tab.title.toLowerCase().includes(normalizedTitleHint)) {
            matchingTabs.push(tab);
          }
        }
        if (sawUnreadableTitle) metadataUnavailable = true;
        const titleMatch = matchingTabs.find((tab) => tab.active) ?? matchingTabs[0];
        if (titleMatch && Number.isSafeInteger(titleMatch.id)) {
          const resolvedId = titleMatch.id as number;
          return {
            group,
            track,
            matched_by: "title_hint",
            tab_id: resolvedId,
            url: titleMatch.url ?? null,
            title: titleMatch.title ?? null,
            requires_explicit_pairing: resolvedId !== pairedTabId,
            created: false,
          };
        }
      }

      // Priority 4: any existing tab in the group (only when no unmatched hint was specified).
      if (validatedUrlHint === undefined && normalizedTitleHint === undefined && groupTabs.length > 0) {
        const fallbackTab = groupTabs.find((tab) => tab.active) ?? groupTabs[0]!;
        if (Number.isSafeInteger(fallbackTab.id)) {
          const resolvedId = fallbackTab.id as number;
          return {
            group,
            track,
            matched_by: "group_tab",
            tab_id: resolvedId,
            url: fallbackTab.url ?? null,
            title: fallbackTab.title ?? null,
            requires_explicit_pairing: resolvedId !== pairedTabId,
            created: false,
          };
        }
      }
    }

    // Priority 5: create & assign a new tab inside the group when explicitly requested,
    // UNLESS existing group members have unreadable metadata under activeTab (preventing duplicates).
    if (
      input.create_if_missing === true &&
      !metadataUnavailable &&
      validatedUrlHint !== undefined &&
      typeof api.tabs?.create === "function"
    ) {
      if (input.assertAuthorized) await input.assertAuthorized();
      const createdTab = await api.tabs.create({ url: validatedUrlHint, active: false });
      if (!Number.isSafeInteger(createdTab.id) || (createdTab.id as number) <= 0) {
        throw Object.assign(new Error("browser did not return an id for the created tab"), {
          code: "tab_group_create_failed",
        });
      }
      const createdTabId = createdTab.id as number;
      input.onCreated?.(createdTab);
      let groupedInBrowser = false;
      try {
        const assigned = await assignTabToGroupInternal({
          tab_id: createdTabId,
          group: group?.group_key ?? groupTitle,
          color: input.color,
          origin_pattern: originFromUrl(validatedUrlHint) ?? undefined,
          is_paired: false,
          assertAuthorized: input.assertAuthorized,
          onBrowserGrouped: () => {
            groupedInBrowser = true;
          },
        });
        // tabs.create may return an empty URL, a provisional URL, or the
        // requested URL before a redirect. Read back the actual tab after
        // assigning it. Retain a pending tab without reporting false success.
        const live = await getTabSafe(createdTabId);
        if (input.assertAuthorized) await input.assertAuthorized();
        const confirmed = live !== null && live.id === createdTabId &&
          live.windowId === createdTab.windowId && assigned.group.tab_ids.includes(createdTabId) &&
          (assigned.group.native_group_id === null || live.groupId === assigned.group.native_group_id) &&
          urlMatchesHint(live.url, validatedUrlHint) === 3;
        return {
          group: assigned.group,
          track: assigned.group.track,
          matched_by: confirmed ? "created_tab" : "none",
          tab_id: createdTabId,
          url: confirmed ? validatedUrlHint : null,
          title: confirmed ? live.title ?? null : null,
          requires_explicit_pairing: true,
          created: true,
          ...(!confirmed ? { metadata_unavailable: true } : {}),
        };
      } catch (error) {
        if (!groupedInBrowser && typeof api.tabs?.remove === "function") {
          await api.tabs.remove(createdTabId).catch(() => {});
        }
        throw error;
      }
    }

    if (group === null) {
      const ensured = await ensureGroup({
        title: groupTitle,
        color: input.color,
        origin_patterns: validatedUrlHint ? [originFromUrl(validatedUrlHint)!].filter(Boolean) : [],
        assertAuthorized: input.assertAuthorized,
      });
      group = ensured.group;
    }

    return {
      group,
      track: group.track,
      matched_by: "none",
      tab_id: null,
      url: null,
      title: null,
      requires_explicit_pairing: true,
      created: false,
      ...(metadataUnavailable ? { metadata_unavailable: true } : {}),
    };
  }

  function removeTabFromVirtualGroups(tabId: number): Promise<void> {
    if (!Number.isSafeInteger(tabId) || tabId <= 0) return Promise.resolve();
    return withStoreLock(async () => {
      const store = await readVirtualStore();
      let changed = false;
      for (const record of Object.values(store)) {
        const filteredPaired = record.paired_tab_ids.filter((id) => id !== tabId);
        const filteredMembers = record.member_tab_ids.filter((id) => id !== tabId);
        if (
          filteredPaired.length !== record.paired_tab_ids.length ||
          filteredMembers.length !== record.member_tab_ids.length
        ) {
          record.paired_tab_ids = filteredPaired;
          record.member_tab_ids = filteredMembers;
          record.updated_at = now();
          changed = true;
        }
      }
      if (changed) {
        await writeVirtualStore(store);
      }
    });
  }

  return {
    detectTrack,
    listGroups,
    listTaskGroups,
    resolveExistingTaskTab,
    ensureGroup,
    assignTabToGroup,
    resolveTabInGroup,
    removeTabFromVirtualGroups,
  };
}
