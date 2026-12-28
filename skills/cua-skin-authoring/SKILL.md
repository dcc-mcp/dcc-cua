---
name: cua-skin-authoring
description: >-
  Author, scaffold, validate, and inject open `dcc-cua.skin.v1` / `dcc-buddy.skin.v1`
  companion skins, custom animations/effects, and bring-your-own-agent PNG sprite
  packs for DCC-MCP native viewports (Maya, Blender, Houdini, 3ds Max) via
  `dcc-buddy-daemon`, Chrome browser overlays, and **DCC Buddy** (`dcc-mcp-desktop`).
  Use when creating a new Voxy, Orb, Prism, or custom PNG mascot agent, customizing
  idle/celebration motion, click bursts, done badges, or per-impression overrides,
  configuring `DCC_CUA_SKIN` / `DCC_CUA_SKIN_PATH` / `.dcc-mcp/cua-skin.json`, or
  validating a community skin pack.
license: MIT-0
metadata:
  dcc-mcp:
    dcc: computer-use
    layer: design-system
    compatibility: dcc-buddy-daemon 0.2+ / dcc-cua 1.24+ on Windows, macOS, Linux, and Chrome extension.
    version: "1.2.0"
    search-hint: "dcc-buddy dcc-cua skin authoring custom agent sprite png voxy orb prism hexie nody motion idle celebrate click_burst impression_overrides DCC_CUA_SKIN DCC_CUA_SKIN_PATH cua-skin.json browser overlay"
    tags: "computer-use, dcc-buddy, skin, custom-agent, sprite, motion, effects, cursor-theme, voxy"
---

# DCC Buddy / DCC-CUA Open Agent & Skin Authoring

Create fully customizable `dcc-cua.skin.v1` (and `dcc-buddy.skin.v1`) agent packs —
covering **appearance (parametric SDF shapes OR your own transparent PNG mascot)**,
**motion & choreography (`motion`)**, and **visual effects & per-impression bindings
(`effects`)** — shared 1:1 across native DCC overlays (`dcc-buddy-daemon`),
Chrome Shadow DOM (`swarm-overlay.ts`), and **DCC Buddy** (`dcc-mcp-desktop`) with
zero Rust recompilation.

> **Runtime & Skill installation**: Follow the canonical
> [dcc-cua install guide](https://github.com/dcc-mcp/dcc-cua#install-and-enable-the-official-cli)
> (`dccmcp components ensure dcc-cua --yes`) and
> [dcc-mcp-agent-plugins install guide](https://github.com/dcc-mcp/dcc-mcp-agent-plugins#install).
> In headless CI/Docker/SSH environments without a display, do not install or start `dcc-buddy-daemon`
> unless the user explicitly requests `dcc-buddy-daemon --headless` for HTTP/SSE state aggregation or CI smoke tests.

## Studio skin and portrait boundary

Before designing or changing a DCC-MCP interface or visual, read `README.md`,
`studio/system.json`, `studio/ui/README.md`, `studio/ui/tokens.css` and
`studio/brand/README.md` in **dcc-mcp/artwork**. Reuse shared components and
semantic tokens across desktop, mobile, web and embedded DCC panels. Adapt the
layout to actual space, DPI and input method. Pin the source version and file
SHA-256 values downstream.

For an embedded panel, use the native controls and live theme first.
Resolve `studio/ui/hosts/profiles.json` by `hosts[].id`, `aliasIds` or a
verified `aliases` match. Use that host's `defaultTheme` and explicit
light or dark defaults only for missing values. Match native color, hover,
focus, selection, density and DPI. Respect `reserve` and `submitMode` in
their keyboard scope. Restore `focus` on exit. Require a documented profile
and native comparison before claiming support for another host.

Use **DCC Buddy** for product names in UI, docs, service labels and package
captions. Use `dcc-buddy`, `DCC_BUDDY` or `DccBuddy` for new product identifiers.
Preserve existing CLI, IPC, package, repository, schema and environment names.
Keep DCC-MCP for the protocol and organization. Pair the Studio companion mark
with original workflow art and a plain host name. Omit vendor marks by default.
Use Buddy Ink Display for covered short titles, system fonts for controls and
body text, and semantic theme colors with visible labels.

Keep conversation portraits human. Select `classic` (小L), `fold` (小X) or
`chick` (小C) with `neutral` (base or `idle`), `thinking`, `searching`, `executing`,
`waiting`, `success`, `failed`, `speaking` and `blink`. Restore the underlying
state after a blink. Fall back to the same person and a label.

Display pets only for a real, explicitly dispatched, active MCP or CUA task.
A daemon, tool mention, ordinary chat or busy flag alone never qualifies.
Keep `lead` and seven actual specialists, `model`, `rig`, `skin`, `anim`, `param`,
`lookdev` and `code`. Never send a profile key as a role. Use the Studio skin
and `statusArt` mapping, preserve handedness and show a static label under
reduced motion. Suppress overlays for clean capture and human takeover.
Require matched readback for success. Clear the pet on completion, cancellation
or loss of the task binding.

For specialist design review, check `studio/specialists/review.json` for each role's parent, candidate, five poses, sample sizes and approval state. Keep active skin selection on `studio/system.json` → `profiles[key].skin` until a reviewed change is adopted. Preserve the existing `agent-buddy.skin.v1` contract and IDs. Verify receiver support separately.

Resolve human portraits from `studio/portraits/<profile>.json`. Copy each
Studio skin as a directory with its descriptor and idle, look, work,
happy and warn PNGs. Set `sprites.flip_with_gaze: false` to keep the
crown, left tab and right headset fixed. Verify skins on both themes at
their smallest intended size. The older cursor impression examples describe a separate signal schema. Never forward those cursor labels as DCC Buddy protocol roles. The optional presets below keep their
existing IDs and capabilities. They do not change the dispatch rule.

For application UI use scoped project dcc-cua through the DCC-MCP
`ui-control` route. Report `provider=dcc-cua runtime=<version> pid=<PID> hwnd=<HWND>`
for the authorized target before the first observation or input. If the route
or any binding is missing, stop UI work and report the gap. Never switch to a
generic browser or desktop controller. Record real demonstrations with
StageCut on the same target. Keep raw footage, timestamps and matching
readback separate from illustrative overlays or replay.

## Five open customization levels

1. **Level 1 — Instant Presets & Palette Swap**
   Pick from built-in aliases (`voxy`, `mint`, `ember`, `violet`, `blueprint`,
   `orb`, `prism`, `hexie`, `nody`) or override `palette` / `geometry` / `particles`.
2. **Level 2 — Declarative Motion, Effects & Per-Impression Bindings**
   Configure `motion` (`idle_animation`, `celebrate_animation`, `hover_amp`,
   `hop_height`, `gaze_strength`, `gaze_ticks`, `eye_catchlight`, `focused_brows`,
   `blink_interval_secs`, `spring_omega`, `pulse_pop_scale`) and `effects`
   (`click_burst`, `celebrate_colors`, `celebrate_count`, `done_badge`,
   `aura_style`, `show_label_pill`, `pill_bg`, `pill_text`, `impression_overrides`).
3. **Level 3 — Bring-Your-Own-Agent PNG Sprite (`body_shape: "custom_sprite"`)**
   Replace the entire agent silhouette with your own transparent PNG mascot or
   original artwork (`sprites.idle` plus optional mood PNGs `work`, `look`, `happy`,
   `warn`) while automatically inheriting spring physics, idle/celebration hops,
   velocity squash-and-stretch, horizontal gaze flip (`flip_with_gaze`), multi-agent
   `parent_id` split sizing, click bursts, and done badges!
4. **Level 4 — OpenAI Codex Desktop Pet & Spritesheet Atlas Interop (`body_shape: "sprite_atlas"`)**
   Reuse ANY community **Codex Pet** (`pet.json` + `spritesheet.webp`/`.png`, v1 `8×9` or v2 `8×11` with 16-angle look directions) OR custom studio spritesheet directly — with **zero conversion** via `--skin codex:<pet-id>` / `$env:DCC_CUA_SKIN="codex:boba"`, OR import & upgrade it into a portable `dcc-cua.skin.v1` pack (adding harmonized colors, click bursts, celebration effects, DCC signal slots, and Chrome extension sync) via `import_codex_pet.py`!
5. **Level 5 — Declarative Dynamics & Custom FX Elements (`dynamics`, `fx_layers`, `custom_fx`)**
   Customize soft-body physics (`enter_style`, `exit_style`, `squash_intensity`, `squash_stiffness`, `vfx_scale`) and compose custom animated visual elements (`ring`, `star`, `orbiter`, `spark_burst`, `halo`, `scanline`, `badge_dot`, `diamond`) per impression/mood purely via JSON. Read [references/fx-extensibility.md](references/fx-extensibility.md).

## Codex Desktop Pet Interop (Direct & Import)

### Option A — Use any installed Codex pet directly (zero conversion)

```powershell
# List all Codex pets installed in ~/.codex/pets
python skills/cua-skin-authoring/scripts/import_codex_pet.py --list

# Run directly with dcc-buddy-daemon over Maya / Blender / Houdini / 3ds Max / Desktop:
dcc-buddy daemon --skin codex:boba
# Or point directly at any pet.json or pet folder:
dcc-buddy daemon --skin "$env:USERPROFILE\.codex\pets\boba\pet.json"
# Or set via env:
$env:DCC_CUA_SKIN = "codex:boba"
```

### Option B — Convert & upgrade a Codex pet (or custom spritesheet) into a portable `dcc-cua.skin.v1` pack

```powershell
python skills/cua-skin-authoring/scripts/import_codex_pet.py boba `
  --burst stars --celebrate confetti_hop --done-badge check_orb `
  --output .dcc-mcp/cua-skin.json
```

*(Also supports arbitrary studio spritesheets via `--from-sheet my-sheet.png --cols 8 --rows 4` and lightweight non-embedded output via `--external-png`.)*

## One-Command Scaffolding (`init_skin.py`)

### Bring your own PNG mascot in one command

```powershell
python skills/cua-skin-authoring/scripts/init_skin.py `
  --id "studio.my-agent" `
  --name "My Studio Bot" `
  --from-image path/to/my-agent.png `
  --primary "#FF6B4A" --secondary "#D9482B" `
  --idle bouncy_hop --celebrate sparkle_rise --burst stars --done-badge star_orb `
  --output .dcc-mcp/cua-skin.json
```

Optional per-mood PNG overrides: `--work-image`, `--look-image`, `--happy-image`, `--warn-image`.

### Scaffold a customized parametric companion

```powershell
python skills/cua-skin-authoring/scripts/init_skin.py `
  --id "studio.orb-cyan" `
  --name "Studio Orb" `
  --template orb `
  --idle figure8_float --celebrate ring_burst --burst rings --done-badge halo_ring `
  --output .dcc-mcp/cua-skin.json
```

## Validate & Inject (Zero Recompile)

1. Validate any skin JSON (including PNG header/size/dimension bounds and eye contrast):

```powershell
python skills/cua-skin-authoring/scripts/validate_skin.py path/to/my-skin.skin.json
```

2. Only for an authorized dispatch, activate via a supported override (industry-standard 5-tier precedence, highest first):
   - **CLI flag**: `dcc-buddy daemon --skin my-skin` (and `dcc-buddy-daemon --skin path/to/my-skin.skin.json`)
   - **Environment variables**: `DCC_CUA_HOME` (default `~/.dcc-cua`), `DCC_CUA_CONFIG`, `DCC_CUA_SKIN_JSON`, `DCC_CUA_SKIN_PATH`, `DCC_CUA_SKIN`, `DCC_CUA_SKIN_PATHS`, `DCC_CUA_CODEX_PETS_DIR`, `DCC_CUA_CURSOR_SCALE`, `DCC_CUA_FONT_SCALE`, `DCC_CUA_ADAPTIVE_RESOLUTION`, `DCC_CUA_REFERENCE_HEIGHT`, `DCC_CUA_DOCK`
   - **Workspace config**: `.dcc-mcp/cua-config.json` (schema [`docs/schemas/cua-config-v1.schema.json`](../../docs/schemas/cua-config-v1.schema.json)) or drop-in `.dcc-mcp/cua-skin.json`
   - **Unified User Home config**: `$DCC_CUA_HOME/config.json` (default `~/.dcc-cua/config.json`, managed via `dcc-cua config init|set|show|skins`, searching `$DCC_CUA_HOME/skins/` & `$DCC_CUA_HOME/pets/`)
   - **Live NDJSON / Browser hot-swap**: `{"configure": {"skin": { ... }, "cursor_scale": 1.1, "font_scale": 1.05}}` or `{"configure": {"skin_name": "codex:miku"}}`

## Guardrails

- **Security & Size Caps (Fail-Closed)**: Custom sprites only accept bounded
  `data:image/png;base64,...` (`<= 256 KiB` encoded, `<= 256x256` px) or safe
  relative `.png` files beside `cua-skin.json` (inlined automatically at load
  time). Remote HTTP URLs and `..` path traversal are always rejected.
- **Zero Dark Halo**: Keep `geometry.zero_halo: true` and use clean transparent
  edges on PNG sprites so agents blend seamlessly over dark DCC viewports and
  light web pages alike.
- **Eye Readability**: For parametric shapes, maintain `>= 3.0:1` eye/pupil contrast.

## References

- Full field reference, motion/effects tables, and precedence: [references/skin-contract.md](references/skin-contract.md)
- Complete 22-state Voxy cursor impression & signal-slot catalog: [references/cursor-impressions.md](references/cursor-impressions.md)
- Formal JSON Schema: [docs/schemas/swarm-skin-v1.schema.json](../../docs/schemas/swarm-skin-v1.schema.json)
- Starter custom PNG agent example: `assets/skins/custom-agent-sprite.skin.json` in `dcc-buddy`
