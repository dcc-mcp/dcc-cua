# Voxy Cursor Impressions & Signal-Slot Catalog

DCC adapters (Maya, Blender, Houdini, 3ds Max, ZBrush, Nuke) and Browser agents
drive companion impressions through the typed `signal` slot on any
`dcc-cua.swarm-cursor.v1` event — zero renderer code required in the host app.

## 1. Mother-to-Sub-Agent Swarm Split (`parent_id`)

Send `parent_id` when spawning specialist mini-cursors from Mother Voxy. The
renderer spawns each child at Mother Voxy's live position and uses `smin`
metaball fusion + spring physics to peel them apart smoothly:

```json
{"agent_id":"voxy_mother","name":"Voxy","space":"window_px","x":640,"y":360,"radius":23}
{"batch":[
  {"agent_id":"voxy_subd","parent_id":"voxy_mother","name":"SubD","role":"smooth","space":"window_px","x":480,"y":300,"signal":{"domain":"dcc","impression":"smooth","subd_level":3,"modifier":"subsurf","badge":"SubD 3"}},
  {"agent_id":"voxy_mod","parent_id":"voxy_mother","name":"Bevel","role":"modifier","space":"window_px","x":490,"y":440,"signal":{"domain":"dcc","impression":"bevel","subd_level":1,"modifier":"bevel","wireframe":true,"badge":"Bevel 0.2"}},
  {"agent_id":"voxy_sym","parent_id":"voxy_mother","name":"Mirror","role":"sculpt","space":"window_px","x":790,"y":360,"signal":{"domain":"dcc","impression":"mirror","symmetry":true,"intensity":0.7,"badge":"Mirror X"}}
]}
```

## 2. Complete Signal-Slot Impression Matrix (22 States)

| Domain | `impression` | Key Signal Fields | Live Visual Behavior on Voxy |
| :--- | :--- | :--- | :--- |
| **Base** | `idle` | — | Soft `SubD-3` puff, gentle breathing, slow drifting shoulder voxels |
| **Base** | `pointer` / `select` | — | Balanced `SubD-2` cube, eyes track target |
| **Base** | `grab` | velocity | Directional spring stretch + trailing pixel lag |
| **Base** | `click` | `effect: "pulse"` | Tight `SubD-1` precision cube + cyan ripple / 4-voxel burst in browser |
| **Base** | `type` | — | Tight cube + blinking vertical `#E9F6FB` text caret beside Voxy |
| **Base** | `wait` | — | 3 tiny cyan voxel squares orbiting around Voxy |
| **Base** | `done` | `mood: "happy"` | Adorable `^^` happy eyes + emerald completion dot |
| **Base** | `warn` | `mood: "warn"` | Amber outline pulse + alert state |
| **DCC Modeling** | `smooth` | `subd_level: 0..3`, `wireframe` | **Live Subdivision morph**: `0` = crisp cage + corner brackets → `3` = plush rounded SubD puff |
| **DCC Modeling** | `sculpt` | `intensity: 0..1` | Concentric pulsing brush radius aura scaled by `intensity` |
| **DCC Modeling** | `bevel` | `modifier: "bevel"` | Crisp 45° luminous corner chamfer accents + `SubD-1` tight silhouette |
| **DCC Modeling** | `extrude` | `modifier: "extrude"` | Directional pull arrow extending from Voxy's face edge |
| **DCC Modeling** | `mirror` | `symmetry: true` | Dashed vertical mirror plane + translucent reflected ghost mini-voxel |
| **DCC Modeling** | `array` | `modifier: "array"` | 2 translucent trailing echo voxel copies fanning behind Voxy |
| **DCC Modeling** | `boolean` | `modifier: "boolean"` | Dashed amber subtraction corner cutout indicator |
| **DCC Rig/Lookdev** | `rig` | `crown: "joint"` | Cyan rigging joint orb + precision cross reticle |
| **DCC Rig/Lookdev** | `uv` | `modifier: "uv"` | Cute 2×2 ice/navy UV checkerboard tile hovering at top-right |
| **DCC Rig/Lookdev** | `light` | `modifier: "light"` | Soft warm studio key-light directional rays |
| **DCC Rig/Lookdev** | `render` | `progress: 0..1` | Animated horizontal cyan scanline sweep across Voxy's face |
| **DCC Sim** | `sim` | velocity | Energetic bounce + velocity squash-and-stretch |
| **Browser** | `scroll` | — | Velocity tilt + clean scroll badge |
| **Browser** | `extract` | `highlight_rect` | Horizontal DOM scan beam + magnetic element outline + 4-voxel burst |

## 3. Adapter Integration Example (Maya / Blender Python)

```python
# Emit whenever a DCC tool modifies Subdivision or adds a modifier:
send({
    "agent_id": "voxy_modeler",
    "name": "Voxy",
    "role": "smooth",
    "space": "window_px",
    "x": screen_x,
    "y": screen_y,
    "signal": {
        "domain": "dcc",
        "impression": "smooth",
        "subd_level": 2,          # Maya displaySmoothMesh / Blender Subsurf level
        "modifier": "subsurf",
        "symmetry": True,
        "wireframe": False,
        "intensity": 0.75,
        "badge": "SubD 2 · Mirror",
    },
})
```
