# Qualify a hard-surface modeling technique

Use a small part from the intended asset. A backpack hose grip can test repeated
ribs and a continuous sleeve. A separate buckle, removable plate or zipper
tooth should retain its own joint or object boundary.

## Keep the comparison attributable

1. Freeze dimensions, camera, lighting, material, source geometry and final
   framing. Write down the requested edit and the measurable result.
2. Build the baseline, change only the repeat mechanism, change only the seam,
   then combine both changes. Save all four scenes and reopen them in a fresh
   host. Keep the recorded feature independent of the initial appearance.
3. Check evaluated geometry and editability. For repetition, change the count
   after reopening and check that the sleeve stays fixed. For a continuous
   surface, check seam location, connected components, boundary edges, face
   winding and adjacent face normals. A deliberate crease has its own target
   angle.
4. Keep a rule in the production skill when its predicted change appears in
   the single-variable test. Record host version, inputs and counterexamples.
   Measure host startup, native edits and visible frame updates separately.

## Repeatable Blender example

From the installed skill directory, choose a new output directory with a
writable parent. The first command creates four native scenes. The second
starts a new Blender process, verifies the saved scenes, changes the count in
memory and writes `verified.json`. Add `--render` after the output path in
the second command to produce three images with the same camera and lighting.

```sh
blender --background --factory-startup --disable-autoexec --python-exit-code 1 --python scripts/blender_sleeve_comparison.py -- build ./sleeve-check
blender --background --factory-startup --disable-autoexec --python-exit-code 1 --python scripts/blender_sleeve_comparison.py -- verify ./sleeve-check
```

| Change | Native operation | Readback on Blender 5.1.1 |
| --- | --- | --- |
| Repeat count | Use an Array modifier with a constant axial offset. Change `count` from 6 to 9. | Both six-rib versions evaluate to the same 4,608 rib triangles. The count edit produces nine ribs with the original sleeve geometry. |
| Continuous seam | Weld only the coincident inner and outer loops using `bmesh.ops.remove_doubles`. For separated loops, construct the bridging faces first. | The 48-sided sleeve changes from two components and 192 boundary edges to one component and zero boundary edges. All 96 joined seam edges have aligned incident face normals. |

The four cases compare the same initial triangle positions at five decimal
places. The example uses separate circular grip ribs. A screw thread would
require a pitched helix and its own continuity check.

## Using the ideas in another host

Look up the active adapter's `mesh-ops` recipe and its argument schema.
Identify the modeling unit and the intended seam selection before choosing
a weld threshold. Maya exposes `polyMergeVertex`. 3ds Max Editable Poly
exposes `polyop.weldVertsByThreshold` with the object's vertex weld threshold.
Run the four cases in that host before claiming equivalent behavior. For a
repeated feature, verify what changes when the artist edits count, spacing
or the source feature. Linked copies alone establish reuse of shape.

## Sources

The repetition choice follows the [Blender Production Router](https://github.com/XliuXjianX/blender-production-skills/blob/0da972636c85598bebfb3080cf7768d01b41cf99/blender-production-router/SKILL.md).
The seam test follows [Direct Surface Modeling](https://github.com/XliuXjianX/blender-production-skills/blob/0da972636c85598bebfb3080cf7768d01b41cf99/blender-direct-surface-modeling/SKILL.md).
For silhouette and scale reviews, see [Prop Artist](https://github.com/arjun988/blender-skills/blob/904f095d8f36a6e72adaebb08d07f884a074743d/.claude/skills/prop-artist/SKILL.md).
For a separate highlight review on Maya, see [Scenario Maya Modeling](https://github.com/scenario-labs/skills/blob/3c4d18cd0be2e5280a5accebfeef9ddc98b9a15b/skills/dcc/maya/scenario-maya-modeling/SKILL.md).
Native command references are the [Blender Array modifier](https://docs.blender.org/api/main/bpy.types.ArrayModifier.html), [Blender BMesh operations](https://docs.blender.org/api/current/bmesh.ops.html), [Maya Merge Vertex](https://help.autodesk.com/cloudhelp/2026/ENU/Maya-Tech-Docs/CommandsPython/polyMergeVertex.html) and [3ds Max Editable Poly weld methods](https://help.autodesk.com/cloudhelp/2023/ENU/MAXScript-Help/files/3ds-Max-Objects-and-Interfaces/Editable-Meshes-Splines-Patches/Editable_Poly/Editable_Poly-Methods/GUID-B801F6E2-FCA6-43CF-A736-B7C157135A65.html).
