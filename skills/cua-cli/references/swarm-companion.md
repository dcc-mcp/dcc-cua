# Swarm Companion & Multi-Agent `swarm-cursors`

Single-responsibility reference for DCC-CUA's built-in unified Swarm Companion,
automatic interaction VFX, configuration, and explicit multi-agent showcase streams.

## 1. Built-in Default Companion (Single-Agent Sessions)

Every scoped window session (`ControlBanner` + `WindowSession` on native desktop, and
paired browser tabs via `BrowserSwarmOverlay`) automatically attaches the unified
**Swarm Companion** (Voxy / custom skin / Codex Pet) by default:

- **Replaces legacy indicators**: disables both the legacy upstream mouse cursor
  (opt-in only via `DCC_CUA_LEGACY_CURSOR=1`) and the legacy top-center gray text bar
  (opt-in only via `DCC_CUA_LEGACY_BANNER=1`) while keeping all native capture-exclusion
  and Escape safety invariants intact.
- **Dynamic Agent-colored PID border**: `DccCuaControlFrame` / `DccCuaExteriorControlFrame`
  (native) and `.frame-border` (Chrome MV3) dynamically follow the active Agent / skin
  accent color in real time.
- **VLM-safe by default**: native companion windows run with `WDA_EXCLUDEFROMCAPTURE` so
  agent screenshots stay clean while the human operator sees live visual companionship.
- **Quick metadata probes (`list`, `apps`, `doctor`)** stay silent/headless because they
  never open a window control session.

### Configuration

```powershell
dcc-cua config set --companion auto   # auto (default) | always | off  (or DCC_CUA_COMPANION)
dcc-cua config set --skin voxy        # voxy | mint | ember | violet | orb | prism | codex:<pet-id> | path.skin.json
dcc-cua config show                   # inspect effective layered config & provenance
dcc-cua config skins                  # list built-in presets, custom packs, and Codex pets
```

## 2. Automatic Interaction VFX & Game/Pet State Machine

| State / Trigger | Impression / Field | Visual Behavior |
|---|---|---|
| **Entering** | automatic on spawn | Elastic spring pop-in + fade-in + spawn ripple |
| **Cross-Window Warp** | `switch_window` + `portal_from` | Enters from directional window edge with luminous portal ring & motion streak (e.g. Maya main → Render View, or Maya → VS Code) |
| **Safe-Zone Patrol** | `patrol` + `safe_zone_patrol` | Latches onto window edge; on maximized/fullscreen/topmost windows rests & slowly patrols inside a non-obstructing top safe zone |
| **Gaze & Route Preview** | `look_at`, `path` | Eyes/head lock onto target; glowing dotted trajectory + traveling chevron ahead of moving companion |
| **Click Laser Ray** | `click` + `click_ray_target` | Companion perches near target and fires an agent-colored laser beam + impact star + double shockwave |
| **Elastic Drag** | `drag` + `rubber_band_from` | Anchor pin + glowing elastic tension cord + sliding tension beads |
| **Press-and-Hold Charge** | `hold` + `hold_progress` | Segmented `0% → 100%` radial charge progress ring + pulsing contact dot |
| **Text-Box Kinetic Typing** | `type` | Perches beside input field with blinking neon caret, glowing highlight box, and arcing keystroke sparks (**never echoes raw typed text or passwords**) |
| **Hotkey Combo** | `effect: "key_combo"` + `keys` | Keycap badge flash beside companion |
| **External Web Visit** | `web` | Expanding concentric network radar waves |
| **Waiting & Deep Sleep** | `wait` → `sleep` | Orbiting 3-dot halo (`> 1.8s` idle), transitioning smoothly into cozy floating `zZz` particles on long waits (`> 10s`) |
| **Flexible Micro-Thoughts** | `thought` | Short, natural rotating cartoon thoughts (avoiding stiff boilerplate like *"this is a long task please wait"*) |
| **Warning / Blocker** | `mood: "warn"` | Amber alert aura + cartoon sweat droplet |
| **DCC Rigging** | `rig` | Articulated FK/IK kite-diamond bone chain, glowing joint pivots & skin-weight heat halo |
| **DCC Bucket Rendering** | `render` | Dancing `[  ]` Arnold/Cycles-style render buckets + raytrace sweep scanline |
| **DCC Solver / Sim** | `sim` | 12 swirling FLIP/Pyro advection vortex particles with velocity trails & pressure rings |
| **DCC UV / Shader / Keyframe** | `uv` / `shader` / `keyframe` | 4×4 UV checkerboard with seam pins / glossy Lookdev Fresnel sphere / sweeping timeline with golden `◆` keyframes |
| **Exaggerated Liquify** | `liquify` | Soft-body viscous melt into a glossy puddle with falling gravity drips & elastic rebound on exit |
| **Exaggerated Explode** | `explode` | Overpressure puff → 12-point comic blast star, dual shockwaves, 14 ballistic gravity shards & smoke puffs |
| **Permission / Security Wall** | `permission` | Red-amber hexagonal laser forcefield + animated padlock + horizontal wall-bump recoil shake & sweat drops |
| **Glitch / Error** | `glitch` | RGB chromatic ghost split + horizontal scan-tear bars + crackling electric zig-zag arcs |
| **Dynamics Enter / Exit** | `Entering` → `Exiting` | Ballistic drop-in with landing squash & dust spark ring; anticipation crouch → hyper-stretch supernova star pop on exit |
| **Completion** | `done` | Celebratory bounce + voxel confetti + `✓` badge |

## 3. Explicit Multi-Agent Hives & OBS Showcases (`dcc-cua swarm-cursors`)

Reserve explicit `dcc-cua swarm-cursors` subprocesses for **multi-agent hives**
(Mother + split specialists via `parent_id`), **custom 3D-to-2D telemetry streams**, or
**video showcase recordings (`--capture-visible`)**:

```powershell
dcc-cua swarm-cursors --window-id <HWND> --capture-visible
```

- **Default chrome (`--dock frame`)**: skin-colored breathing 4-edge target border with no
  top-right status pill (`--dock hud` / `--dock feed` / `--dock off` are opt-in).
- **Fire-and-forget NDJSON stream** (never block core work on animations; let Rust spring-interpolate):
  - Move, gaze & thought: `{"agent_id":"lead","name":"Voxy","x":0.42,"y":0.55,"look_at":[0.20,0.40],"thought":"Sculpting ridge","mood":"work","verb":"Smooth","signal":{"domain":"dcc","impression":"smooth","subd_level":2}}`
  - Laser click / hold: `{"agent_id":"lead","x":0.38,"y":0.50,"click_ray_target":[0.44,0.54],"hold_progress":0.75,"signal":{"impression":"hold"}}`
  - Multi-agent split: emit sub-agents with `"parent_id":"lead","radius":19`
  - Complete & graceful exit: `{"agent_id":"lead","x":0.42,"y":0.55,"mood":"happy","effect":"pulse","signal":{"impression":"done"}}`, then `"remove":true`, pause `~400ms`, and send `{"cmd":"quit"}`
