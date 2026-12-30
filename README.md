<p align="center">
  <img src="assets/brand/dcc-cua-logo.png" alt="DCC-CUA Voxy Logo" width="880">
</p>

<p align="center">
  English | <a href="README.zh-CN.md">简体中文</a>
</p>

# dcc-cua
[![Indexed on TensorBlock MCP Index](https://mcp-index.tensorblock.co/v1/servers/github-dcc-mcp-dcc-cua-8bb2b9b1/badge.svg)](https://www.tensorblock.co/mcp/servers/github-dcc-mcp-dcc-cua-8bb2b9b1)


Cross-platform Computer Use Automation runtime and CLI, backed by the
open-source [CUA SDK](https://github.com/trycua/cua).

[Cross-session queue and local history](docs/design/cross-session-history.md) · [Agent planning and verified steps](docs/design/agent-planned-steps.md) · [Checked batches](docs/design/agent-batch-handoff.md) · [Global runtime updates](docs/design/global-runtime-updates.md)

## Install and enable the official CLI

The standard entry point for DCC-MCP tooling is the `dccmcp` CLI (with
`dcc-mcp-cli` kept as a compatibility alias). Agents should install the
official build rather than building from source. If `dccmcp` is missing,
obtain user consent before running the official install commands:

```bash
# Linux/macOS
curl -fsSL https://raw.githubusercontent.com/dcc-mcp/dcc-mcp-core/main/scripts/install-cli.sh | sh

# Windows PowerShell
powershell -ExecutionPolicy Bypass -c "irm https://raw.githubusercontent.com/dcc-mcp/dcc-mcp-core/main/scripts/install-cli.ps1 | iex"
```

On Windows the installer adds `%LOCALAPPDATA%\dcc-mcp\bin` to the user `PATH`
and prints a reminder to open a new terminal. **Open a new terminal before
running `dccmcp`** so the updated `PATH` takes effect. On Linux/macOS, add the
`~/.local/bin` install directory to `PATH` yourself if the shell does not
already include it.

The `dccmcp` installer provides only the CLI and its compatibility alias.
The `.mcp.json` MCP server below launches a **separate `dcc-cua` runtime
executable**. After installation authorization, use the same component manager
and default user directory for every Agent:

```bash
dccmcp components ensure dcc-cua --yes
```

The explicit `--yes` is required because this command mutates the shared
installation directory. Without it, the command fails before changing files.
The component manager verifies the official release and reconciles its shared
installation. Keep development builds outside this release directory. When
diagnosing multiple versions, record the resolved executable path and content
hash as well as its version; a version label alone does not identify a build.
Portable installations from the [official release assets](https://github.com/dcc-mcp/dcc-cua/releases/latest)
remain available as an explicit override. Verify their checksums and keep the
executable named `dcc-cua` for self-update support.

The official DCC-MCP Skill and plugin integration is installed from the
[agent plugins guide](https://github.com/dcc-mcp/dcc-mcp-agent-plugins#install).
See [transport selection and live observation](docs/design/transport-selection.md)
for the entry-point policy and the Windows, macOS and Linux X11 live frame
contract. Use dcc-cua mcp-server for agent integrations. Keep task-jsonl for
terminal workers and deterministic benchmarks.
For this runtime, enable the `dccCuaTaskAuthorization` MCP server shipped in
[`.mcp.json`](.mcp.json). Verify the CLI and that the runtime executable is
resolvable, then confirm the MCP server is registered in your agent client:

```bash
dccmcp --version
dcc-cua --version
```

Run this check from the directory that contains `.mcp.json` — either the root
of a repository checkout or the root of an extracted release archive. PowerShell
reports a missing file if you run it from anywhere else:

```powershell
# Windows PowerShell: show the configured MCP server command
(Get-Content .mcp.json -Raw | ConvertFrom-Json).mcpServers.dccCuaTaskAuthorization.command
```

`dcc-cua manifest` describes runtime capabilities, but it does **not** prove
that an agent client registered the MCP server; confirm registration in the
agent's MCP server list.

Keep an official CLI build current with `dccmcp update check` and
`dccmcp update`. The runtime's own update flow uses `dcc-cua update --check`
and `dcc-cua update --apply`. No separate driver executable is installed.
`dcc-cua` is a Rust runtime and does not bind a DCC host's Python version; as
a consumer of Python 3.7 embedded DCC hosts, compatibility is retained through
2026-12-31.

## Low-latency control

[Local decisions and live visual waits](docs/design/low-latency-decisions.md)
shows how to verify several controls in one fresh observation, check a
paired browser group by exact URL and wait for a visual change without
sending unchanged frames.

## Real modeling demos

Three backpack workflows captured from scoped application windows. The GIFs loop
and the MP4s are playable from a local checkout. Each file is a continuous
viewport excerpt at original speed (1×).

| Blender | Maya | 3ds Max |
| --- | --- | --- |
| ![Three backpacks take shape together in one Blender scene](docs/showcase/blender-modeling.gif) | ![Three backpack meshes grow through native edits in Maya](docs/showcase/maya-modeling.gif) | ![3ds Max builds one backpack after another](docs/showcase/3ds-max-modeling.gif) |
| Shared scene with three logical input lanes · [MP4 (4.2 s)](docs/showcase/blender-modeling.mp4) | Native mesh construction from an empty scene · [MP4 (16.2 s)](docs/showcase/maya-modeling.mp4) | Serial construction, one backpack at a time · [MP4 (14.7 s)](docs/showcase/3ds-max-modeling.mp4) |

Blender and the serial Max recording build Alpine, Transit and Expedition with
230 parts. Each Max button press runs eight native feature builders for one bag.
Maya constructs Aegis, Kestrel and Nomad from 41 meshes and shows their edges
during modeling. The colored lane markers belong to the scene tools. Desktop
input uses one shared OS keyboard and mouse stream.

The installed Blender recipe builds the 230-part design. Maya and Max batch
use the same 41-part design for comparison.
[Run the batch recipes](plugins/dcc-cua-computer-use/skills/dcc-backpack-modeling/references/rebuild.md) · [Recording intervals and provenance](docs/showcase/README.md#modeling-recordings).

### Pure Computer-Use Architecture Demo (Antigravity + Gemini Neon Extra High + DCC-CUA + StageCut)

Recorded inside **Google Antigravity** with **Gemini Neon (Extra High)** driving **Blender 5.1.1** purely through `dcc-cua` native WGC capture and guarded keyboard/pointer input (zero `bpy` / zero `dcc-mcp-blender` plugin calls), then framed and rendered with **[StageCut](https://github.com/dcc-mcp/stagecut)** (`dusk` Studio Backdrop, camera pan/zoom, restrained spotlights, adaptive captions):

| Pure Computer-Use Modeling & 360° Verification | Multi-Angle Architecture Comparison |
| --- | --- |
| ![Pure Computer-Use Blender 5.1.1 architectural modeling recorded with Antigravity, Gemini Neon Extra High, DCC-CUA and StageCut](docs/showcase/blender-architecture-pure-cua.gif) | ![360-degree viewport comparison against architectural reference](docs/showcase/blender-architecture-pure-cua-360.webp) |
| **126 beveled curved Edit-Mode meshes** (`157,330` verts / `311,964` tris, `0` errors) · [Full StageCut MP4 (43 s)](docs/showcase/blender-architecture-pure-cua.mp4) | Pure GUI modeling + 360° orbit + wireframe topology review · [Benchmarks & CI Report](benchmarks/results/README.md) · [Provenance](docs/showcase/README.md#pure-computer-use-architectural-modeling-in-blender-antigravity--gemini-neon-extra-high--dcc-cua--stagecut) |

## Voxy Swarm Cursors & Custom Skins

`dcc-cua` ships with **Voxy** (the DCC-MCP 2.5D Subdivision Default Cube companion)
as the default visual cursor across native DCC windows (Maya, Blender, 3ds Max, Houdini)
and the Chrome MV3 browser extension (`browser-extension/chrome/swarm-overlay.ts`).

### Key capabilities

- **100% original & declarative choreography (`motion`)**: choose from 5 idle
  loops (`orbital_hover`, `figure8_float`, `bouncy_hop`, `gentle_bob`, `still`),
  5 celebration styles (`confetti_hop`, `ring_burst`, `halo_spin`, `sparkle_rise`,
  `none`), plus tunable `hover_amp`, `hop_height`, `gaze_strength`, `spring_omega`,
  `blink_interval_secs`, and `pulse_pop_scale` — all in JSON with zero recompilation.
- **Declarative effects & per-impression bindings (`effects`)**: swap `click_burst`
  (`voxels`, `rings`, `sparks`, `stars`, `none`), `celebrate_colors`, `done_badge`
  (`check_orb`, `star_orb`, `halo_ring`, `none`), `aura_style`, `pill_bg`/`pill_text`,
  and `impression_overrides` (map any impression or DCC modifier like `sculpt`,
  `smooth`, `sim`, `render`, or `click` to a custom color, badge, and size scale).
- **Bring-Your-Own-Agent PNG Sprites (`body_shape: "custom_sprite"`)**: drop in
  your own transparent PNG mascot or studio logo (one file or per-mood `idle` /
  `work` / `look` / `happy` / `warn`) and automatically inherit spring physics,
  hover/hop, squash-and-stretch, horizontal `flip_with_gaze`, click bursts,
  celebrations, and multi-agent `parent_id` split sizing across both native DCC
  viewports and Chrome Shadow DOM.
- **Native OpenAI Codex Desktop Pet Interop (`body_shape: "sprite_atlas"` & `codex:<id>`)**:
  reuse ANY community **Codex Pet** (`~/.codex/pets/<id>/pet.json` + `spritesheet.webp`/`.png`,
  both v1 `8×9` and v2 `8×11` with 16-angle `look-directions`) directly with
  `--skin codex:<id>` or convert & upgrade it into a portable `dcc-cua.skin.v1`
  pack via `skills/cua-skin-authoring/scripts/import_codex_pet.py` — sized to nimble
  CUA mouse-cursor proportions (`scale: 0.98`, `mother_radius: 20`, `sub_agent_radius: 15`)
  and dynamically mapped across all **9 v1 + 2 v2 Codex animation states**:
  - `Row 0 idle` (resting/ready), `Row 1 move_right` & `Row 2 move_left` (brisk horizontal/diagonal travel),
    `Row 3 wave` (automatic greeting on spawn, handoff, or `shy`/`wave` verb),
    `Row 4 happy` (`happy`/`done`), `Row 5 warn` (`warn`/retry),
    `Row 6 wait` (`wait` impression or thinking/pause verbs),
    `Row 7 work` (active DCC/Browser tool impressions),
    `Row 8 review` (`look`/`extract`/`review` inspection),
    and `Rows 9–10` (Codex v2 16-angle clockwise `look_at` tracking).
- **Rich multi-layer state particles & VFX**: brisk cursor motion emits tapering
  velocity wake motes; `work` renders a rotating luminous energy comet; `wait`
  displays a smooth 6-dot comet spinner; `review` shows a directional focus reticle
  locked onto `look_at`; `wave` pops welcoming corner sparkles; `warn` pulses dual
  amber radar halos; `happy` launches ballistic-arc confetti voxels + 4-point stars
  + expanding joy rings; and DCC signal impressions (`sculpt`, `smooth`, `bevel`,
  `light`, `sim`, `render`, `mirror`, `array`) add live domain-specific micro-particles.
- **1K / 2K / 4K resolution-adaptive scaling & independent typography control**:
  automatically scales companion size and label typography across 720p, 1080p (1K),
  1440p (2K), and 2160p (4K) displays without double-scaling OS DPI (`logical_h / reference_height`),
  with independent `cursor_scale` (`0.5..2.5`) and `font_scale` (`0.6..2.2`)
  overrides across native Windows overlays and Chrome MV3 Shadow DOM.
- **Skin-colored breathing window border (`--dock frame`, default)**: replaces the
  top-right status pill during normal agent operation with a softly breathing
  4-edge target window glow dynamically colored by the active companion's
  `palette.primary` ↔ `palette.secondary` (use `--dock hud` or `--dock feed`
  only when an explicit telemetry bar/dock is needed, or `--dock off` for cursors
  only).
- **2.5D eye & head-turn gaze tracking (`look_at`)**: pass `"look_at": [x, y]` so
  companions visibly turn toward a reference image, Maya NURBS slider, Houdini
  SOP node, or browser search bar.
- **Dynamic multi-size swarm hierarchy (`parent_id` + `radius`)**: split sub-agents
  out of a lead Mother companion (`radius: 28..34`) into specialists (`18..22`) and
  micro-scouts (`12..15`) with smooth spring-interpolated size transitions.

### Unified Configuration (`$DCC_CUA_HOME/config.json`) & Skin Search Paths

`dcc-cua` follows an industry-standard **5-tier layered inheritance hierarchy**
(highest priority first, schema: [`docs/schemas/cua-config-v1.schema.json`](docs/schemas/cua-config-v1.schema.json)):

1. **CLI flags**: `--skin`, `--config`, `--skin-dir`, `--codex-pet-dir`, `--cursor-scale`, `--font-scale`, `--dock`, `--cursor-style`, `--adaptive-resolution` / `--no-adaptive-resolution`, `--reference-height`
2. **Environment variables**: `DCC_CUA_HOME` (default `~/.dcc-cua`), `DCC_CUA_CONFIG`, `DCC_CUA_SKIN_JSON`, `DCC_CUA_SKIN_PATH`, `DCC_CUA_SKIN`, `DCC_CUA_SKIN_PATHS` (`;` / `:` separated), `DCC_CUA_CODEX_PETS_DIR`, `DCC_CUA_CURSOR_SCALE`, `DCC_CUA_FONT_SCALE`, `DCC_CUA_ADAPTIVE_RESOLUTION`, `DCC_CUA_REFERENCE_HEIGHT`, `DCC_CUA_DOCK`, `DCC_CUA_CURSOR_STYLE`
3. **Workspace config**: `.dcc-mcp/cua-config.json` (and drop-in `.dcc-mcp/cua-skin.json`)
4. **User Home config**: `$DCC_CUA_HOME/config.json` (default `~/.dcc-cua/config.json`, plus skins under `$DCC_CUA_HOME/skins/` & pets under `$DCC_CUA_HOME/pets/`)
5. **Built-in defaults**: `voxy`, `dock: "frame"`, `cursor_scale: 1.0`, `font_scale: 1.0`, `adaptive_resolution: true` (`reference_height: 1080`)

Start or verify the companion overlay daemon directly from the CLI:

```powershell
# Start dcc-buddy-daemon with the default voxy skin (requires dcc-buddy v0.2.2+)
dcc-buddy daemon --skin voxy

# Or start a fresh daemon with a Codex Pet / custom skin pack (stop any existing daemon first)
dcc-buddy daemon --skin codex:boba

# Inspect live daemon health, active sessions, and Protocol v2 snapshot
dcc-buddy status --json
```

### Bundled animated & custom-agent skin packs (hosted in `dcc-buddy`)

Built-in animated skin packs (`voxy`, `mint`, `ember`, `violet`, `blueprint`,
`orb`, `prism`, `hexie`, `nody`, and the starter `custom-agent-sprite` PNG
mascot) are bundled with [`agent-buddy`](https://github.com/dcc-mcp/agent-buddy):

| Preset alias | Shape / Style |
| --- | --- |
| `voxy` *(default)* | `voxy_subd` — Cyan 2.5D SubD cube, square voxel eyes, `orbital_hover` + `confetti_hop` |
| `mint` | `voxy_subd` — Emerald-mint studio palette, 3 orbiting voxels |
| `ember` | `voxy_subd` — Warm sunset-amber glow, `bouncy_hop` + `sparks` + `sparkle_rise` |
| `violet` | `voxy_subd` — Neon dark-studio violet + cyan visor, `halo_spin` + `stars` |
| `blueprint` | `voxy_subd` — Low-SubD CAD / Maya wireframe cube, `corners` aura + `ring_burst` |
| `orb` | `orb_bot` — Luminous floating AI orb, `figure8_float` + `ring_burst` + `halo_ring` |
| `prism` | `diamond_prism` — Faceted FX crystal, `gentle_bob` + `sparkle_rise` + `star_orb` |
| `hexie` | `hexie_protocol` — MCP protocol hexagon + tethered vertex node |
| `nody` | `nody_bezier` — Bezier pointer-drop + twin tangent handles |
| *(file path)* | `custom_sprite` — Starter Bring-Your-Own-Agent PNG mascot (`Kitsune Bot`) |

### Replace with your own agent, animations, and effects in 30 seconds

1. **One-command scaffold from any transparent PNG mascot** (auto-embeds base64 & validates):
   ```powershell
   python skills/cua-skin-authoring/scripts/init_skin.py `
     --id "studio.my-agent" --name "My Studio Bot" `
     --from-image path/to/my-agent.png `
     --idle bouncy_hop --celebrate sparkle_rise --burst stars --done-badge star_orb `
     --output .dcc-mcp/cua-skin.json
   ```
   *(Or scaffold a parametric template with `--template voxy|orb|prism|hexie|nody`,
   and edit `motion` / `effects` / `impression_overrides` following
   [`docs/schemas/swarm-skin-v1.schema.json`](docs/schemas/swarm-skin-v1.schema.json)
   and [`skills/cua-skin-authoring/SKILL.md`](skills/cua-skin-authoring/SKILL.md).)*
2. **Validate before loading**:
   ```powershell
   python skills/cua-skin-authoring/scripts/validate_skin.py .dcc-mcp/cua-skin.json
   ```
3. **Inject or hot-swap via any of the 4 supported paths** (highest priority first):
   - **CLI flag**: `dcc-buddy daemon --skin path/to/my-agent.skin.json` (or `--skin orb`)
   - **Protocol v2 event stream**: `dcc-buddy emit --session lead --role lead --status busy --detail "Working"` (or write JSONL to `dcc-buddy daemon --stdio` / pipe `\\.\pipe\dcc-buddy-v1`)
   - **Environment variables**: `DCC_CUA_SKIN` (preset alias or path), `DCC_CUA_SKIN_PATH`, or inline `DCC_CUA_SKIN_JSON`
   - **Project / user settings file**: drop your validated JSON at `.dcc-mcp/cua-skin.json` (workspace) or `~/.dcc-mcp/cua-skin.json` (global default)
4. **Browser extension setup & skin sync**: run
   `python scripts/setup-browser-extension.py --mode isolated-launch --skin path/to/my-agent.skin.json`
   to launch a clean isolated Chrome profile with the MV3 extension and your custom agent skin pre-loaded (omitting `--skin` delegates skin selection to `dcc-buddy`).

## Runtime and integration

The project began inside `dcc-mcp-core`, where it reproduced the Computer Use
workflow used by Codex. CUA SDK's cross-platform support made that boundary
useful beyond one host, so it was extracted and extended as `dcc-cua` for any
agent or application to embed.

`dcc-mcp-core` remains one consumer, not a runtime dependency. The Host protocol
is product-neutral; `application_label` is only a bounded human-readable
safety-banner label. Its public protocol is owned by this repository and
provides:

- exact PID/window/title scope; agent requests cannot widen the target;
- a fresh observation ID is required for every mutation;
- bounded text, key, drag, and coordinate input;
- fail-closed rejection when target application identity is missing or unreadable,
  plus a shared defense-in-depth policy for known terminal, command-interpreter,
  authentication, password, and security application identities;
- explicit stop/resume lifecycle and structured errors;
- a visible, vector-rendered CUA mouse-pointer cursor on Windows, Linux, and
  the packaged macOS Host,
  plus a Host-owned, localized `<agent> is controlling <app>` safety banner
  with a session-specific hue and softly breathing target-window frame on
  Windows. Windows and Linux reuse CUA's native per-session cursor and badge;
  macOS re-enters the same `dcc-cua` executable
  as a private SDK worker so AppKit remains on that worker's main thread.
  Headless macOS sessions still return CUA's structured readiness refusal. All
  supported indicators are click-through. Capture exclusion is backend-specific:
  exact-window capture backends exclude their indicator surfaces, while the
  Windows verified-visible desktop `BitBlt` fallback can include the safety
  banner or frame. Indicators are safety UI, not target content, and must not
  be used as action evidence.
  Windows physical Escape and the cross-platform `interrupt_all` Host request
  advance the same Host-process stop generation for every active connection.
  The Windows Escape boundary uses a non-exclusive low-level hook only while a
  control banner is active, so another application's global hotkey cannot
  silently disable the stop control; the key is consumed instead of also being
  delivered to the controlled application. A blocking message pump refreshes
  the hook every second and fails active banners closed if refresh stops.
  Agent-injected Escape is not an
  operator stop signal: it passes through to the granted target window and
  does not advance the shared stop generation.

Windows mixed-DPI acceptance can be collected without activating or inputting
into the target with `python -B scripts/indicator-acceptance-probe.py
--target-pid <pid> --target-hwnd <hwnd>`. The probe emits JSONL and fails closed
unless the exact 45-DIP frame, 20-band fade, motion policy, monitor migration,
window styles, and target-scoped z-order contract are all observed.

The repository is a Cargo workspace with thirteen product responsibilities plus
the Hakari dependency-unification support crate:

- `dcc-cua-core`: scoped Computer Use domain, safety policy, execution fences
  (`execution_frame`, `macos_frame`, capture-exclusion / input-suppression
  guards, Host-process stop generation and Windows physical Escape boundary),
  and CUA execution boundary;
- `dcc-cua-e2e`: opt-in controlled GUI tests against the upstream CUA
  Electron fixture and the public Host IPC contract;
- `dcc-cua-browser`: exact-window browser binding, tab snapshots, typed
  browser actions, and bounded file transfer;
- `dcc-cua-client`: reusable Core-side Host IPC client with request
  correlation and binary image attachments;
- `dcc-cua-host`: long-lived versioned IPC, request routing, and non-blocking
  `dcc-buddy-client` telemetry / `YieldOverlay` integration (`< 2 ns` no-op
  when `dcc-buddy-daemon` is absent);
- `dcc-cua-platform-windows`: the single Windows execution adapter for exact
  PID/HWND UI Automation fallback, input injection, foreground fencing, and
  upstream Windows platform integration;
- `dcc-cua-protocol`: shared Host wire limits and per-user local endpoint
  identity used by both the Host and reusable Client;
- `dcc-cua-shm`: cross-platform shared-memory image handoff;
- `dcc-cua-semantic-profiles`: validated application selectors, surfaces,
  targets, route hints, and fallback edges;
- `dcc-cua-profiles`: reusable package-store, inheritance, matching, and
  identity-fenced context services for CLI and embedded consumers;
- `dcc-cua-showcase`: bounded frame-channel recording, OpenH264 encoding,
  segmented MP4 publication, and terminal recording evidence;
- `dcc-cua-cli`: the thin CLI process that composes the workspace crates.

Inside `dcc-cua-core`, source files follow domain responsibility rather
than numeric partitions: `contracts.rs` owns public requests/results and shared
limits, `runtime.rs` owns driver/session orchestration, `window_target.rs` owns
exact native-window identity, `observation.rs` owns observation construction,
and `policy.rs` owns trust-boundary validation, action translation, and SDK
error/result normalization.

Application-specific adapters stay above this workspace. Browser control uses
CUA's typed CDP routes first, then a browser semantic/DOM adapter, exact-window
OS accessibility, and finally explicitly approved exact-window pixels. It does
not enter UIA before proving an available CDP route. Unreal/Fab flows belong in
the Unreal or browser adapter and should combine typed Unreal APIs with scoped
CUA. If the in-editor Fab download route is unavailable, the UE profile points
to the Fab profile's Epic Games Launcher fallback. Fab account and purchase
boundaries remain explicit; security and human-verification clicks additionally
require a trusted-confirmation task grant.

### Independent semantic profiles

The `dcc-cua-semantic-profiles` crate owns the declarative profile model and
built-in profiles. The `dcc-cua-profiles` crate owns the reusable package store,
store-aware inheritance, deterministic matching, and identity-fenced context
selection. It exposes the same typed services used by the CLI, so an embedded
application does not need to spawn a process or parse CLI output. The built-ins
are the official defaults; installed user or studio packages can override them
through an explicitly refreshed `ProfileStore` snapshot.

Profiles are declarative routing and vocabulary contracts. They do not launch
an application, switch control routes, perform a fallback, or prove application
state. Core and Host still own exact-window scope, fresh observations, grants,
actions, and post-action verification.

Portable profile packages use `profile-package.json` schema 2. The manifest
declares typed `artifacts` rather than an untyped file list, requires exactly
one `semantic_profile`, and declares the minimum compatible CLI through
`requires.dcc_cua`. Skills, documentation, fixtures, context documents, and
companion source are optional artifact types. A package is installed only after
every declared artifact, version requirement, identity, path, and size limit is
validated. Install, replace, and dependency-aware uninstall are staged and
rolled back if the resulting store is not valid. Cross-profile fallback and
inheritance edges must resolve entirely within the ready snapshot.

Application startup knowledge uses generic identity-fenced documents, so the
same contract can represent an Excel workbook/template, PowerPoint deck/theme,
DCC plugin ABI, game data snapshot, or policy revision:

```powershell
dcc-cua profile context --id excel `
  --identity document=sha256:... --identity template=quarterly-v3 `
  --selector workflow=financial-review
```

Identity and selector values are exact and case-sensitive. Every matching
document is returned; duplicate document IDs or an index/document fence
disagreement fail closed. The JSON schemas live under `docs/schemas/`.

| Field | Agent meaning |
| --- | --- |
| `profile_version` | SemVer of the Profile data. In a package it must equal `profile-package.json.version`. |
| `application` | Stable host family plus optional exact host-version tokens. `maya-2024` therefore cannot match a Maya 2025 title. |
| `extends` | Optional single parent ID plus SemVer requirement. Runtime resolves and flattens inheritance before the Agent uses the Profile. It never inherits authorization or window scope. |
| `selectors` | Candidate application/window or URL identities. Selector objects are OR alternatives. Inside one object, the application constraint is ANDed with one match from the combined generic/localized title aliases. URL-only selectors never match native windows. |
| `surfaces[]` | A stable task area such as `outliner`, `dialog`, or `launcher_download`. Its `route` selects the owning executor. |
| `targets[]` | Stable intent vocabulary. `names`, BCP-47 keyed `localized_names`, and `automation_ids` narrow live matches; `supported_actions` is an allow-list. Optional `key_bindings` maps a supported semantic action to 1-4 verified keys. |
| `fallback` | A reference to another `profile_id` and `surface_id`. The agent must re-discover, bind, observe, and verify that route; no transition is automatic. |
| `settings` | Profile-wide route preference, optional `default_locale` for untagged aliases, dialog style, and destructive-confirmation policy. Surface routes take precedence for a concrete task. |

Route ownership is explicit:

| Route | Owning path |
| --- | --- |
| `accessibility` | The profile CLI can inspect and act when exactly one fresh live element matches. |
| `unreal_typed_api` | The Unreal adapter/Skill executes the typed operation and returns authoritative state. |
| `browser_dom` | The exact-bound browser adapter executes DOM work. Do not substitute the in-app Browser skill. |
| `os_native_dialog` | The platform-native dialog path binds and controls the exact dialog window. |
| `visual_fallback` | `dcc-cua` uses a fresh exact-window visual observation; desktop scope remains explicit and separate. A declared `key_bindings` action may execute after that same observation fence. |

Multilingual aliases are additive and locale-agnostic at runtime. Every alias is
eligible to match, so an agent does not need to guess the current UI locale
before discovery. Locale tags make coverage inspectable through
`dcc-cua profiles` and maintainable by profile authors. Matching trims and
collapses whitespace and applies Unicode lowercase conversion. Keep profile,
surface, target, role, action, and automation IDs stable; localize only visible
window-title fragments and element names. `default_locale` identifies untagged
aliases when known. Existing profiles that only use `window_title_contains` and
`names` remain valid.

Use this profile-aware agent loop:

1. Run `dcc-cua profiles`, inspect its `supported_locales`, and print the
   candidate with `dcc-cua profile --id ID`. When the application/window is
   already known, use `dcc-cua profile match --app APP --title TITLE`; a unique
   version-specific match wins over the family Profile, while equally specific
   candidates are reported as ambiguous instead of being guessed.
2. Discover the real PID/window with `dcc-cua list --on-screen`, then bind that
   exact identity. Confirm that its application/title or URL matches a selector.
3. Choose the task surface and query the stable target ID. Use localized names
   only to match live UI. Reject actions absent from `supported_actions`.
4. Dispatch through the surface route above. `profile --action` is supported
   only for `accessibility`; other routes are intentionally declarations for
   their owning adapter.
5. If a target has `fallback`, switch to the referenced profile/surface and
   repeat discovery, exact binding, and observation. For example,
   `ue/fab/download` falls back to `fab/launcher_download` when the in-editor
   path is unavailable.
6. Take a fresh observation after every mutation and verify the requested state
   independently. Input delivery alone is not success.

Inspect the extension catalog without starting a DCC process:

```powershell
dcc-cua profiles
dcc-cua profile --id maya
dcc-cua profile --id maya-2024
dcc-cua profile match --app maya.exe --title "Autodesk Maya 2024: scene.ma"
dcc-cua profile --profile-file C:\profiles\maya-studio.json
```

`dcc-cua profiles` lists only usable built-in and installed profiles by default.
Use `dcc-cua profiles --state invalid` to inspect rejected installed packages,
including their path, validation reason, and remediation hint. Use `--state all`
only when both usable and rejected entries are needed in one diagnostic view.

After discovery, inspect or execute one accessibility target using the exact
identity returned by `list`:

```powershell
dcc-cua list --app maya.exe --on-screen
dcc-cua profile --id maya --pid $pid --window-id $hwnd --surface home --query new_scene
dcc-cua profile --id maya --pid $pid --window-id $hwnd --surface home --query new_scene --action click --activate
```

Maya's profile explicitly sets `dialog_style` to `os_native` and routes its
file dialog surface through `os_native_dialog`, so an adapter can request the
operating system's native dialog semantics instead of treating it as an
application-rendered panel.

The repository also ships standalone Agent Skills under `skills/`:

- [`cua-cli`](skills/cua-cli/SKILL.md): the default general dcc-cua route with automatic decision programs for complex DCC, browser, form, and background-control workflows, isolated parallel execution, shared-native-focus serialization, verification, and resumable checkpoints.
- [`dcc-model-quality`](skills/dcc-model-quality/SKILL.md): cross-DCC topology, normals, UV, material, lighting, and save/reopen acceptance with a portable OBJ audit.
- `cua-profile-authoring`: official and user-authored semantic profile guidance.

They are included in release archives so another agent can install a standalone
Skill without coupling to the Rust workspace. `cua-cli` uses the released
`dcc-cua` CLI; `dcc-model-quality` adds DCC-native evidence and a portable audit.

Multiple agents may keep independent exact PID/HWND sessions open for different
applications. For complex work, `cua-cli` automatically selects a bounded
decision program and can assign isolated browser DOM, form, UIA, or background
work to parallel workers. Workers that share native focus, an active tab, a
modal chain, a selection, or application-global transaction state are
serialized. Raw actions that consume the single OS keyboard/mouse stream use one
fair Host-wide FIFO and hold it through the post-action wait and capture. Run one
Host process per interactive OS seat so the shared Escape broadcast and
raw-input ordering have one owner.
Related steps keep the existing DCC process and document. The task reports
whether it attached to an existing PID/HWND or received a runtime-created
instance, and uses that exact binding for observations, retries and resume. A
retry does not launch another GUI; launching a new target is a separate decision
boundary within the requested task scope.
Public `session_id` values are connection-scoped: Host mints a private CUA
runtime identity for every opened window or desktop session and rewrites it at
the IPC boundary. Two agents may therefore both use `session-1` without sharing
cursor, browser refs, recording ownership, capture scope, or cleanup state.

Game automation is supported as an exact-window black-box test surface for
menus, launch flows, HUD interaction, input replay, screenshots, and visual
regression. For authoritative 3D state, performance, physics, or gameplay
assertions, combine CUA input/vision with engine-native telemetry and test APIs
such as Unreal Automation or Gauntlet; protected anti-cheat environments and
exclusive full-screen capture are outside this Host's contract.

This project wraps the CUA SDK for agent-friendly, bounded operations. The
`dcc-cua` CLI owns its Host and update lifecycle and uses the SDK in-process;
users do not install or run a separate `cua-driver` executable or daemon. Use
this CLI/Host for its safety envelope, exact-window capability, fresh
observations, grants, friendly actions, and software-specific adapters.

## Development gates

Every Rust file is limited to 2000 lines. Unit tests live in a sibling
`src/tests.rs` module rather than production files, use `rstest`, and run with
`cargo-nextest`; the same layout gate runs before formatting in CI. A
Hakari-managed `dcc-cua-workspace-hack` unifies dependency features for the
four supported build targets while leaving target and host graphs separate for
the upstream MSVC Spectre dependency. Install both tools once:

```powershell
vx cargo install cargo-nextest cargo-hakari --locked
```

```powershell
vx cargo hakari generate --diff
vx cargo hakari manage-deps --dry-run
pwsh -NoProfile -File scripts/check-rust-layout.ps1
vx cargo fmt --all -- --check
vx cargo nextest run --workspace --all-targets --locked
vx cargo test --workspace --doc --locked
```

Use Cua-Bench only as an external development harness for deterministic tasks
with reset and outcome evaluators. Drive those tasks through the same
`host-jsonl` contract used in production, and report success, action count,
visual/semantic/post-action observation count, image pixels/encoded bytes,
errors, elapsed time, and wire bytes. Keep transport
microbenchmarks in Rust and do not add Cua-Bench, its Python environment, or VM
providers to the shipped runtime. A live game session without a reset/oracle is
showcase evidence, not a repeatable benchmark.

Pass `--metrics-output artifacts/cua-bench/dcc-cua-metrics.json` to the
development `host-jsonl` bridge. The bridge atomically refreshes the report
after every response, so a long-running task can be inspected before EOF.
`run_status` is `running`, `succeeded`, or `failed`; `transport_success` is null
until the bridge finishes. The v3 report separates attempted/succeeded/rejected
actions, visual/semantic/post-action observations, image pixels/encoded bytes,
live-observation start/clean-stop lifecycle, errors, elapsed time, and JSON payload bytes.
`action_kinds` and `error_codes` make repeated pointer motion and platform
refusals visible without reparsing the full JSONL trajectory. Cua-Bench remains
responsible for reset and outcome evaluation.

On Windows, `vx.toml` selects MSVC 14.44 with Spectre-mitigated libraries and
injects its Windows SDK environment into Cargo. Release archives contain the
`dcc-cua` executable, platform companions, the C ABI SDK, assets, bundled
Skills, plugins, and project and upstream license notices.
Each target also publishes a stable
`dcc-cua-install-manifest-<target>.json` containing the exact HTTPS archive URL
and SHA-256 digest for package managers such as `dcc-mcp-cli`. The built-in
updater requires the exact `<archive>.sha256` sidecar and verifies it before
extracting any bundle files.

## CLI

For a new Linux application that needs pointer input, use the
[private X11 and StageCut workflow](docs/private-x11-workflow.md) to keep
the user's desktop free. Windows users can retain
[background control delivery](docs/background-and-headless-automation.md).

```powershell
cargo run -p dcc-cua-cli -- list --app chrome.exe --title "New Tab" --on-screen
cargo run -p dcc-cua-cli -- wait-window --app UE5Editor.exe --title "PCG Fab" --on-screen
cargo run -p dcc-cua-cli -- apps
cargo run -p dcc-cua-cli -- tools
cargo run -p dcc-cua-cli -- call --tool check_permissions --json '{}'
cargo run -p dcc-cua-cli -- call --tool set_config --json-file payload.json
cargo run -p dcc-cua-cli -- manifest
cargo run -p dcc-cua-cli -- desktop-snapshot --output desktop.png
cargo run -p dcc-cua-cli -- screen-size
cargo run -p dcc-cua-cli -- cursor-position
cargo run -p dcc-cua-cli -- desktop-act --action-json '{"action":"click","x":100,"y":100}'
cargo run -p dcc-cua-cli -- act --pid 4242 --window-id 123456 --action-json '{"action":"click","x":100,"y":100}' --observation-width 1568 --observation-height 931 --output after.png
cargo run -p dcc-cua-cli -- launch --name Calculator
cargo run -p dcc-cua-cli -- doctor
cargo run -p dcc-cua-cli -- doctor --spawn target/debug/dcc-cua
cargo run -p dcc-cua-cli -- snapshot --app chrome.exe --output screenshot.png
cargo run -p dcc-cua-cli -- snapshot --pid 4242 --window-id 123456 --pixels-only --output game.png
cargo run -p dcc-cua-cli -- accessibility --app chrome.exe
cargo run -p dcc-cua-cli -- window-state --app chrome.exe
cargo run -p dcc-cua-cli -- activate --app chrome.exe
cargo run -p dcc-cua-cli -- set-window-frame --pid 4242 --window-id 123456 --x 80 --y 80 --width 1280 --height 720
cargo run -p dcc-cua-cli -- invoke-menu --app maya.exe --menu File --menu "New Scene"
cargo run -p dcc-cua-cli -- click --app chrome.exe --x 100 --y 100 --observation-width 1568 --observation-height 931
cargo run -p dcc-cua-cli -- click --app chrome.exe --element-index 12
cargo run -p dcc-cua-cli -- toggle --app chrome.exe --element-index 14
cargo run -p dcc-cua-cli -- set-value --app chrome.exe --element-index 15 --value Published
cargo run -p dcc-cua-cli -- drag --app chrome.exe --from-x 100 --from-y 100 --to-x 300 --to-y 200 --observation-width 1568 --observation-height 931 --duration-ms 750 --steps 32
cargo run -p dcc-cua-cli -- type --app chrome.exe --text "hello" --focused
cargo run -p dcc-cua-cli -- hotkey --app chrome.exe --key CTRL --key L
cargo run -p dcc-cua-cli -- scroll --app UE5Editor.exe --scroll-x 4 --by page --x 600 --y 900 --observation-width 1568 --observation-height 931
cargo run -p dcc-cua-cli -- act --pid 4242 --window-id 123456 --action-json '{"action":"click","x":100,"y":100}' --observation-width 1568 --observation-height 931
cargo run -p dcc-cua-cli -- snapshot --pid 4242 --window-id 123456 --output after.png
cargo run -p dcc-cua-cli -- verify --pid 4242 --window-id 123456 --expect-json '[{"window":{"exists":true}}]'
cargo run -p dcc-cua-cli -- clipboard-write --pid 4242 --window-id 123456 --text "bounded text"
cargo run -p dcc-cua-cli -- clipboard-read --pid 4242 --window-id 123456 --include-text
cargo run -p dcc-cua-cli -- --version
cargo run -p dcc-cua-cli -- update --check
cargo run -p dcc-cua-cli -- update --apply
```

Normal CLI commands check for updates in the background. When a newer platform
bundle is available, the CLI prints the version and update command to stderr.
MCP clients can receive the same notice in their initialization instructions.
The check is cached for 24 hours and retries after an hour if GitHub is unreachable.
Set `DCC_CUA_NO_UPDATE_CHECK=1` to disable automatic checks and notices.

Use `dcc-cua update --check` to query releases immediately, `dcc-cua update` for
an interactive installation, or `dcc-cua update --apply` for a non-interactive
installation. The updater verifies the platform archive's SHA-256 before updating
the executable and its platform companions. A successful upgrade rotates
`.dcc-cua-previous.zip` in the install directory to the immediate previous
runtime and its platform companions, including the SDK if present. Reapplying a
release keeps the same recovery archive. Historical user backups remain separate. Releases that bundle the official
`dcc-cua` router Skill also
refresh existing copies in supported user and current-project Agent Skill
directories. Shared aliases keep pointing to the same installation. Extra local
files and newer router versions are preserved. Subsequent updates remove retired
Skill files whose checksums still match the updater's inventory. When adopting
an older Skill without an inventory, the updater preserves extra files.
Reapplying the current release
repairs the runtime and retries failed Skill refreshes. On Windows, close
affected clients before updating, then reconnect and start a new Agent session.

Release discovery for explicit updates uses the GitHub REST API first and falls
back to the public `releases/latest` redirect when the API is rate limited.
Set `GITHUB_TOKEN` or `GH_TOKEN` to raise the unauthenticated API quota.

`manifest` is the stable machine-readable discovery entry for Core and other
independent callers. It reports the current platform, Host protocol, frame
limits, snapshot transports, capabilities, endpoint, recommended stdio/JSONL
launch arguments, and that no separate driver executable is required.

One-shot CLI commands write their normal structured success or error envelope
to stdout. A command error preserves a non-zero exit code and emits exactly one
JSON envelope, so stdout pipelines, redirects, and command substitution can
parse failures directly. Stderr carries update notices and fixed process
diagnostics such as an internal panic or an unavailable stdout pipe. Public
error codes come only from
bounded local categories and the message is fixed; raw command/option text,
error strings, paths, arguments, tokens, and remote payloads are never copied
into the one-shot envelope. Long-lived `host-jsonl`, native
messaging, and MCP commands keep their protocol-specific stdout framing.

### Connection, task and observation lifetimes

A dispatcher can identify an agent to the visual companion on the first
`tools/call` for `start_task`. Set `params._meta.agent_context` to an object
such as `{"session_id":"maya-modeler","parent_session_id":"lead","role":"model","label":"Modeler"}`.
Allocate the session ID when dispatching the worker and reuse it for its MCP
and CUA calls. Concurrent siblings receive distinct IDs. Parent and label are
optional. The role defaults to `lead` and also accepts `model`, `rig`, `skin`,
`anim`, `param`, `lookdev`, and `code`.

MCP servers and direct CLI workers inherit dispatch defaults from
`DCC_MCP_AGENT_SESSION_ID`, `DCC_MCP_AGENT_PARENT_SESSION_ID`,
`DCC_MCP_AGENT_ROLE`, and `DCC_MCP_AGENT_LABEL`. Explicit metadata overrides
the optional defaults. The session ID must agree when supplied both ways.
Window feedback uses the native PID and HWND bound during session startup.
The Host keeps its task ID and capabilities independent of companion identity.
Shared actors require a v2 companion with connection-owned starts. Each CUA
attachment registers, reports activity, and detaches on one acknowledged IPC
stream so another attachment can keep the same actor active.

For an interactive DCC launch or reconnect, the official CUA skill calls
`prepare_workspace` after reporting the new task binding and before the
first editing action. Pass `{"task_id":"<task-id>"}` on that connection. It
selects the profile from the bound process image and title, uses the existing
grants, runs welcome recovery, and reports the verification observation.
A read-only task returns `not_interactive`. Discovery and ordinary desktop
tasks do not trigger workspace preparation.

On Windows, call `dismiss_welcome` on the same open task to recover a recognized
English startup screen or Simplified Chinese Maya Application Home. For Blender, Maya, or Houdini use an exact `pixels_only`
window grant with `get_window_state`, `snapshot`, and `execute_action`. Grant
only the non-secret `raw_input` actions the profile needs. Blender Quick Setup
uses a click on the observed Continue control; the ordinary Blender splash
uses `keypress` Escape. Maya Application Home uses its Go to Maya button.
Houdini Start Here requires its product-specific cards and a unique Close
label. In an Unreal semantic task, an introductory tutorial additionally
requires a unique, current Close this Message button and a semantic click grant.
For Simplified Chinese Maya, the exit must read `转到 Maya` and match the
App Home navigation labels `最近`, `快速入门`, `学习`, and `社区`. Generic close or confirmation text is never a dismissal target. Simplified Chinese Unreal project selection and
tutorial panels require operator handling; a translated close tooltip alone
does not identify a welcome screen. The Unreal project chooser requires
operator selection.

```json
{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"dismiss_welcome","arguments":{"task_id":"<task-id>","profile":"blender"}}}
```

If activation is needed, grant `change_window_state` and call it separately
with `operation: activate`. Recognition uses passive snapshots, local Windows
OCR, the installed application profile, and the process image for the exact
HWND. Each gesture uses its own observation ID and the normal foreground input
guard. The result includes the action IDs and verification observation.
`workspace_observed` needs no input. `dismissed` confirms the recognized
transition. An unrecognized or protected screen, missing affordance, or
unverified transition needs inspection. Repeating the call on the same task
preserves the fence around a previously attempted gesture. Only a verified
workspace or another recognized stage permits the flow to advance.

Keep one `dcc-cua mcp-server` stdio connection open for the entire automation
loop: `start_task` → `dcc_cua_task_call` (`snapshot`, then `execute_action`,
then another observation as needed) → `stop_task`. Use the returned `task_id`
only on that connection, and use observations/opaque references only in their
owning task session while still current. Task expiry, stop, disconnect or a new
connection does not permit replay. There is no cross-connection resume token;
after reconnecting, start a new authorized task and take a fresh observation.
`task_not_found` means the ID is unavailable on the current connection, not
proof that it exists on some other connection. `task_stopped` and `task_expired`
require a new task. `manifest.connection_lifetime` publishes this contract.

An exact native application-menu command uses the same persistent task. Include
`invoke_menu` in the window task's `allowed_methods`, then call
`dcc_cua_task_call` with `method: "invoke_menu"` and
`params: {"request":{"path":["File","Open"]}}`. The route stays
bound to the attested PID/HWND and participates in the same foreground input
lease.

Separate CLI invocations create separate runtime sessions, even with the same
`--session` label, PID and window ID. A `snapshot` result is useful to inspect,
but its opaque `element_token`, observation ID, browser ref or window-state
token cannot authorize a later CLI invocation. Current one-shot `act` already
captures a fresh observation internally, performs the action and returns a
post-observation. An `element_index` is resolved against that new tree, so it
can identify a different element if the UI changed; it is not a portable ref.
Coordinates are similarly mapped against the new capture. Use the persistent
MCP task loop when actions must consume the exact observations you inspected.
On `stale_observation`, reobserve in the same live task and reassess the action;
do not blindly replay input or widen the target.

A resident Host is a process, not a shared task/session. Each `host-call`
invocation opens and closes its own Host connection. `host-ensure` establishes
Host availability only; it neither authorizes input nor creates a session or
transfers grants. `host-jsonl`, `host-batch` and `LogicalTaskSession` keep one
connection for their own lifetime, but still require the correct Host schema
and any applicable trusted authorization. Closing it destroys its session state.

`dcc-cua tools` lists **driver tools**, not Host IPC methods. In particular:

- `start_session` is a driver tool, not a valid `host-call --method`.
- Host IPC uses `open_session` with `session_id` and a `TaskGrant`; subsequent
  `get_window_state` calls require `session_id`, `task_grant_id` and the returned
  `window_capability` on that same connection, rather than `pid`, `window_id`
  and a `session` label. Supplying an ID does not create or authorize a session.
- Agent clients should normally use `mcp-server` and `start_task`, then
  `dcc_cua_task_call` with `method="get_window_state"` and `params={}`. The
  bridge injects its private session/grant/capability. Do not copy those private
  credentials between connections or use another connection's task ID.

One-shot Host failures retain only allowlisted error codes and fixed guidance.
`invalid_request` indicates a method/schema or request-validation problem;
`session_not_found` indicates no session on this connection;
`task_authorization_required` indicates a missing trusted authorization.
Starting another resident Host cannot repair these lifetime or authority errors.

`list`, `apps`, `tools`, `desktop-snapshot`, `screen-size`, `cursor-position`, and
`doctor` are read-only. `snapshot` and `act` require one exact
target; if an application has multiple windows, pass `--pid` and
`--window-id` instead of relying on an app name.

On Windows, for a live custom-rendered window whose accessibility provider is missing or
unresponsive, use `snapshot --pid PID --window-id HWND --pixels-only`. This
explicit mode does not start accessibility. It inventories the native window,
captures only that PID/HWND, and recaptures identity, bounds, DPI, visibility,
occlusion, and capture generation before publishing. Partial overlap uses a
redacted exact-window crop with opaque-black rectangles for proven occluders.
The provenance exposes the proof failure and redacted rectangles. Coordinate
input requires an unobscured point. Partial occlusion may yield exact-HWND WGC
content without redacted rectangles, or a redacted desktop crop; semantic background actions remain
available when their provider supports them. It never returns or crops a
whole-desktop screenshot. A normal snapshot that reaches a typed bounded
accessibility timeout may use the same exact-window capture route, with
provenance labeled `accessibility_timeout_degraded`; explicit mode is labeled
`pixels_only`.
The manifest omits `runtime.exact_window_pixels` and the corresponding Host
capability on macOS and Linux, where this route returns `BackendUnavailable`.
An absent provider is labeled `accessibility_unavailable_degraded` rather than
being misreported as a timeout.

The standalone `accessibility` command distinguishes a custom-rendered window
that has no usable semantic provider from a provider or worker failure. It
returns `no_accessibility_provider`, marks the condition non-retryable for that
window class, and points callers to `snapshot --pixels-only` plus OCR or another
perception layer. `backend_unavailable` continues to mean that a provider or
backend failed and must not be treated as proof that the window class is
permanently inaccessible.

For a packaged Unity player, use the repository's
[`examples/profiles/unity-runtime`](examples/profiles/unity-runtime) package as
the supported starting point. An unmodified build stays on the exact-window
pixel, zoom, and `live_observation` path. A developer-owned or test build may
explicitly embed the package's disabled-by-default read-only companion to expose
active uGUI/UI Toolkit labels and render-pixel rectangles through
`profile-state`. The executable selector must be customized for the product,
and companion state is accepted only when its process ID and window ID equal
the current DCC-CUA binding. The companion has no action endpoint; all input,
authorization, and post-action verification remain in the exact-window Host.
Do not inject it into a third-party build or use it to bypass security controls.

Every successful window `snapshot` names its image coordinate system in
`coordinate_space`. Its `width` and `height` are read from the encoded PNG IHDR
and therefore describe the pixels in the file written by `--output`, not an
application render size. Raw-coordinate window actions require those values as
`--observation-width` and `--observation-height`; semantic element actions do
not. For a point `(x, y)` in that image and device-pixel window bounds, the
equivalent desktop point is
`screen_x = bounds.x + x * bounds.width / observation_width` and
`screen_y = bounds.y + y * bounds.height / observation_height`. `window-state`
bounds are already device pixels, including maximized-window borders and
negative monitor coordinates. Do not multiply them by
`screen-size.structuredContent.scale_factor`; that would scale twice.

When `snapshot --activate` receives a typed `foreground_activation_refused`
error with `background_delivery_viable: true`, it keeps the same exact
PID/HWND-bound session and captures without foreground activation instead of
discarding the observation. The successful result reports
`activation.status: "refused_fallback_background"` and `degraded: true` inside
the activation receipt. Missing background-viability proof, activation timeouts,
and every other activation error remain fatal.

`doctor` runs CUA's `check_permissions` and `health_report` concurrently with
driver/window discovery. It reports the upstream structured checks for native
accessibility, screen capture, platform support, and input readiness, and exits
non-zero when the authoritative health status is not `ok`. Its `ready` field
also becomes false when the current Windows session is disconnected, its input
desktop is not the interactive `Default` desktop, or the process cannot read
the current input surface, even if UIA and screen-capture permissions remain
available. A temporarily absent foreground window is reported as diagnostic
state but does not by itself imply that the desktop is locked. Exact-window
capture and showcase recording remain independently observable, while raw
input first requires a successful read-only cursor probe and then activates and
revalidates the granted PID/HWND before injection. The report includes the
native WTS, observation, and input-surface state; raw mouse/keyboard routes fail
before input with `interactive_desktop_unavailable`, while
exact-element Windows UIA operations can continue through their background
semantic path.

Use `doctor --route visual` when the intended contract is exact-window capture
plus bounded coordinate input on a custom-rendered DCC or game surface. The
report keeps the strict aggregate `ready` field and adds independent `routes`
for `full`, `visual`, and `semantic`; a degraded UIA provider therefore remains
visible without incorrectly rejecting a healthy WGC/Win32 visual route. On
Windows, a timed-out global UIA desktop enumeration is reported as a degraded
`exact_window_uia_fallback` semantic route when UIA permission remains present;
the fallback still requires an exact PID/HWND and a fresh fenced observation.
The default `doctor` behavior remains strict and backward compatible.

`list` accepts optional `--app`, `--pid`, `--window-id`, `--title`, and
`--on-screen` filters. `--app` is case-insensitive; `--title` is exact and
bounded, so Core can select a UE/Fab subwindow without receiving the entire
inventory over Host IPC. `wait-window` polls CUA's native window inventory for an app,
process ID, window handle, or exact title. It is capped at 30 seconds and is
intended for launch/switch orchestration before a target-bound action.

`snapshot` returns the screenshot plus a bounded semantic tree (default 512
elements and 16 levels). `accessibility` reads a larger semantic tree without
transferring screenshot pixels when the agent needs to locate a deeply nested
control. Prefer the returned `element_token`/`element_index` over guessed
pixels, then verify the post-action state. UIA element `bounds` are explicitly
tagged as `virtual_desktop`, while window pixel actions use non-negative
coordinates from the latest exact-window screenshot. Desktop actions use signed
virtual-desktop coordinates, including negative X/Y on Windows monitors left of
or above the primary display. Coordinate actions fail before session start
unless both image dimensions from `snapshot.coordinate_space` are supplied.
`window-state`, `activate`,
`set-window-frame`, and `invoke-menu` operate on the same exact target scope.
Long-lived recording remains on the persistent Host session so its start/stop
lifecycle is not lost when a one-shot CLI process exits.

The friendly selector forms also include toggle, drag, set-text, and set-value.
Click, toggle, scroll, press, hotkey, type, and value actions can target the
latest semantic tree with --element-index or --element-token; coordinate
actions remain available for custom-rendered surfaces. Semantic `type`
uses CUA's canonical `type_text` element path; `type --x X --y Y`
uses CUA's pixel-focus-then-type path for Chromium/Electron and other
custom-rendered inputs; `press` and `hotkey` accept the same focus coordinates.
`press --modifier M` and drag's `--modifier M` map to CUA's native modifier
fields, while click and drag accept `--button left|middle|right`.
Scroll accepts one signed axis per action (`--scroll-x` or `--scroll-y`), an
optional `--by line|page`, and either a semantic element or exact window-local
coordinates. This preserves horizontal timeline/canvas scrolling instead of
silently converting it to a vertical wheel action.

One-shot window and desktop actions always attempt a fresh post-action
snapshot. `--output FILE` writes that post-action image, and the JSON result
includes `post_snapshot`. If capture fails after input was already delivered,
the command reports `action_was_executed: true` instead of returning a generic
mutation failure that could cause an unsafe retry.
Their banner and frame exist only for that command's session lifetime. Core and
other multi-step agents should keep one Host IPC session open so the same exact
PID/HWND retains its visible banner, breathing frame, cursor, and observation
fence across actions. The Windows UIA worker starts through a separate readiness
handshake. A due upstream-session refresh never crosses an action request: Core
refreshes before the next observation and requires a new observation fence
before input. A refresh or activation timeout leaves the local long-running
session alive and returns a typed no-blind-retry result. Only a timeout after an
action was actually dispatched is completion-unknown and invalidates that exact
local window session.

The shared Core window session owns this execution frame (`execution_frame`), so
direct `dcc-cua` window actions and Host IPC sessions keep the same target-window
frame and capture-exclusion fence while delegating optional visual companion
rendering out-of-process to `dcc-buddy-daemon` (`"banner": {"managed_by": "dcc-buddy", ...}`).
Desktop-scope sessions have no single PID/HWND to frame and therefore retain the
localized CUA desktop marker instead (and still yield external `dcc-buddy`
overlays during desktop pixel captures).

For common controls, `click`, `double-click`, `right-click`, `move`, `scroll`,
`press`, `hotkey`, and `type` build the same fenced CUA actions without manual
JSON. `type` requires `--focused` or an explicit `--element-index`/
`--element-token`; `hotkey` accepts repeated `--key` values.

`apps` uses CUA's cross-platform application inventory. `launch` accepts one
explicit selector (`--name`, `--bundle-id`, `--aumid`, `--path`, or
`--launch-path`) or at least one bounded `http`, `https`, or Epic Launcher URL,
supports repeated `--url`/`--arg` values, and applies the same
sensitive-application deny policy as the host.

`snapshot`, `act`, `verify`, `clipboard-read`, and `clipboard-write` accept the
same `--app`, `--pid`, `--window-id`, and `--title` window selectors. Multiple
selectors are conjunctive. Conflicting duplicate selectors, missing or zero
native identities, no match, multiple matches, and PID/HWND/title drift fail
closed before a mutation or clipboard readback. Prefer the PID/HWND pair
returned by `list` and take a fresh snapshot before an action.

An `act` success receipt proves bounded delivery, not application effect. Require
its successful `post_snapshot` and verify a changed tree/value, changed pixels,
or an application-specific state before accepting the mutation. A
`window.exists=true` predicate proves liveness only. Likewise,
`clipboard-write` is not its own postcondition: for a non-sensitive bounded
test value, use an exact-bound `clipboard-read --include-text` comparison, or
verify the application-specific pasted/changed value without exposing private
clipboard content.

Clipboard access is session-scoped and grant-gated: `clipboard_read` does not
return text unless the caller asks for it, and `clipboard_write` accepts exactly
one bounded text, image path, or regular-file path. Recording is also
grant-gated through `recording_start`, `recording_stop`, and `recording_state`.
`live_observation_start` prefetches the exact window's latest frame with a
requested ceiling of 1..30 FPS. Windows owns one persistent D3D11
device, capture session, frame pool, and reusable staging texture for the feed;
if that backend cannot initialize, the state identifies the one-shot WGC
fallback instead of silently claiming the fast path. macOS and Linux retain the
same latest-frame contract through bounded driver PNG capture/decode. Decision snapshots preserve
the full-window coordinate mapping while bounding their longest edge with
`max_dimension` (default 1568, accepted range 256..4096); showcase recording
keeps its independent video sizing. State reports the lifetime `effective_fps`,
EWMA `recent_effective_fps`, `last_capture_duration_ms`,
`max_capture_duration_ms`, and `capture_mode`. While active, `snapshot` consumes
only a newer frame, encodes that selected frame once, and skips UIA; use
`accessibility_snapshot` separately when semantic state is needed. Stop it with
`live_observation_stop`.

Showcase video rolls into independently decodable five-minute MP4 segments so
an interrupted long run cannot invalidate footage that was already finalized.
The first segment retains the compatible `showcase.mp4` path; later segments
use ordered names such as `showcase-0002.mp4`. Only the active tail is written
as `*.partial.mp4` and exposed as `current_partial`. Each completed segment
starts with an IDR access unit and carries its own SPS/PPS track configuration.
`recording_stop` finalizes the tail, clears `current_partial`, and atomically
publishes `showcase.manifest.json` with the ordered, non-overlapping segment
timeline. If the interactive desktop is temporarily unavailable, the live
producer and recording owner remain active but report `paused` and
`video_paused`; cached frames are not encoded again. Capture resumes in the same
stream only after a strictly newer frame, while a missing window or changed
PID/HWND owner remains terminal. A crash can therefore strand only the
explicitly partial tail, not the earlier readable segments.

## Host IPC

Start one persistent host process instead of spawning a process per action:

```powershell
cargo run -p dcc-cua-cli -- host --stdio
cargo run -p dcc-cua-cli -- host
cargo run -p dcc-cua-cli -- host-ensure
cargo run -p dcc-cua-cli -- ping --spawn target/debug/dcc-cua
cargo run -p dcc-cua-cli -- interrupt-all
cargo run -p dcc-cua-cli -- host-call --method list_apps --json '{}'
cargo run -p dcc-cua-cli -- host-batch --json '[{"method":"list_apps","params":{}},{"method":"screen_size","params":{}}]'
cargo run -p dcc-cua-cli -- host-call --spawn target/debug/dcc-cua --method list_apps --json '{}'

# Keep one Host connection open and process one JSON request per input line.
cargo run -p dcc-cua-cli -- host-jsonl --spawn target/debug/dcc-cua --output-dir artifacts
# Batch only stateless discovery lines within a short window.
cargo run -p dcc-cua-cli -- host-jsonl --parallel-discovery --spawn target/debug/dcc-cua
```

`dcc-cua-client` is the direct embedding path for dcc-mcp-core. It opens
the per-session endpoint, performs `hello`, sends JSON requests, and returns
the following binary image frame without base64 decoding in the control path:

```rust,no_run
let mut host = dcc_cua_client::HostClient::connect_default("dcc-mcp-core").await?;
let response = host.request("list_windows", serde_json::json!({})).await?;
let stopped = host.interrupt_all().await?;
```

For one logical task, consume the negotiated client into
`LogicalTaskSession`. It opens exactly one window session, injects its private
grant/capability into every scoped request, and returns the still-negotiated
connection on `close`:

```rust,no_run
let host = dcc_cua_client::HostClient::connect_default("dcc-mcp-core").await?;
let mut task = host.open_logical_task_session(
    "task-42",
    serde_json::json!({
        "task_grant_id": "grant-42",
        "application_label": "Chrome",
        "process_id": 1200,
        "window_handle": 2400,
        "allow_browser_input": true
    }),
    15 * 60 * 1000,
).await?;
let snapshot = task.request("snapshot", serde_json::json!({})).await?;
let host = task.close().await?;
```

`HostClient::interrupt_all` and `dcc-cua interrupt-all [--endpoint PATH]`
broadcast a cooperative safety stop to every connection in the selected Host
process. The calling connection is cleaned up before acknowledgement. Other
connections poll the shared stop generation while otherwise idle, then
proactively stop live observation, finalize recording, invalidate frames, and
retain interrupted window/desktop tombstones; those sessions return
`user_interrupted` on subsequent use. An already-running native SDK call remains
bounded by the Host action timeout because CUA exposes no portable preemption
primitive.

`dcc-cua host-ensure [--endpoint PATH]` is the idempotent supervisor entry
for Core and adapters. It first probes the local endpoint, starts this same
version of `dcc-cua host` only when absent, and waits for a negotiated ping.
An endpoint served by a different CLI version fails closed with restart
guidance instead of being reported as ready.
Windows also holds one named singleton per endpoint because named pipes alone
permit multiple server instances; Unix keeps the existing socket bind as its
singleton boundary. Independent Core bridges can therefore share one Host per
interactive OS session while retaining connection-scoped agent sessions.

`ping`, `host-call`, and `host-batch` require a resident Host unless `--spawn`
is supplied. A missing or refused local endpoint returns `host_not_running`
with the fixed recovery hint `dcc-cua host-ensure`. If the failed command used
`--endpoint PATH`, pass the same `--endpoint PATH` to `host-ensure`; the error
does not echo the path. These commands do not automatically start a Host or
retry the request. Permission failures, handshake failures, and a missing
`--spawn` executable are not classified as an absent resident Host.

`doctor --spawn BINARY` and `ping --spawn BINARY` verify a separate, temporary
stdio Host; their success does not establish that a resident endpoint exists.
The `call --tool NAME` command uses the direct native-driver tool surface,
not the Host method surface. To list Host windows, use
`host-call --method list_windows --json '{}'` after `host-ensure`, or `list`
for direct inventory. An `invalid_action` from `call` is not evidence that
the resident Host is absent.

When Core owns the Host lifecycle, use `HostProcess::spawn` to start the CLI
with `host --stdio`, reuse the same negotiated `HostClient`, and call
`shutdown` when the task ends. This keeps process supervision out of Core's
request code while preserving the same protocol as endpoint connections.

```rust,no_run
let mut host = dcc_cua_client::HostProcess::spawn(
    "dcc-cua",
    "dcc-mcp-core",
    dcc_cua_client::SnapshotTransport::SharedMemory,
).await?;
let response = host.client_mut().request("list_apps", serde_json::json!({})).await?;
let _status = host.shutdown().await?;
```

Supervisors can poll `host.is_running()` and call `host.restart(...)` after a
process exit. Restart is explicit and never replays requests; Core must reopen
sessions and obtain a fresh observation before sending another action.
`HostClient::ping` and `dcc-cua ping` provide a small protocol-level
liveness check without querying the native CUA backend or transferring its
tool inventory.
`HostClient::doctor` and `dcc-cua doctor --endpoint/--spawn` probe the
selected CUA runtime owned by that Host process. The structured report keeps
transport liveness separate from driver, window inventory, permission, and
native health readiness.

Long waits can use `HostClient::request_with_cancel`; it sends `cancel` on the
same connection and consumes both the cancellation acknowledgement and the
wait terminal response.

Read-only discovery and observation calls can use `HostClient::request_batch`
to write several requests before one flush; responses are returned in request
order. Core callers that need task/turn tracing can use
`HostClient::request_batch_with_ids`, which preserves caller-owned IDs through
the same pipelined write. The Host dispatches stateless discovery calls
(`ping`, `list_apps`, `list_tools`, `list_windows`, `screen_size`, and
`cursor_position`) concurrently; exact-window and desktop session state stays
serialized. The client matches responses by `request_id`, so completion order
does not change the caller's result order. Mutating methods stay on `request`
so side effects remain explicit. The handshake advertises this as
`pipelined_read_requests` and `parallel_discovery_requests`.

The `host-batch` CLI accepts `{request_id?, method, params}` objects and uses
one persistent Host connection; supplied IDs are echoed, while omitted IDs
receive a deterministic `host-batch-N` ID. If a response contains image
pixels, pass `--output-dir DIR`; metadata-only batches can omit it. `host-call` and
`host-batch` accept `--spawn BINARY` for a one-shot stdio-managed Host when a
supervisor does not already own an endpoint.

Use `dcc-cua task-jsonl` for authorized window tasks from a terminal script.
Keep the process open and send one `{id,name,arguments}` object per line. It
runs the same task service as `dcc-cua mcp-server` and initializes its
connection as `dcc-cua-task-jsonl` for diagnostics and browser-provider discovery. The tool names,
arguments, scoped task IDs and results follow the MCP task contract.
Each reply carries the matching ID and either a tool result or a protocol error.
Check `result.isError` before consuming `result.structuredContent`. Use
`start_task` once with the exact target and bounded actions, reuse its task ID
in `dcc_cua_task_call`, then call `stop_task` on the same connection.

A terminal-only example reads connection metrics without targeting a window:

```bash
echo '{"id":1,"name":"dcc_cua_metrics","arguments":{}}' | dcc-cua task-jsonl
```

For a complete native-input example, run the Blender benchmark from a checkout.
It opens a disposable document, binds its window, clicks the viewport, executes
batched modeling and rigging keys, and checks the scene after each batch.

```bash
python scripts/test_blender_workflows.py --entry task-jsonl --binary /path/to/dcc-cua --blender /path/to/blender --terminal-snapshot --response-projection structured_only --report terminal-plan.json
```

`--entry task-jsonl` also selects the pointer and checkpoint benchmarks with
`--pointer-sequence` or `--checkpoint-resume`. `--response-projection full` and
`structured_only` are supported on both entries. Reports record the selected
entry and the entry-specific received-byte counter; foreground guards and
application readbacks remain the same.

`host-jsonl` is the streaming CLI bridge for dcc-mcp-core and scripts. It keeps
one negotiated Host session open, reads one `{request_id?, method, params}`
object per line from stdin, and writes one response object per line to stdout.
When present, `request_id` is preserved end to end for Core task/turn tracing.
Binary image attachments are written to `--output-dir`; `shared_memory` keeps
image pixels out of the Host control pipe. The machine manifest publishes the
transport-neutral `host-jsonl` entry point so Core can prefer shared memory and
fall back to binary attachments when its native shared-memory reader is absent.

Consumers that need a standard MCP tool-result envelope can opt in with
`--response-format mcp`. Each JSONL response then contains `content`,
`structuredContent`, and `isError`; window, desktop, post-action, browser, and
native-tool image attachments are promoted to native MCP `image` content. The
default `host` response format remains unchanged. This flag projects Host
responses only—it does not turn the JSONL transport into an MCP JSON-RPC
server.

```bash
dcc-cua host-jsonl --response-format mcp --snapshot-transport shared_memory
```

In either CLI response format, a `snapshot` or `execute_action` request can
set `"response_projection":"structured_only"` alongside `method`. Use this for
planned steps that consume an observation ID and structured evidence. Omit the
field or set it to `full` when the planner needs pixels. The choice applies to
one request on the open connection. The MCP server accepts the same field on
`dcc_cua_task_call`. Each entry point uses its own connection-bound session.

A compact response still validates attachments and counts captured image bytes.
The CLI writes those bytes locally when `--output-dir` is explicit. Without
that flag it can return a compact binary-frame receipt without writing a file.
The MCP image block in a full response is ready for a vision-capable client.

`--parallel-discovery` batches contiguous `ping`, `list_apps`, `list_tools`,
`list_windows`, `screen_size`, and `cursor_position` requests for up to 5 ms or
32 lines, preserves input order and `request_id`, and leaves stateful,
visual, browser, and mutating requests serialized.
The Host enforces the same per-connection ceiling with backpressure and reaps
completed discovery tasks while the connection stays open, so a long-running
Core bridge cannot retain one task allocation per request.
The Rust Client rejects larger single batches before writing to the transport;
`host-jsonl --parallel-discovery` automatically splits a longer stream into
bounded batches on the same connection.
The endpoint admits at most 32 simultaneous client connections and applies
transport backpressure before creating another connection task. The manifest
publishes both connection and per-connection discovery limits for supervisors.
Each logical agent task should own one persistent Host connection and one
TaskGrant-bound window session on that connection. `open_session` defaults to a
15-minute idle timeout, accepts a bounded `idle_timeout_ms` from 1 second to 24
hours, and renews the lease after every authorized session request. Expiry
stops the session, invalidates its observations, and requires a fresh session;
it does not silently replay the previous request. A connection may own up to
16 window, desktop, and launch sessions in total. Different connections may use
the same public `session_id`; their random window capabilities and observation
state remain private to the owning connection. Background-safe actions can make
progress independently, while physical desktop input is arbitrated by one
host-global FIFO so two agents cannot interleave keys or pointer mutations.
Disconnecting one agent stops only the sessions owned by that connection.
Supervisors can discover this contract through
`host.session_concurrency` and the `multi_agent_sessions` capability in
`dcc-cua manifest`.
Clients have 10 seconds from connection acceptance to complete `hello`.
Negotiated Host connections remain long-lived, while their logical-task window
sessions use the bounded idle lease above.
EOF, transport failures, and malformed frames all abort outstanding discovery
work and stop every private window, desktop, and launch session on that connection.
`--metrics-output FILE` atomically checkpoints development metrics after every
response and finalizes them at EOF or failure; it does not alter response JSONL
or the production Host protocol.

## Browser provider routing

CDP remains the default provider for browser sessions that dcc-cua can bind and
control directly. Use the optional extension only when CDP is unavailable or a
user-owned signed-in tab must remain under the browser's extension permission
boundary. The machine-readable planner makes that decision explicit:

```powershell
dcc-cua browser-extension plan --browser chrome --extension-id PUBLISHED_ID --cdp-state available
dcc-cua browser-extension plan --browser chrome --extension-id PUBLISHED_ID --cdp-state unavailable
dcc-cua browser-extension install-native-host --browser chrome --extension-id PUBLISHED_ID
```

`install-native-host` registers the current checksum-verified `dcc-cua` binary as
`com.dcc_mcp.dcc_cua` for the exact published extension identity. It does not
silently sideload an extension. Once the store listing is published, ordinary
users install the signed store package with browser/user authorization. Unpacked
development copies use a [separate update path](browser-extension/chrome/README.md#which-installation-gets-updated);
a GitHub ZIP is not a store release. To pair, click the extension action in the exact
tab once. That click starts the Native Messaging bridge, which registers the
paired provider with the persistent Host.

For long forms, follow the [paired form editing and save verification guide](browser-extension/chrome/README.md#automating-a-signed-in-form). A locally matching field or successful native write is not evidence that a website saved or published the item.

On the existing logical-task session, call `browser_extension_status` with its
exact session credentials. If a provider is ready, call
`browser_extension_call` with the selected `provider_id`, exact expected
origin, method (`snapshot`, `click`, `type`, or `unpair`), and method-specific
params. Snapshot refs remain extension-owned and actions are fenced by the
latest extension snapshot. A permission, origin, identity, pairing, or protocol
failure is terminal for that route; do not silently fall back to CDP after such
a failure.

```text
{"request_id":"core-task-42","method":"list_apps","params":{}}
{"request_id":"core-task-43","method":"list_windows","params":{"on_screen_only":true}}
```

For large or frequent images, use `connect_default_with_transport(...,
SnapshotTransport::SharedMemory)` and open the returned descriptor with
`dcc_cua_shm::SharedImageReader`; window/desktop snapshots, verification
screenshots, and browser responses containing one image keep pixels out of the
control pipe. Published regions remain owned independently of observation-cache
invalidation until their response handoff is replaced or the session ends.
Shared-memory client batches reject more than one image publisher for the same
window or desktop session, preventing an unread descriptor from being replaced.
Native extension results and browser responses containing multiple images use one
bounded binary attachment frame with offset descriptors.

On Windows, the default endpoint is the per-session named pipe
`\\.\pipe\dcc-cua-v1-session-<WindowsSessionId>` with a protected DACL
that grants access only to LocalSystem and the current Windows logon SID. The
Host reserves the pipe name with a first-instance-only create and fails closed
if it was pre-created; the Rust client also verifies the connected server
process belongs to the current Windows user before sending `hello`. On Unix, the default
endpoint is `$XDG_RUNTIME_DIR/dcc-cua-v1.sock` when that directory is
owned by the current user with mode `0700`; otherwise it falls back to
`$TMPDIR/dcc-cua-<uid>/dcc-cua-v1.sock`. The Host creates a missing
endpoint parent with mode `0700` and refuses relative paths or parents
that are not current-user `0700` directories. The protocol uses an unsigned
big-endian `u32` length followed by one UTF-8 JSON request or response. A
client selects `snapshot_transport` as `binary_frame` (the default) or
`shared_memory` in `hello`; binary snapshots are followed by one additional
length-prefixed PNG frame, avoiding base64 pixel transfer and keeping the JSON
frame under 4 MiB. Requests may include a top-level `request_id` (1–128
characters); the host echoes it on the JSON response, including errors. The
handshake advertises the exact capabilities of this build.
`dcc_cua_client::HostClient::capabilities()` and
`supports_capability(...)` expose that negotiated list without requiring Core
to parse Host handshake JSON; callers can choose shared memory, batching, or
optional routes from the actual Host instead of assuming them.

Native tool results expose every returned image in `attachments`. The single
binary frame following the JSON response is the concatenation of those images;
each descriptor gives its `offset`, `length`, and `mime_type`.

The supported request surface is `hello`, `ping`, `list_apps`, `list_tools`, `list_windows`, `wait_for_window`, `launch_app`, `open_session`,
`get_window_state`, `change_window_state` (`activate`, `restore_activate`, or `close`), `set_window_frame`, `invoke_menu`, `snapshot`,
`accessibility_snapshot`, `verify_state`, `call_tool`, `call_global_tool`, `get_session_state`, `cursor_tool`, `escalate_session`, `find`, `wait_for`, `browser_snapshot`,
`browser_prepare`, `browser_navigate`, `browser_click`, `browser_type`, `browser_pointer`,
`browser_set_input_files`, `browser_download`, `browser_dialog`,
`clipboard_read`, `clipboard_write`, `recording_start`, `recording_stop`,
`recording_state`, `live_observation_start`, `live_observation_state`,
`live_observation_stop`,
`desktop_snapshot`, `screen_size`, `cursor_position`, `open_desktop_session`,
`desktop_session_snapshot`, `execute_desktop_action`, `stop_desktop_session`,
`zoom`,
`get_input_state`, `poll_session_events`, `execute_action`, `resume_session`, `terminate_app`, and
`stop_session`; `cancel` is available while `wait_for` is active and
`cancel_window_wait` while `wait_for_window` is active on the same connection.

`get_input_state` and `poll_session_events` expose one bounded, per-session
event stream with orthogonal `current_state` (interactive input) and
`current_target_state` (exact-window availability). Always continue polling
from the response-level `latest_sequence`; component `sequence` fields identify
only that component's last transition. The stream deduplicates unchanged
statuses without advancing the cursor while refreshing their sampled metadata,
reports overflow with `resync_required`, and emits
`target_minimized`/`target_restored` as well as input suspend/resume events.
For a visible target, `target_foreground_lost` and `target_foreground_restored`
report focus changes. In `pixels_only`, use `get_input_state` followed by
`poll_session_events` with the latest sequence to wait without activating the
window. Recheck the exact target and take a fresh snapshot before further input.
A minimized target pauses every action with `automatic_input=false`. For a
grant originally bound to an exact PID/HWND, an agent may explicitly request
`change_window_state` with `operation: "restore_activate"`; this restores only
that HWND, validates ownership and final foreground state, and still requires a
fresh observation. It never runs automatically or blind-retries. Interactive
desktop readiness is checked again immediately before each Windows mutation,
and all action/UIA/browser/shared observation caches are invalidated even when
the restore attempt only partially succeeds. Live observation, showcase, and
recording ownership remain intact.
`execute_action` accepts `capture_after: true` plus optional
`post_snapshot_delay_ms` (0..5000), `post_snapshot_max_nodes`, and
`post_snapshot_max_depth`. Set `post_snapshot_mode: "semantic"` when the next
action only needs the bounded accessibility tree; this skips transferring
post-action pixels while keeping the fresh observation and semantic evidence.
The default mode is `full`, which returns both pixels and the semantic tree.
The Host then performs
the mutation and captures the next exact-window observation in one serialized
request, returns the selected pixel/semantic evidence as `post_snapshot`, and
keeps that observation current for the next action. The handshake advertises this as
`action_post_snapshot` and `action_post_snapshot_delay`. Use the delay for
custom-rendered applications that need a bounded settle period instead of
issuing a second snapshot. If only the post-action capture fails, the response
still reports the completed mutation and sets `observation_required: true`.
An action without `capture_after` also sets `observation_required: true`.
`execute_desktop_action` accepts the same `capture_after: true` flag and returns
the next full-display image and desktop state in `post_snapshot`; it has no
window accessibility-tree bounds.
Semantic actions use CUA `element_index` values from the latest
accessibility snapshot, and `set_text`/`set_value`/`set_checked` use CUA's
native semantic value path. Coordinate actions remain available for
custom-drawn surfaces. For applications that miss fast keystrokes, use
`action: "type_chars"` with `delay_ms` (0..200); it requires an
`element_index`/`element_token`, or the explicit `type_chars_only: true` when
the target field is already focused. This maps to CUA's cross-platform
`type_text` input path with character pacing and does not accept screen
coordinates.
`list_windows` supports optional `app`, `pid`, `window_id`, `window_title`, and
`on_screen_only` filters;
these are applied by the native backend before the response crosses IPC.
`open_session` grants may bind an exact `window_title` when Core does not yet
have the PID/HWND; the Host still requires the title to resolve to exactly one
native window before starting the CUA session.
`open_session.params.activate_before` performs only exact PID/HWND activation;
it does not restore a minimized target. The Host revalidates the same identity
at the Windows mutation boundary and validates the final foreground state. The
option defaults to `false`; title-only and process-only bootstrap activation
fail closed, and no general native-tool permission is granted. To recover a
minimized exact target, open without bootstrap activation and issue the explicit
grant-scoped `restore_activate` operation before taking a fresh observation.
If it becomes minimized after the session opens, use the typed target event
contract above. `activate` retains its existing semantics; only the explicit
`restore_activate` operation performs an exact restore before activation.
`close` posts a polite `WM_CLOSE` only to an exact Windows PID/HWND target and
requires `allow_trusted_confirmation: true`. It never terminates the process
and reports failure unless the HWND actually disappears.
`wait_for_window` accepts `query` with `app`, `process_id`, `window_handle`,
`window_title`, and `on_screen_only`; its `timeout_ms` is capped at 30 seconds.
When a request ID is supplied, cancel it on the same connection with
`cancel_window_wait` and `{"wait_id":"<request_id>"}`. The Rust Client's
`wait_for_window_with_cancel` helper sends that route automatically.
`find` filters the current accessibility tree by text, role, or element index
and returns a fresh `accessibility_state_id`. `wait_for` is bounded to 30 seconds and supports `element_present`,
`text_contains`, `text_equals`, `value_equals`, and `target_foreground`.
In semantic sessions the `target_foreground` condition polls native window
state without moving the pointer or activating the window. This lets the
agent wait while the user has control. Resuming still
requires a fresh observation and exact target revalidation. `launch_app` requires a non-empty `session_id`, `task_grant_id`, `application_label`, and
`allow_app_launch: true`; `terminate_app` requires the separate
`allow_app_terminate: true` grant and force-closes only the exact session target;
neither permission inherits from an open DCC window
session. Clipboard operations require `allow_clipboard_read` or
`allow_clipboard_write`; recording operations require `allow_recording: true`;
live observation requires `allow_live_observation: true`.
Grant IDs are capped at 128 characters and application labels at 80; both reject
control characters and surrounding whitespace. The manifest exposes these
limits under `host.grant_limits` for non-DCC callers.
When CUA returns a newly launched PID, the Host keeps its private runtime
session alive and `open_session` with the same public `session_id`, task grant,
and application label promotes that ownership into the exact window session. This lets
CUA standard mode prove that `terminate_app` targets a process created by that
runtime; a different PID or grant is rejected. Keep these requests on one
persistent Host connection because launch ownership is connection-scoped.
The direct CLI keeps the same runtime-owned default. To force-close one
externally launched exact target, pass both `terminate --confirm` and
`--allow-external`. That explicit acknowledgement creates a short-lived
Unrestricted CUA runtime used only for the termination call; exact window
resolution, live PID/window revalidation, process-fingerprint checking, and
post-termination session cleanup still fail closed. Host IPC does not inherit
this CLI acknowledgement or gain a model-callable elevation route.
Browser mutations additionally require `allow_browser_input: true`.
`browser_prepare` is destructive and separately requires
`allow_browser_prepare: true`; it never changes a personal browser profile
implicitly and forwards CUA's explicit setup refusal/approval contract.
For an isolated browser, mint the one-use approval through an operator-owned
upstream CUA installation, then pass its token to `browser_prepare`; DCC CUA
never mints a browser approval on behalf of an agent. Existing-profile attachment requires
a trusted Core authorization host created through
`ComputerUseDriver::create_with_authorization_host`; the default runtime and
Host process keep refusing it.
`browser_snapshot` first binds the exact native window, then snapshots a
specific CUA tab; `browser_click`, `browser_type`, and `browser_pointer` require
the latest browser `snapshot_id`, exact binding, and an explicit input route.
After successful existing-profile `browser_prepare`, `attachment.next_action`
points to `browser_snapshot`, the public DCC method. Grant both methods in the
browser task's `allowed_methods`. Follow the hint on the same task/connection
with `dcc_cua_task_call` using `method: "browser_snapshot"` and
`params: {"request": {}}`; the empty request selects binding, and Core supplies
the authorized native PID/window ID. Use the returned `target_id` and a
`tab_id` from `tabs` for a subsequent tab snapshot. Do not call the internal SDK method
`get_browser_state` or supply SDK `mode`, `pid`, or `window_id` fields through
the task bridge. Preparation does not bind automatically or grant additional
methods; an omitted `browser_snapshot` permission still fails closed.
If existing-profile setup is refused after the SDK reports setup-page side
effects, `structuredContent.recovery.kind: "existing_profile_setup"` describes
manual recovery for the last validated native PID/window ID. A recognized
native browser name supplies its internal setup URL and the checkbox label
`Allow remote debugging for this browser instance`; an unknown application
does not receive a guessed URL. Verify that setting manually and review any
leftover setup tab before retrying. `cleanup.status` distinguishes
`manual_cleanup_required`, `closed_by_driver`, and `not_opened`. These are
reported effects, not proof of current tab ownership or setting state. If the
SDK reports `setup_tab_creation_unproven: true`, manually review the exact
window for a possible leftover setup tab even when `opened_setup_page` is false.
The recovery status remains `manual_cleanup_required` for this uncertain outcome.
The adapter performs no extra navigation, input, tab closure, or automatic retry;
the SDK exposes no reusable cleanup capability when its exact-tab proof fails.
Keep the original refusal and obtain fresh authorized observations before
continuing. Native automatic setup/cleanup acceptance remains a separate gate.
Hosts advertising `nearest_ancestor_role_v1` accept `scope_ancestor_role` only
for a `semantic_v2` tab snapshot with an exact `target_id`, `tab_id`,
`scope_ref`, and `query`. CUA resolves the nearest same-frame ancestor with the
requested accessibility role and refuses missing, ambiguous, stale, or
unproven ancestry. A successful first page reports
`snapshot.scope: "ancestor_subtree"` plus `scope_anchor` evidence containing
the requested ref, normalized role, accessible name, frame kind, and positive
ancestor distance. Scoped continuation tokens are connection-scoped and
single-use; each continued page reports `snapshot.scope: "continuation"` and
must preserve that exact anchor. A new observation invalidates prior refs and
continuations.
`browser_navigate` defaults to `delivery_mode: "background"`, preserving the
selected tab. Callers that require a visible switch must explicitly request
`delivery_mode: "foreground"`; DCC applies its exact-window activation path
and reports the activation result. Try CUA Driver 0.64.4 confirms
dispatch and ref invalidation but does not provide DOM readback in its official
navigation receipt, so `readback_state: "not_provided"` requires a fresh
`browser_snapshot` for URL and page-state verification. A post-dispatch failure
remains a structured unknown-completion receipt with target/tab identity and a
stable error code. `browser_navigate`,
`browser_set_input_files`, and `browser_download` invalidate the tab snapshot.
Upload uses `allow_browser_input`; download is a separate
destructive grant (`allow_browser_download`) and CUA's host approval evidence.
When the completed artifact is proven inside `destination_root`, the result
includes a verified `file_path`/`artifact_ref`, the actual `stored_filename`, byte
count and best-effort SHA-256/content-detected `mime_type`. Unproven artifacts
leave location fields absent. `suggested_filename` separately records the browser's suggested
name, or `null` with `suggested_filename_status: "unavailable" | "invalid"`.
Treat the suggested name as display metadata; use the verified artifact location
for extraction/import. No file is renamed and no source URL is returned.
`browser_dialog` only resolves page-owned JavaScript dialogs and requires the
exact current `dialog_id` for accept/dismiss.
Attaching to a logged-in Chromium profile keeps CUA's R2 gate: launch the Host
with `dcc-cua host --grant existing-profile` and also set the session's
`allow_browser_prepare` grant. Without both approvals, attachment is refused.
`allow_trusted_confirmation: true` on an exact window or desktop task grant
only permits the Host to ask for confirmation; it never authorizes an action
by itself. Embeddings that support confirmation must start the library Host
with `dcc_cua_host::run_with_confirmation_host` and a constructor-owned
`TrustedActionConfirmationHost`. The callback is not reachable through Host
IPC. The packaged CLI Host does not install a native confirmation callback on
any platform. It cannot open a modal authorization dialog, including during
lifecycle diagnostics. Authorization belongs to the connected Agent Host or an
explicit library embedding. Each request binds the session, task grant,
exact capability, PID/HWND when window-scoped, current
observation/accessibility state, intent, and complete action into a SHA-256
digest. A library embedding owns its confirmation surface and must not expose
action text or secrets in diagnostics.
The Host accepts only an inline decision echoing that exact digest, so a
decision cannot be replayed after the evidence, target, or action changes.
Missing, failed, or mismatched callbacks remain `approval_required`; explicit
denial or cancellation has its own typed error.

Exact-window foreground raw input declared as `navigate` or `ordinary_edit`
does not open an action-time prompt for bounded pointer actions or the closed
safe-key envelope. That keyboard envelope permits one unmodified alphanumeric
or reviewed navigation key; a held keypress permits only one or two unique
WASD/arrow keys for 1–10,000 ms. Modified shortcuts, function keys, Delete,
Backspace, multi-key taps, and unknown or malformed key tokens require
action-time confirmation regardless of the caller-provided intent. Keyboard
aliases, key lists, and modifier lists are classified before `input_kind`, so
they cannot borrow a task-granted semantic element policy. A backend selector
or any other non-keyboard routing field also excludes the closed safe-key
envelope. These actions still require `allow_raw_input: true`, the exact
session/task/window capabilities, and the latest Host observation. Text and
secret-value injection, sensitive intents, semantic controls classified above the task-grant tier,
window or process scope changes, and non-foreground raw input keep their
existing confirmation or refusal behavior.

For Windows pixel tasks, grant `keyboard_shortcut` with `input_kind` and
`authorization_category` both set to `raw_input` and `secret_input: false`.
Use a single foreground `execute_action` with `keys: ["C"]` or `keys: ["V"]`
and `modifiers: ["CTRL"]`. A `pixels_only` task returns `task_authorization_denied`
when it lacks raw input permission or the exact shortcut scope. In a semantic
session, a physical shortcut without raw input permission returns
`raw_input_not_granted`. Clipboard access alone cannot authorize a shortcut.
A native `drag` moves the pointer.
The source application supplies any file data. See the
[single-window file drag fixture](docs/windows-file-drag.md).

For long-running automation, an embedding may instead collect explicit user
input before the task and install a constructor-owned
`TrustedTaskAuthorizationHost` through `HostSecurityServices`. The task grant
references only an authorization ID; Host IPC cannot mint or widen it. At
session open, the trusted host returns a short-lived in-memory lease
bound to the task grant, application label, PID/HWND, action kind, input kind,
risk category, secret/non-secret mode, and browser origin where applicable.
Host revalidates expiry and revocation before every otherwise-confirmed action.
An active exact-target lease runs without modal prompts. Once a session references a
task authorization, target changes, origin changes, category changes, expiry,
revocation, or validation failure return a typed `task_authorization_*` refusal
and never fall back to a popup. An explicit task-start denial returns
`task_authorization_denied`. Non-MCP sessions without a task authorization or
an embedding-owned confirmation callback return a typed authorization error
for actions that require approval; they do not fall back to a native popup.

The packaged `dcc-cua mcp-server` treats the connected Agent Host as the user
authorization boundary. IDE, Agent sandbox, and permission policy decide
whether the tool may be called; DCC-CUA does not repeat that decision with an
authorization card, Windows Hello/PIN, a physical-key sequence, or another
prompt. One `start_task` call declares the exact PID/HWND or owned-browser
target plus its bounded Host methods and action scopes. The runtime creates a
short-lived internal lease and returns provider, runtime version, PID, and HWND
before any observation or input. `dcc_cua_task_call` still enforces target,
scope, expiry, stop state, fresh observations, and post-action verification.
See [plugin integration](docs/agent-plugin.md) and
[ADR 0028](docs/adr/0028-delegate-task-authorization-to-agent-hosts.md).

Use `dcc-cua connections` for a bounded, read-only JSON list of instrumented
local MCP connections. Each client can also read its own
`dcc-cua://connection/current` and `dcc-cua://connection/metrics` MCP
resources. The first reports process creation identity, compiled runtime
identity, client-provided metadata, task counts, and observed or inferred close
reasons without starting a Host or touching UI. The second reports connection
latency, protocol message bytes, estimated protocol tokens, explicitly
reported model tokens, and post-snapshot reuse. Older bridges and chat IDs not
supplied by clients remain unknown. See
[connection diagnostics and lifecycle boundaries](docs/design/mcp-connection-diagnostics.md).

For local IPC versus stdio, native readiness, and the limits of remote SDK
building blocks, see [desktop connections](docs/desktop-connections.md).
`--endpoint` accepts a local pipe/socket path, not a remote service URL.

Embeddings can construct that broker with
`dcc_cua_host::trusted_task_authorization_broker`. It returns two separate
capabilities: a move-only `TrustedTaskAuthorizationIssuer` retained by the
authenticated user-input surface, and a `TrustedTaskAuthorizationHost` trait
object installed in `HostSecurityServices`. After one explicit user input, the
issuer registers a task grant, application label, capability, either an exact
PID/HWND or the closed owned-browser spec, action/risk scopes, browser origins,
and expiry. It returns only a random
authorization ID for the task grant. Registrations are single-use for session
open, bounded to 24 hours, revalidated before every action, and revocable. The
issuer is not serializable or available through CLI arguments, environment
variables, stdin, or Host IPC, so those routes cannot mint or widen a task
authorization.

Browser tasks may instead register the closed owned-browser target
`browser=chromium, profile=isolated_new`. After the same single user input,
DCC-CUA starts an isolated profile in one upstream session and derives its PID,
native HWND, and exact CDP binding. Clients cannot provide or replace those
identities, an executable, a profile path, or a CDP endpoint. The trusted
embedding starts the session and reports `provider`, runtime version, PID, and HWND
before the first observation or input. Authorized HTTP(S) origins are copied
into the Host lease and checked for navigation and browser mutations. Repeating
`browser_prepare` is denied, and hidden upload controls use only
`browser_set_input_files`, never a native file chooser. Existing-browser
attachment still requires a separately authorized exact target.

On Windows, isolated launch requires a vendor-signed Chrome or Edge installation
whose executable and parent directories cannot be modified by the runtime's
current token. An elevated administrator runtime can therefore be refused even
when the browser is installed and its signature is valid. Run the task runtime
with standard-user privileges; keep the protected-installation check intact.
Structured `browser_prepare` refusals report a safe refusal code and field-level
ownership evidence without exposing browser profile paths or endpoints.

Secret-bearing input uses an opaque `secret_handle` instead of putting the
secret in Host IPC. The packaged Host resolves that handle from the current
platform keyring only after the exact action confirmation succeeds. `text` and
`secret_handle` are mutually exclusive for `execute_action`,
`execute_desktop_action`, and `browser_type`; a missing constructor-owned vault,
unknown handle, stale observation, or denied confirmation fails closed. The
confirmation digest binds the handle, target, evidence, and action but never the
resolved value. Short-lived resolved buffers are redacted from `Debug` and
zeroized where the downstream action contract permits.

For credentials generated by a web portal, `clipboard_capture_secret` requires
the same exact session/capability, the latest window observation,
`allow_clipboard_read`, `allow_clipboard_write`, and
`allow_trusted_confirmation`. After the user confirms, Host reads only the
structured privacy-sensitive clipboard text, stores it under the requested
handle in the platform keyring, clears the clipboard, and returns only the
handle plus whether clearing succeeded. It never returns the captured value.
The extension semantic snapshot also never uses a form control's current value
as its accessible-name fallback, so passwords, API keys, and authentication
codes cannot leak through unlabeled controls.

Password, credential, authentication-code, security-setting, privacy-setting,
purchase, payment, publishing, and account controls inside an otherwise
eligible application are classified as `action_confirmation`: they can proceed
only after the exact task grant and an explicit user decision. This does not
make task grants blanket approval. Terminal/run-dialog controls, unverifiable
targets, protected operating-system authentication/password-manager surfaces,
scope escape, safety bypass, and automated human-verification circumvention
remain hard-denied. The task-grant gate defaults to false and does not follow
from raw-input, browser-profile, or session-escalation access.

On Windows, non-pixel semantic access reuses one exact PID/HWND UIA worker per
session; CUA remains the cross-platform, browser, and visual backend. An
`accessibility_snapshot` creates a fresh non-pixel observation and returns
`dcc-wuia:` tokens; click, toggle, set-text, and set-value can consume those
tokens without a screenshot, raw-input grant, or explicit window activation.
The target application may still choose to activate itself when it opens a
visible menu or dialog. The UIA worker script is loaded over its private stdin
pipe instead of being written to a same-user-writable temporary file or using
`ExecutionPolicy Bypass`. Readiness, requests, and responses carry a checked
protocol version, and the PowerShell policy-tier, sensitive-target, and stale
fence decisions have fixture-driven behavioral tests.

`accessibility_snapshot` accepts optional `scope`, `diff`, and `disable_diff`
parameters. `scope: "document"` walks only the active web `Document` subtree
in Chromium/Edge windows and excludes browser chrome; `"chrome"` keeps the
window shell; `"all"` (the default) preserves the full-window behavior. The
response header always reports `document_title`, `document_url`,
`focused_element`, and `selected_elements`, and includes a compact
line-oriented `compact_text` rendering. With `diff: true`, the response returns
only nodes added, removed, or changed since the previous snapshot in the task,
while the session retains the full tree for semantic authorization; set
`disable_diff: true` to force a full refresh.

On Windows, background semantic UIA actions also accept a UIA descendant that
belongs to a different renderer process only when that descendant is inside the
exact selected window's native child hierarchy. The process image must be
`msedgewebview2.exe`, the renderer HWND must still be visible and rooted under
the selected top-level HWND, and the element must be on-screen with valid
bounds. The observed process ID and native HWND are part of the element fence,
so a stale or reparented element is rejected. This is narrow WebView2 support,
not a blanket cross-process exception; detached windows, foreign renderers,
overlays, raw-coordinate fallback, and unverified DPI or bounds remain
unsupported.
If the upstream Windows session start itself times out, Host reports
`upstream_session.state: "visual_only"` and never re-enters that unresponsive
driver session. Exact local WGC/UIA observation remains available only after
the existing explicit escalation grant; semantic or upstream evidence stays
unavailable until a new session is opened.

For native windows whose UIA/AX provider is unavailable (for example a
game-engine editor or custom-rendered DCC surface), `snapshot` first attempts
the semantic window capture. After an explicit `escalate_session` approval,
the same exact-window session first uses CUA's native platform capture for that
validated HWND. Only when exact-window capture is unavailable may it crop a CUA
desktop frame, which requires the target to be foreground so another window
cannot be mistaken for it. The standalone Windows Host enters Per-Monitor V2
DPI awareness before creating CUA, and resized exact-window frames are mapped
back to native target coordinates. Exact Windows visual
captures also attach the bounded Windows UIA tree when available; otherwise
they are marked `accessibility_available: false`. Coordinate actions remain
bound to their exact PID/HWND.
One-shot CLI `act` and friendly action commands accept the same `--activate`
flag, so their pre-action observation and mutation remain in that foreground
session instead of racing a separate activation process.
`desktop_snapshot` is a full-display visual discovery surface; it does not
widen an existing window session or grant desktop-wide mutation. For an
explicit desktop input scope, use `open_desktop_session`, then take a fresh
`desktop_session_snapshot` and call `execute_desktop_action`; raw input grant
and the exact desktop capability are required.
Action responses preserve the CUA SDK's structured result, text, degraded
status, and image attachments. Host transports image bytes as the negotiated
binary attachment, so Core does not need to decode base64 on its control path.
While `wait_for` is running, the same connection accepts `cancel` with the
exact session grant and window capability; the host returns both a cancellation
acknowledgement and the wait's cancelled terminal response. Other requests stay
ordered and are rejected until that wait completes.
On Windows, `activate` uses the input-gated exact PID/HWND foreground primitive;
other platforms retain CUA's scoped `bring_to_front` operation. It never
restores a minimized target, and the returned state is independently
revalidated. An activation timeout is `completion_unknown`, requires a fresh
observation, and never authorizes a blind retry or tears down live observation,
showcase, or recording ownership.
`set_window_frame` uses an exact PID/HWND `SetWindowPos` path on Windows and
CUA's native cross-platform mutation elsewhere, followed by independent
geometry readback. Moving or resizing a window invalidates native and browser
observations, so callers must snapshot again before the next action.
`invoke_menu` forwards CUA's live native menu-path resolver, never guesses
pixels, and fails closed for missing or ambiguous levels. A successful native
delivery can remain `unverifiable`; take a fresh accessibility snapshot and
verify the application state before the next mutation. Host sessions require
the explicit `allow_menu_invoke: true` task grant because native menu commands
can be destructive; the one-shot CLI command itself is the explicit request.

`zoom` is a typed, read-only crop of the latest window `snapshot`. It requires
the matching `observation_id`, keeps the exact PID/HWND binding, limits the
requested width to 500 pixels, and returns the JPEG through the negotiated
binary or shared-memory image transport. This is useful for dense DCC/UE/Fab
panels where the full observation is resized.

Window actions accept CUA's `element_token` as an alternative to
`element_index`; when both are supplied the token wins. They also accept
`delivery_mode: "background" | "foreground"`. The default is `background`,
which preserves the user's foreground and lets CUA select its accessibility or
synthetic-event route. Background UIA receipts include
`focus_mutation_attempted`, `foreground_changed`, and `cursor_moved`. Use
`foreground` after CUA reports that the background route is unavailable and the
task explicitly permits foreground input.

On Windows, a foreground coordinate click revalidates the exact PID/HWND
immediately before `SendInput`. If foreground was lost before any input was
sent, dcc-cua performs one bounded reacquisition attempt. The delivery receipt
reports `activation_attempts`, the pre- and post-dispatch foreground HWND/PID,
and exact inserted-event counts. Once dispatch begins the click is never
repeated; a post-dispatch foreground change returns successful physical
delivery with `effect: "unverifiable"` and requires a fresh observation.

Element indexes and tokens belong to the exact accessibility snapshot that
created them. They are not interchangeable with indexes or tokens from a pixel
snapshot, another backend, another window, or an earlier persistent session.
The friendly semantic CLI commands take a fresh accessibility snapshot and
rebind an index to its current token before delivery.

On Windows, a background UIA action can succeed even when Windows refuses to
restore the previous foreground window (or that window disappears during the
action). In that case the action result remains successful with
`action_executed: true` and reports the independent failure under
`foreground_restore.success: false`. Do not retry the input; take a fresh
observation and verify application state.

`get_session_state` reads CUA's live capture policy. The explicit CLI
`--pixels-only` route and typed bounded accessibility-timeout degradation are
read-only exact-window observations and never widen to desktop capture.
`escalate_session` grants legacy pixel fallback only inside the existing exact-window scope and requires the
separate `allow_session_escalation: true` grant plus one of CUA's bounded
escalation reasons; it does not widen the session to desktop control.
The stable reasons are `ax_tree_pixel_mismatch`, `background_delivery_failed`,
`foreground_ineffective`, `no_window_target`, `uia_timeout`, and `other`.
Use `--escalation-detail` for the separate bounded audit note; `manifest`
publishes the same enum and meanings for machine discovery.
The host exposes cursor visibility, badge and state controls through
`cursor_tool`. It maps `move_cursor` to a window-scoped `hover` and injects
the session ID. A marker move never selects desktop scope or clicks a button.
Driver 0.88 uses its default native marker. Per-session theme and motion
setters are unavailable, and startup no longer installs a theme. Application
identity remains the real executable icon in the dynamic control banner.

The safety banner remains a native overlay rather than a WebView. Static SVG
art can be added as a cached theme layer later, while the app name and stop
state remain runtime text; the current Win32 backend draws the small capsule
directly and does not rerender an SVG every frame.

Extension tools from the live CUA inventory are available through `call_tool`
only after `open_session` grants `allow_native_tool: true`. The host injects
the exact session PID/HWND/session values from the live SDK schema and rejects
reserved arguments. CUA's canonical action-result vocabulary is always kept on
the dedicated routes, including platform-specific pointer actions. Click,
keyboard, browser, clipboard, recording, and
session-lifecycle tools stay on their dedicated grant-gated routes so the
extension surface cannot bypass observation or approval fences. This includes
CUA's legacy `page` compatibility tool; browser work must enter through the
exact-binding `browser_snapshot` route before any browser mutation.

The CLI `call` and `host-call` commands accept either `--json JSON` or
`--json-file PATH`; `host-call` reuses the persistent Host endpoint instead of
creating a new CUA driver for each request. `host-call --output FILE` consumes
both binary-frame images and negotiated shared-memory image descriptors.
`--json-file -` reads UTF-8 JSON from stdin, keeping large payloads off the
process command line. Host clients use `call_global_tool` for the grant-gated
global CUA tools `check_permissions`, `health_report`, `get_accessibility_tree`, `get_config`,
`set_config`, `replay_trajectory`, and `install_ffmpeg`; window tools continue
through `call_tool` with an exact session capability.

Example host requests:

```json
{"method":"list_apps","params":{}}
{"method":"launch_app","params":{"session_id":"session-1","grant":{"task_grant_id":"task-1","application_label":"Unreal Editor","allow_app_launch":true},"launch":{"name":"Calculator"}}}
{"method":"call_tool","params":{"session_id":"session-1","task_grant_id":"task-1","window_capability":"cua-window-...","tool":"debug_window_info","arguments":{}}}
{"method":"zoom","params":{"session_id":"session-1","task_grant_id":"task-1","window_capability":"cua-window-...","request":{"observation_id":"session-1-obs-1","x1":120,"y1":80,"x2":420,"y2":220}}}
{"method":"call_global_tool","params":{"grant":{"task_grant_id":"task-1","application_label":"Desktop","allow_native_tool":true},"tool":"health_report","arguments":{}}}
```

## Build and test

```powershell
vx cargo hakari generate --diff
vx cargo hakari manage-deps --dry-run
vx cargo fmt --all -- --check
vx cargo check --workspace --all-targets --locked
vx cargo nextest run --workspace --all-targets --locked
vx cargo test --workspace --doc --locked
vx cargo nextest run --locked -p dcc-cua-e2e --features gui-e2e --no-run
pwsh -NoProfile -File scripts/run-gui-e2e.ps1 -Binary target/debug/dcc-cua.exe
```

## CI/CD and release

CI checks layout, formatting, workspace tests, the locked release build, and a
real release-binary E2E on Windows, Linux, and macOS. The E2E validates the
machine manifest, platform identity, shared-memory negotiation, a spawned Host
handshake, lightweight ping, pipelined/streaming request correlation, invalid
request recovery (including a UTF-8 BOM on the first JSONL line), and the
CUA application/tool inventories. On macOS the release Host also proves the
bundled private-worker route and its AppKit-owned session cursor. All three
platforms build CUA's official Electron fixture and verify the
real launch -> scoped PNG snapshot -> semantic find -> input -> state oracle ->
exact-window raw-input coordinate click -> independent state oracle ->
exact browser binding -> semantic browser snapshot -> click/type -> independent
state oracle -> cleanup path. Each lane also builds CUA's native WPF, GTK3, or
AppKit fixture and verifies an exact `Window -> Arrange -> Left` menu path by
reading fresh UIA, AT-SPI, or AX application state. Concurrent-session coverage
uses two independent endpoint clients controlling two Electron windows on
Linux/macOS and two non-foreground WPF windows on Windows; it also verifies
same-named public sessions remain runtime-isolated, Host-wide stop propagation,
and serialized concurrent raw input. The same CLI
E2E launches a real endpoint Host and
checks ping plus pipelined application/tool discovery over the platform transport
(Windows named pipe or Unix socket).
An additional lifecycle E2E uses Host IPC itself to launch an isolated native
fixture (Calculator as a fresh instance on macOS), promote the launch into the
same private runtime session, record a real mutation to `action.json`, stop the
recording, terminate only that proven PID, and verify its windows disappear.
The release workflow packages `dcc-cua`, assets, Skills, and
both MIT license notices. A newly created tag, its peeled commit, the checked-out
HEAD, and the GitHub Release target must resolve to the same commit. Each native
target is built once; a single workflow artifact then binds the complete asset
set to one artifact ID and content digest before create-only GitHub Release
attachment. Recovery preserves existing tags and never overwrites assets.
Every consumer verifies the SHA-256 of the exact raw workflow artifact ZIP
before extracting it; the action-managed download is quarantined and is not the
published source. After create-only upload, the workflow reads the release back
and requires the exact target commit, asset names, sizes, digests, no extras,
and an unchanged native Latest release.

Before building or attaching any release assets, both normal release and native
publication recovery poll the exact source SHA for successful `CI`, three-platform
`Blender workflows`, and `VX + just toolchain` runs. Missing, queued, canceled,
or failed runs fail closed. A release source therefore remains a draft until the
complete checks for that immutable commit succeed.

PRs and pushes to `main` use the same path planner. README and documentation
edits get lightweight text checks. Browser-only source changes run the extension
suite. Native changes select affected platforms and shared browser contracts.
Mixed changes combine checks. Release anchors, build inputs, unknown changes and
manual checks use full coverage. The release gate verifies the actual successful
jobs for the tagged SHA, including both Mac architectures and all three Blender
platforms. A reduced run cannot authorize publication.

For a single unassigned hosted Mac job on a first main CI or Blender run, inspect
`python scripts/retry_macos_ci.py --run-id RUN_ID --source-sha FULL_SHA`.
With `--apply` it retries only that job and its dependents in the original run.
It refuses started jobs, other failures and repeat attempts. After checks pass,
use the existing Release recovery for an empty draft or Resume native publication
for a complete native draft with the original artifact evidence.

The native release contract contains one archive, SHA-256 sidecar, and install
manifest for each supported Rust target:

| Platform | Release target | GitHub runner |
| --- | --- | --- |
| Windows x64 | `x86_64-pc-windows-msvc` | `windows-latest` |
| Linux x64 | `x86_64-unknown-linux-gnu` | `ubuntu-latest` |
| macOS Apple silicon | `aarch64-apple-darwin` | `macos-15` |
| macOS Intel | `x86_64-apple-darwin` | `macos-26-intel` |

The upload job fails closed unless all four target triples have matching
archives, checksums, manifests, and aggregate provenance. Native executables are
not currently platform-signed: the published verification contract is SHA-256
checksums and recorded `not_performed` signing facts, not a code-signing claim.
Intel macOS remains a public support target
while the official `macos-26-intel` runner is available. The ARM lane selects
Xcode 26.3 from `macos-15`; the Intel lane selects Xcode 26.6 from
`macos-26-intel`. Both fail closed unless the runner architecture and macOS 26
SDK match. The runner and release contract must change together if either
hosted image or pinned toolchain is retired.

Non-documentation pushes to `main` run Release Please after validation.
Release Please owns the manifest version and conventional-commit changelog.
The retired bootstrap variable `DCC_CUA_RELEASE_READY` no longer suppresses
release planning or explicitly requested publication recovery. Publication still
requires the exact-source CI and immutable artifact checks above; browser-store
publication retains its separate readiness gate and protected environment.

The workflow uses the official `cargo-workspace` release-please plugin so all
workspace crates and `Cargo.lock` stay aligned. It does not publish crates;
`publish = false` remains intentional.

The CUA SDK revision is pinned in `Cargo.toml` and `Cargo.lock`. Release
integrity checks do not operate a user's desktop or prove real-user raw-input
behavior. Native desktop permissions, an interactive session, and separate
runtime acceptance are still required for real capture and input on Windows,
macOS, and Linux.
