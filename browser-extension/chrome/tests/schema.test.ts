import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";

import Ajv2020 from "ajv/dist/2020.js";

import {
  MAX_FILE_NAME_CHARS,
  MAX_MIME_TYPE_CHARS,
  MAX_REQUEST_ID_CHARS,
  MAX_SNAPSHOT_NODES,
  MAX_TEXT_CHARS,
  MAX_UPLOAD_CHUNKS_PER_FILE,
  MAX_UPLOAD_CHUNK_BASE64_CHARS,
  MAX_UPLOAD_FILES,
  MAX_UPLOAD_FILE_BYTES,
  PROTOCOL_SCHEMA,
  validateNativeRequest,
} from "../protocol.ts";

function jsonFile(path: string): unknown {
  return JSON.parse(readFileSync(new URL(path, import.meta.url), "utf8"));
}

test("protocol fixtures and schema remain fail-closed", () => {
  const schema = jsonFile("../protocol-v1.schema.json") as Record<string, unknown>;
  const fixtures = jsonFile("../protocol-v1.fixtures.json") as {
    valid: unknown[];
    invalid: unknown[];
  };
  const validate = new Ajv2020({ allErrors: true, strict: true }).compile(schema);

  for (const fixture of fixtures.valid) {
    assert.equal(validate(fixture), true, JSON.stringify(validate.errors));
  }
  for (const fixture of fixtures.invalid) {
    assert.equal(validate(fixture), false, `unexpectedly accepted ${JSON.stringify(fixture)}`);
  }
});

test("hello pairing rejects task scope reserved for native task commands", () => {
  const schema = jsonFile("../protocol-v1.schema.json") as Record<string, unknown>;
  const fixtures = jsonFile("../protocol-v1.fixtures.json") as { valid: Array<{ type?: string; pairing?: object }> };
  const hello = fixtures.valid.find((fixture) => fixture.type === "hello")!;
  const validate = new Ajv2020({ allErrors: true, strict: true }).compile(schema);
  assert.equal(validate(hello), true);
  assert.equal(validate({ ...hello, pairing: { ...hello.pairing, task_scope: "forged" } }), false);
});

test("runtime bounds stay synchronized with the published schema", () => {
  const schema = jsonFile("../protocol-v1.schema.json") as {
    $defs: {
      request_id: { maxLength: number };
      snapshot: { properties: { max_nodes: { maximum: number } } };
      type: { properties: { text: { maxLength: number } } };
      upload_file_descriptor: {
        properties: {
          name: { maxLength: number };
          mime_type: { maxLength: number };
          size: { maximum: number };
        };
      };
      upload_chunk: {
        properties: {
          file_index: { maximum: number };
          total_chunks: { maximum: number };
          data_base64: { maxLength: number };
        };
      };
      set_input_files: { properties: { files: { maxItems: number } } };
      claim_tab: { properties: { title: { maxLength: number; pattern: string } } };
    };
  };

  assert.equal(schema.$defs.request_id.maxLength, MAX_REQUEST_ID_CHARS);
  assert.equal(schema.$defs.snapshot.properties.max_nodes.maximum, MAX_SNAPSHOT_NODES);
  assert.equal(schema.$defs.type.properties.text.maxLength, MAX_TEXT_CHARS);
  assert.equal(schema.$defs.upload_file_descriptor.properties.name.maxLength, MAX_FILE_NAME_CHARS);
  assert.equal(schema.$defs.upload_file_descriptor.properties.mime_type.maxLength, MAX_MIME_TYPE_CHARS);
  assert.equal(schema.$defs.upload_file_descriptor.properties.size.maximum, MAX_UPLOAD_FILE_BYTES);
  assert.equal(schema.$defs.upload_chunk.properties.file_index.maximum, MAX_UPLOAD_FILES - 1);
  assert.equal(schema.$defs.upload_chunk.properties.total_chunks.maximum, MAX_UPLOAD_CHUNKS_PER_FILE);
  assert.equal(schema.$defs.upload_chunk.properties.data_base64.maxLength, MAX_UPLOAD_CHUNK_BASE64_CHARS);
  assert.equal(schema.$defs.set_input_files.properties.files.maxItems, MAX_UPLOAD_FILES);
  assert.equal(schema.$defs.claim_tab.properties.title.maxLength, 256);

  const rawSchema = jsonFile("../protocol-v1.schema.json") as Record<string, unknown>;
  const validate = new Ajv2020({ allErrors: true, strict: true }).compile(rawSchema);
  const claimBase = {
    schema: PROTOCOL_SCHEMA,
    request_id: "req-claim-sync",
    method: "claim_tab",
    session_nonce: "nonce-1",
    tab_id: 7,
    target_tab_id: 12,
    url: "https://ci.example.test/jobs",
  };
  const valid256 = { ...claimBase, title: "A".repeat(256) };
  assert.equal(validate(valid256), true);
  assert.equal(validateNativeRequest(valid256).method, "claim_tab");

  for (const invalidTitle of ["A".repeat(257), "Line1\nLine2", "Bell\u0007Title"]) {
    const candidate = { ...claimBase, title: invalidTitle };
    assert.equal(validate(candidate), false, `schema accepted ${JSON.stringify(invalidTitle)}`);
    assert.throws(() => validateNativeRequest(candidate));
  }
});
