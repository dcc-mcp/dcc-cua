# DCC Buddy / DCC-CUA Open Skin & Custom Agent Contract (`dcc-cua.skin.v1` / `dcc-buddy.skin.v1`)

Every built-in, community, or custom-sprite companion pack conforms to
`docs/schemas/swarm-skin-v1.schema.json` so native Rust overlays
(`dcc-buddy-daemon`), the Chrome extension Shadow DOM (`swarm-overlay.ts`), and
**DCC Buddy** (`dcc-mcp-desktop`) render the exact same agent identity,
choreography, and effects without recompilation. All new `motion`, `effects`, and
`sprites` blocks are optional (`#[serde(default)]`) so legacy v1 skin packs stay
100% compatible.

## Resolution Precedence

`dcc-buddy-daemon` (`renderer::swarm_cursors::resolve_skin_spec()`) resolves the active pack
in strict top-down priority:

1. CLI `--skin <preset|path|json>`
2. `DCC_CUA_SKIN_JSON` (inline `dcc-cua.skin.v1` JSON string)
3. `DCC_CUA_SKIN_PATH` (absolute or relative path to `.skin.json`)
4. `DCC_CUA_SKIN` (built-in alias `voxy` / `mint` / `ember` / `violet` / `blueprint` / `orb` / `prism` / `hexie` / `nody` / `goop`, or file path)
5. Workspace `.dcc-mcp/cua-skin.json`
6. User profile `~/.dcc-mcp/cua-skin.json`
7. Built-in official default: **`dcc-mcp.voxy`** (`voxy_subd`)

Runtime hot-swap: any live session (native NDJSON stdin or Chrome extension
`dcc_cua_swarm_cursor` message) can switch skins at any frame via:

```json
{"configure": {"skin": {"schema": "dcc-cua.skin.v1", "id": "studio.my-bot", "name": "My Bot", "body_shape": "orb_bot", "palette": {"primary": "#38BDF8", "secondary": "#6366F1", "eye": "#F0F9FF"}, "motion": {"idle_animation": "figure8_float", "celebrate_animation": "ring_burst"}, "effects": {"click_burst": "rings", "done_badge": "halo_ring"}}}}
```

## Core Fields

| Field | Type / Range | Default | Purpose |
| :--- | :--- | :--- | :--- |
| `schema` | `"dcc-cua.skin.v1"` | required | Contract version gate |
| `id` | `^[a-z0-9][a-z0-9._-]{1,63}$` | `"dcc-mcp.voxy"` | Stable machine identifier |
| `name` | 1..48 printable chars | `"Voxy (SubD Default Cube)"` | Display name in settings UI |
| `body_shape` | `voxy_subd` \| `hexie_protocol` \| `nody_bezier` \| `orb_bot` \| `diamond_prism` \| `custom_sprite` \| `goop_cat` \| `classic_pointer` | `"voxy_subd"` | Parametric 2D SDF silhouette OR user-supplied custom PNG sprite |
| `palette.*` | `#RRGGBB` (`primary`, `secondary`, `eye` required; `accent`, `navy`, `pupil`, `blush`, `tab`, `success`, `warn`, `swarm_palette`, `role_colors` optional) | DCC-MCP cyan/blue | Companion & multi-agent swarm palette |
| `geometry.*` | `subd_idle` (`0.08..=0.92`), `subd_work` (`0.08..=0.92`), `bevel_depth` (`0..=0.35`), `eye_style` (`voxel_square`\|`pill`\|`visor`), `breathing_amp`, `stretch_max`, `zero_halo` | Voxy SubD defaults | Analytic SDF shape & deformation tokens |
| `particles.*` | `kind` (`voxels`\|`vertex_node`\|`bezier_handles`\|`none`), `count` (`0..=4`), `orbit_speed` (`0..=8.0`) | `voxels`, `2`, `3.4` | Companion signature micro-particles |
| `swarm_split.*` | `mother_radius` (`12..=40`), `sub_agent_radius` (`10..=32`), `inherit_body_shape` | `23.0`, `18.5`, `true` | Multi-agent `parent_id` split hierarchy sizing |

## Declarative Motion & Choreography (`motion`)

| Field | Values / Bounds | Default | Purpose |
| :--- | :--- | :--- | :--- |
| `idle_animation` | `orbital_hover` \| `figure8_float` \| `bouncy_hop` \| `gentle_bob` \| `still` | `orbital_hover` | Resting idle animation loop |
| `celebrate_animation` | `confetti_hop` \| `ring_burst` \| `halo_spin` \| `sparkle_rise` \| `none` | `confetti_hop` | Completion choreography on `happy` / `done` |
| `hover_amp` | `0.0..=2.5` | `1.0` | Idle levitation amplitude multiplier |
| `hop_height` | `0.0..=2.5` | `1.0` | Idle/celebrate hop height multiplier |
| `gaze_strength` | `0.0..=2.0` | `1.0` | Eye & 2.5D head-turn strength toward `look_at` |
| `gaze_ticks` | `bool` | `true` | Directional gaze-lock ticks when `look_at` is set |
| `eye_catchlight` | `bool` | `true` | Specular white catchlight dot inside pupils |
| `focused_brows` | `bool` | `true` | Focused brows during grab/sculpt/rig/extrude |
| `blink_interval_secs` | `0.0..=12.0` (`0` disables) | `3.6` | Automatic natural eye-blink cadence |
| `spring_omega` | `8.0..=48.0` | `24.0` | Critically damped spring speed (lower = floaty, higher = snappy) |
| `pulse_pop_scale` | `0.0..=0.35` | `0.11` | Tactile scale pop impulse on click/action pulses |

## Declarative Effects & Impression Overrides (`effects`)

| Field | Values / Bounds | Default | Purpose |
| :--- | :--- | :--- | :--- |
| `click_burst` | `voxels` \| `rings` \| `sparks` \| `stars` \| `none` | `voxels` | Click/action pulse particle style |
| `celebrate_colors` | `0..=8` `#RRGGBB` hex colors | skin default | Custom celebration confetti / sparkle palette |
| `celebrate_count` | `0..=12` | `6` | Number of celebration particles |
| `done_badge` | `check_orb` \| `star_orb` \| `halo_ring` \| `none` | `check_orb` | Completion badge shown on `happy` / `done` |
| `aura_style` | `adaptive` \| `ring` \| `corners` \| `none` | `adaptive` | Signal-slot aura presentation policy |
| `show_label_pill` | `bool` | `true` | Show/hide floating agent label pill |
| `pill_bg` / `pill_text` | `#RRGGBB` | `#0B162A` / `#F8FAFF` | Custom pill background and text color |
| `impression_overrides` | `map<impression_or_modifier, { color?, badge?, radius_scale? }>` (max 32) | `{}` | Bind custom accent color, short badge label, and size multiplier (`0.5..=2.0`) to any signal impression or DCC modifier key |

## Bring-Your-Own-Agent Sprite Pack (`sprites`, for `body_shape: "custom_sprite"`)

| Field | Values / Bounds | Default | Purpose |
| :--- | :--- | :--- | :--- |
| `idle` | `data:image/png;base64,...` or relative `.png` path | required | Default agent mascot/logo sprite (`<= 256 KiB` encoded, `<= 256x256` px) |
| `work`, `look`, `happy`, `warn` | optional PNG data URI or relative `.png` path | falls back to `idle` | Optional per-mood sprite swaps |
| `flip_with_gaze` | `bool` | `true` | Horizontally mirrors custom sprite when looking left (`look_dx < -0.22`) |
| `accent_ring` | `bool` | `true` | Draws agent-colored ring halo behind sprite for multi-agent clarity |
| `scale` | `0.5..=2.0` | `1.15` | Visual sprite size multiplier relative to agent radius |

## Multi-Frame Animated Sprite Atlas & Codex Pet Interop (`sprite_atlas`, for `body_shape: "sprite_atlas"`)

| Field | Values / Bounds | Default | Purpose |
| :--- | :--- | :--- | :--- |
| `format` | `codex_v1` \| `codex_v2` \| `custom_grid` | `codex_v1` | Built-in row mapping (`codex_v1` = 8×9, `codex_v2` = 8×11 w/ 16-angle look) |
| `image` | relative `.png`/`.webp` path or `data:image/png\|webp;base64,...` (`<= 4 MiB`, `<= 4096x4096`) | required | Transparent spritesheet atlas |
| `cols` / `rows` | `1..=32` | `8` / `9` | Grid cell counts |
| `fps` | `1.0..=30.0` | `9.0` | Animation playback speed |
| `scale` | `0.5..=2.5` | `0.98` | Nimble cursor scale multiplier relative to agent radius |
| `accent_ring` | `bool` | `false` (auto on split sub-agents) | Subtle agent-colored ring halo behind pet |
| `states` | `map<state, { row, frames }>` (max 24) | Codex v1/v2 table | Custom row overrides (`idle`, `move_right`, `move_left`, `wave`, `happy`, `warn`, `wait`, `work`, `review`, `look_a`, `look_b`) |

**Codex Pet Ecosystem Resolution**:
- Passing `--skin codex:<pet-id>` (or `DCC_CUA_SKIN=codex:<pet-id>`) resolves `$CODEX_HOME/pets/<pet-id>/pet.json` or `~/.codex/pets/<pet-id>/pet.json` directly.
- Passing any Codex pet directory or `pet.json` path auto-detects `codex_v1` (8×9) vs `codex_v2` (8×11), harmonizes `palette.primary`/`secondary` from the pet's pixels, and layers `dcc-cua`'s signal slots, multi-agent split sizing, click bursts, and celebration effects right on top.

## Security & Visual Guardrails

1. **Fail-Closed Sprite Loading**: Remote URLs (`http://`, `https://`), absolute
   paths, `..` traversal, corrupt PNG headers, and images exceeding `256 KiB` or
   `256×256` px are rejected fail-closed; native fallback renders Voxy cleanly.
2. **Relative `.png` Auto-Inlining**: When loaded from a local file (e.g.
   `.dcc-mcp/cua-skin.json`), safe relative `.png` paths in `sprites.*` are read
   relative to the JSON's parent folder and converted to bounded `data:image/png;base64,...`
   so the resolved pack stays portable across IPC and Chrome Shadow DOM.
3. **Zero Dark Halo**: Native premultiplied bilinear blitting and `zero_halo: true`
   keep custom sprites and parametric companions crisp over dark DCC viewports
   and light web pages alike.
