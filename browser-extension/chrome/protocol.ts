import {
  MAX_TAB_GROUP_ORIGIN_PATTERNS,
  MAX_TAB_GROUP_ORIGIN_PATTERN_CHARS,
  MAX_TAB_GROUP_TITLE_CHARS,
  MAX_TAB_GROUP_URL_HINT_CHARS,
  codePointLength,
  isTabGroupColor,
  validateHttpUrlHint,
  validateOriginPattern,
  type TabGroupColor,
} from "./tab-groups.ts";

export const PROTOCOL_SCHEMA = "dcc-cua.browser-extension.v1";
export const PROTOCOL_MIN = 1;
export const PROTOCOL_MAX = 1;
export const MAX_REQUEST_ID_CHARS = 128;
export const MAX_TEXT_CHARS = 4096;
export const MAX_SNAPSHOT_NODES = 300;
export const MAX_UPLOAD_FILES = 32;
export const MAX_UPLOAD_FILE_BYTES = 128 * 1024 * 1024;
export const MAX_UPLOAD_TOTAL_BYTES = 256 * 1024 * 1024;
export const MAX_UPLOAD_CHUNK_BASE64_CHARS = 700_000;
export const MAX_UPLOAD_CHUNKS_PER_FILE = 256;
export const MAX_UPLOAD_ID_CHARS = 128;
export const MAX_FILE_NAME_CHARS = 255;
export const MAX_MIME_TYPE_CHARS = 128;

export type NativeMethod =
  | "ping"
  | "snapshot"
  | "click"
  | "type"
  | "navigate"
  | "upload_chunk"
  | "set_input_files"
  | "list_tab_groups"
  | "list_task_tab_groups"
  | "resolve_existing_task_tab"
  | "ensure_tab_group"
  | "assign_tab_to_group"
  | "resolve_tab_in_group"
  | "list_open_tabs"
  | "claim_tab"
  | "activate_tab"
  | "close_tab"
  | "cdp_set_focus_emulation"
  | "cdp_set_file_input_files"
  | "cdp_ax_snapshot"
  | "unpair"
  | "reload_extension";

export type UploadFileDescriptor = {
  name: string;
  mime_type: string;
  size: number;
  sha256: string;
};

export type NativeHelloAck = {
  schema: typeof PROTOCOL_SCHEMA;
  type: "hello_ack";
  protocol: typeof PROTOCOL_MAX;
  capabilities: string[];
};

type PairedRequestBase = {
  schema: typeof PROTOCOL_SCHEMA;
  request_id: string;
  session_nonce: string;
  tab_id: number;
  task_scope?: string;
};

export type NativeRequest =
  | { schema: typeof PROTOCOL_SCHEMA; request_id: string; method: "ping" }
  | (PairedRequestBase & { method: "snapshot"; max_nodes: number })
  | (PairedRequestBase & { method: "click"; snapshot_id: string; ref: string })
  | (PairedRequestBase & { method: "navigate"; snapshot_id: string; url: string; deadline_unix_ms: number })
  | (PairedRequestBase & {
      method: "type";
      snapshot_id: string;
      ref: string;
      text: string;
      replace: true;
    })
  | (PairedRequestBase & {
      method: "upload_chunk";
      upload_id: string;
      file_index: number;
      chunk_index: number;
      total_chunks: number;
      data_base64: string;
    })
  | (PairedRequestBase & {
      method: "set_input_files";
      snapshot_id: string;
      ref: string;
      upload_id: string;
      files: UploadFileDescriptor[];
    })
  | (PairedRequestBase & { method: "list_tab_groups" })
  | (PairedRequestBase & { method: "list_task_tab_groups" })
  | (PairedRequestBase & { method: "resolve_existing_task_tab"; group: string; url_hint: string })
  | (PairedRequestBase & {
      method: "ensure_tab_group";
      title: string;
      color?: TabGroupColor;
      origin_patterns?: string[];
    })
  | (PairedRequestBase & {
      method: "assign_tab_to_group";
      group: string;
      target_tab_id?: number;
      color?: TabGroupColor;
      origin_pattern?: string;
    })
  | (PairedRequestBase & {
      method: "resolve_tab_in_group";
      group: string;
      url_hint?: string;
      title_hint?: string;
      create_if_missing?: boolean;
      color?: TabGroupColor;
    })
  | (PairedRequestBase & { method: "list_open_tabs" })
  | (PairedRequestBase & { method: "close_tab"; target_tab_id: number })
  | (PairedRequestBase & {
      method: "claim_tab";
      target_tab_id: number;
      title: string;
      url: string;
    })
  | (PairedRequestBase & {
      method: "activate_tab";
      target_tab_id?: number;
    })
  | (PairedRequestBase & {
      method: "cdp_set_focus_emulation";
      enabled: boolean;
    })
  | (PairedRequestBase & {
      method: "cdp_set_file_input_files";
      files: string[];
      backend_node_id: number;
      intercept_chooser?: boolean;
    })
  | (PairedRequestBase & {
      method: "cdp_ax_snapshot";
      max_nodes?: number;
    })
  | (PairedRequestBase & { method: "unpair" })
  | (PairedRequestBase & { method: "reload_extension" });

export type Pairing = {
  session_nonce: string;
  tab_id: number;
  window_id: number;
  origin: string;
  document_id: string;
};

const METHODS = new Set<NativeMethod>([
  "ping",
  "snapshot",
  "click",
  "type",
  "navigate",
  "upload_chunk",
  "set_input_files",
  "list_tab_groups",
  "list_task_tab_groups",
  "resolve_existing_task_tab",
  "ensure_tab_group",
  "assign_tab_to_group",
  "resolve_tab_in_group",
  "list_open_tabs",
  "claim_tab",
  "activate_tab",
  "close_tab",
  "cdp_set_focus_emulation",
  "cdp_set_file_input_files",
  "cdp_ax_snapshot",
  "unpair",
  "reload_extension",
]);
const COMMON_KEYS = new Set(["schema", "request_id", "method", "session_nonce", "tab_id", "task_scope"]);
const METHOD_KEYS: Record<NativeMethod, ReadonlySet<string>> = {
  ping: new Set(),
  snapshot: new Set(["max_nodes"]),
  click: new Set(["snapshot_id", "ref"]),
  type: new Set(["snapshot_id", "ref", "text", "replace"]),
  navigate: new Set(["snapshot_id", "url", "deadline_unix_ms"]),
  upload_chunk: new Set(["upload_id", "file_index", "chunk_index", "total_chunks", "data_base64"]),
  set_input_files: new Set(["snapshot_id", "ref", "upload_id", "files"]),
  list_tab_groups: new Set(),
  list_task_tab_groups: new Set(),
  resolve_existing_task_tab: new Set(["group", "url_hint"]),
  ensure_tab_group: new Set(["title", "color", "origin_patterns"]),
  assign_tab_to_group: new Set(["group", "target_tab_id", "color", "origin_pattern"]),
  resolve_tab_in_group: new Set(["group", "url_hint", "title_hint", "create_if_missing", "color"]),
  list_open_tabs: new Set(),
  claim_tab: new Set(["target_tab_id", "title", "url"]),
  activate_tab: new Set(["target_tab_id"]),
  close_tab: new Set(["target_tab_id"]),
  cdp_set_focus_emulation: new Set(["enabled"]),
  cdp_set_file_input_files: new Set(["files", "backend_node_id", "intercept_chooser"]),
  cdp_ax_snapshot: new Set(["max_nodes"]),
  unpair: new Set(),
  reload_extension: new Set(),
};

export function isObject(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}

export function boundedString(value: unknown, name: string, maximum: number): string {
  if (typeof value !== "string" || value.length === 0 || value.length > maximum) {
    throw new Error(`${name} must be a non-empty string of at most ${maximum} characters`);
  }
  return value;
}

export function boundedCodePointString(value: unknown, name: string, maximum: number): string {
  if (typeof value !== "string" || value.length === 0 || codePointLength(value) > maximum) {
    throw new Error(`${name} must be a non-empty string of at most ${maximum} characters`);
  }
  return value;
}

export function positiveInteger(value: unknown, name: string): number {
  if (!Number.isSafeInteger(value) || (value as number) <= 0) {
    throw new Error(`${name} must be a positive safe integer`);
  }
  return value as number;
}

export function nonNegativeInteger(value: unknown, name: string, maximum: number): number {
  if (!Number.isSafeInteger(value) || (value as number) < 0 || (value as number) > maximum) {
    throw new Error(`${name} must be an integer between 0 and ${maximum}`);
  }
  return value as number;
}

const SAFE_MIME_RE = /^[A-Za-z0-9][A-Za-z0-9!#$&^_.+-]*\/[A-Za-z0-9][A-Za-z0-9!#$&^_.+-]*$/u;
const SHA256_HEX_RE = /^[0-9a-f]{64}$/u;
const BASE64_RE = /^(?:[A-Za-z0-9+/]{4})*(?:[A-Za-z0-9+/]{2}==|[A-Za-z0-9+/]{3}=)?$/u;
const CONTROL_CHAR_RE = /[\u0000-\u001f\u007f]/u;

export function validateUploadChunkPayload(message: Record<string, unknown>) {
  const upload_id = boundedString(message.upload_id, "upload_id", MAX_UPLOAD_ID_CHARS);
  const file_index = nonNegativeInteger(message.file_index, "file_index", MAX_UPLOAD_FILES - 1);
  const total_chunks = positiveInteger(message.total_chunks, "total_chunks");
  if (total_chunks > MAX_UPLOAD_CHUNKS_PER_FILE) {
    throw new Error(`total_chunks must be between 1 and ${MAX_UPLOAD_CHUNKS_PER_FILE}`);
  }
  const chunk_index = nonNegativeInteger(message.chunk_index, "chunk_index", total_chunks - 1);
  if (
    typeof message.data_base64 !== "string" ||
    message.data_base64.length > MAX_UPLOAD_CHUNK_BASE64_CHARS ||
    !BASE64_RE.test(message.data_base64)
  ) {
    throw new Error(
      `data_base64 must be valid base64 of at most ${MAX_UPLOAD_CHUNK_BASE64_CHARS} characters`,
    );
  }
  return { upload_id, file_index, chunk_index, total_chunks, data_base64: message.data_base64 };
}

export function validateUploadFileDescriptors(value: unknown): UploadFileDescriptor[] {
  if (!Array.isArray(value) || value.length < 1 || value.length > MAX_UPLOAD_FILES) {
    throw new Error(`files must contain between 1 and ${MAX_UPLOAD_FILES} entries`);
  }
  let totalBytes = 0;
  const descriptors: UploadFileDescriptor[] = [];
  const allowedKeys = new Set(["name", "mime_type", "size", "sha256"]);
  for (const item of value) {
    if (!isObject(item)) {
      throw new Error("each upload file descriptor must be an object");
    }
    for (const key of Object.keys(item)) {
      if (!allowedKeys.has(key)) {
        throw new Error(`unexpected upload file descriptor field: ${key}`);
      }
    }
    const name = boundedString(item.name, "file name", MAX_FILE_NAME_CHARS);
    if (name === "." || name === ".." || name.includes("/") || name.includes("\\") || CONTROL_CHAR_RE.test(name)) {
      throw new Error("file name must be a safe single basename");
    }
    const mime_type = boundedString(item.mime_type, "mime_type", MAX_MIME_TYPE_CHARS);
    if (!SAFE_MIME_RE.test(mime_type)) {
      throw new Error("mime_type must be a valid MIME type");
    }
    const size = nonNegativeInteger(item.size, "file size", MAX_UPLOAD_FILE_BYTES);
    totalBytes += size;
    if (totalBytes > MAX_UPLOAD_TOTAL_BYTES) {
      throw new Error(`total upload size exceeds ${MAX_UPLOAD_TOTAL_BYTES} bytes`);
    }
    const sha256 = boundedString(item.sha256, "sha256", 64);
    if (!SHA256_HEX_RE.test(sha256)) {
      throw new Error("sha256 must be 64 lowercase hexadecimal characters");
    }
    descriptors.push({ name, mime_type, size, sha256 });
  }
  return descriptors;
}

function nativeMethod(value: unknown): NativeMethod {
  const method = boundedString(value, "method", 32) as NativeMethod;
  if (!METHODS.has(method)) {
    throw new Error(`unsupported native method: ${method}`);
  }
  return method;
}

function capabilities(value: unknown): string[] {
  if (!Array.isArray(value) || value.length < 1 || value.length > 32) {
    throw new Error("capabilities must contain between 1 and 32 entries");
  }
  const entries = value.map((entry) => boundedString(entry, "capability", 128));
  if (new Set(entries).size !== entries.length) {
    throw new Error("capabilities must not contain duplicates");
  }
  return entries;
}

export function validateNativeHelloAck(message: unknown): NativeHelloAck {
  if (!isObject(message)) {
    throw new Error("native hello acknowledgment must be an object");
  }
  const allowed = new Set(["schema", "type", "protocol", "capabilities"]);
  for (const key of Object.keys(message)) {
    if (!allowed.has(key)) {
      throw new Error(`unexpected native hello acknowledgment field: ${key}`);
    }
  }
  if (
    message.schema !== PROTOCOL_SCHEMA ||
    message.type !== "hello_ack" ||
    message.protocol !== PROTOCOL_MAX
  ) {
    throw new Error("native host did not negotiate browser extension protocol v1");
  }
  return {
    schema: PROTOCOL_SCHEMA,
    type: "hello_ack",
    protocol: PROTOCOL_MAX,
    capabilities: capabilities(message.capabilities),
  };
}

export function validateNativeRequest(message: unknown): NativeRequest {
  if (!isObject(message)) {
    throw new Error("native request must be an object");
  }
  if (message.schema !== PROTOCOL_SCHEMA) {
    throw new Error("native request schema is unsupported");
  }
  const requestId = boundedString(message.request_id, "request_id", MAX_REQUEST_ID_CHARS);
  const method = nativeMethod(message.method);
  const allowed = new Set([...COMMON_KEYS, ...METHOD_KEYS[method]]);
  for (const key of Object.keys(message)) {
    if (!allowed.has(key)) {
      throw new Error(`unexpected native request field: ${key}`);
    }
  }
  if (method === "ping") {
    return { schema: PROTOCOL_SCHEMA, request_id: requestId, method };
  }

  const base: PairedRequestBase = {
    schema: PROTOCOL_SCHEMA,
    request_id: requestId,
    session_nonce: boundedString(message.session_nonce, "session_nonce", 64),
    tab_id: positiveInteger(message.tab_id, "tab_id"),
    ...(message.task_scope !== undefined
      ? { task_scope: boundedString(message.task_scope, "task_scope", 256) } : {}),
  };
  if (method === "snapshot") {
    const maxNodes = message.max_nodes ?? MAX_SNAPSHOT_NODES;
    if (!Number.isSafeInteger(maxNodes) || (maxNodes as number) < 1 || (maxNodes as number) > MAX_SNAPSHOT_NODES) {
      throw new Error(`max_nodes must be between 1 and ${MAX_SNAPSHOT_NODES}`);
    }
    return { ...base, method, max_nodes: maxNodes as number };
  }

  if (
    method === "unpair" ||
    method === "reload_extension" ||
    method === "list_tab_groups" ||
    method === "list_task_tab_groups" ||
    method === "list_open_tabs"
  ) {
    return { ...base, method };
  }
  if (method === "close_tab") {
    if (!base.task_scope) throw new Error("close_tab requires a native task scope");
    return { ...base, method, target_tab_id: positiveInteger(message.target_tab_id, "target_tab_id") };
  }
  if (method === "claim_tab") {
    const target_tab_id = positiveInteger(message.target_tab_id, "target_tab_id");
    if (typeof message.title !== "string") {
      throw new Error("title must be a string");
    }
    const title = message.title;
    if (codePointLength(title) > 256 || CONTROL_CHAR_RE.test(title)) {
      throw new Error("title must be at most 256 printable characters");
    }
    const url = validateHttpUrlHint(
      boundedCodePointString(message.url, "url", MAX_TAB_GROUP_URL_HINT_CHARS),
    );
    return { ...base, method, target_tab_id, title, url };
  }
  if (method === "activate_tab") {
    const target_tab_id =
      message.target_tab_id !== undefined
        ? positiveInteger(message.target_tab_id, "target_tab_id")
        : undefined;
    return {
      ...base,
      method,
      ...(target_tab_id !== undefined ? { target_tab_id } : {}),
    };
  }
  if (method === "cdp_set_focus_emulation") {
    if (typeof message.enabled !== "boolean") {
      throw new Error("enabled must be a boolean");
    }
    return { ...base, method, enabled: message.enabled };
  }
  if (method === "cdp_set_file_input_files") {
    if (!Array.isArray(message.files) || message.files.length < 1 || message.files.length > 32) {
      throw new Error("files must contain between 1 and 32 entries");
    }
    const files = message.files.map((item) => boundedString(item, "file", 4096));
    const backend_node_id = positiveInteger(message.backend_node_id, "backend_node_id");
    const intercept_chooser =
      message.intercept_chooser !== undefined
        ? (() => {
            if (typeof message.intercept_chooser !== "boolean") {
              throw new Error("intercept_chooser must be a boolean");
            }
            return message.intercept_chooser;
          })()
        : undefined;
    return {
      ...base,
      method,
      files,
      backend_node_id,
      ...(intercept_chooser !== undefined ? { intercept_chooser } : {}),
    };
  }
  if (method === "cdp_ax_snapshot") {
    const max_nodes =
      message.max_nodes !== undefined
        ? (() => {
            const count = positiveInteger(message.max_nodes, "max_nodes");
            if (count > 512) throw new Error("max_nodes must be between 1 and 512");
            return count;
          })()
        : undefined;
    return { ...base, method, ...(max_nodes !== undefined ? { max_nodes } : {}) };
  }
  if (method === "ensure_tab_group") {
    const title = boundedCodePointString(message.title, "title", MAX_TAB_GROUP_TITLE_CHARS);
    if (CONTROL_CHAR_RE.test(title) || title.trim().length === 0) {
      throw new Error("title must contain non-empty printable characters");
    }
    const color =
      message.color !== undefined
        ? (() => {
            if (!isTabGroupColor(message.color)) {
              throw new Error("color must be a valid tab group color");
            }
            return message.color;
          })()
        : undefined;
    const origin_patterns =
      message.origin_patterns !== undefined
        ? (() => {
            if (
              !Array.isArray(message.origin_patterns) ||
              message.origin_patterns.length > MAX_TAB_GROUP_ORIGIN_PATTERNS
            ) {
              throw new Error(
                `origin_patterns must be an array of at most ${MAX_TAB_GROUP_ORIGIN_PATTERNS} entries`,
              );
            }
            return message.origin_patterns.map((entry) => {
              const pattern = boundedCodePointString(
                entry,
                "origin_pattern",
                MAX_TAB_GROUP_ORIGIN_PATTERN_CHARS,
              );
              return validateOriginPattern(pattern);
            });
          })()
        : undefined;
    return {
      ...base,
      method,
      title,
      ...(color !== undefined ? { color } : {}),
      ...(origin_patterns !== undefined ? { origin_patterns } : {}),
    };
  }
  if (method === "assign_tab_to_group") {
    const group = boundedCodePointString(message.group, "group", MAX_TAB_GROUP_TITLE_CHARS);
    if (CONTROL_CHAR_RE.test(group) || group.trim().length === 0) {
      throw new Error("group must contain non-empty printable characters");
    }
    const target_tab_id =
      message.target_tab_id !== undefined
        ? positiveInteger(message.target_tab_id, "target_tab_id")
        : undefined;
    const color =
      message.color !== undefined
        ? (() => {
            if (!isTabGroupColor(message.color)) {
              throw new Error("color must be a valid tab group color");
            }
            return message.color;
          })()
        : undefined;
    const origin_pattern =
      message.origin_pattern !== undefined
        ? validateOriginPattern(
            boundedCodePointString(
              message.origin_pattern,
              "origin_pattern",
              MAX_TAB_GROUP_ORIGIN_PATTERN_CHARS,
            ),
          )
        : undefined;
    return {
      ...base,
      method,
      group,
      ...(target_tab_id !== undefined ? { target_tab_id } : {}),
      ...(color !== undefined ? { color } : {}),
      ...(origin_pattern !== undefined ? { origin_pattern } : {}),
    };
  }
  if (method === "resolve_existing_task_tab") {
    const group = boundedCodePointString(message.group, "group", MAX_TAB_GROUP_TITLE_CHARS);
    if (CONTROL_CHAR_RE.test(group) || group.trim().length === 0) {
      throw new Error("group must contain non-empty printable characters");
    }
    const url_hint = validateHttpUrlHint(
      boundedCodePointString(message.url_hint, "url_hint", MAX_TAB_GROUP_URL_HINT_CHARS),
    );
    return { ...base, method, group, url_hint };
  }
  if (method === "resolve_tab_in_group") {
    const group = boundedCodePointString(message.group, "group", MAX_TAB_GROUP_TITLE_CHARS);
    if (CONTROL_CHAR_RE.test(group) || group.trim().length === 0) {
      throw new Error("group must contain non-empty printable characters");
    }
    const url_hint =
      message.url_hint !== undefined
        ? validateHttpUrlHint(
            boundedCodePointString(message.url_hint, "url_hint", MAX_TAB_GROUP_URL_HINT_CHARS),
          )
        : undefined;
    const title_hint =
      message.title_hint !== undefined
        ? (() => {
            const hint = boundedCodePointString(
              message.title_hint,
              "title_hint",
              MAX_TAB_GROUP_TITLE_CHARS,
            );
            if (CONTROL_CHAR_RE.test(hint)) {
              throw new Error("title_hint must not contain control characters");
            }
            return hint;
          })()
        : undefined;
    const create_if_missing =
      message.create_if_missing !== undefined
        ? (() => {
            if (typeof message.create_if_missing !== "boolean") {
              throw new Error("create_if_missing must be a boolean");
            }
            return message.create_if_missing;
          })()
        : undefined;
    const color =
      message.color !== undefined
        ? (() => {
            if (!isTabGroupColor(message.color)) {
              throw new Error("color must be a valid tab group color");
            }
            return message.color;
          })()
        : undefined;
    return {
      ...base,
      method,
      group,
      ...(url_hint !== undefined ? { url_hint } : {}),
      ...(title_hint !== undefined ? { title_hint } : {}),
      ...(create_if_missing !== undefined ? { create_if_missing } : {}),
      ...(color !== undefined ? { color } : {}),
    };
  }
  if (method === "upload_chunk") {
    return { ...base, method, ...validateUploadChunkPayload(message) };
  }
  if (method === "navigate") {
    const url = new URL(boundedString(message.url, "url", 2048));
    if (!['http:', 'https:'].includes(url.protocol) || url.username || url.password) {
      throw new Error("navigation requires an HTTP(S) URL without credentials");
    }
    return { ...base, method, url: url.href,
      snapshot_id: boundedString(message.snapshot_id, "snapshot_id", 128),
      deadline_unix_ms: positiveInteger(message.deadline_unix_ms, "deadline_unix_ms") };
  }
  const evidence = {
    snapshot_id: boundedString(message.snapshot_id, "snapshot_id", 128),
    ref: boundedString(message.ref, "ref", 128),
  };
  if (method === "click") {
    return { ...base, method, ...evidence };
  }
  if (method === "set_input_files") {
    return {
      ...base,
      method,
      ...evidence,
      upload_id: boundedString(message.upload_id, "upload_id", MAX_UPLOAD_ID_CHARS),
      files: validateUploadFileDescriptors(message.files),
    };
  }
  if (typeof message.text !== "string" || message.text.length > MAX_TEXT_CHARS) {
    throw new Error(`text must be a string of at most ${MAX_TEXT_CHARS} characters`);
  }
  if (message.replace !== true) {
    throw new Error("type currently requires replace=true");
  }
  return { ...base, method, ...evidence, text: message.text, replace: true };
}

export function buildHello(pairing: Pairing, extension: { id: string; version: string }) {
  return {
    schema: PROTOCOL_SCHEMA,
    type: "hello",
    protocol: { min: PROTOCOL_MIN, max: PROTOCOL_MAX },
    extension: {
      id: boundedString(extension.id, "extension id", 128),
      version: boundedString(extension.version, "extension version", 64),
    },
    capabilities: [
      "explicit_tab_pairing_v1",
      "semantic_snapshot_v1",
      "dom_click_v1",
      "dom_replace_text_v1",
      "tab_navigation_v1",
      "dom_set_input_files_v1",
      "semantic_tab_groups_v1",
      "task_tab_group_lookup_v1",
      "autonomous_tab_control_v1",
      "task_tab_cleanup_v1",
      "cdp_enhanced_opt_in_v1",
      "extension_reload_v1",
    ],
    pairing,
  };
}

export function successResponse(requestId: string, result: unknown) {
  return { schema: PROTOCOL_SCHEMA, type: "response", request_id: requestId, ok: true, result };
}

export function errorResponse(requestId: unknown, code: string, message: string) {
  return {
    schema: PROTOCOL_SCHEMA,
    type: "response",
    request_id:
      typeof requestId === "string" && requestId.length <= MAX_REQUEST_ID_CHARS
        ? requestId
        : "invalid-request",
    ok: false,
    error: {
      code: boundedString(code, "error code", 64),
      message: boundedString(message, "error message", 256),
    },
  };
}
