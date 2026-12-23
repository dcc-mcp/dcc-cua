---
name: dcc-model-quality
description: Audit 3D models, characters, props and complete scenes across DCC applications with full 360-degree video and per-angle silhouette checks. Use for topology, normals, hard and soft edges, UV mirrors and tangents, shader or normal-map handoff, intersections, lighting, saving and cross-application acceptance.
license: MIT
metadata:
  dcc-mcp:
    dcc: multi
    layer: workflow
    version: "1.1.0"
---

# Audit an editable model before refinement

Before refinement, complete the [baseline movie and per-angle review](#full-orbit-review-for-every-3d-model-and-scene). For a new asset establish a first complete version, then review it before corrections.

Start with the failure visible at delivery size. Match front, side and three-quarter proportions to an identified reference. Mark the largest silhouette error, a contact or construction error and a surface defect, if present. Fix the highest-impact one first. Capture the current cage, shaded model and camera before editing a working copy.

1. **Freeze the acceptance contract.** Record application and renderer versions, the expected open or closed topology, UV set and UDIM scope, material set, tangent-space normal-map convention, intentional UV mirrors or stacks, texture color spaces, lighting rig, camera and output size. A check outside the exporter's proven scope is `unavailable`, not passed.
2. **Construct the form and normals.** Identify rigid pieces, flexible panels and real joints. Follow a fastener or strap through its attachment. Check degenerate faces, non-manifold edges and vertices, winding direction and outward face normals before relying on subdivision. Compare the cage and preview at the delivered level. Put support loops where a specific radius, silhouette or recess needs them.
3. **Inspect hard and soft edges.** Check the native edge or crease state and the evaluated corner normals at grazing highlights. A portable OBJ can expose split corner normals but cannot prove the original DCC hard/soft edge state. Preserve that evidence in the editable source and a reopened native receipt.
4. **Read the UVs on the object.** Use a directional checker or letters at the intended density. Declare mirrors, stacks, tiling and UDIMs before interpreting overlaps. For intentional mirrors, require an explicit contract and pass only the documented OBJ face lines through `--allowed-mirrored-uv-lines`; the report still counts every reversed triangle. Measure distortion and clearance on prominent parts as well as the whole atlas. Inspect a reduced mip.
5. **Pair shader and tangent space.** Verify the correct normal-map channel convention and tangent basis, normal texture color space, base-color and ORM assignments, UV set names and material-to-face assignments in the native scene. A green-channel convention or tangent basis that cannot be read back is `unavailable`; do not infer it from a preview.
6. **Prove contacts and clipping.** Check intended contacts separately from unintended self-intersections and part interpenetration. Retain native intersection-analysis output and the camera view used for visual confirmation. A triangulated OBJ does not establish triangle-level intersection status in this skill.
7. **Light the delivered surface.** Compare the cage and final surface under a controlled environment plus a broad grazing light. Keep camera, lens, lights, exposure, color management, renderer and output fixed. Check silhouette, hard/soft normal breaks, normal-map detail and missing or inverted textures from more than the hero view.
8. **Verify the saved deliverable.** Reopen the editable file and, where supported, the receiving application. Recheck the same contract and lighting rig. Review the back and attachment close-ups. Record remaining defects and every unavailable check. A finite count of quads, a smooth preview or a texture preview alone cannot establish the result.

## Full orbit review for every 3D model and scene

1. **Render a baseline movie first.** Reopen the actual deliverable. Freeze the evaluation pose, lighting, lens, camera height, framing, exposure and scale. Use a full 360-degree turntable per asset and an unobstructed camera orbit around the complete assembled scene. Keep real scenery, floor, occluders and back faces enabled. Include a separate object pass for anything hidden in the assembled view. Never substitute a screen-space rotation. Start at the documented front, distribute frames uniformly, and record the last-to-first seam.
2. **Decode that finished video.** Use FFprobe to check duration and decoded frame count. Compute SHA-256 over each source asset at render time and over the entire finished movie separately. Keep the source and movie digests, camera settings and frame range in the render manifest. Recompute and compare them before extracting views and for each repair pass. Reject stale evidence. Use FFmpeg on the encoded movie to extract at least twelve views from 0° through 330° at 30° intervals. Omit a duplicate 360° endpoint. Inspect 90° and 270° at full resolution and compare each angle to the reference and previous version. For example, a 72-frame movie gives frames 0, 6, …, 66 at 30-degree intervals. Keep labeled sheets and the video. Add close-ups at ambiguous angles.
3. **Review each angle against its reference.** Align the foot or base, scale and camera before comparing contours. Check crown and hair volume, face projection, limb separation, grip and attachment contacts, edge thickness, surface penetration, missing geometry, normals and negative space. For scenes check wall thickness, scenery seams, ground contact, backing, lighting continuity and foreground occlusion. Record each angle, defect, change and residual risk. If the reference lacks a reverse view, mark the judgment as inferred.
4. **Repair and replay.** Change the relevant geometry, rig or layout, then save and reopen. Re-render the same full orbit, extract the same frames from the new encoded movie and compare before and after. Recheck the original hero shot, animation extremes and target export. Keep prior evidence separate. A stale digest, missing turn, unchecked angle or inaccessible receiver leaves that check pending.

Use the [portable audit and host evidence](references/host-tools.md) for the exact checks. In the portable triangulated-OBJ report, indexed exchange topology, winding, closed-shell orientation, OBJ corner-normal evidence and the declared UV mirror policy are machine-checkable. Native hard/soft edge identity, tangent conventions, shader execution, controlled lighting and triangle intersections must come from the host. A native pass cannot replace the portable UV audit, and the portable report cannot certify unavailable native behavior.

For a showcase, retain the reference and its provenance, the original cage and result, a shaded A/B, edited wireframe, checker and UV layout. Label each stage by how it was produced (native controls, scripted geometry, or read-only inspection). Record application, scene and task identities, active edit time and verification time separately. Show actual input and visible acknowledgments when demonstrating CUA.

For application UI use scoped project dcc-cua through the DCC-MCP
`ui-control` route (see the canonical
[dcc-cua install guide](https://github.com/dcc-mcp/dcc-cua#install-and-enable-the-official-cli)
for setup). Report `provider=dcc-cua runtime=<version> pid=<PID> hwnd=<HWND>`
for the authorized target before the first observation or input. If the route
or any binding is missing, stop UI work and report the gap. Never switch to a
generic browser or desktop controller. Record real demonstrations with
StageCut on the same target. Keep raw footage, timestamps and matching
readback separate from illustrative overlays or replay.

Bind the exact authorized document before input. Use bounded sequences for known native operations and checkpoints at selection, mode or document changes. Plan independent parts concurrently and coordinate shared focus, selection and modifiers. Preserve the user's chosen authoring method. Maya, Blender, 3ds Max and Houdini receipts can establish different checks, so record the host and tool used rather than treating one application's result as universal.
