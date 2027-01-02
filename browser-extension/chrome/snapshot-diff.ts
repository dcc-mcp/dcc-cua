export type DiffableSnapshotRef = {
  ref: string;
  role: string;
  name: string;
  visibility?: string;
  frame?: string;
  actions?: readonly string[];
  states?: Record<string, unknown>;
};

export type DiffableAxNode = {
  node_id: string;
  role: string;
  name: string;
  value: string | null;
  backend_dom_node_id: number | null;
  focused: boolean;
  disabled: boolean;
  sensitive?: boolean;
};

export type StructuralDiffNodeSummary = {
  id: string;
  role: string;
  name: string;
};

export type StructuralDiffChange = {
  id: string;
  role: string;
  name: string;
  changes: string[];
};

export type StructuralTreeDiff = {
  base_snapshot_id: string | null;
  added: StructuralDiffNodeSummary[];
  changed: StructuralDiffChange[];
  removed: StructuralDiffNodeSummary[];
  unchanged_count: number;
  compact: string[];
};

export type SelectOptionCandidate = {
  index: number;
  value: string;
  label: string;
  disabled: boolean;
  selected: boolean;
};

const MAX_COMPACT_LINES = 64;
const MAX_LINE_CHARS = 160;
const MAX_LABEL_CHARS = 64;

/**
 * Strictly normalize boolean-like values from DOM, ARIA, or CDP AX properties.
 * Unlike `Boolean("false")`, string `"false"`, `"0"`, `"mixed"`, `0`, `null`,
 * and `undefined` always normalize to `false`.
 */
export function normalizeStrictBoolean(value: unknown): boolean {
  if (typeof value === "boolean") return value;
  if (typeof value === "number") return value === 1;
  if (typeof value === "string") {
    const trimmed = value.trim().toLowerCase();
    return trimmed === "true" || trimmed === "1";
  }
  return false;
}

function compactText(raw: unknown, maxChars = MAX_LABEL_CHARS): string {
  return String(raw ?? "")
    .replace(/\s+/gu, " ")
    .trim()
    .slice(0, maxChars);
}

function formatCompactLine(prefix: "+" | "~" | "-", id: string, role: string, name: string, detail?: string): string {
  const quotedName = name ? ` "${compactText(name, 48)}"` : "";
  const idPart = id ? `${id} ` : "";
  const suffix = detail ? ` [${detail}]` : "";
  return `${prefix}${idPart}${compactText(role, 32)}${quotedName}${suffix}`.slice(0, MAX_LINE_CHARS);
}

/**
 * Deterministically match a caller-supplied text or value query against enabled
 * `<option>` entries of a `<select>` control.
 *
 * Priority:
 * 1. Exact `option.value` match
 * 2. Exact normalized `option.label` match
 * 3. Case-insensitive exact `option.value` or `option.label` match
 * 4. Case-insensitive prefix match on `option.label`
 * 5. Case-insensitive substring match on `option.label`
 */
export function matchSelectOption(
  options: readonly SelectOptionCandidate[],
  query: string,
): SelectOptionCandidate | null {
  const enabled = options.filter((opt) => !opt.disabled);
  if (enabled.length === 0) return null;

  const trimmed = query.replace(/\s+/gu, " ").trim();
  const lower = trimmed.toLowerCase();

  for (const opt of enabled) {
    if (opt.value === query) return opt;
  }
  if (trimmed.length > 0) {
    for (const opt of enabled) {
      if (opt.value.trim() === trimmed) return opt;
    }
    for (const opt of enabled) {
      if (opt.label.replace(/\s+/gu, " ").trim() === trimmed) return opt;
    }
    for (const opt of enabled) {
      if (
        opt.value.trim().toLowerCase() === lower ||
        opt.label.replace(/\s+/gu, " ").trim().toLowerCase() === lower
      ) {
        return opt;
      }
    }
    for (const opt of enabled) {
      if (opt.label.replace(/\s+/gu, " ").trim().toLowerCase().startsWith(lower)) {
        return opt;
      }
    }
    for (const opt of enabled) {
      if (opt.label.replace(/\s+/gu, " ").trim().toLowerCase().includes(lower)) {
        return opt;
      }
    }
  }
  return null;
}

function semanticIdentityKey(node: DiffableSnapshotRef, occurrence: number): string {
  const role = compactText(node.role, 32);
  const name = compactText(node.name, 96);
  const frame = compactText(node.frame ?? "main", 32);
  return `${frame}|${role}|${name}|#${occurrence}`;
}

function buildSemanticKeyedMap(nodes: readonly DiffableSnapshotRef[]): Map<string, DiffableSnapshotRef> {
  const counts = new Map<string, number>();
  const map = new Map<string, DiffableSnapshotRef>();
  for (const node of nodes) {
    const base = `${compactText(node.frame ?? "main", 32)}|${compactText(node.role, 32)}|${compactText(node.name, 96)}`;
    const next = (counts.get(base) ?? 0) + 1;
    counts.set(base, next);
    map.set(semanticIdentityKey(node, next), node);
  }
  return map;
}

/**
 * Compute a compact structural diff (`+added / ~changed / -removed`) between two
 * DOM semantic snapshots so callers can inspect deltas without re-reading every
 * unchanged control. Sensitive fields never emit values in diff summaries.
 */
export function computeSemanticSnapshotDiff(
  previous: readonly DiffableSnapshotRef[],
  current: readonly DiffableSnapshotRef[],
  baseSnapshotId: string | null = null,
): StructuralTreeDiff {
  const prevMap = buildSemanticKeyedMap(previous);
  const currMap = buildSemanticKeyedMap(current);

  const added: StructuralDiffNodeSummary[] = [];
  const changed: StructuralDiffChange[] = [];
  const removed: StructuralDiffNodeSummary[] = [];
  const compact: string[] = [];
  let unchangedCount = 0;

  for (const [key, node] of currMap) {
    const prior = prevMap.get(key);
    if (!prior) {
      added.push({ id: node.ref, role: node.role, name: node.name });
      if (compact.length < MAX_COMPACT_LINES) {
        compact.push(formatCompactLine("+", node.ref, node.role, node.name));
      }
      continue;
    }

    const deltas: string[] = [];
    const prevVis = prior.visibility ?? "";
    const currVis = node.visibility ?? "";
    if (prevVis !== currVis) {
      deltas.push(`visibility=${prevVis}->${currVis}`);
    }

    const prevFocused = normalizeStrictBoolean(prior.states?.focused);
    const currFocused = normalizeStrictBoolean(node.states?.focused);
    if (prevFocused !== currFocused) {
      deltas.push(`focused=${prevFocused}->${currFocused}`);
    }

    const prevDisabled = normalizeStrictBoolean(prior.states?.disabled);
    const currDisabled = normalizeStrictBoolean(node.states?.disabled);
    if (prevDisabled !== currDisabled) {
      deltas.push(`disabled=${prevDisabled}->${currDisabled}`);
    }

    const sensitive = normalizeStrictBoolean(node.states?.sensitive) || normalizeStrictBoolean(prior.states?.sensitive);
    if (!sensitive) {
      const prevSel = prior.states?.selected_option ?? null;
      const currSel = node.states?.selected_option ?? null;
      if (prevSel !== currSel) {
        deltas.push(
          `selected_option=${compactText(prevSel ?? "", 32)}->${compactText(currSel ?? "", 32)}`,
        );
      }
    }

    const prevActions = Array.isArray(prior.actions) ? prior.actions.join(",") : "";
    const currActions = Array.isArray(node.actions) ? node.actions.join(",") : "";
    if (prevActions !== currActions) {
      deltas.push(`actions=${prevActions}->${currActions}`);
    }

    if (deltas.length > 0) {
      changed.push({ id: node.ref, role: node.role, name: node.name, changes: deltas });
      if (compact.length < MAX_COMPACT_LINES) {
        compact.push(formatCompactLine("~", node.ref, node.role, node.name, deltas.join(", ")));
      }
    } else {
      unchangedCount += 1;
    }
  }

  for (const [key, prior] of prevMap) {
    if (!currMap.has(key)) {
      removed.push({ id: prior.ref, role: prior.role, name: prior.name });
      if (compact.length < MAX_COMPACT_LINES) {
        compact.push(formatCompactLine("-", "", prior.role, prior.name));
      }
    }
  }

  return {
    base_snapshot_id: baseSnapshotId,
    added,
    changed,
    removed,
    unchanged_count: unchangedCount,
    compact,
  };
}

function axIdentityKey(node: DiffableAxNode, counts: Map<string, number>): string {
  if (typeof node.backend_dom_node_id === "number" && Number.isSafeInteger(node.backend_dom_node_id)) {
    const base = `dom:${node.backend_dom_node_id}:${compactText(node.role, 32)}`;
    const n = (counts.get(base) ?? 0) + 1;
    counts.set(base, n);
    return `${base}#${n}`;
  }
  const base = `ax:${compactText(node.role, 32)}|${compactText(node.name, 96)}`;
  const n = (counts.get(base) ?? 0) + 1;
  counts.set(base, n);
  return `${base}#${n}`;
}

/**
 * Compute a compact structural diff (`+added / ~changed / -removed`) between two
 * pruned CDP accessibility trees.
 */
export function computeAxTreeDiff(
  previous: readonly DiffableAxNode[],
  current: readonly DiffableAxNode[],
  baseSnapshotId: string | null = null,
): StructuralTreeDiff {
  const prevCounts = new Map<string, number>();
  const prevMap = new Map<string, DiffableAxNode>();
  for (const node of previous) {
    prevMap.set(axIdentityKey(node, prevCounts), node);
  }

  const currCounts = new Map<string, number>();
  const currMap = new Map<string, DiffableAxNode>();
  for (const node of current) {
    currMap.set(axIdentityKey(node, currCounts), node);
  }

  const added: StructuralDiffNodeSummary[] = [];
  const changed: StructuralDiffChange[] = [];
  const removed: StructuralDiffNodeSummary[] = [];
  const compact: string[] = [];
  let unchangedCount = 0;

  for (const [key, node] of currMap) {
    const prior = prevMap.get(key);
    if (!prior) {
      added.push({ id: node.node_id, role: node.role, name: node.name });
      if (compact.length < MAX_COMPACT_LINES) {
        compact.push(formatCompactLine("+", node.node_id, node.role, node.name));
      }
      continue;
    }

    const deltas: string[] = [];
    if (prior.name !== node.name) {
      deltas.push(`name=${compactText(prior.name, 32)}->${compactText(node.name, 32)}`);
    }
    const prevFocused = normalizeStrictBoolean(prior.focused);
    const currFocused = normalizeStrictBoolean(node.focused);
    if (prevFocused !== currFocused) {
      deltas.push(`focused=${prevFocused}->${currFocused}`);
    }
    const prevDisabled = normalizeStrictBoolean(prior.disabled);
    const currDisabled = normalizeStrictBoolean(node.disabled);
    if (prevDisabled !== currDisabled) {
      deltas.push(`disabled=${prevDisabled}->${currDisabled}`);
    }
    const sensitive =
      normalizeStrictBoolean(prior.sensitive) ||
      normalizeStrictBoolean(node.sensitive) ||
      /password|passcode|otp|secret/iu.test(node.name);
    if (!sensitive && prior.value !== node.value) {
      deltas.push(`value=${compactText(prior.value ?? "", 32)}->${compactText(node.value ?? "", 32)}`);
    }

    if (deltas.length > 0) {
      changed.push({ id: node.node_id, role: node.role, name: node.name, changes: deltas });
      if (compact.length < MAX_COMPACT_LINES) {
        compact.push(formatCompactLine("~", node.node_id, node.role, node.name, deltas.join(", ")));
      }
    } else {
      unchangedCount += 1;
    }
  }

  for (const [key, prior] of prevMap) {
    if (!currMap.has(key)) {
      removed.push({ id: prior.node_id, role: prior.role, name: prior.name });
      if (compact.length < MAX_COMPACT_LINES) {
        compact.push(formatCompactLine("-", "", prior.role, prior.name));
      }
    }
  }

  return {
    base_snapshot_id: baseSnapshotId,
    added,
    changed,
    removed,
    unchanged_count: unchangedCount,
    compact,
  };
}
