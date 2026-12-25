import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import test from "node:test";

import { parseDocument, stringify } from "yaml";

const WORKFLOW_URL = new URL(
  "../../../.github/workflows/release-please.yml",
  import.meta.url,
);

const MACOS_TOOLCHAIN = "dcc-mcp/dcc-cua/.github/actions/select-macos-toolchain";
const ACTION_PINS: Record<string, string> = {
  [MACOS_TOOLCHAIN]: "1f876ffcf7495604c2f79972eccd1263a007aa2e",
  "actions/checkout": "3d3c42e5aac5ba805825da76410c181273ba90b1",
  "actions/download-artifact": "d3f86a106a0bac45b974a628896c90dbdf5c8093",
  "actions/setup-node": "820762786026740c76f36085b0efc47a31fe5020",
  "actions/upload-artifact": "ea165f8d65b6e75b540449e92b4886f43607fa02",
  "dtolnay/rust-toolchain": "4360b52568e2003a75bf9bc1d59f33a8e3fc893c",
  "google-github-actions/auth": "7c6bc770dae815cd3e89ee6cdf493a5fab2cc093",
  "googleapis/release-please-action":
    "45996ed1f6d02564a971a2fa1b5860e934307cf7",
};

type Step = {
  if?: string;
  env?: Record<string, unknown>;
  id?: string;
  name?: string;
  run?: string;
  uses?: string;
  with?: Record<string, unknown>;
};

type Job = {
  if?: string;
  needs?: string | string[];
  outputs?: Record<string, unknown>;
  permissions?: Record<string, string>;
  steps?: Step[];
  "timeout-minutes"?: number | string;
};

type Workflow = {
  jobs?: Record<string, Job>;
  on?: Record<string, unknown>;
  permissions?: Record<string, string>;
};

const STEP_ALLOWLIST: Record<string, string[]> = {
  validate: [
    "uses:actions/checkout",
    "name:Validate release configuration",
    "uses:dtolnay/rust-toolchain",
    "run:cargo metadata --locked --no-deps --format-version 1",
    "run:python -B -m unittest scripts.test_release_workflow scripts.test_release_integrity scripts.test_verify_release_assets scripts.test_verify_final_archive scripts.test_verify_uploaded_artifact scripts.test_download_uploaded_artifact scripts.test_select_ci_source_sha scripts.test_refresh_release_please_prs scripts.test_resolve_release_recovery scripts.test_publish_verified_release scripts.test_release_identity_preflight scripts.test_verify_release_ci",
  ],
  "release-please": [
    "uses:actions/checkout",
    "name:Resolve immutable release recovery",
    "name:Refuse pre-existing release identities",
    "name:Reuse already published release identities",
    "uses:googleapis/release-please-action",
    "name:Refresh independent release PRs from current main",
    "name:Read active release source bindings",
  ],
  "verify-source-ci": [
    "uses:actions/checkout",
    "name:Require successful CI and three-platform Blender workflows",
  ],
  build: [
    "uses:actions/checkout",
    "name:Verify native release source binding",
    `uses:${MACOS_TOOLCHAIN}`,
    "uses:dtolnay/rust-toolchain",
    "run:sudo apt-get update && sudo apt-get install --no-install-recommends -y libx11-dev libxi-dev libxtst-dev libxkbcommon-dev",
    'run:swiftc_path="$(xcrun --find swiftc)"',
    "run:cargo build --release --locked -p dcc-cua-cli",
    "run:cargo build --release --locked -p dcc-cua-sdk",
    "run:cargo build --release --locked -p dcc-cua-uia",
    "name:Package dcc-cua",
    "uses:actions/upload-artifact",
    "name:Download exact native artifact by ID",
    "name:Verify downloaded immutable native artifact",
  ],
  "consolidate-native": [
    "uses:actions/checkout",
    "name:Checkout release verification tools",
    "name:Verify native build artifact set",
    "name:Download and verify native build artifacts",
    "name:Write immutable native release provenance",
    "uses:actions/upload-artifact",
  ],
  "attach-assets": [
    "uses:actions/checkout",
    "name:Checkout release verification tools",
    "name:Verify immutable native artifact identity",
    "name:Audit immutable native artifact download",
    "name:Download and extract verified native artifact",
    "name:Verify native release asset completeness and provenance",
    "name:Publish verified native assets before stable visibility",
    "name:Retain native publication evidence",
  ],
  "package-browser-extension": [
    "uses:actions/checkout",
    "name:Verify browser extension release source binding",
    "uses:actions/setup-node",
    "run:npm --prefix browser-extension/chrome ci",
    "run:npm --prefix browser-extension/chrome run check",
    "run:npm --prefix browser-extension/chrome test",
    "run:npm --prefix browser-extension/chrome run build",
    "run:python -B browser-extension/chrome/scripts/test_extension.py",
    "name:Package browser extensions",
    "name:Verify browser extension asset set",
    "uses:actions/upload-artifact",
  ],
  "attach-browser-extension-assets": [
    "uses:actions/checkout",
    "name:Checkout release verification tools",
    "name:Verify immutable browser extension artifact identity",
    "name:Audit immutable browser extension artifact download",
    "name:Download and extract verified browser extension artifact",
    "name:Verify browser extension asset set",
    "name:Publish verified extension assets before stable visibility",
    "name:Retain extension publication evidence",
  ],
  "publish-chrome-web-store": [
    "uses:actions/checkout",
    "name:Verify immutable browser extension artifact identity",
    "name:Audit immutable browser extension artifact download",
    "name:Download and extract verified browser extension artifact",
    "name:Verify browser extension asset set",
    "uses:google-github-actions/auth",
    "name:Submit Chrome Web Store release",
  ],
  "publish-edge-addons": [
    "uses:actions/checkout",
    "name:Verify immutable browser extension artifact identity",
    "name:Audit immutable browser extension artifact download",
    "name:Download and extract verified browser extension artifact",
    "name:Verify browser extension asset set",
    "name:Submit Edge Add-ons release",
  ],
  "publish-firefox-addons": [
    "uses:actions/checkout",
    "uses:actions/setup-node",
    "run:npm --prefix browser-extension/chrome ci",
    "name:Verify immutable browser extension artifact identity",
    "name:Audit immutable browser extension artifact download",
    "name:Download and extract verified browser extension artifact",
    "name:Verify browser extension asset set",
    "name:Submit Firefox Add-ons release",
  ],
};

const SOURCE_BINDING_STATEMENTS = [
  "set -euo pipefail",
  'head_sha="$(git rev-parse HEAD)"',
  'tag_sha="$(git rev-parse "${TAG_NAME}^{commit}")"',
  'release_target="$RELEASE_TARGET"',
  "python -B scripts/release_integrity.py verify-source \\",
  '--head-sha "$head_sha" \\',
  '--tag-sha "$tag_sha" \\',
  '--release-target "$release_target" \\',
  '--expected-sha "$EXPECTED_SHA"',
];

const NATIVE_ARTIFACT_IDENTITY_STATEMENTS = [
  "set -euo pipefail",
  'gh api "repos/$GITHUB_REPOSITORY/actions/artifacts/$ARTIFACT_ID" > "$RUNNER_TEMP/artifact.json"',
  "python -B .release-tools/scripts/release_integrity.py verify-artifact \\",
  '--metadata "$RUNNER_TEMP/artifact.json" \\',
  '--expected-id "$ARTIFACT_ID" \\',
  '--expected-digest "$EXPECTED_ARTIFACT_DIGEST" \\',
  "--expected-name dcc-cua-native-release \\",
  '--expected-run-id "$GITHUB_RUN_ID" \\',
  '--expected-head-sha "$EXPECTED_HEAD_SHA"',
];

const EXTENSION_ARTIFACT_IDENTITY_STATEMENTS = [
  "set -euo pipefail",
  'gh api "repos/$GITHUB_REPOSITORY/actions/artifacts/$ARTIFACT_ID" > "$RUNNER_TEMP/artifact.json"',
  "python -B scripts/release_integrity.py verify-artifact \\",
  '--metadata "$RUNNER_TEMP/artifact.json" \\',
  '--expected-id "$ARTIFACT_ID" \\',
  '--expected-digest "$EXPECTED_ARTIFACT_DIGEST" \\',
  "--expected-name dcc-cua-browser-extension \\",
  '--expected-run-id "$GITHUB_RUN_ID" \\',
  '--expected-head-sha "$EXPECTED_HEAD_SHA"',
];

const NATIVE_ARTIFACT_EXTRACTION_STATEMENTS = [
  "set -euo pipefail",
  'archive="$RUNNER_TEMP/native-release-artifact.zip"',
  "gh api \\",
  '"repos/$GITHUB_REPOSITORY/actions/artifacts/$ARTIFACT_ID/zip" \\',
  '> "$archive"',
  "python -B .release-tools/scripts/release_integrity.py verify-extract \\",
  '--archive "$archive" \\',
  '--expected-digest "$EXPECTED_ARTIFACT_DIGEST" \\',
  "--output dist",
];

const EXTENSION_ARTIFACT_EXTRACTION_STATEMENTS = [
  "set -euo pipefail",
  'archive="$RUNNER_TEMP/browser-extension-artifact.zip"',
  "gh api \\",
  '"repos/$GITHUB_REPOSITORY/actions/artifacts/$ARTIFACT_ID/zip" \\',
  '> "$archive"',
  "python -B scripts/release_integrity.py verify-extract \\",
  '--archive "$archive" \\',
  '--expected-digest "$EXPECTED_ARTIFACT_DIGEST" \\',
  "--output dist",
];

const EXTENSION_ASSET_SET_STATEMENTS = [
  "set -euo pipefail",
  "python -B scripts/release_integrity.py verify-extension-assets \\",
  "--directory dist \\",
  '--version "$EXTENSION_VERSION"',
];

const NATIVE_PUBLICATION_STATEMENTS = [
  "set -euo pipefail",
  "python -B .release-tools/scripts/publish_verified_release.py \\",
  "--component native \\",
  "--repository \"$GITHUB_REPOSITORY\" \\",
  "--directory dist \\",
  "--version \"${TAG_NAME#v}\" \\",
  "--tag \"$TAG_NAME\" \\",
  "--source-sha \"$SOURCE_SHA\" \\",
  "--workflow-head-sha \"$GITHUB_SHA\" \\",
  "--native-tag \"$TAG_NAME\" \\",
  "--evidence \"$RUNNER_TEMP/native-publication-${GITHUB_RUN_ATTEMPT}.jsonl\""
];

const EXTENSION_PUBLICATION_STATEMENTS = [
  "set -euo pipefail",
  "python -B .release-tools/scripts/publish_verified_release.py \\",
  "--component extension \\",
  "--repository \"$GITHUB_REPOSITORY\" \\",
  "--directory dist \\",
  "--version \"$EXTENSION_VERSION\" \\",
  "--tag \"$TAG_NAME\" \\",
  "--source-sha \"$SOURCE_SHA\" \\",
  "--workflow-head-sha \"$GITHUB_SHA\" \\",
  "--native-tag \"v$(tr -d '\\r\\n' < version.txt)\" \\",
  "--evidence \"$RUNNER_TEMP/extension-publication-${GITHUB_RUN_ATTEMPT}.jsonl\""
];

const RUN_STATEMENT_DIGESTS: Record<string, string> = {
  "validate|Validate release configuration": "9f1fb49966965c0d92b7a8febe16fb2cc8f39b5552965a07cfdc4b82653f9069",
  "validate|#3": "007b41ff968a7d8b2e96752351831db1ab9ff3248cf5215b5fa2e6b19ed1234e",
  "validate|#4": "ce5ddbb1b237a03a5028b67f7ac67b6d255855f58213cabae6927c525c7de84e",
  "release-please|Resolve immutable release recovery": "3f6abfb9d7ee8be152c7c8c89f0b4af58126dd4d57eafbb635b78c6ffb9a9650",
  "release-please|Refuse pre-existing release identities": "a35d677f61b0df0e0489e4e5fe46b5f7caeed812bbe4273b280567e8f2ec2eb9",
  "release-please|Reuse already published release identities": "66451b7afa5be4d35678a7462e2a9ec5d98d4f055efa2ebad407e30c94285a00",
  "release-please|Refresh independent release PRs from current main": "2be98e30902d17319ab0347ce92c886e80573c2a50ce9d52f1aec56e213f8652",
  "release-please|Read active release source bindings": "8e12d4ace21c0f9b422a107e617d73b6e2195d36513d5a075fa2adbbba63bbd7",
  "verify-source-ci|Require successful CI and three-platform Blender workflows": "2c825089ec9eec79d87c391ca4ee276f2e42638160c7dca4a635adc38cf68eb7",
  "build|Verify native release source binding": "f5b22c310112a3262860d60370d8ee7bc73f1b6c86dfd79453715bf51183fa27",
  "build|#4": "697a9090807f6cb7ad4f9f73dd38d52160f1fce829b3be137f7117148a37e9b5",
  "build|#5": "4e76b39a502964fdbcae32ff23ab3ad042dda3cd73ac0a7852d44dda0605b231",
  "build|#6": "b90711ea4af19f26b51ca5d7ca11dcbf2c9597d75e26d06658253999a73567e8",
  "build|#7": "82a277e78b5585f8ede70eee07e97ddccb40791527c8514c8f2dafb46e4ca0e0",
  "build|#8": "dd98148f9ff664a8430070fd6ecd9e4fa8c3744a605d8c3e0c947be8bcd4f689",
  "build|Package dcc-cua": "eb0ae1a5d0caee16a7664b21f839b6f52392bdf589631b7cadbbd68ba9611d4c",
  "build|Download exact native artifact by ID": "d40f6e023fc4abbe98b497cd076ec4b0b6c7d455cf6bee9f655b9d5862d4c89c",
  "build|Verify downloaded immutable native artifact": "e9d378c66d4f3241118c5c5a2b4d6bbf49bd86befa724e65c4142291c8ce0805",
  "consolidate-native|Verify native build artifact set": "3b6fc5ffceca3e1a606ee43bb9ab338a356a0a2c0f62242ffe259c63db5cf5b6",
  "consolidate-native|Download and verify native build artifacts": "68ac24904ac71c8f7f6044ac7abea1ec7468b4ee3656227a49078be748db3721",
  "consolidate-native|Write immutable native release provenance": "ddd15810911e16bf46418d7c7ad5d8b5e761cff4c7294a0762d1ab9ca308d2c2",
  "attach-assets|Verify immutable native artifact identity": "1fe28f38c51eaf56ee0e658b5b87ac7edb44a427ffcaedd48ffdad2eeb699de8",
  "attach-assets|Download and extract verified native artifact": "a8990631fcad1483b8ab5f552e61624aa2699f88cf085d2ea4b58084823f6ee8",
  "attach-assets|Verify native release asset completeness and provenance": "e0c16c6167691faa6ecf40e881838f21cba912711ada1c74577e8041c9bc1b0c",
  "attach-assets|Publish verified native assets before stable visibility": "07370503f2e519a47921a4ed40f8db754df84a1703cdd132804dce37fd4f8ea5",
  "package-browser-extension|Verify browser extension release source binding": "f5b22c310112a3262860d60370d8ee7bc73f1b6c86dfd79453715bf51183fa27",
  "package-browser-extension|#3": "ea914f3855acfa08dce0988d9e918c5aee81b877d891d789a7ea6f668aedfd1a",
  "package-browser-extension|#4": "20e54c943b7b465505a2056e5b7e54e2df18e24d6c51c54692c56b99dc5df285",
  "package-browser-extension|#5": "ad3642d0e2d48d1a364750fae19b60f784cd61cba09d4307334190a6289097d6",
  "package-browser-extension|#6": "e15b990e0610e87d68ac5416283eeb310f1be29247f6ea1f707038c3454272a0",
  "package-browser-extension|#7": "fe87b566d1909517db3c2bac37c836fee08779f2e1b2b3d8fc73a9022c5e9347",
  "package-browser-extension|Package browser extensions": "a36ad9657587b4c868a9ba38ae4246f52c2a2cb6d5fd4e2eeb8c498d35990a93",
  "package-browser-extension|Verify browser extension asset set": "f75d416f0b832a307b0820123f4eb8a9318561734b4249f56e8d36be9d56246b",
  "attach-browser-extension-assets|Verify immutable browser extension artifact identity": "dcfc8adc9cfe1836b7290a3d2100001f84fa68af97c51b5969e176985eca33ca",
  "attach-browser-extension-assets|Download and extract verified browser extension artifact": "1dda8d720c3ad3fc6fdc88d28c6ebf0ae9e8cc8fa6be77d3b361b38a3c236cb8",
  "attach-browser-extension-assets|Verify browser extension asset set": "f75d416f0b832a307b0820123f4eb8a9318561734b4249f56e8d36be9d56246b",
  "attach-browser-extension-assets|Publish verified extension assets before stable visibility": "557e33f6b5aeba265e3d4f34eeb1d5c33c39059956042d45ef06a463536f1e33",
  "publish-chrome-web-store|Verify immutable browser extension artifact identity": "dcfc8adc9cfe1836b7290a3d2100001f84fa68af97c51b5969e176985eca33ca",
  "publish-chrome-web-store|Download and extract verified browser extension artifact": "1dda8d720c3ad3fc6fdc88d28c6ebf0ae9e8cc8fa6be77d3b361b38a3c236cb8",
  "publish-chrome-web-store|Verify browser extension asset set": "f75d416f0b832a307b0820123f4eb8a9318561734b4249f56e8d36be9d56246b",
  "publish-chrome-web-store|Submit Chrome Web Store release": "5d7475ac62569c72517ea447a20b5601bf820af246f701619b612396d027758e",
  "publish-edge-addons|Verify immutable browser extension artifact identity": "dcfc8adc9cfe1836b7290a3d2100001f84fa68af97c51b5969e176985eca33ca",
  "publish-edge-addons|Download and extract verified browser extension artifact": "1dda8d720c3ad3fc6fdc88d28c6ebf0ae9e8cc8fa6be77d3b361b38a3c236cb8",
  "publish-edge-addons|Verify browser extension asset set": "f75d416f0b832a307b0820123f4eb8a9318561734b4249f56e8d36be9d56246b",
  "publish-edge-addons|Submit Edge Add-ons release": "29c4e7e2ac484e37f6e3cfe06ade616ca4db2fae9238b9ccd15c3a85f3fe1a88",
  "publish-firefox-addons|#2": "ea914f3855acfa08dce0988d9e918c5aee81b877d891d789a7ea6f668aedfd1a",
  "publish-firefox-addons|Verify immutable browser extension artifact identity": "dcfc8adc9cfe1836b7290a3d2100001f84fa68af97c51b5969e176985eca33ca",
  "publish-firefox-addons|Download and extract verified browser extension artifact": "1dda8d720c3ad3fc6fdc88d28c6ebf0ae9e8cc8fa6be77d3b361b38a3c236cb8",
  "publish-firefox-addons|Verify browser extension asset set": "f75d416f0b832a307b0820123f4eb8a9318561734b4249f56e8d36be9d56246b",
  "publish-firefox-addons|Submit Firefox Add-ons release": "7883a6e1f5db317d8f718fefe7dbc4b91cddb66ded2e184527ac2fc727f59a38"
};

function executableLines(run: string | undefined): string[] {
  return (run ?? "")
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter((line) => line.length > 0 && !line.startsWith("#"));
}

function stepIdentity(step: Step): string {
  if (step.name !== undefined) return `name:${step.name}`;
  if (step.uses !== undefined) return `uses:${step.uses.split("@")[0]}`;
  const first = executableLines(step.run)[0];
  assert.ok(first, "anonymous run step must contain an executable statement");
  return `run:${first}`;
}

function assertExecutableInvocation(step: Step, command: string): void {
  assert.deepEqual(
    executableLines(step.run).filter((line) => line.includes(command)),
    [command],
    `${step.name ?? "run step"} must execute the exact reviewed command`,
  );
}

function assertExecutableStatements(step: Step, expected: string[]): void {
  assert.deepEqual(
    executableLines(step.run),
    expected,
    `${step.name ?? "run step"} executable statements changed`,
  );
}

function parseWorkflow(source: string): Workflow {
  const document = parseDocument(source, { uniqueKeys: true });
  assert.deepEqual(
    document.errors.map((error) => error.message),
    [],
    "release workflow must be valid YAML with unique mapping keys",
  );
  return document.toJS({ maxAliasCount: 0 }) as Workflow;
}

function mutateWorkflow(
  source: string,
  mutation: (workflow: Workflow) => void,
): string {
  const workflow = parseWorkflow(source);
  mutation(workflow);
  return stringify(workflow, { lineWidth: 0 });
}

function replaceRequired(
  source: string,
  search: string | RegExp,
  replacement: string,
  description: string,
): string {
  const mutated = source.replace(search, replacement);
  assert.notEqual(mutated, source, `${description} must change its fixture`);
  return mutated;
}

function steps(job: Job): Step[] {
  assert.ok(Array.isArray(job.steps), "job must define a steps list");
  return job.steps;
}

function namedStep(job: Job, name: string): Step {
  const matches = steps(job).filter((step) => step.name === name);
  assert.equal(matches.length, 1, `expected exactly one ${name} step`);
  return matches[0]!;
}

function actionStep(job: Job, ownerAndName: string): Step {
  const matches = steps(job).filter((step) =>
    step.uses?.startsWith(`${ownerAndName}@`),
  );
  assert.equal(
    matches.length,
    1,
    `expected exactly one ${ownerAndName} action step`,
  );
  return matches[0]!;
}

function requiredJob(jobs: Record<string, Job>, name: string): Job {
  const job = jobs[name];
  assert.ok(job, `missing ${name} job`);
  return job;
}

function assertNeeds(job: Job, expected: string[]): void {
  const actual = Array.isArray(job.needs)
    ? job.needs
    : job.needs === undefined
      ? []
      : [job.needs];
  assert.deepEqual(actual, expected);
}

function validateReleaseWorkflow(source: string): void {
  const workflow = parseWorkflow(source);
  assert.deepEqual(workflow.permissions, {});
  assert.deepEqual(Object.keys(workflow.on ?? {}), ["workflow_dispatch", "push"]);

  assert.deepEqual(workflow.on?.workflow_dispatch, {
    inputs: {
      recover_component: {
        description: "Rebuild empty existing releases from their immutable tags",
        type: "choice",
        required: true,
        default: "both",
        options: ["native", "browser-extension", "both"],
      },
    },
  });
  const { plan, ...jobs } = workflow.jobs ?? {};
  assert.deepEqual(plan, {
    uses: "./.github/workflows/plan-checks.yml",
    permissions: { contents: "read" },
  });
  const validation = requiredJob(jobs, "validate");
  assertNeeds(validation, ["plan"]);
  assert.equal(validation.if, "needs.plan.outputs.tier != 'docs'");
  for (const jobName of ["consolidate-native", "attach-assets"]) {
    const job = requiredJob(jobs, jobName);
    assert.equal(steps(job)[0]?.with?.ref, "${{ needs.release-please.outputs.source_sha }}");
    assert.deepEqual(namedStep(job, "Checkout release verification tools").with, {
      ref: "${{ github.sha }}",
      path: ".release-tools",
      "persist-credentials": false,
    });
  }
  for (const job of Object.values(jobs)) {
    for (const step of steps(job)) {
      if (step.env?.EXPECTED_HEAD_SHA !== undefined) {
        assert.equal(step.env.EXPECTED_HEAD_SHA, "${{ github.sha }}");
      }
    }
  }
  const recovery = namedStep(requiredJob(jobs, "release-please"), "Resolve immutable release recovery");
  assert.equal(recovery.if, "github.event_name == 'workflow_dispatch'");
  assert.equal(recovery.env?.RECOVER_COMPONENT, "${{ inputs.recover_component }}");
  assert.deepEqual(Object.keys(jobs).sort(), [
    "attach-assets",
    "attach-browser-extension-assets",
    "build",
    "consolidate-native",
    "package-browser-extension",
    "publish-chrome-web-store",
    "publish-edge-addons",
    "publish-firefox-addons",
    "release-please",
    "validate",
    "verify-source-ci",
  ]);

  const expectedPermissions: Record<string, Record<string, string>> = {
    validate: { contents: "read" },
    "release-please": {
      actions: "write",
      contents: "write",
      "pull-requests": "write",
    },
    build: { actions: "read", contents: "read" },
    "verify-source-ci": { actions: "read", contents: "read" },
    "consolidate-native": { actions: "read", contents: "read" },
    "attach-assets": { actions: "read", contents: "write" },
    "package-browser-extension": { contents: "read" },
    "attach-browser-extension-assets": {
      actions: "read",
      contents: "write",
    },
    "publish-chrome-web-store": {
      actions: "read",
      contents: "read",
      "id-token": "write",
    },
    "publish-edge-addons": { actions: "read", contents: "read" },
    "publish-firefox-addons": { actions: "read", contents: "read" },
  };
  for (const [jobName, job] of Object.entries(jobs)) {
    const permissions = expectedPermissions[jobName];
    assert.ok(permissions, `unexpected ${jobName} job`);
    assert.deepEqual(job.permissions, permissions);
    const timeout = job["timeout-minutes"];
    if (jobName === "build") {
      assert.equal(
        timeout,
        "${{ matrix.platform == 'macos-x86_64' && 90 || 45 }}",
        "build must use the reviewed bounded timeout",
      );
    } else {
      const maximumTimeout = jobName === "verify-source-ci" ? 250 : 45;
      assert.ok(
        typeof timeout === "number" && Number.isInteger(timeout) &&
          timeout > 0 && timeout <= maximumTimeout,
        `${jobName} must have a bounded timeout`,
      );
    }
    assert.deepEqual(
      steps(job).map(stepIdentity),
      STEP_ALLOWLIST[jobName],
      `${jobName} steps must match the reviewed allowlist and order`,
    );
    for (const step of steps(job)) {
      if (step.uses === undefined || step.uses.startsWith("./")) continue;
      const reference = /^([^@]+)@([0-9a-f]{40})$/.exec(step.uses);
      assert.ok(reference, `${step.uses} has an invalid action ref`);
      const action = reference[1]!;
      const revision = reference[2]!;
      assert.equal(
        revision,
        ACTION_PINS[action],
        `${action} must use the reviewed immutable pin`,
      );
      assert.match(revision, /^[0-9a-f]{40}$/);
    }
  }

  const observedRunDigests: Record<string, string> = {};
  for (const [jobName, job] of Object.entries(jobs)) {
    steps(job).forEach((step, index) => {
      if (step.run === undefined) return;
      const key = `${jobName}|${step.name ?? `#${index}`}`;
      observedRunDigests[key] = createHash("sha256")
        .update(executableLines(step.run).join("\n"))
        .digest("hex");
    });
  }
  assert.deepEqual(
    observedRunDigests,
    RUN_STATEMENT_DIGESTS,
    "every executable release statement must match the reviewed allowlist",
  );

  const allowedReleaseMutations = new Set<string>();
  for (const [jobName, job] of Object.entries(jobs)) {
    for (const step of steps(job)) {
      for (const line of executableLines(step.run)) {
        if (/\bgh\s+release\s+(create|delete|edit|upload)\b/i.test(line)) {
          assert.ok(
            allowedReleaseMutations.has(`${jobName}|${step.name ?? ""}|${line}`),
            `unreviewed release mutation in ${jobName}: ${line}`,
          );
        }
      }
    }
  }

  assert.ok(!source.includes("--clobber"));
  assert.ok(!source.includes("release_tag"));

  const release = requiredJob(jobs, "release-please");
  const releaseSteps = steps(release);
  const releaseCheckout = actionStep(release, "actions/checkout");
  const existingIdentity = namedStep(
    release,
    "Refuse pre-existing release identities",
  );
  const releaseAction = actionStep(
    release,
    "googleapis/release-please-action",
  );
  assert.ok(releaseSteps.indexOf(releaseCheckout) < releaseSteps.indexOf(existingIdentity));
  assert.ok(releaseSteps.indexOf(existingIdentity) < releaseSteps.indexOf(releaseAction));
  assert.equal(releaseCheckout.with?.ref, "${{ github.sha }}");
  assert.equal(releaseCheckout.with?.["fetch-depth"], 0);
  assert.equal(releaseCheckout.with?.["fetch-tags"], true);
  assert.match(existingIdentity.run ?? "", /release_integrity\.py changed-tags/);
  assert.match(existingIdentity.run ?? "", /git ls-remote --exit-code --tags/);
  assert.match(existingIdentity.run ?? "", /release_identity_preflight\.py/);
  assertExecutableInvocation(
    existingIdentity,
    "python -B scripts/release_integrity.py changed-tags \\",
  );
  assert.equal(
    release.outputs?.release_created,
    "${{ steps.release.outputs.release_created == 'true' || steps.existing_release.outputs.release_created == 'true' || steps.recovery.outputs.release_created == 'true' }}",
  );
  assert.equal(
    release.outputs?.tag_name,
    "${{ steps.release.outputs.tag_name || steps.existing_release.outputs.tag_name || steps.recovery.outputs.tag_name }}",
  );
  assert.equal(
    release.outputs?.source_sha,
    "${{ steps.release.outputs.sha || steps.existing_release.outputs.sha || steps.recovery.outputs.source_sha }}",
  );
  assert.equal(
    release.outputs?.extension_source_sha,
    "${{ steps.release.outputs['browser-extension/chrome--sha'] || steps.existing_release.outputs.extension_source_sha || steps.recovery.outputs.extension_source_sha }}",
  );
  assert.equal(
    release.outputs?.extension_release_created,
    "${{ steps.release.outputs['browser-extension/chrome--release_created'] == 'true' || steps.existing_release.outputs.extension_release_created == 'true' || steps.recovery.outputs.extension_release_created == 'true' }}",
  );
  assert.equal(
    release.outputs?.extension_tag_name,
    "${{ steps.release.outputs['browser-extension/chrome--tag_name'] || steps.existing_release.outputs.extension_tag_name || steps.recovery.outputs.extension_tag_name }}",
  );

  const sourceBinding = namedStep(release, "Read active release source bindings");
  assert.equal(sourceBinding.id, "source_binding");
  assertExecutableStatements(sourceBinding, [
    "python -B scripts/read_release_source_bindings.py",
  ]);
  assert.deepEqual(sourceBinding.env, {
    GH_TOKEN: "${{ secrets.GITHUB_TOKEN }}",
    NATIVE_CREATED: release.outputs?.release_created,
    NATIVE_TAG: release.outputs?.tag_name,
    NATIVE_SOURCE: release.outputs?.source_sha,
    EXTENSION_CREATED: release.outputs?.extension_release_created,
    EXTENSION_TAG: release.outputs?.extension_tag_name,
    EXTENSION_SOURCE: release.outputs?.extension_source_sha,
  });
  assert.equal(
    release.outputs?.native_release_target,
    "${{ steps.source_binding.outputs.native_release_target }}",
  );
  assert.equal(
    release.outputs?.extension_release_target,
    "${{ steps.source_binding.outputs.extension_release_target }}",
  );

  const sourceCi = requiredJob(jobs, "verify-source-ci");
  assertNeeds(sourceCi, ["release-please"]);
  assert.equal(
    sourceCi.if,
    "needs.release-please.outputs.release_created == 'true' || needs.release-please.outputs.extension_release_created == 'true'",
  );
  const sourceCiStep = namedStep(
    sourceCi,
    "Require successful CI and three-platform Blender workflows",
  );
  assert.deepEqual(sourceCiStep.env, {
    GH_TOKEN: "${{ secrets.GITHUB_TOKEN }}",
    NATIVE_CREATED: "${{ needs.release-please.outputs.release_created == 'true' }}",
    NATIVE_SOURCE: "${{ needs.release-please.outputs.source_sha }}",
    EXTENSION_CREATED: "${{ needs.release-please.outputs.extension_release_created == 'true' }}",
    EXTENSION_SOURCE: "${{ needs.release-please.outputs.extension_source_sha }}",
  });
  assert.match(sourceCiStep.run ?? "", /scripts\/verify_release_ci\.py/);
  assert.match(sourceCiStep.run ?? "", /verify_source "\$NATIVE_SOURCE"/);
  assert.match(sourceCiStep.run ?? "", /verify_source "\$EXTENSION_SOURCE"/);
  assert.ok(
    (sourceCiStep.run ?? "").includes(
      'if [ "$NATIVE_CREATED" != true ] || [ "$EXTENSION_SOURCE" != "$NATIVE_SOURCE" ]; then',
    ),
    "extension-only reruns must verify their own source",
  );
  assert.match(sourceCiStep.run ?? "", /--timeout-seconds 14400/);

  const build = requiredJob(jobs, "build");
  assertNeeds(build, ["release-please", "verify-source-ci"]);
  const sourceCheckout = steps(build)[0]!;
  assert.equal(sourceCheckout.uses?.split("@", 1)[0], "actions/checkout");
  assert.equal(
    sourceCheckout.with?.ref,
    "${{ needs.release-please.outputs.source_sha }}",
  );
  assert.deepEqual(actionStep(build, MACOS_TOOLCHAIN), {
    if: "contains(matrix.target, 'apple-darwin')",
    uses: `${MACOS_TOOLCHAIN}@${ACTION_PINS[MACOS_TOOLCHAIN]}`,
    with: {
      "expected-runner": "${{ matrix.os }}",
      "expected-arch": "${{ matrix.arch }}",
    },
  });
  const nativeSource = namedStep(build, "Verify native release source binding");
  assert.match(nativeSource.run ?? "", /git rev-parse HEAD/);
  assert.match(nativeSource.run ?? "", /\$\{TAG_NAME\}\^\{commit\}/);
  assert.deepEqual(nativeSource.env, {
    EXPECTED_SHA: "${{ needs.release-please.outputs.source_sha }}",
    RELEASE_TARGET: "${{ needs.release-please.outputs.native_release_target }}",
    TAG_NAME: "${{ needs.release-please.outputs.tag_name }}",
  });
  assertExecutableInvocation(
    nativeSource,
    "python -B scripts/release_integrity.py verify-source \\",
  );
  assertExecutableStatements(nativeSource, SOURCE_BINDING_STATEMENTS);
  const nativeUpload = actionStep(build, "actions/upload-artifact");
  assert.equal(nativeUpload.id, "upload-native");
  assert.equal(nativeUpload.with?.name, "dcc-cua-native-${{ matrix.platform }}");
  assert.equal(nativeUpload.with?.overwrite, false);
  const nativeExactDownload = namedStep(
    build,
    "Download exact native artifact by ID",
  );
  assert.equal(
    nativeExactDownload.env?.ARTIFACT_ID,
    "${{ steps.upload-native.outputs.artifact-id }}",
  );
  assert.equal(
    nativeExactDownload.env?.ARTIFACT_DIGEST,
    "${{ steps.upload-native.outputs.artifact-digest }}",
  );
  assert.match(nativeExactDownload.run ?? "", /\*\[!0-9\]\*/);
  assert.match(
    nativeExactDownload.run ?? "",
    /mkdir "\$artifact_download_root"/,
  );
  assert.doesNotMatch(
    nativeExactDownload.run ?? "",
    /mkdir -p "\$artifact_download_root"/,
  );
  assertExecutableInvocation(
    nativeExactDownload,
    "python -B scripts/download_uploaded_artifact.py \\",
  );
  for (const argument of [
    '--artifact-id "$ARTIFACT_ID"',
    '--artifact-digest "$ARTIFACT_DIGEST"',
    '--run-id "$GITHUB_RUN_ID"',
    '--head-sha "$EXPECTED_HEAD_SHA"',
    '--repository-id "$EXPECTED_REPOSITORY_ID"',
    '--head-repository-id "$EXPECTED_HEAD_REPOSITORY_ID"',
  ]) {
    assert.ok((nativeExactDownload.run ?? "").includes(argument));
  }
  assert.equal(nativeExactDownload.env?.EXPECTED_HEAD_SHA, "${{ github.sha }}");
  assert.equal(nativeExactDownload.env?.EXPECTED_REPOSITORY_ID, "${{ github.repository_id }}");
  assert.equal(nativeExactDownload.env?.EXPECTED_HEAD_REPOSITORY_ID, "${{ github.repository_id }}");
  const nativeExactVerify = namedStep(
    build,
    "Verify downloaded immutable native artifact",
  );
  assert.equal(
    nativeExactVerify.env?.ARTIFACT_ID,
    "${{ steps.upload-native.outputs.artifact-id }}",
  );
  assert.equal(
    nativeExactVerify.env?.ARTIFACT_DIGEST,
    "${{ steps.upload-native.outputs.artifact-digest }}",
  );
  assert.equal(
    nativeExactVerify.env?.EXPECTED_HEAD_SHA,
    "${{ github.sha }}",
  );
  assertExecutableInvocation(
    nativeExactVerify,
    "python -B scripts/verify_uploaded_artifact.py \\",
  );

  const consolidate = requiredJob(jobs, "consolidate-native");
  assertNeeds(consolidate, ["release-please", "build"]);
  assertExecutableInvocation(
    namedStep(consolidate, "Verify native build artifact set"),
    "python -B .release-tools/scripts/release_integrity.py write-native-plan \\",
  );
  assertExecutableInvocation(
    namedStep(consolidate, "Download and verify native build artifacts"),
    "python -B .release-tools/scripts/release_integrity.py verify-extract \\",
  );
  namedStep(consolidate, "Write immutable native release provenance");
  const consolidatedUpload = actionStep(consolidate, "actions/upload-artifact");
  assert.equal(consolidatedUpload.id, "upload-release");
  assert.equal(consolidatedUpload.with?.name, "dcc-cua-native-release");
  assert.equal(
    consolidate.outputs?.artifact_id,
    "${{ steps.upload-release.outputs.artifact-id }}",
  );
  assert.equal(
    consolidate.outputs?.artifact_digest,
    "${{ steps.upload-release.outputs.artifact-digest }}",
  );

  const attach = requiredJob(jobs, "attach-assets");
  assertNeeds(attach, ["release-please", "consolidate-native"]);
  const nativeDownload = actionStep(attach, "actions/download-artifact");
  assert.equal(
    nativeDownload.with?.["artifact-ids"],
    "${{ needs.consolidate-native.outputs.artifact_id }}",
  );
  assert.equal(
    nativeDownload.with?.path,
    "${{ runner.temp }}/native-action-download-audit",
  );
  const nativeArtifact = namedStep(
    attach,
    "Verify immutable native artifact identity",
  );
  assert.equal(
    nativeArtifact.env?.EXPECTED_ARTIFACT_DIGEST,
    "${{ needs.consolidate-native.outputs.artifact_digest }}",
  );
  assertExecutableInvocation(
    nativeArtifact,
    "python -B .release-tools/scripts/release_integrity.py verify-artifact \\",
  );
  assertExecutableStatements(
    nativeArtifact,
    NATIVE_ARTIFACT_IDENTITY_STATEMENTS,
  );
  assertExecutableInvocation(
    namedStep(attach, "Download and extract verified native artifact"),
    "python -B .release-tools/scripts/release_integrity.py verify-extract \\",
  );
  assertExecutableStatements(
    namedStep(attach, "Download and extract verified native artifact"),
    NATIVE_ARTIFACT_EXTRACTION_STATEMENTS,
  );
  namedStep(attach, "Verify native release asset completeness and provenance");
  assertExecutableStatements(
    namedStep(attach, "Publish verified native assets before stable visibility"),
    NATIVE_PUBLICATION_STATEMENTS,
  );
  const nativeEvidence = namedStep(attach, "Retain native publication evidence");
  assert.equal(nativeEvidence.if, "always()");
  assert.equal(nativeEvidence.with?.["if-no-files-found"], "ignore");

  const extension = requiredJob(jobs, "package-browser-extension");
  assertNeeds(extension, ["release-please", "verify-source-ci"]);
  assert.equal(
    actionStep(extension, "actions/checkout").with?.ref,
    "${{ needs.release-please.outputs.extension_source_sha }}",
  );
  assert.deepEqual(
    namedStep(extension, "Verify browser extension release source binding").env,
    {
      EXPECTED_SHA: "${{ needs.release-please.outputs.extension_source_sha }}",
      RELEASE_TARGET: "${{ needs.release-please.outputs.extension_release_target }}",
      TAG_NAME: "${{ needs.release-please.outputs.extension_tag_name }}",
    },
  );
  assertExecutableInvocation(
    namedStep(extension, "Verify browser extension release source binding"),
    "python -B scripts/release_integrity.py verify-source \\",
  );
  assertExecutableStatements(
    namedStep(extension, "Verify browser extension release source binding"),
    SOURCE_BINDING_STATEMENTS,
  );
  assertExecutableStatements(
    namedStep(extension, "Verify browser extension asset set"),
    EXTENSION_ASSET_SET_STATEMENTS,
  );
  const extensionUpload = actionStep(extension, "actions/upload-artifact");
  assert.equal(extensionUpload.id, "upload-extension");
  assert.equal(
    extension.outputs?.artifact_id,
    "${{ steps.upload-extension.outputs.artifact-id }}",
  );
  assert.equal(
    extension.outputs?.artifact_digest,
    "${{ steps.upload-extension.outputs.artifact-digest }}",
  );

  const extensionConsumers = [
    "attach-browser-extension-assets",
    "publish-chrome-web-store",
    "publish-edge-addons",
    "publish-firefox-addons",
  ];
  assertNeeds(requiredJob(jobs, "attach-browser-extension-assets"), [
    "release-please",
    "package-browser-extension",
    "attach-assets",
  ]);
  for (const jobName of extensionConsumers.slice(1)) {
    assertNeeds(requiredJob(jobs, jobName), [
      "release-please",
      "package-browser-extension",
      "attach-browser-extension-assets",
    ]);
  }
  for (const jobName of extensionConsumers) {
    const job = requiredJob(jobs, jobName);
    const download = actionStep(job, "actions/download-artifact");
    assert.equal(
      download.with?.["artifact-ids"],
      "${{ needs.package-browser-extension.outputs.artifact_id }}",
      `${jobName} must consume the exact build artifact ID`,
    );
    assert.equal(
      download.with?.path,
      "${{ runner.temp }}/extension-action-download-audit",
      `${jobName} must quarantine the action-managed extraction`,
    );
    assert.equal(
      download.with?.["merge-multiple"],
      true,
      `${jobName} must merge the exact artifact at the requested path`,
    );
    assert.equal(
      namedStep(job, "Verify immutable browser extension artifact identity").env
        ?.EXPECTED_ARTIFACT_DIGEST,
      "${{ needs.package-browser-extension.outputs.artifact_digest }}",
      `${jobName} must consume the exact build artifact digest`,
    );
    assertExecutableInvocation(
      namedStep(job, "Verify immutable browser extension artifact identity"),
      "python -B scripts/release_integrity.py verify-artifact \\",
    );
    assertExecutableStatements(
      namedStep(job, "Verify immutable browser extension artifact identity"),
      EXTENSION_ARTIFACT_IDENTITY_STATEMENTS,
    );
    assertExecutableInvocation(
      namedStep(
        job,
        "Download and extract verified browser extension artifact",
      ),
      "python -B scripts/release_integrity.py verify-extract \\",
    );
    assertExecutableStatements(
      namedStep(
        job,
        "Download and extract verified browser extension artifact",
      ),
      EXTENSION_ARTIFACT_EXTRACTION_STATEMENTS,
    );
    assertExecutableStatements(
      namedStep(job, "Verify browser extension asset set"),
      EXTENSION_ASSET_SET_STATEMENTS,
    );
  }
  const extensionAttach = requiredJob(jobs, "attach-browser-extension-assets");
  assert.equal(extensionAttach.if,
    "always() && !cancelled() && needs.release-please.result == 'success' && " +
    "needs.package-browser-extension.result == 'success' && " +
    "needs.release-please.outputs.extension_release_created == 'true' && " +
    "(needs.release-please.outputs.release_created != 'true' || needs.attach-assets.result == 'success')");
  assert.deepEqual(namedStep(extensionAttach, "Checkout release verification tools").with, {
    ref: "${{ github.sha }}", path: ".release-tools", "persist-credentials": false,
  });
  assertExecutableStatements(
    namedStep(extensionAttach, "Publish verified extension assets before stable visibility"),
    EXTENSION_PUBLICATION_STATEMENTS,
  );
  assert.equal(namedStep(extensionAttach, "Retain extension publication evidence").if, "always()");
  assert.equal(nativeDownload.with?.["merge-multiple"], true);
}

test("release workflow is immutable, least-privilege, and source-bound", () => {
  validateReleaseWorkflow(readFileSync(WORKFLOW_URL, "utf8"));
});

test("native release build rejects unreviewed time budgets", () => {
  const source = readFileSync(WORKFLOW_URL, "utf8");
  for (const timeout of [
    undefined, 0, 45, 90,
    "${{ inputs.timeout }}",
    "${{ matrix.platform == 'macos-x86_64' && 999999 || 45 }}",
  ]) {
    const mutation = mutateWorkflow(source, (workflow) => {
      const job = requiredJob(workflow.jobs ?? {}, "build");
      if (timeout === undefined) delete job["timeout-minutes"];
      else job["timeout-minutes"] = timeout;
    });
    assert.throws(
      () => validateReleaseWorkflow(mutation),
      /build must use the reviewed bounded timeout/,
      String(timeout),
    );
  }
});

test("extension publication waits for native success and admits extension-only runs", () => {
  const job = requiredJob(parseWorkflow(readFileSync(WORKFLOW_URL, "utf8")).jobs ?? {}, "attach-browser-extension-assets");
  const expression = (job.if ?? "").replace(/needs\.([a-z-]+)/g, 'needs["$1"]');
  const evaluate = new Function("needs", "always", "cancelled", `return (${expression});`);
  for (const [nativeCreated, nativeResult, cancelled, expected] of [
    ["true", "success", false, true],
    ["true", "failure", false, false],
    ["true", "cancelled", false, false],
    ["true", "skipped", false, false],
    ["false", "skipped", false, true],
    ["false", "skipped", true, false],
  ]) {
    const needs = {
      "release-please": {result: "success", outputs: {release_created: nativeCreated, extension_release_created: "true"}},
      "package-browser-extension": {result: "success"},
      "attach-assets": {result: nativeResult},
    };
    assert.equal(evaluate(needs, () => true, () => cancelled), expected);
  }
});

function assertAdversarialMutations(source: string): void {
  validateReleaseWorkflow(source);
  const lineEnding = source.includes("\r\n") ? "\r\n" : "\n";

  for (const [key, value] of [
    ["NATIVE_CREATED", "true"],
    ["NATIVE_SOURCE", "${{ github.sha }}"],
    ["EXTENSION_SOURCE", "${{ steps.release.outputs.sha }}"],
  ]) {
    const incorrectBindingInput = mutateWorkflow(source, (workflow) => {
      namedStep(requiredJob(workflow.jobs ?? {}, "release-please"),
        "Read active release source bindings").env![key!] = value;
    });
    assert.throws(() => validateReleaseWorkflow(incorrectBindingInput));
  }
  for (const [jobName, stepName] of [
    ["build", "Verify native release source binding"],
    ["package-browser-extension", "Verify browser extension release source binding"],
  ]) {
    for (const replacement of ["${{ github.sha }}", "${{ needs.release-please.outputs.source_sha }}"]) {
      const unverifiedTarget = mutateWorkflow(source, (workflow) => {
        namedStep(requiredJob(workflow.jobs ?? {}, jobName!), stepName!).env!.RELEASE_TARGET = replacement;
      });
      assert.throws(() => validateReleaseWorkflow(unverifiedTarget));
    }
    const exposedWriteToken = mutateWorkflow(source, (workflow) => {
      namedStep(requiredJob(workflow.jobs ?? {}, jobName!), stepName!).env!.GH_TOKEN = "${{ secrets.PERSONAL_ACCESS_TOKEN }}";
    });
    assert.throws(() => validateReleaseWorkflow(exposedWriteToken));
  }
  for (const uses of [
    "./.github/actions/select-macos-toolchain",
    "./.release-tools/.github/actions/select-macos-toolchain",
    `${MACOS_TOOLCHAIN}@main`,
    `${MACOS_TOOLCHAIN}@${"a".repeat(40)}`,
  ]) {
    const unreviewedToolchain = mutateWorkflow(source, (workflow) => {
      actionStep(requiredJob(workflow.jobs ?? {}, "build"), MACOS_TOOLCHAIN).uses = uses;
    });
    assert.throws(() => validateReleaseWorkflow(unreviewedToolchain));
  }
  const bypassedBindingOutput = mutateWorkflow(source, (workflow) => {
    requiredJob(workflow.jobs ?? {}, "release-please").outputs!.native_release_target = "${{ github.sha }}";
  });
  assert.throws(() => validateReleaseWorkflow(bypassedBindingOutput));

  const missingDispatchPermission = mutateWorkflow(source, (workflow) => {
    delete requiredJob(workflow.jobs ?? {}, "release-please").permissions?.actions;
  });
  assert.throws(() => validateReleaseWorkflow(missingDispatchPermission));

  const readOnlyDispatchPermission = mutateWorkflow(source, (workflow) => {
    requiredJob(workflow.jobs ?? {}, "release-please").permissions!.actions = "read";
  });
  assert.throws(() => validateReleaseWorkflow(readOnlyDispatchPermission));

  const downgradedReleasePermission = mutateWorkflow(source, (workflow) => {
    requiredJob(workflow.jobs ?? {}, "release-please").permissions!["pull-requests"] =
      "read";
  });
  assert.throws(() => validateReleaseWorkflow(downgradedReleasePermission));

  const dispatchPermissionOnWrongJob = mutateWorkflow(source, (workflow) => {
    const jobs = workflow.jobs ?? {};
    delete requiredJob(jobs, "release-please").permissions?.actions;
    requiredJob(jobs, "validate").permissions!.actions = "write";
  });
  assert.throws(() => validateReleaseWorkflow(dispatchPermissionOnWrongJob));

  const dispatchPermissionCommentDecoy = replaceRequired(
    source,
    `      actions: write${lineEnding}`,
    `      # actions: write${lineEnding}`,
    "comment-only actions write decoy",
  );
  assert.throws(() => validateReleaseWorkflow(dispatchPermissionCommentDecoy));

  const duplicate = replaceRequired(
    source,
    `  attach-assets:${lineEnding}`,
    `  attach-assets:${lineEnding}  attach-assets:${lineEnding}`,
    "duplicate job",
  );
  assert.throws(() => validateReleaseWorkflow(duplicate));

  const moved = replaceRequired(
    source,
    `  consolidate-native:${lineEnding}`,
    `  consolidate-native-decoy:${lineEnding}`,
    "moved job",
  );
  assert.throws(() => validateReleaseWorkflow(moved));

  const validateCommand =
    "python -B -m unittest scripts.test_release_workflow scripts.test_release_integrity scripts.test_verify_release_assets scripts.test_verify_final_archive scripts.test_verify_uploaded_artifact scripts.test_download_uploaded_artifact scripts.test_select_ci_source_sha scripts.test_refresh_release_please_prs scripts.test_resolve_release_recovery scripts.test_publish_verified_release scripts.test_release_identity_preflight";
  const weakenedValidateCommand =
    "python -B -m unittest scripts.test_release_workflow scripts.test_release_integrity scripts.test_verify_release_assets scripts.test_verify_final_archive";
  assert.throws(() =>
    validateReleaseWorkflow(
      replaceRequired(
        source,
        validateCommand,
        weakenedValidateCommand,
        "missing refresh release contract validation",
      ),
    ),
  );
  const validateDecoy = replaceRequired(
    source,
    validateCommand,
    `${weakenedValidateCommand}${lineEnding}      # ${validateCommand}`,
    "comment-only refresh release validation decoy",
  );
  assert.throws(() => validateReleaseWorkflow(validateDecoy));

  const exactId =
    "artifact-ids: ${{ needs.consolidate-native.outputs.artifact_id }}";
  const decoy = `${replaceRequired(
    source,
    exactId,
    "name: dcc-cua-native-release",
    "artifact ID decoy",
  )}${lineEnding}# ${exactId}${lineEnding}`;
  assert.throws(() => validateReleaseWorkflow(decoy));

  const mergeLine = `          merge-multiple: true${lineEnding}`;
  assert.throws(() =>
    validateReleaseWorkflow(
      replaceRequired(source, mergeLine, "", "missing merge-multiple"),
    ),
  );
  assert.throws(() =>
    validateReleaseWorkflow(
      replaceRequired(
        source,
        mergeLine,
        `          merge-multiple: false${lineEnding}`,
        "false merge-multiple",
      ),
    ),
  );
  assert.throws(() =>
    validateReleaseWorkflow(
      replaceRequired(
        source,
        mergeLine,
        `          merge-multiple: "true"${lineEnding}`,
        "string merge-multiple",
      ),
    ),
  );
  const withoutMerge = replaceRequired(
    source,
    mergeLine,
    "",
    "wrong-job merge-multiple removal",
  );
  const checkoutFetchTags = `          fetch-tags: true${lineEnding}`;
  const wrongJob = replaceRequired(
    withoutMerge,
    checkoutFetchTags,
    `${checkoutFetchTags}${mergeLine}`,
    "wrong-job merge-multiple insertion",
  );
  assert.throws(() => validateReleaseWorkflow(wrongJob));

  const duplicateStep = mutateWorkflow(source, (workflow) => {
    const attachSteps = steps(requiredJob(workflow.jobs ?? {}, "attach-assets"));
    const original = attachSteps[2]!;
    attachSteps.splice(2, 0, { ...original, env: { ...original.env } });
  });
  assert.throws(() => validateReleaseWorkflow(duplicateStep));

  const reorderedSteps = mutateWorkflow(source, (workflow) => {
    const attachSteps = steps(requiredJob(workflow.jobs ?? {}, "attach-assets"));
    [attachSteps[1], attachSteps[2]] = [attachSteps[2]!, attachSteps[1]!];
  });
  assert.throws(() => validateReleaseWorkflow(reorderedSteps));

  const movedToWrongJob = mutateWorkflow(source, (workflow) => {
    const jobs = workflow.jobs ?? {};
    const attachSteps = steps(requiredJob(jobs, "attach-assets"));
    const index = attachSteps.findIndex(
      (step) => step.name === "Audit immutable native artifact download",
    );
    assert.notEqual(index, -1);
    const [movedStep] = attachSteps.splice(index, 1);
    steps(requiredJob(jobs, "release-please")).push(movedStep!);
  });
  assert.throws(() => validateReleaseWorkflow(movedToWrongJob));

  const missingExtensionVerifier = mutateWorkflow(source, (workflow) => {
    const attachSteps = steps(
      requiredJob(workflow.jobs ?? {}, "attach-browser-extension-assets"),
    );
    const index = attachSteps.findIndex(
      (step) => step.name === "Verify browser extension asset set",
    );
    assert.notEqual(index, -1);
    attachSteps.splice(index, 1);
  });
  assert.throws(() => validateReleaseWorkflow(missingExtensionVerifier));

  const movedExtensionVerifier = mutateWorkflow(source, (workflow) => {
    const jobs = workflow.jobs ?? {};
    const attachSteps = steps(
      requiredJob(jobs, "attach-browser-extension-assets"),
    );
    const index = attachSteps.findIndex(
      (step) => step.name === "Verify browser extension asset set",
    );
    assert.notEqual(index, -1);
    const [verifier] = attachSteps.splice(index, 1);
    steps(requiredJob(jobs, "release-please")).push(verifier!);
  });
  assert.throws(() => validateReleaseWorkflow(movedExtensionVerifier));

  const reorderedExtensionVerifier = mutateWorkflow(source, (workflow) => {
    const attachSteps = steps(
      requiredJob(workflow.jobs ?? {}, "attach-browser-extension-assets"),
    );
    const verifier = attachSteps.findIndex(
      (step) => step.name === "Verify browser extension asset set",
    );
    const upload = attachSteps.findIndex(
      (step) => step.name === "Publish verified extension assets before stable visibility",
    );
    assert.notEqual(verifier, -1);
    assert.notEqual(upload, -1);
    [attachSteps[verifier], attachSteps[upload]] = [
      attachSteps[upload]!,
      attachSteps[verifier]!,
    ];
  });
  assert.throws(() => validateReleaseWorkflow(reorderedExtensionVerifier));

  const storeWithoutAttachReadback = mutateWorkflow(source, (workflow) => {
    requiredJob(workflow.jobs ?? {}, "publish-chrome-web-store").needs = [
      "release-please",
      "package-browser-extension",
    ];
  });
  assert.throws(() => validateReleaseWorkflow(storeWithoutAttachReadback));

  const splitClobber = mutateWorkflow(source, (workflow) => {
    const upload = namedStep(
      requiredJob(workflow.jobs ?? {}, "attach-assets"),
      "Publish verified native assets before stable visibility",
    );
    upload.run = [
      "clobber_prefix='--clo'",
      'gh release upload "$TAG_NAME" dist/* --repo "$GITHUB_REPOSITORY" "${clobber_prefix}bber"',
    ].join("\n");
  });
  assert.throws(() => validateReleaseWorkflow(splitClobber));

  for (const replacement of [
    "# python -B scripts/release_integrity.py verify-source \\",
    'echo "python -B scripts/release_integrity.py verify-source \\\"',
  ]) {
    const fakeSourceChecker = mutateWorkflow(source, (workflow) => {
      const sourceStep = namedStep(
        requiredJob(workflow.jobs ?? {}, "build"),
        "Verify native release source binding",
      );
      sourceStep.run = replaceRequired(
        sourceStep.run ?? "",
        "python -B scripts/release_integrity.py verify-source \\",
        replacement,
        "source checker decoy",
      );
    });
    assert.throws(() => validateReleaseWorkflow(fakeSourceChecker));
  }
}

test("parsed contract rejects adversarial mutations with LF and CRLF", () => {
  const canonical = readFileSync(WORKFLOW_URL, "utf8");
  for (const lineEnding of ["\n", "\r\n"]) {
    const source = canonical.replace(/\r?\n/g, lineEnding);
    assertAdversarialMutations(source);
  }
});
