import assert from "node:assert/strict";
import test from "node:test";

import {
  MAX_UPLOAD_CHUNK_BASE64_CHARS,
  MAX_UPLOAD_FILE_BYTES,
  PROTOCOL_SCHEMA,
  buildHello,
  errorResponse,
  successResponse,
  validateNativeHelloAck,
  validateNativeRequest,
} from "../protocol.ts";

function base(method: string) {
  return {
    schema: PROTOCOL_SCHEMA,
    request_id: "request-1",
    method,
    session_nonce: "session-1",
    tab_id: 42,
  };
}

test("ping is the only request that does not require a pairing", () => {
  assert.deepEqual(
    validateNativeRequest({
      schema: PROTOCOL_SCHEMA,
      request_id: "ping-1",
      method: "ping",
    }),
    {
      schema: PROTOCOL_SCHEMA,
      request_id: "ping-1",
      method: "ping",
    },
  );
  assert.throws(() =>
    validateNativeRequest({
      schema: PROTOCOL_SCHEMA,
      request_id: "snapshot-1",
      method: "snapshot",
    }),
  );
});

test("snapshot bounds are fail closed", () => {
  const snapshot = validateNativeRequest({ ...base("snapshot"), max_nodes: 300 });
  assert.equal(snapshot.method, "snapshot");
  if (snapshot.method !== "snapshot") throw new Error("expected snapshot request");
  assert.equal(snapshot.max_nodes, 300);
  for (const max_nodes of [0, 301, 1.5, "10"]) {
    assert.throws(() => validateNativeRequest({ ...base("snapshot"), max_nodes }));
  }
});

test("click and type require exact snapshot evidence", () => {
  const click = validateNativeRequest({
    ...base("click"),
    snapshot_id: "snapshot-1",
    ref: "p1:1",
  });
  if (click.method !== "click") throw new Error("expected click request");
  assert.equal(click.ref, "p1:1");

  const type = validateNativeRequest({
    ...base("type"),
    snapshot_id: "snapshot-1",
    ref: "p1:2",
    text: "dcc-mcp-core",
    replace: true,
  });
  if (type.method !== "type") throw new Error("expected type request");
  assert.equal(type.text, "dcc-mcp-core");
  assert.throws(() =>
    validateNativeRequest({ ...type, replace: false }),
  );
  assert.throws(() =>
    validateNativeRequest({ ...type, text: "x".repeat(4097) }),
  );
});

test("unknown methods and fields cannot widen the protocol", () => {
  assert.throws(() => validateNativeRequest({ ...base("execute_script") }));
  assert.throws(() =>
    validateNativeRequest({ ...base("snapshot"), arbitrary_code: "alert(1)" }),
  );
  const reload = validateNativeRequest({ ...base("reload_extension") });
  assert.equal(reload.method, "reload_extension");
  assert.throws(() =>
    validateNativeRequest({ ...base("reload_extension"), extra: true }),
  );
  const hello = buildHello(
    {
      session_nonce: "nonce-1",
      tab_id: 1,
      window_id: 1,
      origin: "https://studio.youtube.com",
      document_id: "doc-1",
    },
    { id: "ext-id", version: "0.4.2" },
  );
  assert.ok(hello.capabilities.includes("extension_reload_v1"));
  assert.ok(hello.capabilities.includes("autonomous_tab_control_v1"));

  assert.equal(validateNativeRequest({ ...base("list_open_tabs") }).method, "list_open_tabs");
  const claim = validateNativeRequest({
    ...base("claim_tab"),
    target_tab_id: 51,
    title: "CI Run",
    url: "https://ci.example.test/runs/1",
  });
  assert.equal(claim.method, "claim_tab");
  assert.throws(() =>
    validateNativeRequest({
      ...base("claim_tab"),
      target_tab_id: 51,
      title: "A".repeat(257),
      url: "https://ci.example.test/runs/1",
    }),
  );
  assert.throws(() =>
    validateNativeRequest({
      ...base("claim_tab"),
      target_tab_id: 51,
      title: "Bad\u0007Title",
      url: "https://ci.example.test/runs/1",
    }),
  );
  assert.throws(() =>
    validateNativeRequest({
      ...base("claim_tab"),
      target_tab_id: 51,
      title: "Bad",
      url: "https://user:pass@ci.example.test/",
    }),
  );
  const activate = validateNativeRequest({ ...base("activate_tab"), target_tab_id: 51 });
  assert.equal(activate.method, "activate_tab");
  assert.ok(hello.capabilities.includes("cdp_enhanced_opt_in_v1"));
  const focus = validateNativeRequest({ ...base("cdp_set_focus_emulation"), enabled: true });
  assert.equal(focus.method, "cdp_set_focus_emulation");
  const files = validateNativeRequest({
    ...base("cdp_set_file_input_files"),
    files: ["/tmp/demo.png"],
    backend_node_id: 42,
    intercept_chooser: true,
  });
  assert.equal(files.method, "cdp_set_file_input_files");
  assert.equal(files.backend_node_id, 42);
  assert.throws(() =>
    validateNativeRequest({
      ...base("cdp_set_file_input_files"),
      files: ["/tmp/demo.png"],
    }),
  );
  const ax = validateNativeRequest({ ...base("cdp_ax_snapshot"), max_nodes: 64 });
  assert.equal(ax.method, "cdp_ax_snapshot");
  assert.throws(() => validateNativeRequest({ ...base("cdp_ax_snapshot"), max_nodes: 1024 }));
});

test("response envelopes preserve correlation and bounded errors", () => {
  assert.deepEqual(successResponse("request-1", { pong: true }), {
    schema: PROTOCOL_SCHEMA,
    type: "response",
    request_id: "request-1",
    ok: true,
    result: { pong: true },
  });
  const error = errorResponse("request-2", "pairing_mismatch", "pairing changed");
  assert.equal(error.request_id, "request-2");
  assert.equal(error.ok, false);
  assert.equal(error.error.code, "pairing_mismatch");
});

test("native host acknowledgment makes protocol negotiation two-way", () => {
  assert.deepEqual(
    validateNativeHelloAck({
      schema: PROTOCOL_SCHEMA,
      type: "hello_ack",
      protocol: 1,
      capabilities: ["native_host_bridge_v1"],
    }),
    {
      schema: PROTOCOL_SCHEMA,
      type: "hello_ack",
      protocol: 1,
      capabilities: ["native_host_bridge_v1"],
    },
  );
  assert.throws(() =>
    validateNativeHelloAck({
      schema: PROTOCOL_SCHEMA,
      type: "hello_ack",
      protocol: 2,
      capabilities: ["native_host_bridge_v1"],
    }),
  );
  assert.throws(() =>
    validateNativeHelloAck({
      schema: PROTOCOL_SCHEMA,
      type: "hello_ack",
      protocol: 1,
      capabilities: ["native_host_bridge_v1"],
      ignored: true,
    }),
  );
});

test("upload_chunk and set_input_files enforce strict bounds and safe descriptors", () => {
  const hello = buildHello(
    {
      session_nonce: "nonce-1",
      tab_id: 42,
      window_id: 7,
      origin: "https://studio.youtube.com",
      document_id: "doc-1",
    },
    { id: "ext-1", version: "0.4.2" },
  );
  assert.ok(hello.capabilities.includes("dom_set_input_files_v1"));

  const chunk = validateNativeRequest({
    ...base("upload_chunk"),
    upload_id: "upload-1",
    file_index: 0,
    chunk_index: 0,
    total_chunks: 2,
    data_base64: "aGVsbG8=",
  });
  assert.equal(chunk.method, "upload_chunk");
  for (const invalid of [
    { chunk_index: 2 },
    { total_chunks: 0 },
    { file_index: 32 },
    { data_base64: "not*base64!" },
    { data_base64: "AAAA".repeat(Math.ceil((MAX_UPLOAD_CHUNK_BASE64_CHARS + 4) / 4)) },
  ]) {
    assert.throws(() =>
      validateNativeRequest({
        ...base("upload_chunk"),
        upload_id: "upload-1",
        file_index: 0,
        chunk_index: 0,
        total_chunks: 2,
        data_base64: "aGVsbG8=",
        ...invalid,
      }),
    );
  }

  const descriptor = {
    name: "showcase.mp4",
    mime_type: "video/mp4",
    size: 5,
    sha256: "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824",
  };
  const upload = validateNativeRequest({
    ...base("set_input_files"),
    snapshot_id: "snapshot-1",
    ref: "p1:3",
    upload_id: "upload-1",
    files: [descriptor],
  });
  assert.equal(upload.method, "set_input_files");
  for (const badFile of [
    { ...descriptor, name: "../escape.mp4" },
    { ...descriptor, name: "dir/file.mp4" },
    { ...descriptor, mime_type: "video/mp4; evil=1" },
    { ...descriptor, size: MAX_UPLOAD_FILE_BYTES + 1 },
    { ...descriptor, sha256: "NOTHEX" },
    { ...descriptor, extra: true },
  ]) {
    assert.throws(() =>
      validateNativeRequest({
        ...base("set_input_files"),
        snapshot_id: "snapshot-1",
        ref: "p1:3",
        upload_id: "upload-1",
        files: [badFile],
      }),
    );
  }
  assert.throws(() =>
    validateNativeRequest({
      ...base("set_input_files"),
      snapshot_id: "snapshot-1",
      ref: "p1:3",
      upload_id: "upload-1",
      files: [
        { ...descriptor, size: MAX_UPLOAD_FILE_BYTES },
        { ...descriptor, size: MAX_UPLOAD_FILE_BYTES },
        { ...descriptor, size: 1 },
      ],
    }),
  );
});
