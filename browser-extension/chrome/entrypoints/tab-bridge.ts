import { browser } from "wxt/browser";
import { defineUnlistedScript } from "wxt/utils/define-unlisted-script";
import {
  validateContentCommand,
  type Action,
  type ClickCommand,
  type ContentCommand,
  type SetInputFilesCommand,
  type TypeCommand,
  type UploadChunkCommand,
} from "../content-protocol";
import {
  MAX_UPLOAD_FILE_BYTES,
  MAX_UPLOAD_TOTAL_BYTES,
  isObject,
} from "../protocol";
import { snapshotElementName } from "../snapshot-name";
import {
  computeSemanticSnapshotDiff,
  matchSelectOption,
  normalizeStrictBoolean,
  type DiffableSnapshotRef,
  type SelectOptionCandidate,
} from "../snapshot-diff";
import {
  BrowserSwarmOverlay,
  type SwarmCursorEvent,
  type SwarmOverlaySettings,
  type SwarmPerformanceTier,
} from "../swarm-overlay";
import type { ExtensionUxPreferences } from "../ux-preferences";

declare global {
  var __dccCuaContentBridgeV1: boolean | undefined;
}

type RefEntry = { element: HTMLElement; actions: Action[]; name: string; role: string };
type StagedFile = { totalChunks: number; chunks: Array<Uint8Array | undefined>; bytes: number };
type StagedUpload = { uploadId: string; files: Map<number, StagedFile>; totalBytes: number };

type BridgeState = {
  sessionNonce: string | null;
  documentId: string | null;
  documentUrl: string | null;
  generation: number;
  snapshotId: string | null;
  previousSnapshotId: string | null;
  previousSnapshotRefs: DiffableSnapshotRef[] | null;
  refs: Map<string, RefEntry>;
  stagedUpload: StagedUpload | null;
};

function errorCode(error: unknown): string {
  return isObject(error) && typeof error.code === "string" ? error.code : "content_command_failed";
}

export default defineUnlistedScript(() => {
  if (globalThis.__dccCuaContentBridgeV1) return;

  const MAX_NAME_CHARS = 256;
  const UX_PREFS_KEY = "dcc_cua_ux_prefs_v1";
  const PACE_DELAY_MS: Record<ExtensionUxPreferences["pace"], number> = {
    fast: 0,
    smooth: 140,
    showcase: 280,
  };
  type TabUxPrefs = ExtensionUxPreferences & {
    performanceTier?: SwarmPerformanceTier;
    maxFps?: number;
  };

  let uxPrefs: TabUxPrefs = {
    character: "fold_dango",
    islandMode: "auto",
    pace: "fast",
    humanYield: true,
    showFrameBorder: false,
  };
  let humanPaused = false;
  let humanYieldTimer: ReturnType<typeof setTimeout> | null = null;
  const swarmOverlay = new BrowserSwarmOverlay();

  function parseUxPrefs(raw: unknown): TabUxPrefs {
    if (!isObject(raw)) return { ...uxPrefs };
    const perfTier: SwarmPerformanceTier | undefined =
      raw.performanceTier === "auto" ||
      raw.performanceTier === "full" ||
      raw.performanceTier === "balanced" ||
      raw.performanceTier === "lite" ||
      raw.performanceTier === "reduced"
        ? raw.performanceTier
        : undefined;
    const maxFps =
      typeof raw.maxFps === "number" && Number.isFinite(raw.maxFps) ? raw.maxFps : undefined;
    return {
      character:
        raw.character === "fold_dango" || raw.character === "voxy" || raw.character === "minimal"
          ? raw.character
          : uxPrefs.character,
      islandMode:
        raw.islandMode === "auto" || raw.islandMode === "always" || raw.islandMode === "off"
          ? raw.islandMode
          : uxPrefs.islandMode,
      pace:
        raw.pace === "fast" || raw.pace === "smooth" || raw.pace === "showcase"
          ? raw.pace
          : uxPrefs.pace,
      humanYield: typeof raw.humanYield === "boolean" ? raw.humanYield : uxPrefs.humanYield,
      showFrameBorder:
        typeof raw.showFrameBorder === "boolean" ? raw.showFrameBorder : uxPrefs.showFrameBorder,
      ...(perfTier ? { performanceTier: perfTier } : {}),
      ...(maxFps !== undefined ? { maxFps } : {}),
    };
  }

  function applyUxPrefs(next: TabUxPrefs): void {
    uxPrefs = next;
    const skinName =
      next.character === "voxy"
        ? "voxy"
        : next.character === "minimal"
          ? "minimal"
          : "fold_dango";
    swarmOverlay.configure({
      skin_name: skinName,
      dock: "island",
      island_mode: next.islandMode,
      show_frame_border: next.showFrameBorder,
      ...(next.performanceTier ? { performance_tier: next.performanceTier } : {}),
      ...(next.maxFps !== undefined ? { max_fps: next.maxFps } : {}),
    });
  }

  applyUxPrefs(uxPrefs);

  function notifyBackground(payload: Record<string, unknown>): void {
    const send = (browser.runtime as { sendMessage?: (msg: unknown) => Promise<unknown> | void })
      ?.sendMessage;
    if (typeof send === "function") {
      try {
        void Promise.resolve(send(payload)).catch(() => {});
      } catch {
        // Ignore when running inside unit test fixtures without background messaging.
      }
    }
  }

  swarmOverlay.setCallbacks({
    onPauseToggle(nextPaused) {
      humanPaused = nextPaused;
      swarmOverlay.setIslandState({
        paused: nextPaused,
        tone: nextPaused ? "paused" : "active",
      });
      notifyBackground({ type: "dcc_cua_tab_pause_changed", paused: nextPaused });
    },
    onUnpairRequest() {
      humanPaused = false;
      swarmOverlay.setIslandState({ paired: false, paused: false, progress: null, statusText: "" });
      swarmOverlay.clear();
      notifyBackground({ type: "dcc_cua_user_unpair" });
    },
    onOpenPanel() {
      notifyBackground({ type: "dcc_cua_open_panel" });
    },
  });

  // Load persisted UX preferences asynchronously when chrome.storage.local is available.
  const localStorageArea = (
    browser as { storage?: { local?: { get?: (key: string) => Promise<Record<string, unknown>> } } }
  ).storage?.local;
  if (typeof localStorageArea?.get === "function") {
    void Promise.resolve(localStorageArea.get(UX_PREFS_KEY))
      .then((stored) => {
        if (stored && stored[UX_PREFS_KEY] !== undefined) {
          applyUxPrefs(parseUxPrefs(stored[UX_PREFS_KEY]));
        }
      })
      .catch(() => {});
  }

  // Human-yield: gracefully soften Dango & retract paws on real user input (never intercepts events).
  if (typeof window !== "undefined" && typeof window.addEventListener === "function") {
    const onHumanActivity = (ev: Event) => {
      if (!ev.isTrusted || !state.sessionNonce) return;
      notifyBackground({ type: "dcc_cua_tab_human_activity" });
      if (!uxPrefs.humanYield) return;
      const target = ev.target as { getAttribute?: (k: string) => string | null } | null;
      if (target?.getAttribute?.("data-dcc-cua-overlay") === "true") {
        return;
      }
      swarmOverlay.setHumanYield(true);
      if (humanYieldTimer !== null) clearTimeout(humanYieldTimer);
      humanYieldTimer = setTimeout(() => {
        humanYieldTimer = null;
        swarmOverlay.setHumanYield(false);
      }, 1800);
    };
    window.addEventListener("pointerdown", onHumanActivity, { capture: true, passive: true });
    window.addEventListener("keydown", onHumanActivity, { capture: true, passive: true });
  }

  function assertNotPausedByHuman(): void {
    if (humanPaused) {
      throw Object.assign(
        new Error("automation is paused by user takeover in the browser tab"),
        { code: "paused_by_human" },
      );
    }
  }

  function computeStandoffPerch(rect: { left: number; top: number; width: number; height: number }): [number, number] {
    const vw = window.innerWidth || 1280;
    const vh = window.innerHeight || 720;
    const standoff = 46;
    const cy = Math.max(66, Math.min(vh - 44, rect.top + rect.height * 0.5));
    // Prefer sitting outside the left edge, or flip to right edge if target hugs the left border.
    const leftCandidate = rect.left - standoff;
    const rightCandidate = rect.left + rect.width + standoff;
    const x =
      leftCandidate >= 44
        ? leftCandidate
        : rightCandidate <= vw - 44
          ? rightCandidate
          : Math.max(44, Math.min(vw - 44, rect.left + rect.width * 0.5));
    return [x, cy];
  }

  function shortTargetLabel(element: HTMLElement): string {
    const raw = elementName(element) || elementRole(element);
    return raw.length > 20 ? `${raw.slice(0, 19)}…` : raw;
  }
  const state: BridgeState = {
    sessionNonce: null,
    documentId: null,
    documentUrl: null,
    generation: 0,
    snapshotId: null,
    previousSnapshotId: null,
    previousSnapshotRefs: null,
    refs: new Map(),
    stagedUpload: null,
  };

  function isFileInput(element: HTMLElement): element is HTMLInputElement {
    return element instanceof HTMLInputElement && element.type === "file";
  }

  function isSelectElement(element: HTMLElement): element is HTMLSelectElement {
    return (
      (typeof HTMLSelectElement === "function" && element instanceof HTMLSelectElement) ||
      element.tagName === "SELECT"
    );
  }

  function collectSelectOptions(element: HTMLSelectElement): SelectOptionCandidate[] {
    const rawOptions: Array<Record<string, unknown>> =
      element.options && typeof element.options.length === "number"
        ? Array.from(element.options as unknown as ArrayLike<Record<string, unknown>>)
        : typeof element.querySelectorAll === "function"
          ? Array.from(
              element.querySelectorAll("option") as unknown as ArrayLike<Record<string, unknown>>,
            )
          : [];
    const options: SelectOptionCandidate[] = [];
    for (let i = 0; i < rawOptions.length; i += 1) {
      const opt = rawOptions[i];
      if (!opt) continue;
      const value = typeof opt.value === "string" ? opt.value : "";
      const label = boundedText(
        (typeof opt.label === "string" && opt.label) || opt.textContent || value,
        64,
      );
      options.push({
        index: i,
        value,
        label,
        disabled: normalizeStrictBoolean(opt.disabled),
        selected: normalizeStrictBoolean(opt.selected),
      });
    }
    if (options.length > 0 && !options.some((opt) => opt.selected)) {
      const selectedIdx =
        typeof element.selectedIndex === "number" && Number.isInteger(element.selectedIndex)
          ? element.selectedIndex
          : -1;
      if (selectedIdx >= 0 && selectedIdx < options.length) {
        options[selectedIdx]!.selected = true;
      } else if (typeof element.value === "string") {
        const byValue = options.find((opt) => opt.value === element.value);
        if (byValue) byValue.selected = true;
      }
    }
    return options;
  }

  function decodeBase64(encoded: string): Uint8Array {
    if (!encoded) return new Uint8Array(0);
    const binary = atob(encoded);
    const bytes = new Uint8Array(binary.length);
    for (let i = 0; i < binary.length; i += 1) {
      bytes[i] = binary.charCodeAt(i);
    }
    return bytes;
  }

  function hexDigest(buffer: ArrayBuffer): string {
    const view = new Uint8Array(buffer);
    let hex = "";
    for (let i = 0; i < view.length; i += 1) {
      hex += view[i]!.toString(16).padStart(2, "0");
    }
    return hex;
  }

  function boundedText(value: unknown, maximum = MAX_NAME_CHARS): string {
    return String(value ?? "").replace(/\s+/gu, " ").trim().slice(0, maximum);
  }

  function documentIdentity(): string {
    return `${location.origin}:${crypto.randomUUID()}`;
  }

  const CLICKABLE_ROLES = new Set([
    "button",
    "link",
    "menuitem",
    "tab",
    "option",
    "checkbox",
    "radio",
    "switch",
    "treeitem",
  ]);
  const TYPABLE_ROLES = new Set(["textbox", "searchbox", "combobox"]);

  function resolveShadowRoot(element: Element): ShadowRoot | null {
    const chromeDom = (globalThis as { chrome?: { dom?: { openOrClosedShadowRoot?: (el: Element) => ShadowRoot | null } } })
      .chrome?.dom;
    if (typeof chromeDom?.openOrClosedShadowRoot === "function") {
      try {
        return chromeDom.openOrClosedShadowRoot(element);
      } catch {
        // Fall through to open shadowRoot when privileged API is unavailable.
      }
    }
    return element.shadowRoot ?? null;
  }

  function deepActiveElement(): Element | null {
    const visitedRoots = new Set<Document | ShadowRoot>();
    let root: Document | ShadowRoot | null = document;
    let active: Element | null = null;
    while (root && !visitedRoots.has(root)) {
      visitedRoots.add(root);
      const next = (root as { activeElement?: Element | null }).activeElement ?? null;
      if (!next) break;
      active = next;
      root = resolveShadowRoot(next);
    }
    return active;
  }

  function isSensitiveTextTarget(element: Element): boolean {
    if (element instanceof HTMLInputElement && ["password", "hidden"].includes(element.type)) return true;
    const autofill = element.getAttribute("autocomplete");
    return Boolean(autofill && /(?:^|\s)(?:username|current-password|new-password|one-time-code|webauthn|cc-[^\s]+)(?:$|\s)/iu.test(autofill));
  }

  const EDITOR_TEXT_SELECTOR = 'textarea,[contenteditable]:not([contenteditable="false" i]),[role~="textbox" i],[role~="searchbox" i],[role~="combobox" i]';

  // Called for direct text fallback *and* label references. Either can contain
  // a draft, for example a label wrapping a textarea, or an element inside an
  // editor. Do not fetch any body text and then try to redact it after the fact.
  function mayReadNameText(element: Element): boolean {
    return element !== document.body && element !== document.documentElement &&
      element.tagName !== "INPUT" && element.tagName !== "TEXTAREA" &&
      element.tagName !== "SELECT" &&
      !(element as HTMLElement).isContentEditable &&
      !TYPABLE_ROLES.has(element.getAttribute("role")?.toLowerCase() ?? "") &&
      !isSensitiveTextTarget(element) &&
      !element.closest?.(EDITOR_TEXT_SELECTOR) && !element.querySelector?.(EDITOR_TEXT_SELECTOR);
  }

  function lookupElementById(element: Element, id: string): Element | null {
    if (typeof element.getRootNode === "function") {
      const root = element.getRootNode() as { getElementById?: (id: string) => Element | null } | null;
      if (root && root !== document && typeof root.getElementById === "function") {
        const scoped = root.getElementById(id);
        if (scoped) return scoped;
      }
    }
    return typeof document.getElementById === "function" ? document.getElementById(id) : null;
  }

  function labelledByText(element: HTMLElement): string {
    const ids = element.getAttribute?.("aria-labelledby");
    if (!ids) return "";
    const parts: string[] = [];
    for (const id of ids.trim().split(/\s+/u)) {
      if (!id) continue;
      const target = lookupElementById(element, id);
      const text = target && mayReadNameText(target) ? target.textContent?.trim() : "";
      if (text) parts.push(text);
      if (parts.join(" ").length >= MAX_NAME_CHARS) break;
    }
    return parts.join(" ");
  }

  function associatedLabelText(element: HTMLElement): string {
    const id = element.getAttribute("id");
    if (!id) return "";
    if (!element.matches("input,textarea,select")) return "";
    try {
      const escaped = typeof CSS !== "undefined" && typeof CSS.escape === "function"
        ? CSS.escape(id)
        : id.replace(/["\\]/gu, "\\$&");
      const selector = `label[for="${escaped}"]`;
      if (typeof element.getRootNode === "function") {
        const root = element.getRootNode() as { querySelector?: (sel: string) => Element | null } | null;
        if (root && root !== document && typeof root.querySelector === "function") {
          const scopedLabel = root.querySelector(selector);
          if (scopedLabel && mayReadNameText(scopedLabel)) {
            return scopedLabel.textContent?.trim() ?? "";
          }
        }
      }
      if (typeof document.querySelector !== "function") return "";
      const label = document.querySelector(selector);
      return label && mayReadNameText(label) ? label.textContent?.trim() ?? "" : "";
    } catch {
      return "";
    }
  }

  function shadowHostLabel(element: HTMLElement): string {
    const visitedHosts = new Set<Element>();
    let current: Element = element;
    for (let depth = 0; depth < 8; depth += 1) {
      const root = typeof current.getRootNode === "function" ? current.getRootNode() : null;
      const host =
        root && root !== document && isObject(root) && "host" in root
          ? ((root as unknown as ShadowRoot).host as HTMLElement | null | undefined)
          : null;
      if (!host || visitedHosts.has(host)) break;
      visitedHosts.add(host);
      const candidate =
        host.getAttribute?.("aria-label") ||
        host.getAttribute?.("label") ||
        labelledByText(host) ||
        host.getAttribute?.("title");
      if (candidate && candidate.trim()) {
        return candidate;
      }
      current = host;
    }
    return "";
  }

  function elementRole(element: HTMLElement): string {
    const explicit = boundedText(element.getAttribute("role"), 64).toLowerCase();
    if (explicit) return explicit;
    const tag = element.tagName.toLowerCase();
    const roles: Record<string, string> = {
      a: "link",
      button: "button",
      input:
        element instanceof HTMLInputElement && element.type === "file"
          ? "file_input"
          : element instanceof HTMLInputElement && element.type === "checkbox"
            ? "checkbox"
            : element instanceof HTMLInputElement && element.type === "radio"
              ? "radio"
              : "textbox",
      select: "combobox",
      summary: "button",
      textarea: "textbox",
    };
    return roles[tag] ?? "generic";
  }

  function elementName(element: HTMLElement): string {
    const ariaLabel = element.getAttribute("aria-label") || labelledByText(element);
    const alt = element.getAttribute("alt");
    const title = element.getAttribute("title");
    const placeholder = element.getAttribute("placeholder") || associatedLabelText(element);
    // Preserve attribute precedence (including whitespace-only values) while
    // avoiding a layout-backed innerText read for the common metadata case.
    if (ariaLabel || alt || title || placeholder) {
      return snapshotElementName({ ariaLabel, alt, title, placeholder });
    }
    if (mayReadNameText(element)) {
      const textContent = element.textContent ?? "";
      if (textContent.trim()) {
        return snapshotElementName({ innerText: textContent });
      }
      // Generated content and other browser-rendered text have no textContent;
      // retain the old fallback only when the cheap path cannot provide a name.
      const rendered = snapshotElementName({ innerText: element.innerText });
      if (rendered) return rendered;
    }
    const hostLabel = shadowHostLabel(element);
    if (hostLabel) {
      return snapshotElementName({ hostLabel });
    }
    return "";
  }

  function visibility(element: HTMLElement): "in_viewport" | "offscreen" | null {
    if (element.hidden || element.getAttribute("aria-hidden") === "true") return null;
    // Fast path: native C++ checkVisibility() avoids per-node getComputedStyle()
    // style resolution overhead on large DOMs (Chromium 105+, Firefox 106+).
    const checkVis = (element as HTMLElement & {
      checkVisibility?: (options?: Record<string, boolean>) => boolean;
    }).checkVisibility;
    if (typeof checkVis === "function") {
      if (
        !checkVis.call(element, {
          checkOpacity: true,
          checkVisibilityCSS: true,
          contentVisibilityAuto: true,
        })
      ) {
        return null;
      }
    } else {
      const style = getComputedStyle(element);
      if (style.display === "none" || style.visibility === "hidden" || Number(style.opacity) === 0) {
        return null;
      }
    }
    const rect = element.getBoundingClientRect();
    if (rect.width <= 0 || rect.height <= 0) return null;
    const inViewport =
      rect.bottom > 0 &&
      rect.right > 0 &&
      rect.top < window.innerHeight &&
      rect.left < window.innerWidth;
    return inViewport ? "in_viewport" : "offscreen";
  }

  function isOccluded(element: HTMLElement, cx: number, cy: number): boolean {
    if (typeof document.elementsFromPoint !== "function") return false;
    const stack = document.elementsFromPoint(cx, cy);
    if (!Array.isArray(stack) || stack.length === 0) return false;
    const top = stack.find(
      (node) =>
        (node as { getAttribute?: (k: string) => string | null } | null)?.getAttribute?.(
          "data-dcc-cua-overlay",
        ) !== "true",
    );
    if (!top || top === element) return false;
    if (typeof element.contains === "function" && element.contains(top)) return false;
    if (typeof top.contains === "function" && top.contains(element)) return false;
    return true;
  }

  function elementActions(element: HTMLElement): Action[] {
    if (element.matches(":disabled") || element.getAttribute("aria-disabled") === "true") {
      return [];
    }
    if (isFileInput(element)) {
      return ["set_input_files"];
    }
    if (element instanceof HTMLInputElement && element.type === "hidden") {
      return [];
    }
    if (isSelectElement(element)) {
      return ["click", "type"];
    }
    const actions: Action[] = [];
    const role = boundedText(element.getAttribute("role"), 64).toLowerCase();
    if (
      element.matches("a[href],button,input[type=button],input[type=submit],input[type=checkbox],input[type=radio],summary") ||
      CLICKABLE_ROLES.has(role) ||
      element.hasAttribute("onclick")
    ) {
      actions.push("click");
    }
    if (
      element.matches("input:not([type=button]):not([type=submit]):not([type=checkbox]):not([type=radio]),textarea") ||
      TYPABLE_ROLES.has(role) ||
      element.isContentEditable
    ) {
      actions.push("type");
    }
    return actions;
  }

  function collectShadowAwareCandidates(selectors: string, limit: number): HTMLElement[] {
    const MODAL_SELECTOR =
      'dialog[open],[role="dialog"],[aria-modal="true"],tp-yt-paper-dialog,ytcp-uploads-dialog';
    const prioritized: HTMLElement[] = [];
    const ordinary: HTMLElement[] = [];
    const seen = new Set<HTMLElement>();
    const visitedRoots = new Set<Document | ShadowRoot>([document]);
    const visitedSlots = new Set<Element>();
    const roots: Array<{ root: Document | ShadowRoot; inModal: boolean }> = [
      { root: document, inModal: false },
    ];
    const maxShadowRoots = 320;
    const cap = limit + 1;
    let processedRoots = 0;

    function pushElement(el: HTMLElement | undefined, highPriority: boolean): void {
      if (!el || seen.has(el)) return;
      seen.add(el);
      if (highPriority) {
        prioritized.push(el);
      } else {
        ordinary.push(el);
      }
    }

    function enqueueShadowRoot(sr: ShadowRoot | null | undefined, inModal: boolean): void {
      if (!sr || visitedRoots.has(sr) || roots.length + processedRoots >= maxShadowRoots) return;
      if (sr.host?.getAttribute?.("data-dcc-cua-overlay") === "true") return;
      visitedRoots.add(sr);
      if (inModal) {
        roots.unshift({ root: sr, inModal: true });
      } else {
        roots.push({ root: sr, inModal: false });
      }
    }

    function inspectSlottedNodes(slot: Element, inModal: boolean): void {
      if (visitedSlots.has(slot)) return;
      visitedSlots.add(slot);
      const assignedFn = (slot as { assignedElements?: (opts?: { flatten?: boolean }) => Element[] })
        .assignedElements;
      if (typeof assignedFn !== "function") return;
      let assigned: Element[];
      try {
        assigned = assignedFn.call(slot, { flatten: true });
      } catch {
        return;
      }
      const slotLimit = Math.min(assigned.length, 200);
      for (let i = 0; i < slotLimit; i += 1) {
        const node = assigned[i] as HTMLElement | undefined;
        if (!node) continue;
        const nodeInModal = inModal || isFileInput(node) || Boolean(node.closest?.(MODAL_SELECTOR));
        try {
          if (typeof node.matches === "function" && node.matches(selectors)) {
            if (!nodeInModal || prioritized.length < cap) {
              pushElement(node, nodeInModal);
            }
          }
        } catch {
          // Ignore synthetic mocks that do not implement complex selector matching.
        }
        const shadow = resolveShadowRoot(node);
        if (shadow) enqueueShadowRoot(shadow, nodeInModal);
        if (typeof node.querySelectorAll === "function") {
          const descendants = node.querySelectorAll<HTMLElement>(selectors);
          const descLimit = Math.min(descendants.length, 100);
          for (let j = 0; j < descLimit; j += 1) {
            const desc = descendants[j];
            if (!desc) continue;
            const highPriority = nodeInModal || isFileInput(desc);
            if (highPriority && prioritized.length >= cap) continue;
            pushElement(desc, highPriority);
          }
          const nestedHosts = node.querySelectorAll<HTMLElement>("*");
          const nestedScan = Math.min(nestedHosts.length, 200);
          for (let j = 0; j < nestedScan && roots.length + processedRoots < maxShadowRoots; j += 1) {
            const nested = nestedHosts[j];
            if (!nested) continue;
            const nestedShadow = resolveShadowRoot(nested);
            if (nestedShadow) enqueueShadowRoot(nestedShadow, nodeInModal);
            if (nested.tagName === "SLOT") inspectSlottedNodes(nested, nodeInModal);
          }
        }
      }
    }

    // Prioritize open modal/dialog shadow trees (e.g. YouTube Studio's <ytcp-uploads-dialog>
    // appended at the end of <body> after thousands of background dashboard elements).
    // Queue modal shadow roots before capping light-DOM controls so modal shadow trees are
    // never starved when a dialog has many light-DOM descendants.
    try {
      const modals = document.querySelectorAll<HTMLElement>(MODAL_SELECTOR);
      for (let m = 0; m < modals.length; m += 1) {
        const modal = modals[m];
        if (!modal) continue;
        enqueueShadowRoot(resolveShadowRoot(modal), true);
        if (typeof modal.querySelectorAll === "function") {
          const modalAll = modal.querySelectorAll<HTMLElement>("*");
          const modalScanBound = Math.min(modalAll.length, 2_000);
          for (let i = 0; i < modalScanBound && roots.length + processedRoots < maxShadowRoots; i += 1) {
            const descendant = modalAll[i];
            if (!descendant) continue;
            enqueueShadowRoot(resolveShadowRoot(descendant), true);
            if (descendant.tagName === "SLOT") inspectSlottedNodes(descendant, true);
          }
          if (prioritized.length < cap) {
            const modalMatched = modal.querySelectorAll<HTMLElement>(selectors);
            const matchBound = Math.min(modalMatched.length, cap - prioritized.length);
            for (let i = 0; i < matchBound; i += 1) {
              pushElement(modalMatched[i], true);
            }
          }
        }
      }
    } catch {
      // Fall back to standard document-order traversal if a synthetic DOM lacks selector support.
    }

    while (
      roots.length > 0 &&
      processedRoots < maxShadowRoots &&
      (roots[0]!.inModal ? prioritized.length < cap : prioritized.length + ordinary.length < cap)
    ) {
      const next = roots.shift()!;
      const { root, inModal } = next;
      processedRoots += 1;
      const matched = root.querySelectorAll<HTMLElement>(selectors);
      for (let i = 0; i < matched.length; i += 1) {
        const el = matched[i];
        if (!el) continue;
        const highPriority =
          inModal || isFileInput(el) || Boolean(el.closest?.(MODAL_SELECTOR));
        if (highPriority && prioritized.length >= cap) {
          continue;
        }
        pushElement(el, highPriority);
        if (prioritized.length + ordinary.length >= cap && !highPriority) {
          break;
        }
      }
      if (processedRoots < maxShadowRoots) {
        const all = root.querySelectorAll<HTMLElement>("*");
        const hostScanLimit = Math.min(all.length, 2_500);
        for (let i = 0; i < hostScanLimit && roots.length + processedRoots < maxShadowRoots; i += 1) {
          const host = all[i];
          if (!host) continue;
          const hostInModal = inModal || Boolean(host.closest?.(MODAL_SELECTOR));
          const shadow = resolveShadowRoot(host);
          if (shadow) {
            enqueueShadowRoot(shadow, hostInModal);
          }
          if (host.tagName === "SLOT") {
            inspectSlottedNodes(host, hostInModal);
          }
        }
      }
    }
    return prioritized.concat(ordinary);
  }

  function semanticSnapshot(maxNodes: number) {
    state.generation += 1;
    state.snapshotId = `${state.generation}-${crypto.randomUUID()}`;
    state.refs.clear();
    state.documentUrl = location.href;
    const selectors = [
      "a[href]",
      "button",
      "input",
      "textarea",
      "select",
      "summary",
      "[contenteditable=true]",
      "[contenteditable='']",
      "[onclick]",
      "[role=button]",
      "[role=link]",
      "[role=menuitem]",
      "[role=tab]",
      "[role=combobox]",
      "[role=option]",
      "[role=checkbox]",
      "[role=radio]",
      "[role=switch]",
      "[role=slider]",
      "[role=textbox]",
      "[role=searchbox]",
      "[role=treeitem]",
    ].join(",");
    // Limit expensive per-element style/layout work on pages with a very
    // large number of unrelated candidates. A four-times margin preserves
    // useful coverage while making the work bounded for every snapshot.
    const candidateLimit = Math.min(maxNodes * 4, 1_200);
    const candidates = collectShadowAwareCandidates(selectors, candidateLimit);
    const activeElement = deepActiveElement();
    const refs: DiffableSnapshotRef[] = [];
    const scannedCandidates = Math.min(candidates.length, candidateLimit);
    for (let index = 0; index < scannedCandidates; index += 1) {
      if (refs.length >= maxNodes) break;
      const element = candidates[index];
      if (!element) continue;
      const actions = elementActions(element);
      if (actions.length === 0) continue;
      const visible = visibility(element);
      const fileInput = isFileInput(element);
      const effectiveVisibility = visible ?? (fileInput ? "hidden_file_input" : null);
      if (effectiveVisibility === null) continue;
      const ref = `p${state.generation}:${refs.length + 1}`;
      const name = elementName(element);
      const role = elementRole(element);
      state.refs.set(ref, { element, actions, name, role });
      const sensitive = isSensitiveTextTarget(element);
      const states: Record<string, unknown> = {
        disabled: false,
        focusable: element.tabIndex >= 0,
        focused: normalizeStrictBoolean(activeElement !== null && element === activeElement),
        sensitive,
      };
      if (fileInput) {
        states.file_input = true;
        states.multiple = normalizeStrictBoolean(element.multiple);
        const accept = boundedText(element.accept, 128);
        if (accept) states.accept = accept;
      }
      if (isSelectElement(element) && !sensitive) {
        const allOptions = collectSelectOptions(element);
        const selectedOpt = allOptions.find((opt) => opt.selected) ?? null;
        states.selected_option = selectedOpt ? selectedOpt.label : null;
        states.option_count = allOptions.length;
        states.options = allOptions.slice(0, 24).map((opt) => ({
          value: boundedText(opt.value, 64),
          label: opt.label,
          selected: opt.selected,
          ...(opt.disabled ? { disabled: true } : {}),
        }));
      }
      refs.push({
        ref,
        role,
        name,
        actions,
        states,
        visibility: effectiveVisibility,
        frame: "main",
      });
    }
    const diff = state.previousSnapshotRefs
      ? computeSemanticSnapshotDiff(state.previousSnapshotRefs, refs, state.previousSnapshotId)
      : undefined;
    state.previousSnapshotId = state.snapshotId;
    state.previousSnapshotRefs = refs;
    return {
      snapshot_id: state.snapshotId,
      generation: state.generation,
      complete: refs.length < maxNodes && candidates.length <= candidateLimit,
      document: {
        id: state.documentId,
        origin: location.origin,
        url: boundedText(location.href, 2048),
        title: boundedText(document.title),
      },
      refs,
      ...(diff ? { diff } : {}),
    };
  }

  function staleTarget(reason: string): never {
    throw Object.assign(new Error(`${reason}; take a fresh snapshot`), { code: "stale_observation" });
  }

  // For one selected ref, intersect its viewport fragment with nested scrollports.
  // A target can have a viewport rect yet sit outside its scrolling panel.
  function viewportPoint(element: HTMLElement): { clientX: number; clientY: number } | null {
    const rect = element.getBoundingClientRect();
    let left = Math.max(0, rect.left), right = Math.min(window.innerWidth, rect.right);
    let top = Math.max(0, rect.top), bottom = Math.min(window.innerHeight, rect.bottom);
    for (let node: Element = element; left < right && top < bottom;) {
      const parent: Element | null = node.assignedSlot || node.parentElement ||
        (node.getRootNode?.() as ShadowRoot | undefined)?.host || null;
      if (!parent) break;
      node = parent;
      if (parent === document.scrollingElement) continue;
      const style = getComputedStyle(parent);
      if (style.display === "contents") continue;
      const clipsX = /^(auto|scroll|hidden|clip|overlay)$/.test(style.overflowX);
      const clipsY = /^(auto|scroll|hidden|clip|overlay)$/.test(style.overflowY);
      if (!clipsX && !clipsY) continue;
      const box = parent.getBoundingClientRect();
      if (clipsX) {
        const scale = (parent as HTMLElement).offsetWidth ? box.width / (parent as HTMLElement).offsetWidth : 1;
        const x = box.left + parent.clientLeft * scale;
        left = Math.max(left, x); right = Math.min(right, x + parent.clientWidth * scale);
      }
      if (clipsY) {
        const scale = (parent as HTMLElement).offsetHeight ? box.height / (parent as HTMLElement).offsetHeight : 1;
        const y = box.top + parent.clientTop * scale;
        top = Math.max(top, y); bottom = Math.min(bottom, y + parent.clientHeight * scale);
      }
    }
    return left < right && top < bottom ? { clientX: (left + right) / 2, clientY: (top + bottom) / 2 } : null;
  }

  function resolveRef(command: ClickCommand | TypeCommand | SetInputFilesCommand, action: Action) {
    if (state.documentUrl !== location.href || command.snapshot_id !== state.snapshotId) {
      staleTarget("snapshot is no longer current");
    }
    const entry = state.refs.get(command.ref);
    if (!entry || !entry.actions.includes(action)) staleTarget("ref does not allow this action");
    const { element, name, role } = entry;
    const { documentId, documentUrl, generation } = state;
    const allowHiddenFile = action === "set_input_files" && isFileInput(element);

    function checkTarget(checkName: boolean) {
      assertNotPausedByHuman();
      if (command.session_nonce !== state.sessionNonce || documentId !== state.documentId) {
        throw Object.assign(new Error("target no longer belongs to the paired session"), { code: "pairing_mismatch" });
      }
      if (generation !== state.generation || documentUrl !== location.href || documentUrl !== state.documentUrl ||
          !element.isConnected || (element.ownerDocument && element.ownerDocument !== document)) {
        staleTarget("document or observed target changed");
      }
      // The background's browser-window check predates any scroll or paced
      // lead-in. Do not focus/activate the page if the user has moved away.
      if (action !== "set_input_files" && (document.visibilityState === "hidden" || document.hasFocus?.() === false)) {
        throw Object.assign(new Error("paired document is no longer in the foreground"), { code: "target_not_foreground" });
      }
      if (action === "type") assertOrdinaryTextTarget(element);
      if (elementRole(element) !== role || (checkName && elementName(element) !== name) ||
          !elementActions(element).includes(action)) {
        staleTarget("observed target changed");
      }
    }

    function revalidate(checkName = true) {
      checkTarget(checkName);
      const point = visibility(element) === "in_viewport" ? viewportPoint(element) : null;
      if (!point) staleTarget("target is not in the viewport");
      if (action === "click" && isOccluded(element, point.clientX, point.clientY)) {
        throw Object.assign(new Error("target element is occluded by another layer"), { code: "element_occluded" });
      }
      return point;
    }

    function consume() {
      state.refs.clear();
      state.snapshotId = null;
    }
    checkTarget(true);
    if (allowHiddenFile) {
      consume();
    } else {
      const vis = visibility(element);
      if (!vis) staleTarget("target is hidden");
      if (vis === "offscreen" || !viewportPoint(element)) {
        // Scrolling itself changes the observed UI. Consume before doing it so
        // even a failed/throwing scroll cannot be retried on the old evidence.
        consume();
        try { element.scrollIntoView({ block: "center", inline: "nearest", behavior: "instant" }); }
        catch { staleTarget("target could not be scrolled into view"); }
        revalidate();
      } else {
        revalidate();
        consume();
      }
    }
    return { element, revalidate: () => revalidate(), revalidateAfterEdit: () => revalidate(false) };
  }

  function click(command: ClickCommand) {
    assertNotPausedByHuman();
    const { element, revalidate } = resolveRef(command, "click");
    const rect = element.getBoundingClientRect();
    const cx = rect.left + rect.width * 0.5;
    const cy = rect.top + rect.height * 0.5;
    const [perchX, perchY] = computeStandoffPerch(rect);
    const label = shortTargetLabel(element);
    const agentColor = uxPrefs.character === "voxy" ? "#16B9E6" : "#62C6D2";
    swarmOverlay.setIslandState({
      paired: true,
      origin: location.origin,
      paused: false,
      progress: null,
      tone: "active",
      statusText: label ? `点击「${label}」` : "点击目标",
    });
    swarmOverlay.push({
      agent_id: "voxy-browser",
      name: uxPrefs.character === "voxy" ? "Voxy" : "Dango",
      role: "browser",
      color: agentColor,
      space: "window_px",
      x: perchX,
      y: perchY,
      look_at: [cx, cy],
      click_ray_target: [cx, cy],
      highlight_rect: [rect.left, rect.top, rect.width, rect.height],
      tool: "click",
      verb: "点击",
      effect: "pulse",
      ttl_ms: 4500,
      signal: { domain: "browser", impression: "click", subd_level: 1 },
    });
    const dispatchClick = () => {
      if (typeof element.dispatchEvent === "function") {
        const coords = () => ({ bubbles: true, cancelable: true, ...revalidate() });
        if (typeof PointerEvent === "function") {
          element.dispatchEvent(new PointerEvent("pointerdown", { ...coords(), pointerId: 1, isPrimary: true }));
        }
        if (typeof MouseEvent === "function") {
          element.dispatchEvent(new MouseEvent("mousedown", coords()));
        }
        if (typeof PointerEvent === "function") {
          element.dispatchEvent(new PointerEvent("pointerup", { ...coords(), pointerId: 1, isPrimary: true }));
        }
        if (typeof MouseEvent === "function") {
          element.dispatchEvent(new MouseEvent("mouseup", coords()));
        }
      }
      revalidate();
      element.click();
      return {
        action_attempted: true,
        dom_event_dispatched: true,
        physical_input_sent: false,
        effect: "unverified",
        fresh_observation_required: true,
      };
    };
    const leadIn = PACE_DELAY_MS[uxPrefs.pace];
    if (leadIn > 0) {
      return new Promise((resolve, reject) => {
        setTimeout(() => {
          try {
            resolve(dispatchClick());
          } catch (err) {
            reject(err);
          }
        }, leadIn);
      });
    }
    return dispatchClick();
  }

  // Only ordinary text controls may be written or compared. Re-run this check
  // after page callbacks: an input may still be connected but now hold a secret.
  function assertOrdinaryTextTarget(element: HTMLElement): void {
    const input = element instanceof HTMLInputElement;
    if (isSensitiveTextTarget(element)) {
      throw Object.assign(new Error("credential and payment fields require trusted human input"), {
        code: "trusted_human_required",
      });
    }
    if (isSelectElement(element)) {
      if (element.matches(":disabled") || element.getAttribute("aria-readonly") === "true") {
        throw Object.assign(new Error("select control is not writable"), {
          code: "unsupported_control",
        });
      }
      return;
    }
    const native = input || element instanceof HTMLTextAreaElement;
    // Replacing a rich editor's subtree could destroy markup, embedded controls,
    // or unrelated selections. Accept plain editing hosts, including a browser's
    // lone BR placeholder, but never body/document or an inherited editable.
    const plainEditor = !native && element.isContentEditable &&
      element !== document.body && element !== document.documentElement &&
      element.hasAttribute("contenteditable") && !element.parentElement?.isContentEditable &&
      (element.childElementCount === 0 ||
        (element.childNodes.length === 1 && element.firstElementChild?.tagName === "BR"));
    if ((input && !["text", "search", "email", "url", "tel"].includes(element.type)) ||
        (native && element.readOnly) || element.getAttribute("aria-readonly") === "true" ||
        (!native && !plainEditor)) {
      throw Object.assign(new Error("semantic ref is not a writable plain text control"), {
        code: "unsupported_control",
      });
    }
  }

  function replaceText(command: TypeCommand) {
    assertNotPausedByHuman();
    const { element, revalidate, revalidateAfterEdit } = resolveRef(command, "type");
    const rect = element.getBoundingClientRect();
    const cx = rect.left + rect.width * 0.5;
    const cy = rect.top + rect.height * 0.5;
    const [latchX, latchY] = computeStandoffPerch(rect);
    const label = shortTargetLabel(element);
    const agentColor = uxPrefs.character === "voxy" ? "#16B9E6" : "#62C6D2";
    swarmOverlay.setIslandState({
      paired: true,
      origin: location.origin,
      paused: false,
      progress: null,
      tone: "active",
      statusText: label ? `输入「${label}」` : "正在输入",
    });
    swarmOverlay.push({
      agent_id: "voxy-browser",
      name: uxPrefs.character === "voxy" ? "Voxy" : "Dango",
      role: "browser",
      color: agentColor,
      space: "window_px",
      x: latchX,
      y: latchY,
      look_at: [cx, cy],
      highlight_rect: [rect.left, rect.top, rect.width, rect.height],
      tool: "type",
      verb: "输入",
      effect: "pulse",
      ttl_ms: 4500,
      signal: { domain: "browser", impression: "type", subd_level: 1 },
    });
    const dispatchType = () => {
      revalidate();
      if (isSelectElement(element)) {
        const options = collectSelectOptions(element);
        const matched = matchSelectOption(options, command.text);
        if (!matched) {
          throw Object.assign(new Error("no enabled select option matched the requested text or value"), {
            code: "option_not_found",
          });
        }
        const selectProto =
          typeof HTMLSelectElement === "function" ? HTMLSelectElement.prototype : undefined;
        const selectValue = selectProto
          ? Object.getOwnPropertyDescriptor(selectProto, "value")
          : undefined;
        if (selectValue?.set) {
          selectValue.set.call(element, matched.value);
        } else {
          element.value = matched.value;
        }
        if ("selectedIndex" in element) {
          try {
            element.selectedIndex = matched.index;
          } catch {
            // Read-only selectedIndex in synthetic fixtures.
          }
        }
        const rawOptions = element.options as unknown as ArrayLike<{ selected?: boolean }> | undefined;
        if (rawOptions && typeof rawOptions.length === "number") {
          for (let i = 0; i < rawOptions.length; i += 1) {
            if (rawOptions[i]) rawOptions[i]!.selected = i === matched.index;
          }
        }
        element.dispatchEvent(new Event("input", { bubbles: true, composed: true }));
        let fieldReadback: "matched" | "mismatched" | "unavailable" = "unavailable";
        try {
          revalidateAfterEdit();
          element.dispatchEvent(new Event("change", { bubbles: true, composed: true }));
          revalidateAfterEdit();
          const current = selectValue?.get ? selectValue.get.call(element) : element.value;
          if (typeof current === "string") {
            fieldReadback = current === matched.value ? "matched" : "mismatched";
          }
        } catch {
          // Selection event was delivered.
        }
        return {
          action_attempted: true,
          dom_event_dispatched: true,
          physical_input_sent: false,
          effect: "unverified",
          field_readback: fieldReadback,
          fresh_observation_required: true,
        };
      }
      const native = element instanceof HTMLInputElement || element instanceof HTMLTextAreaElement;
      const value = native ? Object.getOwnPropertyDescriptor(
        element instanceof HTMLTextAreaElement ? HTMLTextAreaElement.prototype : HTMLInputElement.prototype,
        "value",
      ) : undefined;
      if (native && !value?.set) {
        throw Object.assign(new Error("text control has no native value setter"), { code: "unsupported_control" });
      }
      const init = { bubbles: true, composed: true, inputType: "insertReplacementText", data: command.text };
      if (!element.dispatchEvent(new InputEvent("beforeinput", { ...init, cancelable: true }))) {
        throw Object.assign(new Error("page canceled the proposed text replacement"), { code: "edit_canceled" });
      }
      // beforeinput can change the bound control, the page, or the pairing. No
      // focus-dependent commands or document-wide selection for plain editors.
      revalidate();
      if (native) value!.set!.call(element, command.text);
      else element.textContent = command.text;
      element.dispatchEvent(new InputEvent("input", init));

      // Synchronous handlers can normalize, roll back or remount a control.
      // Never follow its replacement, read a newly sensitive field, or expose
      // either text. Equality here is not evidence of an application save.
      let fieldReadback: "matched" | "mismatched" | "unavailable" = "unavailable";
      try {
        revalidateAfterEdit();
        element.dispatchEvent(new Event("change", { bubbles: true, composed: true }));
        revalidateAfterEdit();
        const current = native ? value?.get?.call(element) : element.textContent;
        if (typeof current === "string") fieldReadback = current === command.text ? "matched" : "mismatched";
      } catch {
        // Input was delivered. Losing readback does not prove no effect.
      }
      return {
        action_attempted: true,
        dom_event_dispatched: true,
        physical_input_sent: false,
        effect: "unverified",
        field_readback: fieldReadback,
        fresh_observation_required: true,
      };
    };
    const leadIn = PACE_DELAY_MS[uxPrefs.pace];
    if (leadIn > 0) {
      return new Promise((resolve, reject) => {
        setTimeout(() => {
          try {
            resolve(dispatchType());
          } catch (err) {
            reject(err);
          }
        }, leadIn);
      });
    }
    return dispatchType();
  }

  function stageUploadChunk(command: UploadChunkCommand) {
    if (!state.stagedUpload || state.stagedUpload.uploadId !== command.upload_id) {
      state.stagedUpload = {
        uploadId: command.upload_id,
        files: new Map(),
        totalBytes: 0,
      };
    }
    const bytes = decodeBase64(command.data_base64);
    const staged = state.stagedUpload;
    let fileEntry = staged.files.get(command.file_index);
    if (!fileEntry) {
      fileEntry = {
        totalChunks: command.total_chunks,
        chunks: new Array<Uint8Array | undefined>(command.total_chunks),
        bytes: 0,
      };
      staged.files.set(command.file_index, fileEntry);
    } else if (fileEntry.totalChunks !== command.total_chunks) {
      throw Object.assign(new Error("upload chunk total_chunks mismatch"), {
        code: "upload_staging_invalid",
      });
    }
    const previous = fileEntry.chunks[command.chunk_index];
    const previousBytes = previous ? previous.byteLength : 0;
    const nextFileBytes = fileEntry.bytes - previousBytes + bytes.byteLength;
    const nextTotalBytes = staged.totalBytes - previousBytes + bytes.byteLength;
    if (nextFileBytes > MAX_UPLOAD_FILE_BYTES || nextTotalBytes > MAX_UPLOAD_TOTAL_BYTES) {
      state.stagedUpload = null;
      throw Object.assign(new Error("staged upload exceeds bounded byte limit"), {
        code: "upload_size_exceeded",
      });
    }
    fileEntry.chunks[command.chunk_index] = bytes;
    fileEntry.bytes = nextFileBytes;
    staged.totalBytes = nextTotalBytes;
    const isMilestone =
      command.chunk_index === 0 ||
      command.chunk_index + 1 === command.total_chunks ||
      command.chunk_index % 2 === 0;
    if (isMilestone && typeof window !== "undefined") {
      const progress = Math.min(1, Math.max(0.02, (command.chunk_index + 1) / Math.max(1, command.total_chunks)));
      const pct = Math.round(progress * 100);
      // Route long-running upload progress cleanly to the restrained top Dynamic Island
      // instead of pinning the mascot dead-center over page content.
      swarmOverlay.setIslandState({
        paired: true,
        origin: location.origin,
        paused: humanPaused,
        progress,
        tone: "active",
        statusText: `上传文件 ${pct}% (${command.chunk_index + 1}/${command.total_chunks})`,
      });
    }
    return {
      upload_id: command.upload_id,
      file_index: command.file_index,
      chunk_index: command.chunk_index,
      staged_bytes: bytes.byteLength,
    };
  }

  async function setInputFiles(command: SetInputFilesCommand) {
    assertNotPausedByHuman();
    try {
      const { element } = resolveRef(command, "set_input_files");
      if (!isFileInput(element)) {
        throw Object.assign(new Error("semantic ref is not a file input control"), {
          code: "unsupported_control",
        });
      }
      if (command.files.length > 1 && !element.multiple) {
        throw Object.assign(new Error("file input does not accept multiple files"), {
          code: "single_file_input_only",
        });
      }
      const staged = state.stagedUpload?.uploadId === command.upload_id ? state.stagedUpload : null;
      const assembled: Array<{
        bytes: Uint8Array<ArrayBuffer>;
        name: string;
        mime_type: string;
        size: number;
      }> = [];
      let totalBytes = 0;
      for (let index = 0; index < command.files.length; index += 1) {
        const descriptor = command.files[index]!;
        let combined: Uint8Array<ArrayBuffer>;
        const fileEntry = staged?.files.get(index);
        if (descriptor.size === 0 && !fileEntry) {
          combined = new Uint8Array(new ArrayBuffer(0));
        } else {
          if (!fileEntry) {
            throw Object.assign(new Error("staged upload data is missing"), {
              code: "upload_incomplete",
            });
          }
          if (fileEntry.bytes !== descriptor.size) {
            throw Object.assign(new Error("staged upload byte length does not match descriptor"), {
              code: "upload_size_mismatch",
            });
          }
          combined = new Uint8Array(new ArrayBuffer(descriptor.size));
          let offset = 0;
          for (let chunkIndex = 0; chunkIndex < fileEntry.totalChunks; chunkIndex += 1) {
            const chunk = fileEntry.chunks[chunkIndex];
            if (!chunk) {
              throw Object.assign(new Error("staged upload is missing one or more chunks"), {
                code: "upload_incomplete",
              });
            }
            combined.set(chunk, offset);
            offset += chunk.byteLength;
          }
        }
        if (globalThis.crypto?.subtle?.digest) {
          const digest = hexDigest(await globalThis.crypto.subtle.digest("SHA-256", combined));
          if (digest !== descriptor.sha256) {
            throw Object.assign(new Error("staged file sha256 did not match authorized digest"), {
              code: "upload_digest_mismatch",
            });
          }
        }
        totalBytes += descriptor.size;
        assembled.push({
          bytes: combined,
          name: descriptor.name,
          mime_type: descriptor.mime_type,
          size: descriptor.size,
        });
      }
      const transfer = new DataTransfer();
      for (const item of assembled) {
        transfer.items.add(new File([item.bytes], item.name, { type: item.mime_type }));
      }
      element.files = transfer.files;
      if (!element.files || element.files.length !== command.files.length) {
        throw Object.assign(new Error("browser refused file assignment on input control"), {
          code: "file_assignment_failed",
        });
      }
      const rect = element.getBoundingClientRect();
      const targetRect =
        rect.width > 0 && rect.height > 0
          ? rect
          : (element.labels?.[0]?.getBoundingClientRect() ??
            element.closest?.("label,button,[role=button]")?.getBoundingClientRect() ??
            null);
      swarmOverlay.setIslandState({
        paired: true,
        origin: location.origin,
        paused: false,
        progress: null,
        tone: "done",
        statusText: `✓ 已附加 ${command.files.length} 个文件`,
      });
      if (targetRect && targetRect.width > 0 && targetRect.height > 0) {
        const [px, py] = computeStandoffPerch(targetRect);
        swarmOverlay.push({
          agent_id: "voxy-browser",
          name: uxPrefs.character === "voxy" ? "Voxy" : "Dango",
          role: "browser",
          color: "#10B981",
          space: "window_px",
          x: px,
          y: py,
          look_at: [targetRect.left + targetRect.width * 0.5, targetRect.top + targetRect.height * 0.5],
          highlight_rect: [targetRect.left, targetRect.top, targetRect.width, targetRect.height],
          tool: "click",
          mood: "happy",
          verb: "完成",
          ttl_ms: 4000,
          effect: "pulse",
          signal: { domain: "browser", impression: "done", subd_level: 2 },
        });
      }
      element.dispatchEvent(new Event("input", { bubbles: true }));
      element.dispatchEvent(new Event("change", { bubbles: true }));
      return {
        action_attempted: true,
        dom_event_dispatched: true,
        physical_input_sent: false,
        file_count: command.files.length,
        total_bytes: totalBytes,
        files: assembled.map(({ name, size, mime_type }) => ({ name, size, mime_type })),
        effect: "unverified",
        fresh_observation_required: true,
      };
    } finally {
      if (state.stagedUpload?.uploadId === command.upload_id) {
        state.stagedUpload = null;
      }
    }
  }

  function handle(command: ContentCommand): unknown {
    if (command.method === "pair") {
      state.sessionNonce = command.session_nonce;
      state.documentId = documentIdentity();
      state.documentUrl = location.href;
      state.refs.clear();
      state.snapshotId = null;
      state.previousSnapshotId = null;
      state.previousSnapshotRefs = null;
      state.stagedUpload = null;
      humanPaused = false;
      swarmOverlay.setIslandState({
        paired: true,
        origin: location.origin,
        paused: false,
        progress: null,
        tone: "active",
        statusText: "",
      });
      return {
        paired: true,
        document: {
          id: state.documentId,
          origin: location.origin,
          url: boundedText(location.href, 2048),
        },
      };
    }
    if (!state.sessionNonce || command.session_nonce !== state.sessionNonce) {
      throw Object.assign(new Error("command does not match the paired session"), {
        code: "pairing_mismatch",
      });
    }
    if (command.method === "snapshot") return semanticSnapshot(command.max_nodes);
    if (command.method === "upload_chunk") return stageUploadChunk(command);
    if (command.method === "prepare_navigation") {
      assertNotPausedByHuman();
      if (state.documentUrl !== location.href || command.snapshot_id !== state.snapshotId) {
        throw Object.assign(new Error("snapshot is no longer current"), { code: "stale_observation" });
      }
      state.sessionNonce = null;
      state.documentId = null;
      state.documentUrl = null;
      state.snapshotId = null;
      state.previousSnapshotId = null;
      state.previousSnapshotRefs = null;
      state.stagedUpload = null;
      state.refs.clear();
      humanPaused = false;
      swarmOverlay.setIslandState({ paired: false, paused: false, progress: null, statusText: "" });
      swarmOverlay.push({ agent_id: "voxy-browser", x: 0, y: 0, remove: true });
      return { invalidated: true, pairing_required: true };
    }
    if (command.method === "click") return click(command);
    if (command.method === "set_input_files") return setInputFiles(command);
    return replaceText(command);
  }

  browser.runtime.onMessage.addListener((message: unknown, sender, sendResponse) => {
    if (
      isObject(sender) &&
      typeof sender.id === "string" &&
      typeof browser.runtime?.id === "string" &&
      sender.id !== browser.runtime.id
    ) {
      return false;
    }
    if (isObject(message) && message.type === "dcc_cua_ux_prefs_update") {
      applyUxPrefs(parseUxPrefs(message.prefs));
      sendResponse({ ok: true });
      return false;
    }
    if (isObject(message) && message.type === "dcc_cua_set_paused") {
      humanPaused = Boolean(message.paused);
      swarmOverlay.setIslandState({
        paired: Boolean(state.sessionNonce),
        paused: humanPaused,
        tone: humanPaused ? "paused" : "active",
      });
      sendResponse({ ok: true, paused: humanPaused });
      return false;
    }
    if (isObject(message) && message.type === "dcc_cua_session_unpaired") {
      humanPaused = false;
      state.sessionNonce = null;
      state.refs.clear();
      state.snapshotId = null;
      state.previousSnapshotId = null;
      state.previousSnapshotRefs = null;
      swarmOverlay.setIslandState({ paired: false, paused: false, progress: null, statusText: "" });
      swarmOverlay.clear();
      sendResponse({ ok: true });
      return false;
    }
    if (isObject(message) && message.type === "dcc_cua_swarm_cursor") {
      if (isObject(message.configure)) {
        swarmOverlay.configure(message.configure as unknown as SwarmOverlaySettings);
      }
      if (message.cmd === "clear") {
        swarmOverlay.clear();
      } else if (Array.isArray(message.batch)) {
        for (const item of message.batch) swarmOverlay.push(item as SwarmCursorEvent);
      } else if (isObject(message.event)) {
        swarmOverlay.push(message.event as unknown as SwarmCursorEvent);
      }
      sendResponse({ ok: true });
      return false;
    }
    if (!isObject(message) || message.type !== "dcc_cua_command") return false;
    try {
      const result = handle(validateContentCommand(message.command));
      if (result && typeof (result as Promise<unknown>).then === "function") {
        void (result as Promise<unknown>).then(
          (resolved) => sendResponse({ ok: true, result: resolved }),
          (error) =>
            sendResponse({
              ok: false,
              error: {
                code: errorCode(error),
                message: error instanceof Error ? error.message.slice(0, 256) : "content command failed",
              },
            }),
        );
        return true;
      }
      sendResponse({ ok: true, result });
    } catch (error) {
      sendResponse({
        ok: false,
        error: {
          code: errorCode(error),
          message: error instanceof Error ? error.message.slice(0, 256) : "content command failed",
        },
      });
    }
    return false;
  });

  globalThis.__dccCuaContentBridgeV1 = true;
});
