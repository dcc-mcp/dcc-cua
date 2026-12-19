# Showcase sources

## Modeling recordings

These excerpts come from finalized OBS window captures of the applications
running the backpack workflows. Each asset uses a single continuous source
interval at 1× playback. The crop keeps the modeling viewport and removes the
title bars, surrounding panels and desktop. MP4s retain all 30 frames per second
in the selected interval, and the looping GIFs sample the footage at 10 fps.

| Workflow | Source size and duration | GIF source interval | MP4 source interval | Viewport crop `x, y, width, height` |
| --- | --- | --- | --- | --- |
| Blender, one scene with three logical lanes | 1958 × 1164, 10.633 s | [2.700–6.900 s](blender-modeling.gif) | [2.700–6.900 s](blender-modeling.mp4) | `108, 150, 1440, 792` |
| Maya, native mesh construction | 1984 × 1048, 37.433 s | [9.800–17.800 s](maya-modeling.gif) | [7.400–23.600 s](maya-modeling.mp4) | `154, 316, 1240, 464` |
| 3ds Max, serial shaded construction | 1674 × 888, 30.533 s | [9.800–18.800 s](3ds-max-modeling.gif) | [4.700–19.400 s](3ds-max-modeling.mp4) | `86, 204, 920, 404` |

Intervals use the source video clock and exclude the ending timestamp. The
Blender and Maya MP4s run from the empty work area to the built bags. The Maya
GIF starts after shell construction has begun. The 3ds Max MP4 shows three
successive builds, and its shorter GIF begins with the first bag already in view.
The Blender and serial Max recordings use the same three designs with 75, 78
and 77 parts. Max starts with zero objects. Each button click runs eight native
feature builders for one bag, including chamfered boxes, profile meshes and
splines. The saved Max scene contains 33 editable meshes, 138 chamfered boxes
and 59 splines across the three bags. Maya starts from native primitives and
applies face extrusions and bevels to a separate 41-mesh design. Its viewport
shows edges during construction. Blender uses studio lighting and material
colors. Model detail, viewport shading and the work per gesture differ.

The installed Max batch recipe reproduces the 41-part Maya comparison design.
These scripts call each host's native modeling API directly. DCC-MCP agents
can also look up the [shared mesh-ops recipes](https://github.com/dcc-mcp/dcc-mcp-core/tree/477d57e36fdff727373592bb939b238d80089198/skills/mesh-ops)
to discover canonical operations and adapter routes.

### Original OBS sources

| Workflow | SHA-256 |
| --- | --- |
| Blender | `4c8b41f33d47938a904b4111a86850daf7ca335fe5a9b3c2167223a1bf698230` |
| Maya | `c4f6dfdc48e192d3db03214a908c67605d6ffaa00049faaeb7f4addcd2ebd2de` |
| 3ds Max | `e74be956d7e2a695e0b158be8f86a8bc3f2116241f95ad4c41083fb2e204e46e` |

### Published excerpts

| Asset | Bytes | SHA-256 |
| --- | ---: | --- |
| [Blender GIF](blender-modeling.gif) | 491,919 | `93f3525073e47196cfb059ca985f5aa79f5d060a291df51e7b3d0e0b3cf9679d` |
| [Blender MP4](blender-modeling.mp4) | 120,025 | `05ff29d5dd3f0e7becaea8d5e1815d6b9136e03bdecb37af264a87f0e554fea4` |
| [Maya GIF](maya-modeling.gif) | 473,108 | `57452770c922183a3e1c084f337ea1487f3ef7275ffbceb629e5316ee1ddd81b` |
| [Maya MP4](maya-modeling.mp4) | 677,530 | `0bfe3cc1c72fe2a3ce13ddf52e3fe2d894d54c3dc7b15d5b029c3dadacf530a5` |
| [3ds Max GIF](3ds-max-modeling.gif) | 221,914 | `16d902825b5d9ceb6b88aeca7b7308fb5d947b78d5faf555bcdcf355c3f3332a` |
| [3ds Max MP4](3ds-max-modeling.mp4) | 154,398 | `3c369663f12867ba9c0aeee8e5404bd633a49e13347187a9cc1e31c2718deb66` |

## Pure Computer-Use Architectural Modeling in Blender (Antigravity + Gemini Neon Extra High + DCC-CUA + StageCut)

A standalone **100% pure Computer-Use** architectural modeling demonstration recorded in **Google Antigravity** with **Gemini Neon (Extra High)** invoking `dcc-cua` (`v1.33.0`, native Windows WGC capture + guarded physical input) and rendered with **StageCut** (`dusk` Studio Backdrop, camera pan/zoom, restrained spotlights, adaptive captions, 30 fps H.264).

- **Zero plugin / zero `bpy` scripting**: Built directly inside a live **Blender 5.1.1** window purely via guarded keyboard chords, numpad viewports, Edit-Mode curved/beveled mesh modeling, Auto-Smooth normals, and pointer drags — no `dcc-mcp-blender` bridge and no Python script execution.
- **Final verified geometry**: `126` architectural mesh objects, `157,330` vertices, `152,986` quad faces (`311,964` triangles), `0` runtime errors, verified with a 360° viewport orbit and wireframe/topology pass.
- **Native WGC & performance telemetry**: Verified via `scripts/measure_wgc_input.py` and documented alongside full protocol, microbenchmark, and shared-memory benchmarks in [`benchmarks/results/README.md`](../../benchmarks/results/README.md).

| Asset | Purpose | Bytes | SHA-256 |
| --- | --- | ---: | --- |
| [Animated highlight GIF](blender-architecture-pure-cua.gif) | 4× looping highlight of the 43 s StageCut showcase | 1,990,929 | `683f3201cec3bb06c9dc01b09c64dcfd67016ad5aa07e619b70c478949b6b229` |
| [Full StageCut showcase MP4](blender-architecture-pure-cua.mp4) | 43 s 1280 × 720 H.264 showcase (full modeling + 360° & wireframe check) | 2,163,428 | `993c9bc9bb3043dacf7b517e8d7624421436514b621c0d0e128ba58939ccb7b9` |
| [360° vs reference WebP](blender-architecture-pure-cua-360.webp) | Multi-angle render vs reference architectural silhouette | 162,746 | `ec34edcf81af8b6a03600ac83931c975be90780411cc98d7127aa3cd3ee55896` |
| Source full-bitrate StageCut MP4 (local master) | 43 s 1280 × 720 30 fps master | 13,989,352 | `f7345e9c83b843e7f30c4c3e133f52a7b286b0fc591dd7e05be769514c9cd8e6` |

## ImageGen interface reconstruction: a headphone product-video edit

- [Generated source PNG](kdenlive-headphones-workflow.png): 1672 × 941 pixels, 1,627,554 bytes; exact copy of the selected built-in ImageGen output.
- [README WebP](headphones-workflow-showcase.webp): same dimensions, 161,720 bytes; encoded at quality 90 with no crop or visual retouching.
- Source SHA-256: `c62c33089b8ce99143e2e21f193affd124c93636c62e538c142b6771f0f03560`.
- WebP SHA-256: `3d17a0fec8bc3e1365901e366c61775da27bb1f801ccd1e407943ec078b8541f`.
- [Complete prompts, reference chain and asset provenance](imagegen-provenance.json).

This is an **ImageGen interface reconstruction and workflow illustration**,
created on 2026-09-14. It depicts a headphone product-video edit with source
clips, a timeline, narration/music tracks and a portrait preview. It is not a
live recording, a captured application state, a permission receipt, an audit
record, or evidence that an operation or export completed.

### References and attribution

The Kdenlive layout comes from the project-owner screenshot preserved below.
ImageGen replaced its Solar System content with the headphone project, removed
the floating connection HUD and rebalanced panels for landscape framing.

The headphone design was first generated using an interface reference from the
**Blender Documentation Team, Blender Manual**,
[Window System Introduction](https://docs.blender.org/manual/en/latest/interface/window_system/introduction.html).
The [original reference image](https://docs.blender.org/manual/en/latest/_images/interface_window-system_introduction_default-screen.png)
is supplied under [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/),
as described in the [Blender Manual copyright notice](https://docs.blender.org/manual/en/latest/copyright.html).
ImageGen reconstructed neutral dark interface colours and replaced the cube
with an original headphone illustration; this Kdenlive image reuses that
generated headphone identity. The reference-derived PNG and WebP illustrations
in this section are also provided under CC BY-SA 4.0. Application marks and
third-party trademarks remain their owners' property and imply no endorsement.

## Kdenlive solar-system project

![Real Kdenlive solar-system project with separate music and narration tracks](kdenlive-solar-system.png)

- File: [`kdenlive-solar-system.png`](kdenlive-solar-system.png)
- Source: screenshot supplied by the project owner on 2026-09-14 for this public showcase.
- Dimensions: 3841 × 2281 pixels.
- Size: 1,427,788 bytes.
- SHA-256: `e16173506107d1742603facea3e180842ce7b819f2239ad4e92e4052ebe0dbb1`.
- Processing: exact copy of the supplied PNG; no cropping, retouching, or generated UI.

The screenshot shows the existing `solar-system` project in Kdenlive using the
Vertical HD 30 fps profile. Visible elements include scene markers, the vertical
project preview, an ambient music track, a Chinese female narration track, and
the DCC-CUA connected-state banner.

This is a still of the editor state. The control indicator is not evidence that
a particular input ran or an export completed. The screenshot is separate from
the bilingual DCC-MCP introduction video.
