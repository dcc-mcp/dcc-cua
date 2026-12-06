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

export function isTabGroupColor(value: unknown): value is TabGroupColor {
  return typeof value === "string" && COLOR_SET.has(value);
}

export function normalizeTabGroupColor(value: unknown, fallback: TabGroupColor = "grey"): TabGroupColor {
  return isTabGroupColor(value) ? value : fallback;
}

export function normalizeGroupKey(raw: string): string {
  const trimmed = raw.trim();
  if (trimmed.length === 0 || trimmed.length > MAX_TAB_GROUP_TITLE_CHARS || CONTROL_CHAR_RE.test(trimmed)) {
    throw Object.assign(
      new Error(`tab group name must be 1..${MAX_TAB_GROUP_TITLE_CHARS} printable characters`),
      { code: "invalid_request" },
    );
  }
  const slug = trimmed
    .toLowerCase()
    .replace(/[^a-z0-9\u4e00-\u9fff]+/gu, "-")
    .replace(/^-+|-+$/gu, "")
    .slice(0, MAX_TAB_GROUP_KEY_CHARS);
  return slug.length > 0 ? slug : trimmed.toLowerCase().slice(0, MAX_TAB_GROUP_KEY_CHARS);
}

export function validateHttpUrlHint(raw: string): string {
  if (raw.length === 0 || raw.length > MAX_TAB_GROUP_URL_HINT_CHARS) {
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
  return parsed.href;
}

function sanitizeOriginPatterns(patterns: unknown): string[] {
  if (!Array.isArray(patterns)) return [];
  const seen = new Set<string>();
  const result: string[] = [];
  for (const entry of patterns) {
    if (typeof entry !== "string") continue;
    const trimmed = entry.trim();
    if (
      trimmed.length === 0 ||
      trimmed.length > MAX_TAB_GROUP_ORIGIN_PATTERN_CHARS ||
      CONTROL_CHAR_RE.test(trimmed)
    ) {
      continue;
    }
    if (!seen.has(trimmed)) {
      seen.add(trimmed);
      result.push(trimmed);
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

function parseVirtualStore(raw: unknown): Record<string, VirtualTabGroupRecord> {
  if (!isObject(raw)) return {};
  const result: Record<string, VirtualTabGroupRecord> = {};
  for (const [key, entry] of Object.entries(raw)) {
    if (!isObject(entry)) continue;
    if (typeof entry.title !== "string" || entry.title.trim().length === 0) continue;
    let normalizedKey: string;
    try {
      normalizedKey = normalizeGroupKey(typeof entry.group_key === "string" ? entry.group_key : key);
    } catch {
      continue;
    }
    result[normalizedKey] = {
      group_key: normalizedKey,
      title: entry.title.trim().slice(0, MAX_TAB_GROUP_TITLE_CHARS),
      color: normalizeTabGroupColor(entry.color),
      origin_patterns: sanitizeOriginPatterns(entry.origin_patterns),
      paired_tab_ids: sanitizeTabIds(entry.paired_tab_ids),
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
    if (hint.pathname !== "/" && candidate.pathname.startsWith(hint.pathname)) return 2;
    return 1;
  } catch {
    return 0;
  }
}

export type TabGroupsController = {
  detectTrack(): Promise<TabGroupTrack>;
  listGroups(): Promise<{ track: TabGroupTrack; groups: SemanticTabGroup[] }>;
  ensureGroup(input: {
    title: string;
    color?: TabGroupColor;
    origin_patterns?: string[];
    tab_id?: number;
  }): Promise<{ track: TabGroupTrack; group: SemanticTabGroup; created: boolean }>;
  assignTabToGroup(input: {
    tab_id: number;
    group: string;
    color?: TabGroupColor;
    origin_pattern?: string;
    is_paired?: boolean;
  }): Promise<{ track: TabGroupTrack; group: SemanticTabGroup; tab_id: number }>;
  resolveTabInGroup(input: {
    group: string;
    paired_tab_id?: number | null;
    url_hint?: string;
    title_hint?: string;
    create_if_missing?: boolean;
    color?: TabGroupColor;
  }): Promise<TabGroupResolution>;
  removeTabFromVirtualGroups(tabId: number): Promise<void>;
};

export function createTabGroupsController(api: TabGroupsBrowserApi): TabGroupsController {
  const now = api.now ?? (() => Date.now());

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
    if (typeof api.storage?.local?.get !== "function") return {};
    const stored = await api.storage.local.get(VIRTUAL_TAB_GROUPS_STORAGE_KEY);
    return parseVirtualStore(stored?.[VIRTUAL_TAB_GROUPS_STORAGE_KEY]);
  }

  async function writeVirtualStore(store: Record<string, VirtualTabGroupRecord>): Promise<void> {
    if (typeof api.storage?.local?.set !== "function") return;
    await api.storage.local.set({ [VIRTUAL_TAB_GROUPS_STORAGE_KEY]: store });
  }

  async function queryAllTabsSafe(): Promise<BrowserTabLike[]> {
    if (typeof api.tabs?.query !== "function") return [];
    try {
      return await api.tabs.query({});
    } catch {
      return [];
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
  ): SemanticTabGroup {
    const tabIds = new Set<number>(record.paired_tab_ids);
    for (const tab of knownTabs) {
      if (!Number.isSafeInteger(tab.id) || (tab.id as number) <= 0) continue;
      const origin = originFromUrl(tab.url);
      if (origin && record.origin_patterns.some((pattern) => origin === pattern || (tab.url ?? "").startsWith(pattern))) {
        tabIds.add(tab.id as number);
      }
    }
    return {
      group_key: record.group_key,
      title: record.title,
      color: record.color,
      track: "virtual",
      native_group_id: null,
      window_id: null,
      collapsed: false,
      origin_patterns: [...record.origin_patterns],
      paired_tab_ids: [...record.paired_tab_ids],
      tab_ids: [...tabIds],
      updated_at: record.updated_at,
    };
  }

  async function listNativeGroups(): Promise<SemanticTabGroup[]> {
    const [nativeGroups, tabs, virtualStore] = await Promise.all([
      api.tabGroups!.query!({}),
      queryAllTabsSafe(),
      readVirtualStore(),
    ]);
    const tabsByGroup = new Map<number, number[]>();
    for (const tab of tabs) {
      if (
        Number.isSafeInteger(tab.id) &&
        (tab.id as number) > 0 &&
        Number.isSafeInteger(tab.groupId) &&
        (tab.groupId as number) >= 0
      ) {
        const list = tabsByGroup.get(tab.groupId as number) ?? [];
        list.push(tab.id as number);
        tabsByGroup.set(tab.groupId as number, list);
      }
    }
    const groups: SemanticTabGroup[] = [];
    for (const nativeGroup of nativeGroups) {
      const title = (nativeGroup.title ?? "").trim() || `group-${nativeGroup.id}`;
      let groupKey: string;
      try {
        groupKey = normalizeGroupKey(title);
      } catch {
        groupKey = `group-${nativeGroup.id}`;
      }
      const meta = virtualStore[groupKey];
      const nativeTabIds = tabsByGroup.get(nativeGroup.id) ?? [];
      const pairedTabIds = (meta?.paired_tab_ids ?? []).filter((id) => nativeTabIds.includes(id));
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
        tab_ids: nativeTabIds,
        updated_at: meta?.updated_at ?? now(),
      });
    }
    return groups;
  }

  async function listGroups(): Promise<{ track: TabGroupTrack; groups: SemanticTabGroup[] }> {
    const track = await detectTrack();
    if (track === "native") {
      return { track, groups: await listNativeGroups() };
    }
    const [store, tabs] = await Promise.all([readVirtualStore(), queryAllTabsSafe()]);
    const groups = Object.values(store)
      .sort((a, b) => a.group_key.localeCompare(b.group_key))
      .map((record) => toVirtualSemanticGroup(record, tabs));
    return { track, groups };
  }

  async function upsertVirtualMetadata(input: {
    groupKey: string;
    title: string;
    color?: TabGroupColor;
    originPatterns?: string[];
    pairedTabId?: number;
  }): Promise<{ record: VirtualTabGroupRecord; created: boolean }> {
    const store = await readVirtualStore();
    const existing = store[input.groupKey];
    const timestamp = now();
    const record: VirtualTabGroupRecord = {
      group_key: input.groupKey,
      title: input.title.trim().slice(0, MAX_TAB_GROUP_TITLE_CHARS),
      color: input.color ?? existing?.color ?? "grey",
      origin_patterns: mergeUniqueStrings(existing?.origin_patterns ?? [], input.originPatterns ?? []),
      paired_tab_ids:
        input.pairedTabId !== undefined
          ? mergeUniqueTabIds(existing?.paired_tab_ids ?? [], [input.pairedTabId])
          : [...(existing?.paired_tab_ids ?? [])],
      updated_at: timestamp,
    };
    store[input.groupKey] = record;
    await writeVirtualStore(store);
    return { record, created: existing === undefined };
  }

  async function ensureGroup(input: {
    title: string;
    color?: TabGroupColor;
    origin_patterns?: string[];
    tab_id?: number;
  }): Promise<{ track: TabGroupTrack; group: SemanticTabGroup; created: boolean }> {
    const title = input.title.trim();
    const groupKey = normalizeGroupKey(title);
    const color = input.color !== undefined ? normalizeTabGroupColor(input.color) : undefined;
    const originPatterns = sanitizeOriginPatterns(input.origin_patterns ?? []);
    const track = await detectTrack();

    if (track === "native") {
      const existingGroups = await listNativeGroups();
      const matched = existingGroups.find(
        (candidate) => candidate.group_key === groupKey || candidate.title.toLowerCase() === title.toLowerCase(),
      );
      if (matched && matched.native_group_id !== null) {
        if (color !== undefined && color !== matched.color) {
          await api.tabGroups!.update!(matched.native_group_id, { title: matched.title, color });
          matched.color = color;
        }
        const { record } = await upsertVirtualMetadata({
          groupKey: matched.group_key,
          title: matched.title,
          color: matched.color,
          originPatterns,
        });
        matched.origin_patterns = [...record.origin_patterns];
        matched.updated_at = record.updated_at;
        return { track: "native", group: matched, created: false };
      }

      const { record } = await upsertVirtualMetadata({
        groupKey,
        title,
        color: color ?? "grey",
        originPatterns,
      });

      if (Number.isSafeInteger(input.tab_id) && (input.tab_id as number) > 0) {
        const nativeGroupId = await api.tabs!.group!({ tabIds: [input.tab_id as number] });
        const updated = await api.tabGroups!.update!(nativeGroupId, {
          title,
          color: record.color,
        });
        const group: SemanticTabGroup = {
          group_key: groupKey,
          title: updated.title ?? title,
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
        return { track: "native", group, created: true };
      }

      // Native browser APIs cannot create an empty tab group without a tabId;
      // persist logical metadata so subsequent assign/resolve creates the native group.
      const tabs = await queryAllTabsSafe();
      return {
        track: "native",
        group: {
          ...toVirtualSemanticGroup(record, tabs),
          track: "native",
        },
        created: true,
      };
    }

    const { record, created } = await upsertVirtualMetadata({
      groupKey,
      title,
      color,
      originPatterns,
    });
    const tabs = await queryAllTabsSafe();
    return {
      track: "virtual",
      group: toVirtualSemanticGroup(record, tabs),
      created,
    };
  }

  async function assignTabToGroup(input: {
    tab_id: number;
    group: string;
    color?: TabGroupColor;
    origin_pattern?: string;
    is_paired?: boolean;
  }): Promise<{ track: TabGroupTrack; group: SemanticTabGroup; tab_id: number }> {
    if (!Number.isSafeInteger(input.tab_id) || input.tab_id <= 0) {
      throw Object.assign(new Error("tab_id must be a positive safe integer"), {
        code: "invalid_request",
      });
    }
    const groupTitle = input.group.trim();
    const groupKey = normalizeGroupKey(groupTitle);
    const tab = await getTabSafe(input.tab_id);
    const derivedOrigin = originFromUrl(tab?.url);
    const originPatterns = sanitizeOriginPatterns([
      ...(input.origin_pattern ? [input.origin_pattern] : []),
      ...(derivedOrigin ? [derivedOrigin] : []),
    ]);
    const track = await detectTrack();

    if (track === "native") {
      const existingGroups = await listNativeGroups();
      const matched = existingGroups.find(
        (candidate) => candidate.group_key === groupKey || candidate.title.toLowerCase() === groupTitle.toLowerCase(),
      );
      let nativeGroupId: number;
      if (matched && matched.native_group_id !== null) {
        nativeGroupId = await api.tabs!.group!({
          tabIds: [input.tab_id],
          groupId: matched.native_group_id,
        });
        if (input.color !== undefined && input.color !== matched.color) {
          await api.tabGroups!.update!(nativeGroupId, {
            title: matched.title,
            color: normalizeTabGroupColor(input.color),
          });
        }
      } else {
        nativeGroupId = await api.tabs!.group!({ tabIds: [input.tab_id] });
        await api.tabGroups!.update!(nativeGroupId, {
          title: groupTitle,
          color: normalizeTabGroupColor(input.color),
        });
      }

      const { record } = await upsertVirtualMetadata({
        groupKey,
        title: matched?.title ?? groupTitle,
        color: input.color ?? matched?.color,
        originPatterns,
        pairedTabId: input.is_paired ? input.tab_id : undefined,
      });

      const refreshed = await listNativeGroups();
      const finalGroup =
        refreshed.find((candidate) => candidate.native_group_id === nativeGroupId) ?? {
          group_key: groupKey,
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
    });
    // In virtual mode, also remember non-paired assigned tabs via store only when paired,
    // and include input.tab_id in returned tab_ids.
    const tabs = await queryAllTabsSafe();
    const semanticGroup = toVirtualSemanticGroup(record, tabs);
    if (!semanticGroup.tab_ids.includes(input.tab_id)) {
      semanticGroup.tab_ids.push(input.tab_id);
    }
    return { track: "virtual", group: semanticGroup, tab_id: input.tab_id };
  }

  async function resolveTabInGroup(input: {
    group: string;
    paired_tab_id?: number | null;
    url_hint?: string;
    title_hint?: string;
    create_if_missing?: boolean;
    color?: TabGroupColor;
  }): Promise<TabGroupResolution> {
    const groupTitle = input.group.trim();
    const groupKey = normalizeGroupKey(groupTitle);
    const validatedUrlHint = input.url_hint !== undefined ? validateHttpUrlHint(input.url_hint) : undefined;
    const normalizedTitleHint = input.title_hint?.trim().toLowerCase() || undefined;
    const pairedTabId =
      Number.isSafeInteger(input.paired_tab_id) && (input.paired_tab_id as number) > 0
        ? (input.paired_tab_id as number)
        : null;

    const { track, groups } = await listGroups();
    let group =
      groups.find(
        (candidate) => candidate.group_key === groupKey || candidate.title.toLowerCase() === groupTitle.toLowerCase(),
      ) ?? null;

    const allTabs = await queryAllTabsSafe();
    const tabsById = new Map<number, BrowserTabLike>();
    for (const tab of allTabs) {
      if (Number.isSafeInteger(tab.id) && (tab.id as number) > 0) {
        tabsById.set(tab.id as number, tab);
      }
    }

    if (group !== null) {
      // Priority 1: currently paired tab in matching group (exact_tab_binding preserved).
      if (
        pairedTabId !== null &&
        (group.paired_tab_ids.includes(pairedTabId) || group.tab_ids.includes(pairedTabId))
      ) {
        const pairedTab = tabsById.get(pairedTabId) ?? (await getTabSafe(pairedTabId));
        if (pairedTab !== null || allTabs.length === 0) {
          return {
            group,
            track,
            matched_by: "paired_tab",
            tab_id: pairedTabId,
            url: pairedTab?.url ?? null,
            title: pairedTab?.title ?? null,
            requires_explicit_pairing: false,
            created: false,
          };
        }
      }

      // Gather live candidate tabs inside the matching group.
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
          const score = urlMatchesHint(tab.url, validatedUrlHint);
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
      if (normalizedTitleHint !== undefined && groupTabs.length > 0) {
        const titleMatch =
          groupTabs.find(
            (tab) => tab.active && (tab.title ?? "").toLowerCase().includes(normalizedTitleHint),
          ) ??
          groupTabs.find((tab) => (tab.title ?? "").toLowerCase().includes(normalizedTitleHint));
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

    // Priority 5: create & assign a new tab inside the group when explicitly requested.
    if (input.create_if_missing === true && validatedUrlHint !== undefined && typeof api.tabs?.create === "function") {
      const createdTab = await api.tabs.create({ url: validatedUrlHint, active: false });
      if (!Number.isSafeInteger(createdTab.id) || (createdTab.id as number) <= 0) {
        throw Object.assign(new Error("browser did not return an id for the created tab"), {
          code: "tab_group_create_failed",
        });
      }
      const createdTabId = createdTab.id as number;
      const assigned = await assignTabToGroup({
        tab_id: createdTabId,
        group: groupTitle,
        color: input.color,
        origin_pattern: originFromUrl(validatedUrlHint) ?? undefined,
        is_paired: false,
      });
      return {
        group: assigned.group,
        track: assigned.track,
        matched_by: "created_tab",
        tab_id: createdTabId,
        url: createdTab.url ?? validatedUrlHint,
        title: createdTab.title ?? null,
        requires_explicit_pairing: true,
        created: true,
      };
    }

    if (group === null) {
      const ensured = await ensureGroup({
        title: groupTitle,
        color: input.color,
        origin_patterns: validatedUrlHint ? [originFromUrl(validatedUrlHint)!].filter(Boolean) : [],
      });
      group = ensured.group;
    }

    return {
      group,
      track,
      matched_by: "none",
      tab_id: null,
      url: null,
      title: null,
      requires_explicit_pairing: true,
      created: false,
    };
  }

  async function removeTabFromVirtualGroups(tabId: number): Promise<void> {
    if (!Number.isSafeInteger(tabId) || tabId <= 0) return;
    const store = await readVirtualStore();
    let changed = false;
    for (const record of Object.values(store)) {
      const filtered = record.paired_tab_ids.filter((id) => id !== tabId);
      if (filtered.length !== record.paired_tab_ids.length) {
        record.paired_tab_ids = filtered;
        record.updated_at = now();
        changed = true;
      }
    }
    if (changed) {
      await writeVirtualStore(store);
    }
  }

  return {
    detectTrack,
    listGroups,
    ensureGroup,
    assignTabToGroup,
    resolveTabInGroup,
    removeTabFromVirtualGroups,
  };
}
