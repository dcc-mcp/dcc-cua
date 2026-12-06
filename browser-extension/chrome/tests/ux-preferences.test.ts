import assert from "node:assert/strict";
import test from "node:test";

import {
  BrowserSwarmOverlay,
  FOLD_DANGO_SKIN,
  MINIMAL_RETICLE_SKIN,
  resolvePresetSkin,
} from "../swarm-overlay.ts";
import {
  DEFAULT_UX_PREFERENCES,
  PACE_LEAD_IN_MS,
  appendActionLog,
  buildPolicyInstallCommands,
  buildUserPolicyJson,
  normalizePolicyDrafts,
  normalizePolicyOrigin,
  normalizeUxPreferences,
} from "../ux-preferences.ts";

test("ux preferences default to Fold Dango, restrained auto island, fast pace, and no frame border", () => {
  assert.deepEqual(normalizeUxPreferences(null), DEFAULT_UX_PREFERENCES);
  assert.equal(DEFAULT_UX_PREFERENCES.character, "fold_dango");
  assert.equal(DEFAULT_UX_PREFERENCES.islandMode, "auto");
  assert.equal(DEFAULT_UX_PREFERENCES.pace, "fast");
  assert.equal(DEFAULT_UX_PREFERENCES.humanYield, true);
  assert.equal(DEFAULT_UX_PREFERENCES.showFrameBorder, false);
  assert.equal(PACE_LEAD_IN_MS.fast, 0);
  assert.equal(PACE_LEAD_IN_MS.smooth, 140);
  assert.equal(PACE_LEAD_IN_MS.showcase, 280);

  const cleaned = normalizeUxPreferences({
    character: "invalid",
    islandMode: "always",
    pace: "showcase",
    humanYield: false,
    showFrameBorder: true,
  });
  assert.equal(cleaned.character, "fold_dango");
  assert.equal(cleaned.islandMode, "always");
  assert.equal(cleaned.pace, "showcase");
  assert.equal(cleaned.humanYield, false);
  assert.equal(cleaned.showFrameBorder, true);
});

test("Fold Dango and Minimal presets integrate cleanly with BrowserSwarmOverlay and Dynamic Island", () => {
  assert.equal(resolvePresetSkin("dango")?.id, FOLD_DANGO_SKIN.id);
  assert.equal(resolvePresetSkin("fold_dango")?.body_shape, "fold_dango");
  assert.equal(resolvePresetSkin("minimal")?.id, MINIMAL_RETICLE_SKIN.id);

  const overlay = new BrowserSwarmOverlay();
  overlay.configure({
    skin_name: "fold_dango",
    dock: "island",
    island_mode: "auto",
    show_frame_border: false,
  });
  assert.equal(overlay.getCursorStyle(), "dango");
  assert.equal(overlay.getActiveSkin().body_shape, "fold_dango");
  assert.equal(overlay.getActiveSkin().effects?.show_label_pill, false);

  assert.doesNotThrow(() => {
    overlay.setIslandState({
      paired: true,
      origin: "https://studio.youtube.com",
      paused: false,
      progress: 0.42,
      tone: "active",
      statusText: "上传文件 42%",
    });
    overlay.setHumanYield(true);
    overlay.setHumanYield(false);
    overlay.setShowFrameBorder(false);
  });
});

test("policy builder validates origins, deduplicates rules, and produces strict dcc-cua.user-policy.v1 JSON", () => {
  assert.equal(normalizePolicyOrigin("studio.youtube.com/channel/123"), "https://studio.youtube.com");
  assert.equal(normalizePolicyOrigin("javascript:alert(1)"), null);
  assert.equal(normalizePolicyOrigin("file:///etc/passwd"), null);

  const drafts = normalizePolicyDrafts([
    {
      origin: "https://studio.youtube.com/channel/abc",
      actions: ["browser_extension_pair", "click", "evil_action"],
      ttlHours: 24,
    },
    {
      origin: "https://studio.youtube.com",
      actions: ["type"],
      ttlHours: null,
    },
  ]);
  assert.equal(drafts.length, 1);
  assert.deepEqual(drafts[0]?.actions, ["browser_extension_pair", "click"]);

  const jsonText = buildUserPolicyJson(drafts, 1_765_000_000);
  const parsed = JSON.parse(jsonText);
  assert.equal(parsed.schema, "dcc-cua.user-policy.v1");
  assert.equal(parsed.enforcement, "enforce");
  assert.equal(parsed.default_decision, "ask");
  assert.equal(parsed.rules.length, 1);
  assert.equal(parsed.rules[0].match.origin, "https://studio.youtube.com");
  assert.equal(parsed.rules[0].expires_at_unix, 1_765_000_000 + 24 * 3600);

  const cmds = buildPolicyInstallCommands(jsonText);
  assert.match(cmds.powershell, /USERPROFILE/);
  assert.match(cmds.powershell, /policy\.json/);
  assert.match(cmds.powershell, /UTF8Encoding\(\$false\)/);
  assert.doesNotMatch(cmds.powershell, /Set-Content\s+.*-Encoding\s+utf8/i);
  assert.match(cmds.bash, /\$HOME\/\.dcc-cua/);
});

test("action log ring buffer sanitizes whitespace and enforces bounded length", () => {
  let log = appendActionLog([], {
    timestampMs: 1000,
    method: "click",
    target: "  Publish\n\tButton  ",
    origin: "https://studio.youtube.com",
    status: "ok",
  });
  assert.equal(log[0]?.target, "Publish Button");
  for (let i = 0; i < 30; i += 1) {
    log = appendActionLog(log, {
      timestampMs: 2000 + i,
      method: "snapshot",
      target: `item ${i}`,
      origin: "https://example.com",
      status: "ok",
    });
  }
  assert.equal(log.length, 24);
});
