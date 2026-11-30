# Audit backpack topology and UVs

Use this check before declaring the main shell ready for subdivision or a UV
handoff. Run the native commands inside Maya, then inspect the saved scene.
The verifier reads evaluated geometry and UV data. It does not publish source
assets or make an editable paint-over.

## Judge the longitudinal cage

Keep rings and longitudinal edges continuous through shoulders, waist changes
and front-panel transitions. At an end cap, use grid corners that align with
the side rows and place the UV seam on an existing topology edge. This keeps
the cap boundary, subdivision cage and UV boundary attributable to the same
corners.

For each polygon, divide its longest 3D boundary edge by its shortest 3D
boundary edge. Space the main shell in world units, then report the P95 of
those ratios weighted by polygon area. Area weighting keeps a dense cap or a
small buckle from hiding long body faces. Inspect the P95 and the contributing
faces along the height before changing ring counts.

The latest private main-shell revisions measured with this method improved
from the first value to the second value. The scene files and textures remain
private.

| Design | Area-weighted face-aspect P95 before | After |
| --- | ---: | ---: |
| Ridge | 3.6 | 2.0 |
| Metro | 4.6 | 1.8 |
| Field | 18.3 | 2.0 |

These readings describe topology after cleanup. They are not UV approval.

## Run the triangulated audit

Select only meshes that share the same UV atlas and intended UDIM range. Save
the scene, then run the verifier from the installed skill directory with Maya's
batch Python. The verifier opens that saved file before auditing:

```sh
mayapy scripts/maya_uv_verify.py --scene absolute/path/to/pack.ma --meshes PackShell Harness --uv-set uvMain --resolution 2048 --padding-pixels 16 --output uv-audit-baseline.json
```

The first process writes `uv-audit-baseline.json`. In the reopened process,
write `uv-audit-reopen.json` so both reports remain available for comparison.

Pass every transform in the intended atlas. Use `--all-visible` only when every
visible mesh in the saved scene belongs to that atlas and its UDIM range. If the
audited transforms include a reference, use `--scene` and add
`--load-references`. Without that flag an `--all-visible` audit reports an
incomplete scope when actual reference nodes remain unloaded. Script nodes stay
disabled while the scene opens.

The report uses Maya `MFnMesh.getTriangles()` and `getAssignedUVs()`. Eligible
native triangles contribute to per-mesh area-weighted percentiles for the UV
Jacobian's 2D singular-value ratio and UV-derived texel density at the chosen
resolution. Faces without assigned UVs and degenerate triangles are excluded
from percentile inputs and retained as failing diagnostics.

The verifier checks positive-area overlap among triangles within each mesh and
across all selected meshes. It applies the requested padding to three separate
boundaries: between different meshes, between different UV islands on the same
mesh, and between every chart and its UDIM tile edge. UV island continuity is
derived from shared 3D edges whose endpoint UV indices match, so adjacent faces
in one continuous island do not count as a padding violation. The report keeps
the same-mesh island and tile-margin counts separate from cross-mesh clearance.

The report also includes UV bounds from assigned UVs, positive-area UDIM
occupancy, missing or degenerate triangles, triangles that cross tile
boundaries and the area-weighted P95 face aspect for each mesh. Positive-area
overlap, native `polyUVOverlap`, all three padding scopes, tile crossings,
negative UV orientation and collapsed topology fail the automated gate.
Threshold flags can turn the cage, Jacobian or texel-density spread into a
failing gate. The scan supports UDIM columns 0-9 and rows 0-99, which includes
extended rows such as tile 1101.

Review every warning with the intended seam layout. Mirrored or shared islands
need an explicit production reason. Treat a report that never says
`"final_uv_verified": true` as an automated audit awaiting the visual check.

## Texture and reopen checks

Assign a checker map independently to each intended UDIM at the production
resolution, inspect it and save that checker assignment in the scene. Run the
verifier on that saved file with `--output uv-audit-baseline.json`. Reopen the
same file, repeat the audit without saving further edits, and write
`--output uv-audit-reopen.json`. Compare topology, UV bounds and scene hash
across both runs. Inspect the body, pockets, harness, webbing and
small hardware at the same texel density. Check stretch direction, rotated
islands, visible seam drift and padding at shell boundaries. Confirm that
charts stay inside their declared UDIM range and leave at least the requested
pixel gutter after texture filtering. Report final UV status only after both
reports pass for the intended mesh set, the texel-density spread is accepted
and every UDIM has a checker check.

## Maya references

- [Triangulated mesh data](https://help.autodesk.com/cloudhelp/2025/ENU/MAYA-API-REF/py_ref/class_open_maya_1_1_m_fn_mesh.html)
- [UV overlap command](https://help.autodesk.com/cloudhelp/2026/ENU/Maya-Tech-Docs/CommandsPython/polyUVOverlap.html)
- [Triangulate command](https://help.autodesk.com/cloudhelp/2026/ENU/Maya-Tech-Docs/CommandsPython/polyTriangulate.html)
