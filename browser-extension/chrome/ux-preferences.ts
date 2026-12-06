export type OverlayCharacterMode = "fold_dango" | "voxy" | "minimal";
export type DynamicIslandMode = "auto" | "always" | "off";
export type ActionPaceMode = "fast" | "smooth" | "showcase";

export interface ExtensionUxPreferences {
  character: OverlayCharacterMode;
  islandMode: DynamicIslandMode;
  pace: ActionPaceMode;
  humanYield: boolean;
  showFrameBorder: boolean;
}

export const UX_PREFERENCES_STORAGE_KEY = "dcc_cua_ux_prefs_v1";
export const POLICY_DRAFTS_STORAGE_KEY = "dcc_cua_policy_drafts_v1";

export const DEFAULT_UX_PREFERENCES: ExtensionUxPreferences = {
  character: "fold_dango",
  islandMode: "auto",
  pace: "fast",
  humanYield: true,
  showFrameBorder: false,
};

export const PACE_LEAD_IN_MS: Record<ActionPaceMode, number> = {
  fast: 0,
  smooth: 140,
  showcase: 280,
};

export type PolicyRuleAction =
  | "browser_extension_pair"
  | "browser_extension_navigate"
  | "browser_extension_set_input_files"
  | "click"
  | "type";

export const ALL_POLICY_ACTIONS: readonly PolicyRuleAction[] = [
  "browser_extension_pair",
  "browser_extension_navigate",
  "browser_extension_set_input_files",
  "click",
  "type",
] as const;

export interface PolicySiteDraft {
  id: string;
  origin: string;
  actions: PolicyRuleAction[];
  ttlHours: number | null;
  note?: string;
}

export interface SessionActionEntry {
  id: string;
  timestampMs: number;
  method: string;
  target: string;
  origin: string;
  status: "ok" | "paused" | "error";
}

export function normalizeUxPreferences(raw: unknown): ExtensionUxPreferences {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) {
    return { ...DEFAULT_UX_PREFERENCES };
  }
  const obj = raw as Record<string, unknown>;
  const character: OverlayCharacterMode =
    obj.character === "fold_dango" || obj.character === "voxy" || obj.character === "minimal"
      ? obj.character
      : DEFAULT_UX_PREFERENCES.character;
  const islandMode: DynamicIslandMode =
    obj.islandMode === "auto" || obj.islandMode === "always" || obj.islandMode === "off"
      ? obj.islandMode
      : DEFAULT_UX_PREFERENCES.islandMode;
  const pace: ActionPaceMode =
    obj.pace === "fast" || obj.pace === "smooth" || obj.pace === "showcase"
      ? obj.pace
      : DEFAULT_UX_PREFERENCES.pace;
  const humanYield =
    typeof obj.humanYield === "boolean" ? obj.humanYield : DEFAULT_UX_PREFERENCES.humanYield;
  const showFrameBorder =
    typeof obj.showFrameBorder === "boolean"
      ? obj.showFrameBorder
      : DEFAULT_UX_PREFERENCES.showFrameBorder;
  return { character, islandMode, pace, humanYield, showFrameBorder };
}

export function normalizePolicyOrigin(raw: string): string | null {
  const trimmed = raw.trim();
  if (!trimmed) return null;
  try {
    const parsed = new URL(trimmed.includes("://") ? trimmed : `https://${trimmed}`);
    if (parsed.protocol !== "https:" && parsed.protocol !== "http:") {
      return null;
    }
    return parsed.origin;
  } catch {
    return null;
  }
}

export function normalizePolicyDrafts(raw: unknown): PolicySiteDraft[] {
  if (!Array.isArray(raw)) return [];
  const validActions = new Set<string>(ALL_POLICY_ACTIONS);
  const seenOrigins = new Set<string>();
  const drafts: PolicySiteDraft[] = [];
  for (const item of raw) {
    if (!item || typeof item !== "object" || Array.isArray(item)) continue;
    const obj = item as Record<string, unknown>;
    const origin = typeof obj.origin === "string" ? normalizePolicyOrigin(obj.origin) : null;
    if (!origin || seenOrigins.has(origin)) continue;
    seenOrigins.add(origin);
    const actions = Array.isArray(obj.actions)
      ? obj.actions.filter(
          (a): a is PolicyRuleAction => typeof a === "string" && validActions.has(a),
        )
      : [...ALL_POLICY_ACTIONS];
    const ttlHours =
      typeof obj.ttlHours === "number" && Number.isFinite(obj.ttlHours) && obj.ttlHours > 0
        ? Math.min(8760, Math.round(obj.ttlHours))
        : null;
    const hostSlug = new URL(origin).hostname.replace(/[^a-z0-9.-]/giu, "-").slice(0, 40);
    const id =
      typeof obj.id === "string" && obj.id.trim()
        ? obj.id.trim().slice(0, 64)
        : `allow-${hostSlug}`;
    const note =
      typeof obj.note === "string" && obj.note.trim() ? obj.note.trim().slice(0, 120) : undefined;
    drafts.push({
      id,
      origin,
      actions: actions.length > 0 ? Array.from(new Set(actions)) : ["browser_extension_pair"],
      ttlHours,
      note,
    });
    if (drafts.length >= 32) break;
  }
  return drafts;
}

export function buildUserPolicyJson(
  drafts: PolicySiteDraft[],
  nowUnixSec = Math.floor(Date.now() / 1000),
): string {
  const rules = normalizePolicyDrafts(drafts).map((draft) => {
    const rule: Record<string, unknown> = {
      id: draft.id,
      match: {
        origin: draft.origin,
        actions: draft.actions,
      },
      decision: "allow",
    };
    if (draft.ttlHours !== null) {
      rule.expires_at_unix = nowUnixSec + draft.ttlHours * 3600;
    }
    if (draft.note) {
      rule.note = draft.note;
    }
    return rule;
  });
  return JSON.stringify(
    {
      schema: "dcc-cua.user-policy.v1",
      enforcement: "enforce",
      default_decision: "ask",
      rules,
    },
    null,
    2,
  );
}

export function buildPolicyInstallCommands(policyJson: string): {
  powershell: string;
  bash: string;
} {
  const escapedPs = policyJson.replace(/'/gu, "''");
  const powershell = [
    "$dir = Join-Path $env:USERPROFILE '.dcc-cua'",
    "New-Item -ItemType Directory -Force -Path $dir | Out-Null",
    `$json = @'\n${escapedPs}\n'@`,
    "[System.IO.File]::WriteAllText((Join-Path $dir 'policy.json'), $json, (New-Object System.Text.UTF8Encoding($false)))",
  ].join("\n");

  const bash = [
    'mkdir -p "$HOME/.dcc-cua"',
    `cat <<'EOF' > "$HOME/.dcc-cua/policy.json"\n${policyJson}\nEOF`,
  ].join("\n");

  return { powershell, bash };
}

export function appendActionLog(
  entries: SessionActionEntry[],
  next: Omit<SessionActionEntry, "id">,
  maxEntries = 24,
): SessionActionEntry[] {
  const cleanTarget = next.target.replace(/\s+/gu, " ").trim().slice(0, 72);
  const entry: SessionActionEntry = {
    id: `${next.timestampMs}-${Math.random().toString(36).slice(2, 7)}`,
    timestampMs: next.timestampMs,
    method: next.method.slice(0, 32),
    target: cleanTarget,
    origin: next.origin.slice(0, 128),
    status: next.status,
  };
  return [entry, ...entries].slice(0, maxEntries);
}
