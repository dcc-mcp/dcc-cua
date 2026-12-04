# Swarm Companion & Multi-Agent `swarm-cursors`

Single-responsibility reference for DCC-CUA's built-in unified Swarm Companion,
automatic interaction VFX, configuration, and explicit multi-agent showcase streams.

## Built-in Default Companion (Single-Agent Sessions)

Every scoped window session (`ControlBanner` + `WindowSession` on native desktop, and
paired browser tabs via `BrowserSwarmOverlay`) automatically attaches the unified
**Swarm Companion** (Voxy / custom skin / Codex Pet) by default:

- Replaces both the legacy upstream mouse cursor (`DCC_CUA_LEGACY_CURSOR=1` opt-in) and
  the legacy top-center gray text banner (`DCC_CUA_LEGACY_BANNER=1` opt-in).
- Dynamically syncs the PID-locked target border color to the active Agent / skin accent.
- Keeps native VLM captures clean via `WDA_EXCLUDEFROMCAPTURE`.
- Quick metadata probes (`list`, `apps`, `doctor`) remain silent/headless.
- Configure globally with:
  ```powershell
  dcc-cua config set --companion auto   # auto (default) | always | off  (or DCC_CUA_COMPANION)
  dcc-cua config set --skin voxy        # voxy | mint | ember | violet | orb | prism | codex:<pet-id> | path.skin.json
  ```

## Auto-Triggered Interaction VFX & State Machine

- **Safe-Zone Autonomous Behavior**: latches onto the window edge; on fullscreen/maximized/topmost
  windows rests and gently patrols inside a non-obstructing top safe zone (`Patrol` → `Wait`
  3-dot orbit → cozy long-wait `Sleep` with floating `zZz`).
- **Action Telemetry**: gaze tracking (`look_at`), projected dotted route preview, click
  laser ray + shockwave (`click_ray_target`), elastic drag tether + tension beads (`Drag`),
  press-and-hold `0→100%` radial charge ring (`Hold`), text-box latch + blinking neon caret
  + keystroke sparks (`Type`, strictly never echoing raw typed text/secrets), external web
  radar waves (`Web`), cross-window directional portal warp-in (`SwitchWindow` + `portal_from`),
  cartoon sweat droplet (`Warn`), and natural rotating micro-thought bubbles (`thought`).
- **DCC Ecosystem VFX**: articulated FK/IK bone chain & weight-paint halo (`rig`), dancing `[  ]` render buckets (`render`), swirling fluid/particle solver vortex (`sim`), 4×4 UV checkerboard (`uv`), glossy Lookdev material sphere (`shader`), and sweeping golden timeline diamonds (`keyframe`).
- **Exaggerated Creative & Safety VFX**: viscous molten puddle + gravity drips (`liquify`), multi-stage comic blast + 14 ballistic shards + smoke (`explode`), red-amber hexagonal laser forcefield + animated padlock + horizontal bump shake (`permission`), and RGB chromatic split + electric arcs (`glitch`).
- **Soft-Body Dynamics & 5-Phase Lifecycle**: 2nd-order squash-and-stretch springs (velocity stretch + braking jello wobble), **Entering** (ballistic drop + landing squash + dust spark ring) → **Working** → **Waiting / Sleep** → **Completing** (bounce + confetti + `✓`) → **Exiting** (anticipation crouch → hyper-stretch supernova star pop + border dissolve).

## Explicit Multi-Agent Hives & OBS Showcases

Reserve manual `dcc-cua swarm-cursors --window-id <HWND> [--capture-visible]` strictly for
multi-agent hives (`parent_id` splits), custom 3D-to-2D telemetry streams, or showcase video
recordings (`--dock frame` breathing border by default; `--dock hud|feed|off` opt-in).
