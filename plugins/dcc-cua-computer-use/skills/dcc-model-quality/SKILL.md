---
name: dcc-model-quality
description: Refine and evaluate editable polygon props in a DCC. Use for complaints about shape, edge flow, subdivision, construction, material scale or UV quality, and for comparable modeling showcases across applications.
license: MIT
metadata:
  dcc-mcp:
    dcc: multi
    layer: workflow
    version: "1.0.0"
---

# Refine a model against a reference

Start with the failure visible at delivery size. Match front, side and three-quarter proportions to an identified reference. Mark the largest silhouette error, a contact or construction error and a surface defect, if present. Fix the highest-impact one first. Capture the current cage, shaded model and camera before editing a working copy.

1. **Construct the form.** Identify rigid pieces, flexible panels and real joints. Follow a fastener or strap through its attachment. In a pack, establish its load, panel boundary and gusset before adding seams. Keep repeated stitches instanced or textured according to their screen size.
2. **Inspect how light crosses it.** Compare the cage and one level of subdivision under a broad grazing highlight. Add or slide support loops where a specific radius, silhouette or recess needs them. Carry loops along folds and away from high-curvature highlights. Use an appropriate soft or split normal at a shading transition. Rotate the view to test whether an apparent improvement survives a silhouette change.
3. **Test the intended surface.** Narrow webbing, openings, flat buckle faces and patch borders can collapse when subdivided. Compare hole clearance, thickness and attachment before retaining the edit. Check deformation in the intended pose if the asset will bend.
4. **Read the UVs on the object.** Use a directional checker or letters at the intended density. Follow the weave down a strap, across its seam and onto the panel. Measure distortion on each prominent part as well as the whole asset. Set a margin for the actual texture resolution and inspect a reduced mip. Declare the atlas scope, intentional mirrors, stacks, tiling and UDIMs before interpreting overlaps. Use [host tools and the portable audit](references/host-tools.md).
5. **Verify the saved deliverable.** Reopen the editable file. Compare the same camera, lens, light, material and output size. Review the back and attachment close-ups as well as the hero view. Record the remaining visible defect. A finite count of quads, a valid atlas or a smooth preview alone cannot establish that the result matches the reference.

For a showcase, retain the reference and its provenance, the original cage and result, a shaded A/B, edited wireframe, checker and UV layout. Label each stage by how it was produced (native controls, scripted geometry, or read-only inspection). Record application, scene and task identities, active edit time and verification time separately. Show actual input and visible acknowledgments when demonstrating CUA.

With DCC-CUA, bind the exact authorized instance and document before input. Use bounded sequences for known native operations and checkpoints at selection, mode or document changes. Plan independent parts concurrently and coordinate shared focus, selection and modifiers. Preserve the user's chosen authoring method. If a host lacks a readback or an export, mark that check unavailable and retain the native evidence it can provide.
