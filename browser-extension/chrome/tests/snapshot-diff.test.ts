import assert from "node:assert/strict";
import test from "node:test";

import {
  computeAxTreeDiff,
  computeSemanticSnapshotDiff,
  matchSelectOption,
  normalizeStrictBoolean,
} from "../snapshot-diff.ts";

test("normalizeStrictBoolean normalizes strings, numbers, and nullish values strictly", () => {
  assert.equal(normalizeStrictBoolean(true), true);
  assert.equal(normalizeStrictBoolean("true"), true);
  assert.equal(normalizeStrictBoolean(" TRUE "), true);
  assert.equal(normalizeStrictBoolean(1), true);
  assert.equal(normalizeStrictBoolean("1"), true);

  for (const falsy of [false, "false", "FALSE", "0", 0, "", "mixed", "yes", null, undefined, {}, []]) {
    assert.equal(normalizeStrictBoolean(falsy), false, `expected false for ${JSON.stringify(falsy)}`);
  }
});

test("matchSelectOption prioritizes exact value, exact label, case-insensitive, prefix, and substring while skipping disabled options", () => {
  const options = [
    { index: 0, value: "draft", label: "Draft", disabled: true, selected: false },
    { index: 1, value: "unlisted", label: "Unlisted (Link Only)", disabled: false, selected: true },
    { index: 2, value: "pub", label: "Public", disabled: false, selected: false },
    { index: 3, value: "private", label: "Private - Team Only", disabled: false, selected: false },
  ];

  assert.equal(matchSelectOption(options, "draft"), null, "disabled option must never match");
  assert.equal(matchSelectOption(options, "pub")?.index, 2);
  assert.equal(matchSelectOption(options, "Public")?.index, 2);
  assert.equal(matchSelectOption(options, "  public  ")?.index, 2);
  assert.equal(matchSelectOption(options, "unlisted")?.index, 1);
  assert.equal(matchSelectOption(options, "private")?.index, 3);
  assert.equal(matchSelectOption(options, "link only")?.index, 1);
  assert.equal(matchSelectOption(options, "nonexistent"), null);
});

test("computeSemanticSnapshotDiff reports +added, ~changed, -removed, and unchanged_count without leaking sensitive values", () => {
  const previous = [
    {
      ref: "p1:1",
      role: "button",
      name: "Save",
      visibility: "in_viewport",
      frame: "main",
      actions: ["click"],
      states: { disabled: false, focused: false, sensitive: false },
    },
    {
      ref: "p1:2",
      role: "combobox",
      name: "Visibility",
      visibility: "in_viewport",
      frame: "main",
      actions: ["click", "type"],
      states: { disabled: false, focused: false, sensitive: false, selected_option: "Unlisted" },
    },
    {
      ref: "p1:3",
      role: "button",
      name: "Cancel",
      visibility: "in_viewport",
      frame: "main",
      actions: ["click"],
      states: { disabled: false, focused: false, sensitive: false },
    },
  ];
  const current = [
    {
      ref: "p2:1",
      role: "button",
      name: "Save",
      visibility: "in_viewport",
      frame: "main",
      actions: ["click"],
      states: { disabled: false, focused: false, sensitive: false },
    },
    {
      ref: "p2:2",
      role: "combobox",
      name: "Visibility",
      visibility: "in_viewport",
      frame: "main",
      actions: ["click", "type"],
      states: { disabled: false, focused: true, sensitive: false, selected_option: "Public" },
    },
    {
      ref: "p2:3",
      role: "button",
      name: "Publish Now",
      visibility: "in_viewport",
      frame: "main",
      actions: ["click"],
      states: { disabled: false, focused: false, sensitive: false },
    },
  ];

  const diff = computeSemanticSnapshotDiff(previous, current, "1-abc");
  assert.equal(diff.base_snapshot_id, "1-abc");
  assert.equal(diff.unchanged_count, 1);
  assert.deepEqual(diff.added, [{ id: "p2:3", role: "button", name: "Publish Now" }]);
  assert.deepEqual(diff.removed, [{ id: "p1:3", role: "button", name: "Cancel" }]);
  assert.equal(diff.changed.length, 1);
  assert.equal(diff.changed[0]?.id, "p2:2");
  assert.deepEqual(diff.changed[0]?.changes, ["focused=false->true", "selected_option=Unlisted->Public"]);
  assert.ok(diff.compact.some((line) => line.startsWith("+p2:3 button")));
  assert.ok(diff.compact.some((line) => line.startsWith("~p2:2 combobox")));
  assert.ok(diff.compact.some((line) => line.startsWith('-button "Cancel"')));
});

test("computeAxTreeDiff diffs by backend_dom_node_id and never exposes password values", () => {
  const prev = [
    {
      node_id: "1",
      role: "textbox",
      name: "Password",
      value: "old-secret",
      backend_dom_node_id: 10,
      focused: false,
      disabled: false,
    },
    {
      node_id: "2",
      role: "button",
      name: "Next",
      value: null,
      backend_dom_node_id: 11,
      focused: false,
      disabled: false,
    },
  ];
  const curr = [
    {
      node_id: "1",
      role: "textbox",
      name: "Password",
      value: "new-secret",
      backend_dom_node_id: 10,
      focused: true,
      disabled: false,
    },
    {
      node_id: "3",
      role: "button",
      name: "Submit",
      value: null,
      backend_dom_node_id: 12,
      focused: false,
      disabled: false,
    },
  ];

  const diff = computeAxTreeDiff(prev, curr);
  assert.equal(diff.added.length, 1);
  assert.equal(diff.removed.length, 1);
  assert.equal(diff.changed.length, 1);
  assert.deepEqual(diff.changed[0]?.changes, ["focused=false->true"]);
  assert.equal(JSON.stringify(diff).includes("secret"), false);
});
