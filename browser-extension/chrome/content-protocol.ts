import {
  MAX_SNAPSHOT_NODES,
  MAX_TEXT_CHARS,
  MAX_UPLOAD_ID_CHARS,
  PROTOCOL_SCHEMA,
  boundedString,
  isObject,
  validateUploadChunkPayload,
  validateUploadFileDescriptors,
  type NativeRequest,
  type UploadFileDescriptor,
} from "./protocol.ts";

export type Action = "click" | "type" | "set_input_files";
export type PairCommand = {
  schema: typeof PROTOCOL_SCHEMA;
  method: "pair";
  session_nonce: string;
};
export type SnapshotCommand = {
  schema: typeof PROTOCOL_SCHEMA;
  method: "snapshot";
  session_nonce: string;
  max_nodes: number;
};
export type EvidenceCommand = {
  schema: typeof PROTOCOL_SCHEMA;
  session_nonce: string;
  snapshot_id: string;
  ref: string;
};
export type ClickCommand = EvidenceCommand & { method: "click" };
export type TypeCommand = EvidenceCommand & { method: "type"; text: string; replace: true };
export type UploadChunkCommand = {
  schema: typeof PROTOCOL_SCHEMA;
  method: "upload_chunk";
  session_nonce: string;
  upload_id: string;
  file_index: number;
  chunk_index: number;
  total_chunks: number;
  data_base64: string;
};
export type SetInputFilesCommand = EvidenceCommand & {
  method: "set_input_files";
  upload_id: string;
  files: UploadFileDescriptor[];
};
export type PrepareNavigationCommand = { schema: typeof PROTOCOL_SCHEMA; method: "prepare_navigation"; session_nonce: string; snapshot_id: string };
export type ContentCommand =
  | PairCommand
  | SnapshotCommand
  | ClickCommand
  | TypeCommand
  | UploadChunkCommand
  | SetInputFilesCommand
  | PrepareNavigationCommand;

type ForwardedNativeRequest = Exclude<
  NativeRequest,
  {
    method:
      | "ping"
      | "unpair"
      | "reload_extension"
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
      | "cdp_ax_snapshot";
  }
>;
type ContentMethod = ContentCommand["method"];

const METHODS = new Set<ContentMethod>([
  "pair",
  "snapshot",
  "click",
  "type",
  "upload_chunk",
  "set_input_files",
  "prepare_navigation",
]);
const COMMON_KEYS = new Set(["schema", "method", "session_nonce"]);
const METHOD_KEYS: Record<ContentMethod, ReadonlySet<string>> = {
  pair: new Set(),
  snapshot: new Set(["max_nodes"]),
  click: new Set(["snapshot_id", "ref"]),
  type: new Set(["snapshot_id", "ref", "text", "replace"]),
  upload_chunk: new Set(["upload_id", "file_index", "chunk_index", "total_chunks", "data_base64"]),
  set_input_files: new Set(["snapshot_id", "ref", "upload_id", "files"]),
  prepare_navigation: new Set(["snapshot_id"]),
};

function parseContentCommand(value: unknown): ContentCommand {
  if (!isObject(value) || value.schema !== PROTOCOL_SCHEMA) {
    throw new Error("content command schema is unsupported");
  }
  const method = boundedString(value.method, "method", 32) as ContentMethod;
  if (!METHODS.has(method)) {
    throw new Error(`unsupported content method: ${method}`);
  }
  const allowed = new Set([...COMMON_KEYS, ...METHOD_KEYS[method]]);
  for (const key of Object.keys(value)) {
    if (!allowed.has(key)) {
      throw new Error(`unexpected content command field: ${key}`);
    }
  }
  const sessionNonce = boundedString(value.session_nonce, "session_nonce", 64);
  if (method === "pair") {
    return { schema: PROTOCOL_SCHEMA, method, session_nonce: sessionNonce };
  }
  if (method === "snapshot") {
    if (
      !Number.isSafeInteger(value.max_nodes) ||
      (value.max_nodes as number) < 1 ||
      (value.max_nodes as number) > MAX_SNAPSHOT_NODES
    ) {
      throw new Error(`max_nodes must be between 1 and ${MAX_SNAPSHOT_NODES}`);
    }
    return {
      schema: PROTOCOL_SCHEMA,
      method,
      session_nonce: sessionNonce,
      max_nodes: value.max_nodes as number,
    };
  }
  if (method === "prepare_navigation") {
    return { schema: PROTOCOL_SCHEMA, method, session_nonce: sessionNonce,
      snapshot_id: boundedString(value.snapshot_id, "snapshot_id", 128) };
  }
  if (method === "upload_chunk") {
    return {
      schema: PROTOCOL_SCHEMA,
      method,
      session_nonce: sessionNonce,
      ...validateUploadChunkPayload(value),
    };
  }
  const evidence: EvidenceCommand = {
    schema: PROTOCOL_SCHEMA,
    session_nonce: sessionNonce,
    snapshot_id: boundedString(value.snapshot_id, "snapshot_id", 128),
    ref: boundedString(value.ref, "ref", 128),
  };
  if (method === "click") {
    return { ...evidence, method };
  }
  if (method === "set_input_files") {
    return {
      ...evidence,
      method,
      upload_id: boundedString(value.upload_id, "upload_id", MAX_UPLOAD_ID_CHARS),
      files: validateUploadFileDescriptors(value.files),
    };
  }
  if (typeof value.text !== "string" || value.text.length > MAX_TEXT_CHARS) {
    throw new Error(`text must be a string of at most ${MAX_TEXT_CHARS} characters`);
  }
  if (value.replace !== true) {
    throw new Error("type currently requires replace=true");
  }
  return { ...evidence, method, text: value.text, replace: true };
}

export function validateContentCommand(value: unknown): ContentCommand {
  try {
    return parseContentCommand(value);
  } catch (error) {
    const failure = error instanceof Error ? error : new Error("content command is malformed");
    throw Object.assign(failure, { code: "invalid_request" });
  }
}

export function buildPairCommand(sessionNonce: string): PairCommand {
  return validateContentCommand({
    schema: PROTOCOL_SCHEMA,
    method: "pair",
    session_nonce: sessionNonce,
  }) as PairCommand;
}

export function contentCommandFromNative(request: ForwardedNativeRequest): ContentCommand {
  if (request.method === "navigate") {
    return validateContentCommand({ schema: PROTOCOL_SCHEMA, method: "prepare_navigation",
      session_nonce: request.session_nonce, snapshot_id: request.snapshot_id });
  }
  if (request.method === "snapshot") {
    return validateContentCommand({
      schema: PROTOCOL_SCHEMA,
      method: request.method,
      session_nonce: request.session_nonce,
      max_nodes: request.max_nodes,
    });
  }
  if (request.method === "upload_chunk") {
    return validateContentCommand({
      schema: PROTOCOL_SCHEMA,
      method: request.method,
      session_nonce: request.session_nonce,
      upload_id: request.upload_id,
      file_index: request.file_index,
      chunk_index: request.chunk_index,
      total_chunks: request.total_chunks,
      data_base64: request.data_base64,
    });
  }
  const evidence = {
    schema: PROTOCOL_SCHEMA,
    method: request.method,
    session_nonce: request.session_nonce,
    snapshot_id: request.snapshot_id,
    ref: request.ref,
  };
  if (request.method === "click") {
    return validateContentCommand(evidence);
  }
  if (request.method === "set_input_files") {
    return validateContentCommand({
      ...evidence,
      upload_id: request.upload_id,
      files: request.files,
    });
  }
  return validateContentCommand({
    ...evidence,
    text: request.text,
    replace: request.replace,
  });
}
