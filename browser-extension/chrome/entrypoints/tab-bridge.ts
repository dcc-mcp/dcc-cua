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
  BrowserSwarmOverlay,
  type SwarmCursorEvent,
  type SwarmOverlaySettings,
} from "../swarm-overlay";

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
  refs: Map<string, RefEntry>;
  stagedUpload: StagedUpload | null;
};

function errorCode(error: unknown): string {
  return isObject(error) && typeof error.code === "string" ? error.code : "content_command_failed";
}

export default defineUnlistedScript(() => {
  if (globalThis.__dccCuaContentBridgeV1) return;

  const MAX_NAME_CHARS = 256;
  const swarmOverlay = new BrowserSwarmOverlay();
  const state: BridgeState = {
    sessionNonce: null,
    documentId: null,
    documentUrl: null,
    generation: 0,
    snapshotId: null,
    refs: new Map(),
    stagedUpload: null,
  };

  function isFileInput(element: HTMLElement): element is HTMLInputElement {
    return element instanceof HTMLInputElement && element.type === "file";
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

  function collectCandidates(selectors: string, limit: number): HTMLElement[] {
    const results: HTMLElement[] = [];
    const seen = new Set<HTMLElement>();
    const roots: Array<Document | ShadowRoot> = [document];
    const maxShadowRoots = 64;
    let visitedRoots = 0;

    while (roots.length > 0 && results.length <= limit && visitedRoots < maxShadowRoots) {
      const root = roots.shift();
      if (!root) break;
      visitedRoots += 1;

      const matched = root.querySelectorAll<HTMLElement>(selectors);
      for (let i = 0; i < matched.length && results.length <= limit; i += 1) {
        const el = matched[i];
        if (el && !seen.has(el)) {
          seen.add(el);
          results.push(el);
        }
      }

      if (results.length <= limit && typeof root.querySelectorAll === "function") {
        // Discover nested open/closed Shadow DOM hosts within a bounded budget.
        const all = root.querySelectorAll("*");
        const hostScanLimit = Math.min(all.length, 400);
        for (let i = 0; i < hostScanLimit && roots.length + visitedRoots < maxShadowRoots; i += 1) {
          const host = all[i];
          if (!host) continue;
          const shadow = resolveShadowRoot(host);
          if (shadow) roots.push(shadow);
        }
      }
    }

    return results;
  }

  function labelledByText(element: HTMLElement): string {
    const ids = element.getAttribute("aria-labelledby");
    if (!ids || typeof document.getElementById !== "function") return "";
    const parts: string[] = [];
    for (const id of ids.trim().split(/\s+/u)) {
      if (!id) continue;
      const target = document.getElementById(id);
      const text = target?.textContent?.trim();
      if (text) parts.push(text);
      if (parts.join(" ").length >= MAX_NAME_CHARS) break;
    }
    return parts.join(" ");
  }

  function associatedLabelText(element: HTMLElement): string {
    const id = element.getAttribute("id");
    if (!id || typeof document.querySelector !== "function") return "";
    if (!element.matches("input,textarea,select")) return "";
    try {
      const escaped = typeof CSS !== "undefined" && typeof CSS.escape === "function"
        ? CSS.escape(id)
        : id.replace(/["\\]/gu, "\\$&");
      const label = document.querySelector(`label[for="${escaped}"]`);
      return label?.textContent?.trim() ?? "";
    } catch {
      return "";
    }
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
    const textContent = element.textContent ?? "";
    if (textContent.trim()) {
      return snapshotElementName({ innerText: textContent });
    }
    // Generated content and other browser-rendered text have no textContent;
    // retain the old fallback only when the cheap path cannot provide a name.
    return snapshotElementName({ innerText: element.innerText });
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

  function isOccluded(element: HTMLElement): boolean {
    if (typeof document.elementsFromPoint !== "function") return false;
    const rect = element.getBoundingClientRect();
    const cx = rect.left + rect.width / 2;
    const cy = rect.top + rect.height / 2;
    if (cx < 0 || cy < 0 || cx > window.innerWidth || cy > window.innerHeight) return false;
    const stack = document.elementsFromPoint(cx, cy);
    if (!Array.isArray(stack) || stack.length === 0) return false;
    const top = stack[0];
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
    const seenRoots = new Set<Document | ShadowRoot>([document]);
    const roots: Array<{ root: Document | ShadowRoot; inModal: boolean }> = [
      { root: document, inModal: false },
    ];
    const maxRoots = 320;
    const cap = limit + 1;
    let visitedRoots = 0;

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
      if (!sr || seenRoots.has(sr) || roots.length + visitedRoots >= maxRoots) return;
      seenRoots.add(sr);
      if (inModal) {
        roots.unshift({ root: sr, inModal: true });
      } else {
        roots.push({ root: sr, inModal: false });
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
        enqueueShadowRoot(modal.shadowRoot, true);
        const modalAll = modal.querySelectorAll<HTMLElement>("*");
        const modalScanBound = Math.min(modalAll.length, 2_000);
        for (let i = 0; i < modalScanBound && roots.length + visitedRoots < maxRoots; i += 1) {
          enqueueShadowRoot(modalAll[i]?.shadowRoot, true);
        }
        if (prioritized.length < cap) {
          const modalMatched = modal.querySelectorAll<HTMLElement>(selectors);
          const matchBound = Math.min(modalMatched.length, cap - prioritized.length);
          for (let i = 0; i < matchBound; i += 1) {
            pushElement(modalMatched[i], true);
          }
        }
      }
    } catch {
      // Fall back to standard document-order traversal if a synthetic DOM lacks selector support.
    }

    while (
      roots.length > 0 &&
      visitedRoots < maxRoots &&
      (roots[0]!.inModal ? prioritized.length < cap : prioritized.length + ordinary.length < cap)
    ) {
      const next = roots.shift()!;
      const { root, inModal } = next;
      visitedRoots += 1;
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
      if (visitedRoots < maxRoots) {
        const all = root.querySelectorAll<HTMLElement>("*");
        const scanBound = Math.min(all.length, 2_500);
        for (let i = 0; i < scanBound && roots.length + visitedRoots < maxRoots; i += 1) {
          const host = all[i];
          if (host?.shadowRoot) {
            const hostInModal = inModal || Boolean(host.closest?.(MODAL_SELECTOR));
            enqueueShadowRoot(host.shadowRoot, hostInModal);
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
    const refs: Array<Record<string, unknown>> = [];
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
      const states: Record<string, unknown> = {
        disabled: false,
        focusable: element.tabIndex >= 0,
        sensitive: element instanceof HTMLInputElement && ["password", "hidden"].includes(element.type),
      };
      if (fileInput) {
        states.file_input = true;
        states.multiple = Boolean(element.multiple);
        const accept = boundedText(element.accept, 128);
        if (accept) states.accept = accept;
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
    };
  }

  function resolveRef(
    command: ClickCommand | TypeCommand | SetInputFilesCommand,
    action: Action,
  ): HTMLElement {
    if (state.documentUrl !== location.href || command.snapshot_id !== state.snapshotId) {
      throw Object.assign(new Error("snapshot is no longer current"), {
        code: "stale_observation",
      });
    }
    const entry = state.refs.get(command.ref);
    const allowHiddenFile = action === "set_input_files" && entry !== undefined && isFileInput(entry.element);
    const vis = entry ? visibility(entry.element) : "hidden";
    const visOk = allowHiddenFile || vis === "in_viewport" || vis === "offscreen";
    if (!entry || !entry.element.isConnected || !entry.actions.includes(action)
      || !elementActions(entry.element).includes(action)
      || !visOk
      || elementName(entry.element) !== entry.name || elementRole(entry.element) !== entry.role) {
      throw Object.assign(new Error("semantic ref is stale or does not allow this action"), {
        code: "stale_observation",
      });
    }
    if (!allowHiddenFile && vis === "offscreen" && typeof entry.element.scrollIntoView === "function") {
      entry.element.scrollIntoView({ block: "center", inline: "nearest", behavior: "instant" });
    }
    if (action === "click" && isOccluded(entry.element)) {
      throw Object.assign(new Error("target element is occluded by another layer"), {
        code: "element_occluded",
      });
    }
    state.refs.clear();
    state.snapshotId = null;
    return entry.element;
  }

  function click(command: ClickCommand) {
    const element = resolveRef(command, "click");
    const rect = element.getBoundingClientRect();
    const cx = rect.left + rect.width * 0.5;
    const cy = rect.top + rect.height * 0.5;
    const perchX = Math.max(36, Math.min((window.innerWidth || 1280) - 36, cx - 38));
    const perchY = Math.max(36, Math.min((window.innerHeight || 720) - 36, cy - 30));
    swarmOverlay.push({
      agent_id: "voxy-browser",
      name: "Voxy",
      role: "browser",
      color: "#16B9E6",
      space: "window_px",
      x: perchX,
      y: perchY,
      look_at: [cx, cy],
      click_ray_target: [cx, cy],
      highlight_rect: [rect.left, rect.top, rect.width, rect.height],
      tool: "click",
      verb: "Click",
      thought: `Clicking ${elementName(element) || elementRole(element)}`,
      effect: "pulse",
      signal: { domain: "browser", impression: "click", subd_level: 1, badge: "DOM Click" },
    });
    if (typeof element.dispatchEvent === "function") {
      const coords = {
        bubbles: true,
        cancelable: true,
        clientX: rect.left + rect.width / 2,
        clientY: rect.top + rect.height / 2,
      };
      if (typeof PointerEvent === "function") {
        element.dispatchEvent(new PointerEvent("pointerdown", { ...coords, pointerId: 1, isPrimary: true }));
      }
      if (typeof MouseEvent === "function") {
        element.dispatchEvent(new MouseEvent("mousedown", coords));
      }
      if (typeof PointerEvent === "function") {
        element.dispatchEvent(new PointerEvent("pointerup", { ...coords, pointerId: 1, isPrimary: true }));
      }
      if (typeof MouseEvent === "function") {
        element.dispatchEvent(new MouseEvent("mouseup", coords));
      }
    }
    element.click();
    return {
      action_attempted: true,
      dom_event_dispatched: true,
      physical_input_sent: false,
      effect: "unverified",
      fresh_observation_required: true,
    };
  }

  function replaceText(command: TypeCommand) {
    const element = resolveRef(command, "type");
    if (element instanceof HTMLInputElement && ["password", "hidden"].includes(element.type)) {
      throw Object.assign(new Error("password fields remain a trusted human boundary"), {
        code: "trusted_human_required",
      });
    }
    if (isFileInput(element)) {
      throw Object.assign(new Error("file inputs require authorized set_input_files"), {
        code: "unsupported_control",
      });
    }
    const rect = element.getBoundingClientRect();
    const cx = rect.left + rect.width * 0.5;
    const cy = rect.top + rect.height * 0.5;
    const latchX = Math.max(36, Math.min((window.innerWidth || 1280) - 36, rect.left - 24));
    swarmOverlay.push({
      agent_id: "voxy-browser",
      name: "Voxy",
      role: "browser",
      color: "#16B9E6",
      space: "window_px",
      x: latchX,
      y: cy,
      look_at: [cx, cy],
      highlight_rect: [rect.left, rect.top, rect.width, rect.height],
      tool: "type",
      verb: "Typing",
      thought: `Typing into ${elementName(element) || elementRole(element)}`,
      effect: "pulse",
      signal: { domain: "browser", impression: "type", subd_level: 1, badge: "DOM Type" },
    });
    if (element instanceof HTMLInputElement || element instanceof HTMLTextAreaElement) {
      const prototype =
        element instanceof HTMLTextAreaElement
          ? HTMLTextAreaElement.prototype
          : HTMLInputElement.prototype;
      const setter = Object.getOwnPropertyDescriptor(prototype, "value")?.set;
      if (!setter) {
        throw Object.assign(new Error("text control has no native value setter"), {
          code: "unsupported_control",
        });
      }
      setter.call(element, command.text);
    } else if (element.isContentEditable) {
      if (typeof element.focus === "function") element.focus();
      let inserted = false;
      if (typeof document.execCommand === "function") {
        try {
          document.execCommand("selectAll", false);
          inserted = document.execCommand("insertText", false, command.text);
        } catch {
          inserted = false;
        }
      }
      if (!inserted) {
        element.textContent = command.text;
      }
    } else {
      throw Object.assign(new Error("semantic ref is not a supported text control"), {
        code: "unsupported_control",
      });
    }
    element.dispatchEvent(new InputEvent("input", { bubbles: true, inputType: "insertText", data: command.text }));
    element.dispatchEvent(new Event("change", { bubbles: true }));
    return {
      action_attempted: true,
      dom_event_dispatched: true,
      physical_input_sent: false,
      effect: "unverified",
      fresh_observation_required: true,
    };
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
      swarmOverlay.push({
        agent_id: "voxy-browser",
        name: "Voxy",
        role: "browser",
        color: "#16B9E6",
        space: "window_px",
        x: window.innerWidth * 0.5,
        y: window.innerHeight * 0.5,
        tool: "inspect",
        verb: "Uploading",
        detail: `Streaming chunk ${command.chunk_index + 1}/${command.total_chunks}`,
        progress,
        ttl_ms: 9000,
        signal: { domain: "browser", impression: "wait", subd_level: 1, badge: "Upload" },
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
    try {
      const element = resolveRef(command, "set_input_files");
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
            { left: window.innerWidth * 0.5 - 40, top: window.innerHeight * 0.5 - 20, width: 80, height: 40 });
      swarmOverlay.push({
        agent_id: "voxy-browser",
        name: "Voxy",
        role: "browser",
        color: "#16B9E6",
        space: "window_px",
        x: targetRect.left + targetRect.width * 0.5,
        y: targetRect.top + targetRect.height * 0.5,
        highlight_rect: [targetRect.left, targetRect.top, targetRect.width, targetRect.height],
        tool: "click",
        mood: "happy",
        verb: "Uploaded",
        detail: `Attached ${command.files.length} file${command.files.length === 1 ? "" : "s"}`,
        progress: 1,
        ttl_ms: 6000,
        effect: "pulse",
        signal: { domain: "browser", impression: "done", subd_level: 2, badge: "Done" },
      });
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
      state.stagedUpload = null;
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
      if (state.documentUrl !== location.href || command.snapshot_id !== state.snapshotId) {
        throw Object.assign(new Error("snapshot is no longer current"), { code: "stale_observation" });
      }
      state.sessionNonce = null;
      state.documentId = null;
      state.documentUrl = null;
      state.snapshotId = null;
      state.stagedUpload = null;
      state.refs.clear();
      swarmOverlay.push({ agent_id: "voxy-browser", x: 0, y: 0, remove: true });
      return { invalidated: true, pairing_required: true };
    }
    if (command.method === "click") return click(command);
    if (command.method === "set_input_files") return setInputFiles(command);
    return replaceText(command);
  }

  browser.runtime.onMessage.addListener((message: unknown, _sender, sendResponse) => {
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
