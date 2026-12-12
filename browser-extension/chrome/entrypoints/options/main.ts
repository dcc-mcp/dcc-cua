import { browser } from "wxt/browser";
import {
  ALL_POLICY_ACTIONS,
  DEFAULT_UX_PREFERENCES,
  POLICY_DRAFTS_STORAGE_KEY,
  buildPolicyInstallCommands,
  buildUserPolicyJson,
  normalizePolicyDrafts,
  normalizePolicyOrigin,
  normalizeUxPreferences,
  type ExtensionUxPreferences,
  type PolicyRuleAction,
  type PolicySiteDraft,
  type SessionActionEntry,
} from "../../ux-preferences";
import {
  normalizeEnhancedLease,
  normalizeHttpOrigin,
  type EnhancedOriginLease,
} from "../../cdp-enhanced";

const ACTION_LABELS: Record<PolicyRuleAction, string> = {
  browser_extension_pair: "自动配对",
  click: "点击",
  type: "输入",
  browser_extension_set_input_files: "上传文件",
  browser_extension_navigate: "页面导航",
};

interface PanelStateResponse {
  ok: boolean;
  status?: string;
  paused?: boolean;
  pairing?: { origin?: string; tab_id?: number } | null;
  prefs?: unknown;
  enhancedLease?: unknown;
  actionLog?: SessionActionEntry[];
}

let prefs: ExtensionUxPreferences = { ...DEFAULT_UX_PREFERENCES };
let drafts: PolicySiteDraft[] = [];
let enhancedLease: EnhancedOriginLease = normalizeEnhancedLease(null);
let pairedOrigin: string | null = null;
let paused = false;
let toastTimer: ReturnType<typeof setTimeout> | null = null;

function byId<T extends HTMLElement>(id: string): T {
  const el = document.getElementById(id);
  if (!el) throw new Error(`missing element #${id}`);
  return el as T;
}

function showToast(message: string): void {
  const el = byId<HTMLDivElement>("toast");
  el.textContent = message;
  el.dataset.visible = "true";
  if (toastTimer !== null) clearTimeout(toastTimer);
  toastTimer = setTimeout(() => {
    el.dataset.visible = "false";
  }, 2200);
}

function renderAvatarPreview(): void {
  const box = byId<HTMLDivElement>("avatar-preview");
  if (prefs.character === "minimal") {
    box.innerHTML = `
      <svg viewBox="0 0 40 40" width="36" height="36" fill="none">
        <path d="M12 7H7V12M28 7H33V12M33 28V33H28M12 33H7V28" stroke="#62C6D2" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round"/>
        <circle cx="20" cy="20" r="4.5" fill="#FFF6E5" stroke="#392735" stroke-width="1.8"/>
      </svg>`;
  } else if (prefs.character === "voxy") {
    box.innerHTML = `
      <svg viewBox="0 0 54 54" width="42" height="42" fill="none">
        <rect x="8" y="12" width="34" height="34" rx="9" fill="#0A74DA" stroke="#080D1A" stroke-width="1.8"/>
        <rect x="12" y="12" width="34" height="34" rx="9" fill="#16B9E6" stroke="#080D1A" stroke-width="1.8"/>
        <rect x="17" y="21" width="24" height="15" rx="7" fill="#09101E"/>
        <rect x="22" y="25" width="3.2" height="7" rx="1.6" fill="#E9F6FB"/>
        <rect x="32" y="25" width="3.2" height="7" rx="1.6" fill="#E9F6FB"/>
      </svg>`;
  } else {
    box.innerHTML = `
      <svg viewBox="0 0 64 64" width="44" height="44" fill="none">
        <g transform="translate(32,33) scale(21)">
          <path d="M -0.90 -0.07 C -0.85 -0.61 -0.50 -0.92 -0.04 -0.94 C 0.48 -0.98 0.82 -0.62 0.90 -0.12 C 1.02 0.06 1.06 0.32 0.94 0.54 C 0.75 0.85 0.39 0.96 -0.02 0.95 C -0.45 0.97 -0.84 0.84 -0.97 0.55 C -1.09 0.33 -1.03 0.06 -0.90 -0.07 Z" fill="#FFF6E5" stroke="#392735" stroke-width="0.08"/>
          <ellipse cx="-0.41" cy="0.305" rx="0.105" ry="0.055" fill="#EFAEAA"/>
          <ellipse cx="0.41" cy="0.305" rx="0.105" ry="0.055" fill="#EFAEAA"/>
          <ellipse cx="-0.29" cy="0.115" rx="0.13" ry="0.17" fill="#392735"/>
          <ellipse cx="0.29" cy="0.115" rx="0.13" ry="0.17" fill="#392735"/>
          <circle cx="-0.255" cy="0.063" r="0.042" fill="#FFFFFF"/>
          <circle cx="0.325" cy="0.063" r="0.042" fill="#FFFFFF"/>
          <path d="M -0.115 0.31 Q -0.045 0.375 0.035 0.31" stroke="#392735" stroke-width="0.065" stroke-linecap="round"/>
          <g transform="translate(0.56,-0.67)">
            <path d="M -0.22 0.025 L 0.08 -0.25 Q 0.12 -0.28 0.15 -0.24 L 0.25 -0.115 Q 0.27 -0.085 0.23 -0.055 L -0.065 0.195 Z" fill="#62C6D2" stroke="#392735" stroke-width="0.065"/>
            <rect x="-0.102" y="-0.02" width="0.115" height="0.115" rx="0.02" transform="rotate(-39 -0.05 0.032)" fill="#E9AD55" stroke="#392735" stroke-width="0.042"/>
          </g>
          <circle cx="-1.12" cy="0.48" r="0.20" fill="#FFFEF8" stroke="#392735" stroke-width="0.07"/>
          <circle cx="1.12" cy="0.48" r="0.20" fill="#FFFEF8" stroke="#392735" stroke-width="0.07"/>
        </g>
      </svg>`;
  }
}

function syncSegmented(id: string, value: string): void {
  const group = byId<HTMLDivElement>(id);
  for (const btn of group.querySelectorAll<HTMLButtonElement>("button")) {
    btn.setAttribute("aria-checked", btn.dataset.value === value ? "true" : "false");
  }
}

function renderPreferences(): void {
  syncSegmented("seg-character", prefs.character);
  syncSegmented("seg-island", prefs.islandMode);
  syncSegmented("seg-pace", prefs.pace);
  byId<HTMLInputElement>("chk-human-yield").checked = prefs.humanYield;
  byId<HTMLInputElement>("chk-frame-border").checked = prefs.showFrameBorder;
  renderAvatarPreview();
}

async function savePreferences(): Promise<void> {
  renderPreferences();
  await browser.runtime.sendMessage({ type: "dcc_cua_update_prefs", prefs });
  showToast("已同步至当前标签页");
}

async function saveDrafts(): Promise<void> {
  await browser.storage.local.set({ [POLICY_DRAFTS_STORAGE_KEY]: drafts });
  renderPolicySection();
}

function addOriginDraft(raw: string): void {
  const origin = normalizePolicyOrigin(raw);
  if (!origin) {
    showToast("请输入有效的 http:// 或 https:// 站点域名");
    return;
  }
  if (drafts.some((d) => d.origin === origin)) {
    showToast(`站点 ${origin} 已在策略列表中`);
    return;
  }
  const hostSlug = new URL(origin).hostname.replace(/[^a-z0-9.-]/giu, "-").slice(0, 40);
  drafts = [
    ...drafts,
    {
      id: `allow-${hostSlug}`,
      origin,
      actions: [...ALL_POLICY_ACTIONS],
      ttlHours: null,
    },
  ];
  void saveDrafts();
}

function renderPolicySection(): void {
  const list = byId<HTMLDivElement>("policy-list");
  list.innerHTML = "";
  if (drafts.length === 0) {
    const empty = document.createElement("div");
    empty.className = "log-empty";
    empty.textContent = "暂未添加白名单站点 — 可点击上方快捷域名或输入站点地址生成最小授权策略。";
    list.appendChild(empty);
  } else {
    for (const draft of drafts) {
      const card = document.createElement("div");
      card.className = "policy-item";

      const top = document.createElement("div");
      top.className = "policy-item-top";
      const originEl = document.createElement("span");
      originEl.className = "policy-origin";
      originEl.textContent = draft.origin;

      const controls = document.createElement("div");
      controls.className = "policy-controls";

      const ttlSelect = document.createElement("select");
      for (const [label, val] of [
        ["长期有效", ""],
        ["1 小时", "1"],
        ["24 小时", "24"],
        ["7 天", "168"],
      ] as const) {
        const opt = document.createElement("option");
        opt.value = val;
        opt.textContent = label;
        if ((draft.ttlHours === null && val === "") || String(draft.ttlHours ?? "") === val) {
          opt.selected = true;
        }
        ttlSelect.appendChild(opt);
      }
      ttlSelect.addEventListener("change", () => {
        draft.ttlHours = ttlSelect.value ? Number(ttlSelect.value) : null;
        void saveDrafts();
      });

      const removeBtn = document.createElement("button");
      removeBtn.type = "button";
      removeBtn.className = "btn btn-danger btn-sm";
      removeBtn.textContent = "移除";
      removeBtn.addEventListener("click", () => {
        drafts = drafts.filter((d) => d.origin !== draft.origin);
        void saveDrafts();
      });

      controls.append(ttlSelect, removeBtn);
      top.append(originEl, controls);

      const grid = document.createElement("div");
      grid.className = "policy-actions-grid";
      for (const act of ALL_POLICY_ACTIONS) {
        const lbl = document.createElement("label");
        lbl.className = "action-check";
        const cb = document.createElement("input");
        cb.type = "checkbox";
        cb.checked = draft.actions.includes(act);
        cb.addEventListener("change", () => {
          const next = new Set(draft.actions);
          if (cb.checked) next.add(act);
          else next.delete(act);
          draft.actions = next.size > 0 ? Array.from(next) : ["browser_extension_pair"];
          void saveDrafts();
        });
        const span = document.createElement("span");
        span.textContent = ACTION_LABELS[act];
        lbl.append(cb, span);
        grid.appendChild(lbl);
      }

      card.append(top, grid);
      list.appendChild(card);
    }
  }
  byId<HTMLPreElement>("policy-preview").textContent = buildUserPolicyJson(drafts);
}

function renderActionLog(entries: SessionActionEntry[]): void {
  const ul = byId<HTMLUListElement>("action-log");
  ul.innerHTML = "";
  if (!entries.length) {
    const li = document.createElement("li");
    li.className = "log-empty";
    li.textContent = "本次会话暂无操作记录";
    ul.appendChild(li);
    return;
  }
  for (const item of entries) {
    const li = document.createElement("li");
    li.className = "log-row";
    const left = document.createElement("div");
    const badge = document.createElement("span");
    badge.className = "log-badge";
    badge.dataset.status = item.status;
    badge.textContent = item.method;
    const desc = document.createElement("span");
    desc.style.marginLeft = "8px";
    desc.textContent = [item.target, item.origin].filter(Boolean).join(" · ") || "—";
    left.append(badge, desc);

    const time = document.createElement("span");
    time.className = "log-time";
    time.textContent = new Date(item.timestampMs).toLocaleTimeString();
    li.append(left, time);
    ul.appendChild(li);
  }
}

function renderSession(state: PanelStateResponse): void {
  const pill = byId<HTMLDivElement>("session-pill");
  const label = byId<HTMLSpanElement>("session-label");
  const pauseBtn = byId<HTMLButtonElement>("btn-pause");
  const unpairBtn = byId<HTMLButtonElement>("btn-unpair");
  const addCurrentBtn = byId<HTMLButtonElement>("btn-add-current");

  pairedOrigin = state.pairing?.origin ?? null;
  paused = Boolean(state.paused);
  const isPaired = Boolean(pairedOrigin);

  pauseBtn.disabled = !isPaired;
  unpairBtn.disabled = !isPaired;
  pauseBtn.textContent = paused ? "恢复自动操作" : "暂停接管";

  if (!isPaired) {
    pill.dataset.tone = "idle";
    label.textContent = "未配对 · 点击工具栏图标或 Alt+Shift+P 配对当前标签页";
    addCurrentBtn.hidden = true;
  } else if (paused) {
    pill.dataset.tone = "paused";
    label.textContent = `已暂停接管 · ${pairedOrigin}`;
    addCurrentBtn.hidden = false;
  } else {
    pill.dataset.tone = "active";
    label.textContent = `已配对 · ${pairedOrigin}`;
    addCurrentBtn.hidden = false;
  }
  renderActionLog(state.actionLog ?? []);
}

async function refreshState(): Promise<void> {
  const state = (await browser.runtime.sendMessage({
    type: "dcc_cua_panel_state",
  })) as PanelStateResponse;
  if (state?.ok) {
    if (state.prefs) prefs = normalizeUxPreferences(state.prefs);
    enhancedLease = normalizeEnhancedLease(state.enhancedLease);
    renderPreferences();
    renderSession(state);
    await syncEnhancedCdpState();
  }
}

async function syncEnhancedCdpState(): Promise<void> {
  const checkbox = byId<HTMLInputElement>("chk-enhanced-cdp");
  const statusEl = byId<HTMLSpanElement>("enhanced-cdp-status");
  const revokeBtn = byId<HTMLButtonElement>("btn-revoke-enhanced");
  const permsApi = browser.permissions as {
    contains?: (query: { permissions?: string[]; origins?: string[] }) => Promise<boolean>;
  } | undefined;
  const hasDebuggerApi = Boolean((browser as unknown as { debugger?: unknown }).debugger);
  let hasDebuggerPerm = false;
  if (hasDebuggerApi && typeof permsApi?.contains === "function") {
    try {
      hasDebuggerPerm = await permsApi.contains({ permissions: ["debugger"] });
    } catch {
      hasDebuggerPerm = false;
    }
  }
  checkbox.disabled = typeof permsApi?.contains !== "function";
  const leaseActive = enhancedLease.enabled && enhancedLease.origins.length > 0;
  checkbox.checked = leaseActive;
  revokeBtn.hidden = !leaseActive;
  if (leaseActive && hasDebuggerPerm) {
    statusEl.textContent = `增强 CDP 与同源持久会话已激活 (${enhancedLease.origins.join(", ")})`;
  } else if (leaseActive) {
    statusEl.textContent = `同源持久会话已激活 (${enhancedLease.origins.join(", ")}) · 当前为默认最小权限构建，CDP 需安装 CDP 增强版`;
  } else if (hasDebuggerPerm) {
    statusEl.textContent = "CDP 增强版已就绪（未启用同源持久授权） · 跨页跳转会断开配对";
  } else {
    statusEl.textContent = "默认最小权限模式 · 跨页跳转会断开配对（可选同源持久授权；CDP 需 CDP 增强版）";
  }
}

function parseEnhancedLeaseAck(resp: unknown): EnhancedOriginLease | null {
  if (!resp || typeof resp !== "object" || (resp as { ok?: unknown }).ok !== true) {
    return null;
  }
  const lease = (resp as { lease?: unknown }).lease;
  if (!lease || typeof lease !== "object") {
    return null;
  }
  return normalizeEnhancedLease(lease);
}

async function copyText(text: string, label: string): Promise<void> {
  await navigator.clipboard.writeText(text);
  showToast(`已复制 ${label}`);
}

async function syncTabGroupsPermissionState(): Promise<void> {
  const checkbox = byId<HTMLInputElement>("chk-native-tab-groups");
  const statusEl = byId<HTMLSpanElement>("tab-groups-status");
  const permsApi = browser.permissions as {
    contains?: (query: { permissions: string[] }) => Promise<boolean>;
    request?: (query: { permissions: string[] }) => Promise<boolean>;
    remove?: (query: { permissions: string[] }) => Promise<boolean>;
  } | undefined;
  if (typeof permsApi?.contains !== "function") {
    checkbox.checked = false;
    checkbox.disabled = true;
    statusEl.textContent = "当前浏览器不支持可选 tabGroups 权限，已自动启用虚拟分组模式";
    return;
  }
  try {
    const granted = await permsApi.contains({ permissions: ["tabGroups"] });
    checkbox.checked = granted;
    checkbox.disabled = false;
    statusEl.textContent = granted
      ? "已启用原生标签页分组（Native Track），标签页将按语义工作区自动归组"
      : "当前使用本地虚拟分组（Virtual Track）；点击开启可向浏览器申请可选 tabGroups 权限";
  } catch {
    checkbox.checked = false;
    statusEl.textContent = "当前使用本地虚拟分组（Virtual Track）";
  }
}

async function syncTabLookupPermissionState(): Promise<void> {
  const checkbox = byId<HTMLInputElement>("chk-tab-lookup");
  const status = byId<HTMLSpanElement>("tab-lookup-status");
  try {
    checkbox.checked = await browser.permissions.contains({ permissions: ["tabs"] });
    checkbox.disabled = false;
  } catch {
    checkbox.checked = false;
    checkbox.disabled = true;
  }
  status.textContent = checkbox.checked
    ? "已开启，可按网址查找已绑定窗口中的现有标签页"
    : "开启后可按网址查找尚未配对的标签页";
}

async function init(): Promise<void> {
  const stored = await browser.storage.local.get(POLICY_DRAFTS_STORAGE_KEY);
  drafts = normalizePolicyDrafts(stored[POLICY_DRAFTS_STORAGE_KEY]);
  renderPolicySection();

  for (const [id, key] of [
    ["seg-character", "character"],
    ["seg-island", "islandMode"],
    ["seg-pace", "pace"],
  ] as const) {
    const group = byId<HTMLDivElement>(id);
    group.addEventListener("click", (ev) => {
      const btn = (ev.target as HTMLElement).closest<HTMLButtonElement>("button[data-value]");
      if (!btn?.dataset.value) return;
      prefs = normalizeUxPreferences({ ...prefs, [key]: btn.dataset.value });
      void savePreferences();
    });
  }

  byId<HTMLInputElement>("chk-human-yield").addEventListener("change", (ev) => {
    prefs = { ...prefs, humanYield: (ev.target as HTMLInputElement).checked };
    void savePreferences();
  });
  byId<HTMLInputElement>("chk-frame-border").addEventListener("change", (ev) => {
    prefs = { ...prefs, showFrameBorder: (ev.target as HTMLInputElement).checked };
    void savePreferences();
  });

  byId<HTMLInputElement>("chk-native-tab-groups").addEventListener("change", async (ev) => {
    const checkbox = ev.target as HTMLInputElement;
    const permsApi = browser.permissions as {
      request?: (query: { permissions: string[] }) => Promise<boolean>;
      remove?: (query: { permissions: string[] }) => Promise<boolean>;
    } | undefined;
    try {
      if (checkbox.checked) {
        const granted =
          typeof permsApi?.request === "function"
            ? await permsApi.request({ permissions: ["tabGroups"] })
            : false;
        showToast(granted ? "已开启原生标签页分组" : "未授予 tabGroups 权限，继续使用虚拟分组");
      } else {
        const removed =
          typeof permsApi?.remove === "function"
            ? await permsApi.remove({ permissions: ["tabGroups"] })
            : false;
        showToast(
          removed ? "已撤回原生分组权限，切换回虚拟分组" : "未能撤回 tabGroups 权限，请检查浏览器设置",
        );
      }
    } catch {
      showToast("切换原生标签页分组权限失败，请检查浏览器权限状态");
    }
    await syncTabGroupsPermissionState();
  });

  byId<HTMLInputElement>("chk-tab-lookup").addEventListener("change", async (event) => {
    const checkbox = event.target as HTMLInputElement;
    try {
      if (checkbox.checked) {
        await browser.permissions.request({ permissions: ["tabs"] });
      } else {
        await browser.permissions.remove({ permissions: ["tabs"] });
      }
    } catch {
      showToast("未能更新标签页查找权限");
    }
    await syncTabLookupPermissionState();
  });

  async function revokeEnhancedMode(): Promise<void> {
    try {
      const resp = await browser.runtime.sendMessage({
        type: "dcc_cua_revoke_enhanced_mode",
      });
      const lease = parseEnhancedLeaseAck(resp);
      if (!lease) {
        showToast("撤回增强模式失败，正在重新同步状态");
        await refreshState();
        return;
      }
      enhancedLease = lease;
      await syncEnhancedCdpState();
      showToast("已一键撤回增强同源授权并清理活跃 CDP 会话");
    } catch {
      showToast("撤回增强模式失败，正在重新同步状态");
      await refreshState();
    }
  }

  byId<HTMLButtonElement>("btn-revoke-enhanced").addEventListener("click", () => {
    void revokeEnhancedMode();
  });

  byId<HTMLInputElement>("chk-enhanced-cdp").addEventListener("change", async (event) => {
    const checkbox = event.target as HTMLInputElement;
    if (!checkbox.checked) {
      await revokeEnhancedMode();
      return;
    }
    const candidateOrigin =
      pairedOrigin ??
      normalizeHttpOrigin(byId<HTMLInputElement>("input-origin").value) ??
      drafts[0]?.origin ??
      null;
    if (!candidateOrigin) {
      checkbox.checked = false;
      showToast("请先配对标签页或在下方填写站点域名后再启用增强模式");
      return;
    }
    const permsApi = browser.permissions as {
      request?: (query: { permissions?: string[]; origins?: string[] }) => Promise<boolean>;
    } | undefined;
    try {
      const granted =
        typeof permsApi?.request === "function"
          ? await permsApi.request({
              permissions: ["tabs"],
              origins: [`${candidateOrigin}/*`],
            })
          : false;
      if (!granted) {
        checkbox.checked = false;
        showToast("未授予标签页/站点授权，继续使用默认最小权限");
        await syncEnhancedCdpState();
        return;
      }
      const origins = Array.from(new Set([...enhancedLease.origins, candidateOrigin]));
      const resp = await browser.runtime.sendMessage({
        type: "dcc_cua_update_enhanced_mode",
        enabled: true,
        origins,
      });
      const lease = parseEnhancedLeaseAck(resp);
      if (!lease) {
        checkbox.checked = false;
        showToast("保存增强同源授权失败，正在重新同步状态");
        await refreshState();
        return;
      }
      enhancedLease = lease;
      await syncEnhancedCdpState();
      showToast(`已开启增强同源持久会话：${candidateOrigin}`);
    } catch {
      checkbox.checked = false;
      showToast("申请增强站点权限失败");
      await refreshState();
    }
  });

  byId<HTMLButtonElement>("btn-pause").addEventListener("click", async () => {
    await browser.runtime.sendMessage({ type: "dcc_cua_set_paused", paused: !paused });
    await refreshState();
    showToast(!paused ? "已暂停自动化，由你接管页面" : "已恢复自动操作");
  });
  byId<HTMLButtonElement>("btn-unpair").addEventListener("click", async () => {
    await browser.runtime.sendMessage({ type: "dcc_cua_user_unpair" });
    await refreshState();
    showToast("已断开当前标签页配对");
  });
  byId<HTMLButtonElement>("btn-refresh-log").addEventListener("click", () => void refreshState());
  byId<HTMLButtonElement>("btn-clear-log").addEventListener("click", async () => {
    await browser.runtime.sendMessage({ type: "dcc_cua_clear_action_log" });
    await refreshState();
  });

  byId<HTMLFormElement>("policy-add-form").addEventListener("submit", (ev) => {
    ev.preventDefault();
    const input = byId<HTMLInputElement>("input-origin");
    addOriginDraft(input.value);
    input.value = "";
  });
  byId<HTMLButtonElement>("btn-add-current").addEventListener("click", () => {
    if (pairedOrigin) addOriginDraft(pairedOrigin);
  });
  for (const chip of document.querySelectorAll<HTMLButtonElement>(".chip[data-preset]")) {
    chip.addEventListener("click", () => {
      if (chip.dataset.preset) addOriginDraft(chip.dataset.preset);
    });
  }

  byId<HTMLButtonElement>("btn-copy-json").addEventListener("click", () => {
    void copyText(buildUserPolicyJson(drafts), "policy.json");
  });
  byId<HTMLButtonElement>("btn-copy-ps").addEventListener("click", () => {
    const cmds = buildPolicyInstallCommands(buildUserPolicyJson(drafts));
    void copyText(cmds.powershell, "PowerShell 写入命令");
  });
  byId<HTMLButtonElement>("btn-copy-bash").addEventListener("click", () => {
    const cmds = buildPolicyInstallCommands(buildUserPolicyJson(drafts));
    void copyText(cmds.bash, "Bash 写入命令");
  });

  await Promise.all([refreshState(), syncTabGroupsPermissionState(), syncTabLookupPermissionState()]);
}

void init();
