import { browser } from "wxt/browser";
import { defineUnlistedScript } from "wxt/utils/define-unlisted-script";
import {
  validateContentCommand,
  type Action,
  type ClickCommand,
  type ContentCommand,
  type TypeCommand,
} from "../content-protocol";
import { isObject } from "../protocol";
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

type BridgeState = {
  sessionNonce: string | null;
  documentId: string | null;
  documentUrl: string | null;
  generation: number;
  snapshotId: string | null;
  refs: Map<string, RefEntry>;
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
  };

  function boundedText(value: unknown, maximum = MAX_NAME_CHARS): string {
    return String(value ?? "").replace(/\s+/gu, " ").trim().slice(0, maximum);
  }

  function documentIdentity(): string {
    return `${location.origin}:${crypto.randomUUID()}`;
  }

  function elementRole(element: HTMLElement): string {
    const explicit = boundedText(element.getAttribute("role"), 64).toLowerCase();
    if (explicit) return explicit;
    const tag = element.tagName.toLowerCase();
    const roles: Record<string, string> = {
      a: "link",
      button: "button",
      input:
        element instanceof HTMLInputElement && element.type === "checkbox" ? "checkbox" : "textbox",
      select: "combobox",
      summary: "button",
      textarea: "textbox",
    };
    return roles[tag] ?? "generic";
  }

  function elementName(element: HTMLElement): string {
    const ariaLabel = element.getAttribute("aria-label");
    const alt = element.getAttribute("alt");
    const title = element.getAttribute("title");
    const placeholder = element.getAttribute("placeholder");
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
    const style = getComputedStyle(element);
    if (style.display === "none" || style.visibility === "hidden" || Number(style.opacity) === 0) {
      return null;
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

  function elementActions(element: HTMLElement): Action[] {
    if (element.matches(":disabled") || element.getAttribute("aria-disabled") === "true") {
      return [];
    }
    const actions: Action[] = [];
    if (
      element.matches("a[href],button,input[type=button],input[type=submit],summary") ||
      element.getAttribute("role") === "button" ||
      element.hasAttribute("onclick")
    ) {
      actions.push("click");
    }
    if (
      element.matches("input:not([type=button]):not([type=submit]),textarea") ||
      element.isContentEditable
    ) {
      actions.push("type");
    }
    return actions;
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
      "[onclick]",
      "[role=button]",
      "[role=link]",
      "[role=menuitem]",
    ].join(",");
    // Limit expensive per-element style/layout work on pages with a very
    // large number of unrelated candidates. A four-times margin preserves
    // useful coverage while making the work bounded for every snapshot.
    const candidateLimit = Math.min(maxNodes * 4, 1_200);
    const candidates = document.querySelectorAll<HTMLElement>(selectors);
    const refs: Array<Record<string, unknown>> = [];
    const scannedCandidates = Math.min(candidates.length, candidateLimit);
    for (let index = 0; index < scannedCandidates; index += 1) {
      if (refs.length >= maxNodes) break;
      const element = candidates[index];
      if (!element) continue;
      const actions = elementActions(element);
      if (actions.length === 0) continue;
      const visible = visibility(element);
      if (visible === null) continue;
      const ref = `p${state.generation}:${refs.length + 1}`;
      const name = elementName(element);
      const role = elementRole(element);
      state.refs.set(ref, { element, actions, name, role });
      refs.push({
        ref,
        role,
        name,
        actions,
        states: { disabled: false, focusable: element.tabIndex >= 0,
          sensitive: element instanceof HTMLInputElement && ["password", "file", "hidden"].includes(element.type) },
        visibility: visible,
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

  function resolveRef(command: ClickCommand | TypeCommand, action: Action): HTMLElement {
    if (state.documentUrl !== location.href || command.snapshot_id !== state.snapshotId) {
      throw Object.assign(new Error("snapshot is no longer current"), {
        code: "stale_observation",
      });
    }
    const entry = state.refs.get(command.ref);
    if (!entry || !entry.element.isConnected || !entry.actions.includes(action)
      || !elementActions(entry.element).includes(action) || visibility(entry.element) !== "in_viewport"
      || elementName(entry.element) !== entry.name || elementRole(entry.element) !== entry.role) {
      throw Object.assign(new Error("semantic ref is stale or does not allow this action"), {
        code: "stale_observation",
      });
    }
    state.refs.clear();
    state.snapshotId = null;
    return entry.element;
  }

  function click(command: ClickCommand) {
    const element = resolveRef(command, "click");
    const rect = element.getBoundingClientRect();
    swarmOverlay.push({
      agent_id: "voxy-browser",
      name: "Voxy",
      role: "browser",
      color: "#16B9E6",
      space: "window_px",
      x: rect.left + rect.width * 0.5,
      y: rect.top + rect.height * 0.5,
      highlight_rect: [rect.left, rect.top, rect.width, rect.height],
      tool: "click",
      verb: "Click",
      detail: `Clicked ${elementName(element) || elementRole(element)}`,
      effect: "pulse",
      signal: { domain: "browser", impression: "click", subd_level: 1, badge: "DOM Click" },
    });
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
    if (element instanceof HTMLInputElement && ["password", "file", "hidden"].includes(element.type)) {
      throw Object.assign(new Error("password fields remain a trusted human boundary"), {
        code: "trusted_human_required",
      });
    }
    const rect = element.getBoundingClientRect();
    swarmOverlay.push({
      agent_id: "voxy-browser",
      name: "Voxy",
      role: "browser",
      color: "#16B9E6",
      space: "window_px",
      x: rect.left + rect.width * 0.5,
      y: rect.top + rect.height * 0.5,
      highlight_rect: [rect.left, rect.top, rect.width, rect.height],
      tool: "type",
      verb: "Type",
      detail: `Updated ${elementName(element) || elementRole(element)}`,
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
      element.textContent = command.text;
    } else {
      throw Object.assign(new Error("semantic ref is not a supported text control"), {
        code: "unsupported_control",
      });
    }
    element.dispatchEvent(new InputEvent("input", { bubbles: true, inputType: "insertText" }));
    element.dispatchEvent(new Event("change", { bubbles: true }));
    return {
      action_attempted: true,
      dom_event_dispatched: true,
      physical_input_sent: false,
      effect: "unverified",
      fresh_observation_required: true,
    };
  }

  function handle(command: ContentCommand): unknown {
    if (command.method === "pair") {
      state.sessionNonce = command.session_nonce;
      state.documentId = documentIdentity();
      state.documentUrl = location.href;
      state.refs.clear();
      state.snapshotId = null;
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
    if (command.method === "prepare_navigation") {
      if (state.documentUrl !== location.href || command.snapshot_id !== state.snapshotId) {
        throw Object.assign(new Error("snapshot is no longer current"), { code: "stale_observation" });
      }
      state.sessionNonce = null;
      state.documentId = null;
      state.documentUrl = null;
      state.snapshotId = null;
      state.refs.clear();
      return { invalidated: true, pairing_required: true };
    }
    if (command.method === "click") return click(command);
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
      sendResponse({ ok: true, result: handle(validateContentCommand(message.command)) });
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
