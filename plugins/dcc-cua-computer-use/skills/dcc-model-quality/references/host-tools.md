# Tool choices and evidence

| Intent | Maya | Blender | 3ds Max |
| --- | --- | --- | --- |
| Compare editable cage and smooth surface | Smooth Mesh Preview, then compare cage and preview at an explicit level | Subdivision Surface modifier with specified viewport and render levels | OpenSubdiv or TurboSmooth above Editable Poly |
| Control the highlight on an edge | Multi-Cut support loop, Bevel or Crease Tool | Loop Cut, Bevel or edge crease | Connect, Chamfer or CreaseSet with OpenSubdiv |
| Distinguish shading from the silhouette | Soften/Harden Edges | Smooth shading and sharp edges | Smoothing groups or Edit Normals |
| Inspect UVs in context | UV Editor checker, Unfold, Orient Shell to Edges | UV Editor stretch display, Average Islands Scale and Pack Islands | Unwrap UVW, Edit UVWs, checker and Pack |
| Show what survived saving | Reopen native scene, compare UV set and preview attributes | Reopen .blend, compare mesh UV layer and modifier stack | Reopen .max, compare map channel and modifier stack |

On another polygon modeler, discover tools by their effects and confirm the active UV set or channel. Record the subdivision scheme, level and face-varying boundary interpolation if the same asset must match in another DCC. Equal level numbers or equally named smoothing commands can produce different shapes and UV boundaries.

### Subdivision and texture coordinates

Smooth a working copy of one panel first. Record geometry subdivision and face-corner UV interpolation separately. Compare the base cage, viewport evaluation and render evaluation against the same directional checker. In the backpack example, a valid 974-island atlas gained positive-area overlaps after subdivision. Preserving its linear UV interpolation restored the viewport atlas. The higher render level still needed a separate check. Choose each setting against the delivered texture and visible shape. [Blender subdivision controls](https://docs.blender.org/manual/en/latest/modeling/modifiers/generate/subdivision_surface.html) and [Maya UV boundary options](https://help.autodesk.com/cloudhelp/2025/ENU/Maya-Modeling/files/GUID-071B78B2-ACAF-473D-9B5E-4256C4857B96.htm).

If two hosts disagree on a face, compare the actual triangles and face-corner UVs. A concave UV quad can flip under a different diagonal. In an exchange copy, preserve the source diagonal on the affected face, retain the editable source cage, and verify the receiving host after reopening.

## Portable check for unique atlases

Export a **temporary triangulated OBJ** with geometry and face-corner UVs for one texture set. Keep the native cage and object scale for judging edge flow. A triangulated exchange file describes the evaluated surface, so its edge count cannot describe the original cage. Keep distinct overlapping material atlases in separate exports. Check that the exporter kept the expected triangle count, object scope and UV coordinates, including UDIM offsets.

Run the [portable audit](../scripts/check_obj.py) from the installed skill directory. The script declares its NumPy and Shapely dependencies for uv. A Python 3.10+ environment with NumPy, Shapely 2 and GEOS 3.10+ can run the same file directly. The report goes to standard output. Exit status 1 means the unique-atlas checks found a defect and 2 means the input or options could not be audited.

```sh
uv run --script scripts/check_obj.py model-triangles.obj --resolution 2048 --padding-pixels 8 > uv-report.json
```

The example gutter applies to this example atlas. Choose the resolution and clearance for the texture being delivered. The report measures area-weighted triangle stretch, missing or inverted UVs, tile crossings, positive-area overlaps and clearance. Review the largest intersecting triangle pair in square pixels at the requested resolution when deciding how a defect affects the delivered texture. For deliberately mirrored or stacked UVs, interpret those findings against the documented material contract. Inspect shading, seam placement, directional texture and the final renderer independently.

If a native atlas passes and its exported copy misses the target by a fraction of a pixel, read the reported minimum distances before editing the mesh. In a three-host test, the default text writers produced minima of 7.9995 and 7.9872 pixels from an 8-pixel source. Preserving full native face-corner precision through the same imports recovered the original margins. Verify the precision of the final delivery format or pack with enough headroom for its quantization.

## Sources used in this workflow

- The [Marvelous Designer backpack breakdown, pp. 63–65](https://s3.marvelousdesigner.com/newmdweb/magazine/Online-MD-2025_3rd_Edition.pdf) illustrates load, folds, an inner volume and anchored trim.
- The [OpenSubdiv surface guide](https://opensubdiv.org/docs/subdivision_surfaces.html) explains extraordinary vertices, creases and face-varying boundary rules.
- The [Maya preview controls](https://help.autodesk.com/cloudhelp/2024/ENU/Maya-Modeling/files/GUID-B2DD900C-ACD4-4498-8F35-0D7E4E1CA123.htm) and [3ds Max OpenSubdiv modifiers](https://help.autodesk.com/cloudhelp/2026/ENU/3DSMax-Modeling/files/GUID-1831D8DD-FB85-4B17-AC11-6091B72507E6.htm) identify the native operations.
- [Maya UV Editor tools](https://help.autodesk.com/cloudhelp/2026/ENU/Maya-Modeling/files/GUID-D60FE3EC-401D-4E83-B309-D53D9ED9BD14.htm) include orienting a shell to selected edges. Choose a construction seam or weave direction as the alignment reference.
- The [prop production skill collection](https://github.com/arjun988/blender-skills/blob/main/SKILLS_GUIDE.md) connects reference matching, prop modeling, UVs and look development. The [hard-surface skill](https://github.com/EL4CTEO/blender-skills/blob/main/skills/blender-hardsurface-modeling/SKILL.md) describes editable bevel and subdivision workflows.
