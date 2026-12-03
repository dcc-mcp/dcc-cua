# Extensible Dynamics & Declarative Custom FX Layers (`dcc-cua.skin.v1`)

Single-responsibility reference for customizing companion physics feel (`dynamics`),
conditional decorative FX layers (`fx_layers`), and live per-event elements (`custom_fx`)
purely via JSON — with zero Rust or TypeScript code changes.

## 1. Tunable Soft-Body Dynamics (`skin.dynamics`)

Add an optional `"dynamics"` object to any `dcc-cua.skin.v1` skin pack:

```json
{
  "dynamics": {
    "enter_style": "ballistic_bounce",
    "exit_style": "supernova_pop",
    "squash_intensity": 1.25,
    "squash_stiffness": 210.0,
    "squash_damping": 13.5,
    "recoil_intensity": 1.0,
    "vfx_scale": 1.0,
    "braking_wobble": true
  }
}
```

- `enter_style`: `"ballistic_bounce"` (default drop + landing squash + dust ring) | `"portal_warp"` | `"pop_in"` | `"liquify_rise"` | `"none"`
- `exit_style`: `"supernova_pop"` (default crouch + stretch + 4-point star burst) | `"shrink_fade"` | `"explode_out"` | `"melt_away"` | `"none"`
- `squash_intensity`: `0.0..=2.0` (`0.45` crisp CAD feel, `1.0` default, `1.6+` exaggerated cartoon)
- `squash_stiffness` (`60..=420`), `squash_damping` (`6..=36`), `recoil_intensity` (`0..=2`), `vfx_scale` (`0..=2`)

## 2. Declarative Custom FX Layers (`skin.fx_layers` & `event.custom_fx`)

Attach up to 8 conditional visual layers in a skin pack (`fx_layers`) or up to 6 live
per-event elements (`custom_fx`) using composable primitives:

```json
{
  "fx_layers": [
    {
      "when_impressions": ["render", "sim"],
      "when_moods": ["work"],
      "element": {
        "shape": "diamond",
        "motion": "orbit",
        "layer": "foreground",
        "color": "#FACC15",
        "radius_ratio": 1.55,
        "speed": 2.0,
        "count": 4,
        "opacity": 0.9,
        "offset": [0.0, 0.0]
      }
    }
  ]
}
```

| Field | Supported Values / Bounds |
|---|---|
| `shape` | `"ring"` \| `"star"` \| `"orbiter"` \| `"spark_burst"` \| `"halo"` \| `"scanline"` \| `"badge_dot"` \| `"diamond"` |
| `motion` | `"static"` \| `"pulse"` \| `"orbit"` \| `"rise"` \| `"sweep"` \| `"flash"` |
| `layer` | `"foreground"` (default) \| `"background"` |
| `color` | Optional `#RRGGBB` (falls back to active Agent color; non-hex inputs fail closed) |
| `radius_ratio` | `0.15..=3.2` (relative to companion radius) |
| `count` | `1..=16` instances (`orbiter`, `spark_burst`, `diamond`, `star`) |
| `speed` / `opacity` | `speed: 0.1..=8.0`, `opacity: 0.05..=1.0` |
| `offset` | `[dx, dy]` in `-4.0..=4.0` companion-radius units |
| `when_impressions` / `when_moods` | Optional match filters (omit or leave empty to always render) |
