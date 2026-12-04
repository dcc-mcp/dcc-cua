import assert from "node:assert/strict";
import test from "node:test";

import {
  buildPairCommand,
  contentCommandFromNative,
  validateContentCommand,
} from "../content-protocol.ts";
import { PROTOCOL_SCHEMA, validateNativeRequest } from "../protocol.ts";

test("content commands use the same bounded contract as native requests", () => {
  const request = validateNativeRequest({
    schema: PROTOCOL_SCHEMA,
    request_id: "request-1",
    method: "snapshot",
    session_nonce: "session-1",
    tab_id: 42,
    max_nodes: 300,
  });
  if (request.method !== "snapshot") throw new Error("expected snapshot request");

  assert.deepEqual(contentCommandFromNative(request), {
    schema: PROTOCOL_SCHEMA,
    method: "snapshot",
    session_nonce: "session-1",
    max_nodes: 300,
  });
});

test("content parser rejects unknown fields and weaker bounds", () => {
  const pair = buildPairCommand("session-1");
  assert.deepEqual(validateContentCommand(pair), pair);
  assert.throws(() => validateContentCommand({ ...pair, ignored: true }));
  assert.throws(() =>
    validateContentCommand({
      schema: PROTOCOL_SCHEMA,
      method: "snapshot",
      session_nonce: "session-1",
      max_nodes: 301,
    }),
  );
  assert.throws(() =>
    validateContentCommand({
      schema: PROTOCOL_SCHEMA,
      method: "type",
      session_nonce: "session-1",
      snapshot_id: "snapshot-1",
      ref: "p1:1",
      text: "x".repeat(4097),
      replace: true,
    }),
  );
});

test("content translation strips native-only routing fields", () => {
  const request = validateNativeRequest({
    schema: PROTOCOL_SCHEMA,
    request_id: "request-2",
    method: "click",
    session_nonce: "session-1",
    tab_id: 42,
    snapshot_id: "snapshot-1",
    ref: "p1:1",
  });
  if (request.method !== "click") throw new Error("expected click request");

  const content = contentCommandFromNative(request);
  assert.equal("request_id" in content, false);
  assert.equal("tab_id" in content, false);
  assert.deepEqual(validateContentCommand(content), content);

  const chunk = validateNativeRequest({
    schema: PROTOCOL_SCHEMA,
    request_id: "request-3",
    method: "upload_chunk",
    session_nonce: "session-1",
    tab_id: 42,
    upload_id: "upload-1",
    file_index: 0,
    chunk_index: 0,
    total_chunks: 1,
    data_base64: "aGVsbG8=",
  });
  if (chunk.method !== "upload_chunk") throw new Error("expected upload_chunk");
  const chunkContent = contentCommandFromNative(chunk);
  assert.equal("request_id" in chunkContent, false);
  assert.equal("tab_id" in chunkContent, false);
  assert.deepEqual(validateContentCommand(chunkContent), chunkContent);

  const upload = validateNativeRequest({
    schema: PROTOCOL_SCHEMA,
    request_id: "request-4",
    method: "set_input_files",
    session_nonce: "session-1",
    tab_id: 42,
    snapshot_id: "snapshot-1",
    ref: "p1:3",
    upload_id: "upload-1",
    files: [
      {
        name: "clip.mp4",
        mime_type: "video/mp4",
        size: 5,
        sha256: "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824",
      },
    ],
  });
  if (upload.method !== "set_input_files") throw new Error("expected set_input_files");
  const uploadContent = contentCommandFromNative(upload);
  assert.equal("request_id" in uploadContent, false);
  assert.equal("tab_id" in uploadContent, false);
  assert.deepEqual(validateContentCommand(uploadContent), uploadContent);
});
