# CUA SDK dependency maintenance

The root workspace owns every direct CUA dependency. Core, Host tests, native
adapters and GUI fixtures inherit those declarations. `Cargo.lock` must resolve
all upstream CUA crates to the same immutable Git source. The policy CI checks
this contract with `scripts/test_sdk_dependency_contract.py`.

## Upstream synchronization status

The eight Cua packages use [the 0.88.2 compatibility revision](https://github.com/loonghao/cua/commit/4fb853f398634280aa0e1a1c06be2758a1c136ab)
on top of [official main](https://github.com/trycua/cua/commit/4033f631bd7c8d3b18876db89463b0f8ebf1a7a1).
The [upstream capture change](https://github.com/trycua/cua/pull/11236)
keeps native pixel layouts through capture and resize. Encoding happens
at export. Browser PNG input is decoded once before JPEG export.
The mirror preserves its disabled SDK and Swift schedules. The compatibility
branch adds guarded Windows key and touch entry points, exposes the existing
virtual-desktop mapper and retains the opaque cursor identity needed for
capture exclusion. The X11 frame sender checks server acceptance before
dropping the connection, and the caller still requires a geometry readback.
The host evaluates verification predicates against fresh exact-window reads
since the SDK removed the verification tool. The baseline includes [the fullscreen DXGI optimization](https://github.com/trycua/cua/pull/11092).
Open input and JPEG contributions remain outside the pin.

Contract 0.12.0 separates hover from click. Move requests use hover without
a button, retaining the existing window and coordinate guards. The native
renderer uses the default cursor. The SDK no longer accepts per-session
theme or motion parameters. The host rejects those setters and no longer
writes the old theme to the user's profile. On macOS the SDK selects a
dedicated launch helper when available and otherwise launches in process.

Retire the compatibility branch only after the official SDK provides these
host entry points, a trusted marker identity and equivalent native tests.

## Previous Driver 0.86.0 source

The runtime, adapters and test fixtures use the [Driver 0.86.0 source tag](https://github.com/trycua/cua/tree/c0d4b49c851fc27859d9ecf39e6e3782900fb264/libs/cua-driver/rust).
All nine Driver packages resolve to the same official
[trycua/cua@c0d4b49c851fc27859d9ecf39e6e3782900fb264](https://github.com/trycua/cua/commit/c0d4b49c851fc27859d9ecf39e6e3782900fb264)
commit through the `loonghao/cua` mirror.
Driver 0.86.0 upgrades the upstream contract from `0.9.0` to `0.10.0` (#10280),
retiring the legacy `page` stack and consolidating redundant desktop tools
(`hotkey` -> `press_key`, `move_cursor` -> `click` with `button: "none"`,
`zoom` -> local observation PNG crop, `get_screen_size`/`get_cursor_position`
-> `get_desktop_state` with `metadata_only`, and the cursor setters ->
`set_agent_cursor`). The thin DCC bridge preserves the public browser methods on
top of `get_browser_state`, `browser_prepare` and `browser_cdp`, retaining exact
PID/window/tab binding, guarded input, refresh before input and the host
authorization fences. `browser_set_input_files` and `browser_download` remain
explicit typed refusals because upstream removed their packed browser tool
implementations. Post-tag `main` commits (#10380, #10338, #9548, #10377, #10369,
#9525) are not included in 0.86.0. See
[Driver 0.86.0 compatibility mapping](driver-0-86-compat-mapping.md) for the
full fork, upstream, and post-tag inventory, and
[Driver 0.85.0 compatibility mapping](driver-0-85-compat-mapping.md) for the
previous baseline.
Configured and private workers use the single capability manifest field
from the 0.85.0 SDK. Permission modes and lifetime limits remain explicit.
Upstream already preserves typed Windows launch arguments. The WPF harness
entry point from [loonghao/cua#19](https://github.com/loonghao/cua/pull/19)
displays the `--file` argument so CLI and host checks can verify paths
containing spaces.

`scripts/test_sdk_dependency_contract.py` checks the six direct declarations,
the transitive lockfile identities and versions. Run `cargo hakari generate --diff`
after a targeted lock update. This pin controls source builds. The installed
CLI updates only from a complete published DCC-CUA bundle. A newer SDK tag
alone never authorizes an installation.

The opt-in `exact_macos_text_click_focuses_each_field` GUI regression uses the
packaged DCC private worker and an exact PID/window-bound runtime session. It
clicks two AppKit text roles, requires confirmed focus receipts, types without
an element selector, and reads both field values back through Accessibility.
The native GUI CI runs it with exclusive desktop ownership on both macOS
architectures.

## Previous Driver 0.60.0 source and validation

The 0.60.0 update preserved ancestor-scoped snapshot anchors, single-use continuations,
navigation/loader fences, unambiguous upload associations and owned Windows
consent/cleanup. Its one CDP mock conflict retains upstream click readback and
node-resolution failure behavior alongside the existing upload fixture. The
source passed 110 browser mocks, 32 Windows consent mocks, 35 Windows setup
mocks, core-library strict Clippy and affected-crate formatting. The browser
suite includes a fresh negative case that refuses an ancestor-scope request
whose source ref is absent from the fresh semantics (`source_missing`), without
silently reading the whole page. The existing `ancestor_missing` case separately
checks refusal when the requested ancestor role cannot be proved. Native tests
were not selected.

The targeted update preserves all 617 preceding registry identities/checksums
(including the earlier three Wayland additions), adding only `libloading 0.8.9`
required by the upstream Linux dynamic-library adapters. Upstream removed
`pip-preview`; the remaining nine SDK packages resolve to one exact Git revision.
The dependency contract checks that new graph and still rejects mixed sources.

Current-head Windows and Linux E2E exposed removal of the SDK's legacy
`get_session_state` tool. The Host now reads live lifecycle through `get_session`,
requires the exact public session to be active, and separately labels its
immutable window-only policy as `capture_scope_source=host_exact_window_binding`.
It preserves the upstream lifecycle receipt and refuses missing, foreign,
ending, contradictory or broader-scope state. It does not infer desktop
authorization from lifecycle state, retry a removed tool, or weaken the native
E2E assertions. The original failure logs and pure regression evidence are
retained separately from new-head native CI.

The SDK fork's current-head CI has release-asset discovery and trusted-base
attribution/CLA failures; no whole-SDK qualification or independent full-diff
approval is implied. Local `bin/ci --quick --no-install` also stops in its
Windows `pnpm` launcher while constructing the docs-check plan. No local-ci
signoff was manufactured. Downstream candidate gates and the exact new-head
CI/review must be recorded separately before qualification. Native acceptance
and installation remain NOT_RUN.

## Previous Driver 0.47.11 source and validation

The Driver 0.47.11 compatibility candidate is
`loonghao/cua@1193686f5fdf613fe6bd40146238b6a55432051d`, proposed in
`loonghao/cua#13`. It merges the existing 0.38 compatibility source below,
official Try CUA main `f9a2768c3d7eda97dc9a6e462415759e84d8a61e`, and the
fork's main `c8207ad57b067b9bec2fb2905b85e6330cbd74b0`. Its upstream Driver
workspace declares 0.47.11; its installer bookkeeping remains 0.47.10.

The targeted lock update retains the 614 existing registry package identities
and checksums and adds `wayland-protocols-plasma`, `xkbcommon`, and `xkeysym`.
All ten SDK packages resolve to the single candidate revision. The preceding
candidate `0648502320b473f4a9bd5d75cc3942120db6adcf` passed a Windows
workspace/all-targets compile check with Rust 1.97.1; its SDK browser mock,
Windows setup, consent and process-selection tests also passed. The current
revision passed Windows workspace/all-targets strict Clippy, ten pure browser
boundary cases, formatting, dependency/layout tests, and Hakari drift checks.
These checks do not
establish macOS behavior, complete upstream CI, an independent review, native
acceptance, or a fix for the Intel macOS GUI E2E failure in DCC-CUA #400.

## Previous Driver 0.38 source and validation

- Official Driver release: [cua-driver-rs-v0.38.0](https://github.com/trycua/cua/releases/tag/cua-driver-rs-v0.38.0),
  immutable commit `trycua/cua@85e2b1318bd77ccf3cfa88ccdf875a4bb7eaed19`.
- Compatibility source: `loonghao/cua@05f43bda479d01aee512a0c092fb064ce1a330bd`,
  integrating that release with the prior DCC source
  `be4bbd3eac57796804f43b291a2012dcd2d96896`. Both contributor histories remain
  ancestors. All six workspace declarations must resolve the same ten SDK
  packages to this one immutable revision.
- The compatibility diff against the official release spans 54 files. It
  retains ancestor scopes, hidden file-input association, navigation readback,
  bounded download metadata and owned Windows browser setup/cleanup contracts.
  Upstream's process-family selection replaces the old name-prefix widening;
  pre-launch PID baseline pruning remains intact.
- Source licensing remains MIT in the official root `LICENSE.md` and Driver
  package metadata. No dependency or runtime is installed by changing a pin.

The merge candidate passed 141 selected mock, launch-selection, synthetic UIA and semantic tests.
Its first complete 43-file review identified three issues, fixed in the pinned
revision: single fully-proven consent selection, rollback on a pre-existing
setup page without claiming tab ownership, and the suggested-filename opt-in
API description. The affected 73 selected tests pass on the consent/rollback fixes. A later
44-file review identified COM cleanup disposal order; the final source keeps
owned-tab proof through rollback and disposes its handle before the outer COM
scope ends. Its directly extracted production helper passes success, error and
unwind ordering cases. The suggested relaxation of foreground visibility was
not adopted: hidden documents cannot prove visible foreground readback.
The subsequent URL comparison finding is fixed with parsed URL equality for
the request/commit comparison and raw fallback on parse failure, while the DOM,
frame, loader and visibility fences stay exact. Its directly extracted pure
regression covers seven canonical and non-equivalent URL cases. Exact final review,
downstream compilation, dependency/Hakari gates and platform CI are separate
candidate requirements; prior revisions' green checks do not qualify this pin.
The prior candidate exposed six SDK core Clippy diagnostics under Rust 1.95.
The current candidate resolves those without lint exemptions; strict SDK core
`--lib` Clippy and 17 targeted regression cases pass. A full SDK workspace
Clippy attempt is still blocked offline by an uncached `webpki-roots v1.0.10`;
the core-only result does not establish workspace-wide strict lint success.
A strict Windows platform attempt also stops in the unchanged cursor-overlay
crate on two inherited lints before reaching the platform crate.

Pending Windows setup now retains a process-wide MTA usage token for agile UIA
identities while keeping thread-bound COM scopes local. Pure tests verify that
identities drop before the token on a different thread and on cleanup-scope
refusal; actual COM and browser behavior remain untested locally. A successful
new-tab invocation is recorded as an attempted action until a unique owned-tab
identity is captured; incomplete ownership reports creation as unproven. The prior
Windows reference drift was corrected using the exact-head CI-generated files;
the related Python formatting failure was fixed only in its one reported file.
The previous SDK revision `4791303` completed a 49-file review with zero
findings; the returned file set matches its complete compatibility diff. The
current revision synchronizes the checked-in installer version with the verified
published 0.38.0 installer artifacts, fixes the compatibility fork's missing
image-doctor ledger source, fences URL fragments during foreground readback,
moves native consent inspection off the async executor, and limits DOM upload
supplementation to explicit chooser elements. The prior SDK head `4fae640` passed first-run and image-doctor CI. The current
`05f43bda` revision refreshes Linux/macOS generated download descriptions from
digest-verified exact-head CI artifacts. Its full 54-file detailed review passed
with zero findings; its fresh CI remains a separate qualification gate.
The trusted-base contributor attribution check still needs a repository-aware
solution for imported upstream source-PR references; it cannot be fixed by
executing a policy change from this pull request's head.

Git-source manifest discovery also requires the SDK to explicitly bind its
workspace root. Without that binding, the offline consumer skipped the SDK
manifest while scanning standalone compatibility fixtures. The same consumer
resolves it with the binding. All direct and generated Hakari SDK references
must agree before compilation qualifies the candidate.

The current SDK source `05f43bda` passed downstream `cargo clippy --workspace
--all-targets --locked --offline -- -D warnings`, formatting, dependency/layout
tests and both Hakari drift checks. The lock audit retains all 614 registry package
identities and checksums; only the ten SDK packages move to Driver 0.38.0 at
one source revision. These local checks do not replace the exact downstream
commit's full review and platform CI, or establish native acceptance.

The separately reported console flash and Max capture refusal remain unproven
runtime issues. See [process roles and console launch limits](windows-console-launch-assessment.md)
and [the Max coordinate audit](max-capture-coordinate-audit.md). No provider,
Host, browser, application window, permission or desktop binding was changed.

## Previous source and validation history

Driver 0.36.0 compatibility source `be4bbd3eac57796804f43b291a2012dcd2d96896`
followed [owned Windows setup cleanup #9](https://github.com/loonghao/cua/pull/9),
[download metadata #8](https://github.com/loonghao/cua/pull/8) and
[compatibility #7](https://github.com/loonghao/cua/pull/7). The following results
refer to those historical candidates, not the 0.38.0 pin.

The follow-up preserves the default SDK download privacy contract. Only a
trusted, already-approved host request can opt into a bounded suggested filename
from the first matching frame/GUID download event. Completion still proves the
stored artifact before returning the name; missing/invalid names remain explicit
and do not rename or change the destination. Public callers cannot forge this
metadata request. DCC uses the existing download authorization boundary to opt in.
The download-metadata parent at `6219e5e4` passed 1,007 SDK-core library tests;
two existing explicit native opt-ins remained ignored. That result and the
earlier 55ab validation below are historical evidence for those revisions.

The Windows cleanup follow-up retains the original native window, baseline
tabs, uniquely created tab and Close control through agile COM references.
Full process birth, native identity and complete readback fence cleanup and
checkbox rollback. Missing or reused identity refuses mutation, and a failed
read cannot establish closure. Uncertain native new-tab dispatch is reported as
`setup_tab_creation_unproven`; DCC preserves that receipt and requests manual
review even when `opened_setup_page` is false.

The final cleanup source passes 29 Windows setup tests and three strict native
enumeration tests with independent exact-source review. Its source PR records
the inherited strict-Clippy debt and validation boundaries; the change adds no
lint exemptions. Cancellation before delivery of the blocking setup handle,
reusable cleanup authorization and native Edge acceptance remain separate gates.

This is the Rust **Driver SDK** under `libs/cua-driver/rust`, including
`cua-driver-sdk` and `cua-driver-contract`. It is a separate component from
`libs/cua` and the independently released `cua-sdk-v0.4.4`.

The component-tagged release has native assets for Windows, Linux and macOS.
The selected release is Driver 0.38.0; source adoption does not run its installers. GitHub's
`prerelease` label keeps the monorepo-wide Latest pointer separate; the Driver
release notes identify plain SemVer Driver releases as its stable channel.
The integration pins source, not the repository-wide Latest release.

## Historical Driver 0.38 compatibility details

The selected official Driver 0.38.0 does not contain `scope_ancestor_role`,
`scope_anchor` or `browser_scope_unavailable`. Replacing the source URL with
upstream would silently remove a documented DCC capability. Retain only the
necessary compatibility behavior on the official release base:

- Ancestor-scoped snapshots with fail-closed scope evidence. Generic direct
  scopes and outlines retain same-process iframe descendants via renderer
  identity, while ancestor proofs keep exact frame/document boundaries.
  Advertised schemas remain Bedrock/Vertex-compatible; runtime ancestor and
  semantic-continuation checks remain enforced.
- Hidden file-input associations with unique explicit labels. Preserve valid
  associations within shadow roots and same-process iframes while refusing
  mixed labelable controls; an outer host cannot acquire an inner input.
- Explicit foreground navigation through DCC's exact-window activation path,
  the official Driver navigation dispatch receipt, live-target revalidation
  and partial/unknown completion reporting. The official Driver 0.60.0 receipt
  confirms dispatch and ref invalidation without DOM readback. DCC reports that
  boundary and requires a fresh browser snapshot for page-state verification.
- Responsive existing-profile socket proof. Driver 0.38 shares consented
  sockets: a failed probe releases only its current grant with
  `SharedSocketRelease::Close`; it must not remove another session's hold.
- Exact Windows native consent-window ownership/topmost disambiguation.
- Console-free construction of existing bounded Windows helpers.
- Preserve an intentionally empty host registry. The upstream perception fallback
  must not reintroduce a tool after the Linux pixels-only hook clears it; policy-
  filtered visibility is not evidence that no definitions are registered.

Upstream already contains the old fresh-socket consent retry and stronger
repeated-prompt title/geometry deduplication. Preserve its newer cancellation
settlement and `ConsentNodes` COM cleanup. Additional native-window trees use
that same RAII cleanup. Drop the obsolete netstat subprocess hunk because
upstream uses the native TCP listener API, and do not restore deleted website
documentation paths. The current Driver skill retains the compatibility API
reference. The compatibility branch records the per-patch migration decisions
in `libs/cua-driver/docs/dcc-compatibility-0380.md`.

The migration also compares the unmerged fork candidates, not only the
installed pin. Preserve PR #5's duplicate-ID file-input refusal and borrowed
scroll COM ownership fix, and PR #4's exact launch-family resolution while
retaining its public discovery API. Their existing branches are not rewritten.
Windows console-visibility tests stay opt-in and explicitly selected by the
canonical native runner; this is not evidence that they ran locally.

The dependency graph adds `cua-cursor-motion` at the same immutable SDK source.
The only newly resolved registry packages are the new upstream scripting
engine and its `relative-path` dependency; existing registry versions remain
unchanged. Upstream inventory growth does not grant a new DCC action route:
`run_script` is rejected by both unscoped native entry points. The DCC-facing
Linux pixels-only inventory remains empty even though Driver 0.60.0 registers
the optional `parse_visual_regions` entry in its underlying registry. DCC does
not expose that entry from pixels-only tasks, and the SDK's unavailable
perception client rejects calls without a DCC capture binding.

Driver 0.38 defaults native `get_window_state` trees to Markdown. DCC explicitly
requests `tree_format: "both"` for semantic snapshots and screenshot-plus-
semantics, preserving read-only status/dialog/menu text alongside actionable
elements and their SDK tokens; exact PID/window/session and bounds remain unchanged. The Windows
overlay adapter supplies `target: None` for its existing point-only movement
request because DCC does not have element bounds to pass upstream.

Native input mappings also follow the 0.38 tool inventory. macOS window cursor
movement uses its typed window target and screenshot coordinates; Linux and
Windows overlay movement converts those coordinates once to native window units
and adds the revalidated window origin. A macOS live/resized observation already
converted to native window units uses that same overlay-only route, avoiding a
second SDK screenshot-scale conversion. The overlay retains window scope.
macOS semantic `set_value` omits the unsupported delivery-mode field, and Linux
explicitly refuses `type_chars` delays that its SDK cannot represent.

DCC preserves `element_index` by retaining the actual SDK token returned in the
same observation, bound to observation/session/PID/window identity. Missing or
ambiguous rows fail closed, and action invalidation discards the mapping. Never
invent a bare row token: two sessions can publish snapshots of the same window.
Move and drag require coordinates rather than unsupported semantic selectors.

On Windows, the CLI dispatches the official SDK's public standard-user shell
launch helper before ordinary startup. This lets an elevated Host launch the
fixture under the SDK's verified standard-user token; it does not remove the
SDK's elevation refusal, token checks or helper timeout. Process tests cover
malformed helper invocations without launching applications, and the native
lifecycle test reads the launched token's effective access-control facts:
Medium-or-lower integrity, an absent or deny-only Administrators SID, and only
standard-user privileges. SAFER tokens inherit `TokenElevation` from their
source; the official SDK explicitly does not use that flag to verify a derived
token. No security settings or SDK token-generation logic are changed.

## Verification and acceptance

Keep source check, executed tests, native acceptance, publication and installed
client switching separate. Linux integration must construct the real embedded
SDK and exercise its live inventory and exact-window capture, not only mock
CDP responses. Test socket liveness both with one holder and with a peer holder.
Preserve ancestor-scope, hidden-upload, navigation and target-ownership tests.

A missing local Unix socket/AT-SPI bus is an environment limitation, not a
passing desktop test. Windows Edge setup/cleanup and macOS input require their
own exact-candidate native acceptance. Do not close those issues based on Linux
compilation or pure matcher tests. The upgrade does not install a new binary.

### Candidate evidence (2026-10-18)

With the published `55ab9c62` Git source and no path overrides, Rust 1.95
passed 1,508 downstream library tests (three explicit native opt-ins ignored),
64 CLI/diagnostic/MCP/process tests, the real Linux pixels-only SDK registry
integration test, and strict workspace/all-target Clippy.
The dependency, formatting, layout and generated Hakari gates also passed.

Real Linux SDK acceptance discovered two owned X11 windows, captured the exact
80-by-60 target changing red to blue, and refused a destroyed target with
`missing_window` without writing an image. AT-SPI was unavailable because the
cloud sandbox denies its Unix bus; the observation reports that degradation.
The source follow-up passed 246 browser tests (one existing opt-in ignored)
and the actual source-built Driver CLI direct-MCP protocol schema test.

The `55ab9c62` source follow-up passes all nine real SDK registry/runtime tests,
including a policy-file subprocess regression, and 16 documentation-generator
checks against the source-built CLI. Native CI snapshots supply the generated
Linux/macOS/Windows references. The downstream results and exact-window
acceptance above were rerun against the published pin. The native fixture
returns a degraded root-window node, not proof of AT-SPI child-control access.

The native-action follow-up passed 1,528 library tests (three explicit native
opt-ins ignored), 64 CLI/process tests, the actual empty-registry SDK integration,
strict workspace/all-target Clippy, and dependency/format/layout/Hakari gates.
It adds a contract matrix against the real embedded
SDK inventory, screenshot-scaling and observation-token isolation tests. A real
Linux CLI overlay move placed the agent cursor at the target's window-relative
position while reporting the user pointer unchanged. Native CI must qualify the
final downstream candidate on Windows and both macOS architectures. Local Unix
socket-dependent CLI tests remain blocked by the cloud sandbox's `EPERM`; they
are not counted as passing local tests.

The observation follow-up restores the official `both` projection. Format-sensitive
red/green fixtures cover read-only status, menu and dialog text beside the actual
qualified action token, including refusal to turn text-only row numbers into
tokens. The reviewed local library suite passes 1,537 tests; seven additional pure
Windows privilege-policy cases cover safe and unsafe access facts. A real SDK launch-schema matrix covers selectors, URL/argument forwarding and
session ownership; unsupported false launch defaults are omitted, while explicit
unsupported opt-ins fail before dispatch. A real Linux CLI launch starts the
owned, self-closing X11 fixture and returns its PID with both exact windows;
both unsupported true flags are refused. Windows new-instance remains an
accepted upstream no-op, not an isolation guarantee. The GUI
runner keeps failing on any error but runs all cases with `--no-fail-fast`.
The `dc63d4a` candidate passed all ten CI jobs, including native GUI, release IPC
and immutable artifact verification on Linux, Windows and both macOS architectures.
Its GUI suites passed 17 cases per Linux/macOS target and 52 Windows cases
(including seven pure privilege-fact cases, not 52 distinct native actions).

The review follow-up preserves terminal `InvalidAction` for indexed actions on
pure visual observations, while stale observation IDs and tokenless semantic
snapshots still fail with `StaleObservation`. Three red/green cases verify error
precedence and no dispatch. Schema-only checks continue to inspect the real SDK:
Windows uses its metadata-only inventory without interactive-desktop admission
or cursor startup; Linux/macOS retain the existing runtime to avoid changing
process-global cursor configuration during tests. These follow-up changes require
a fresh exact-head native matrix; the prior candidate's results are not a substitute.

This is not a claim of whole-SDK CI success: the fork's attribution baseline
gate remains tracked separately. The inherited docs container-image gate also
lacks doctor-ledger entries in the fork; image references and baselines are
unchanged. An additional standalone SDK-core strict
Clippy check reports existing source warnings. Live browser, native Windows,
native macOS and installed-client acceptance remain separate gates.

## Updating again

1. Fetch upstream and record the immutable candidate SHA. Compare both sides
   of the fork divergence, including behavioral changes already squashed
   upstream under different hashes.
2. Integrate upstream in an isolated compatibility branch and retain necessary
   patches. Run native adapter tests for merge conflicts and browser contract
   tests for retained patches before publishing its immutable revision.
3. Change the six root dependency declarations together. Run
   `cargo update -p cua-driver-sdk` (plus the other five pins), then
   `cargo hakari generate` and review the lockfile. Avoid unrelated registry
   upgrades.
4. Run the dependency contract, formatting and Hakari checks; compile and test
   the entire downstream workspace with Rust 1.95.0. Verify GUI test compilation
   and the repository's exact-head native CI matrix before delivery claims.
   Note that `cargo hakari verify` currently reports pre-existing failures that
   are unrelated to the pin; capture its output before and after so a bump is
   not blamed for them.
5. Keep local tests, native GUI acceptance, release packaging and installed
   runtime verification as separate evidence. A dependency bump does not update
   an already installed executable.

Return to the official Git source once every required patch is present upstream
and the same downstream acceptance gates pass. Preserve the third-party notice
and remove obsolete compatibility comments at that point.

