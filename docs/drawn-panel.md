# Recognizing a custom-drawn panel

The Windows CUA host advertises `drawn_panel_v1`. A profile can use
`dcc_cua_platform_windows::drawn_panel` to reconcile a native child with
accessible metadata and recognize a grid of application entries. All geometry
uses signed physical virtual-desktop pixels. The generic module has no
application names, selectors, OCR vocabulary or input APIs.

## Integrating another profile

1. Bind a trusted root process and window through the existing task grant.
   Prove one visible, enabled child and independently query its accessible
   pane identity. Reject ambiguous panels and any sensitive or conflicting
   surface. Retain the root and child generations privately.
2. Supply `PanelPolicy`, `PanelFrame` and `AccessiblePane` to `propose`.
   The trusted profile chooses the permitted envelope, minimum size, margin
   and pixel budget. The result is a strict subset of the common interior.
   Use `Proposal::matches` after any delay. The pure geometry API cannot
   inspect a window, take a screenshot or issue a grant.
3. Before reading any image data, obtain the confirmation required by the
   profile. The operator must be able to see the exact immutable boundary.
   A negative result, a dropped authorization or a changed window ends that
   attempt. Never accept an affirmative flag from a remote client.
4. Use `locate_grid_with` on only the authorized in-memory BGRA region. The
   trusted recognizer receives the normalized and original buffer plus the
   validated caption rectangles. Return a unique index, no match or an error.
   The grid must agree at two contrast thresholds. An out-of-range index
   cannot become geometry. Raw text never needs to leave the recognizer.
5. Keep the original frame, owner, panel instance, consent, occlusion and
   pixel fingerprint checks through dispatch. An application profile must
   explicitly authorize the target action. Visual geometry alone never
   enables a click. Do not retain or upload pixels, recognized text or
   derived fingerprints.

## Workbench integration

The [workbench profile](workbench-auto.md) uses this path only for the
verified installation with a single matching same-process child and no
competing semantic surface. A probe returns two additional booleans,
`drawn_panel_bound` and `drawn_panel_area`. No pixels are read by the probe.
Neither flag certifies the active page or an application target.

The profile requires `workbench_auto_consent_v1` and its explicit four-method
grant for this case. The user reviews an outline and presses one native
button. No hand-drawn rectangle is required. A local OCR result is eligible
only after a verified grid, an exact unqualified caption and a second check
of the same panel. An independent visible cue and a one-shot delivery
reference are still required. No login, creation, authorization or messaging
control is part of that grant.

## Offline checks

```powershell
vx cargo test --locked --offline --lib -p dcc-cua-platform-windows -- drawn_panel:: guide::automatic::structure::shell::panel::tests workbench_grid::tests
vx cargo test --locked --offline --lib -p dcc-cua-platform-windows -- --ignored workbench_grid::tests::synthetic_grid workbench_ocr::tests::offline_synthetic
```

The second command uses synthetic tiles and requires the local Simplified
Chinese OCR engine and Microsoft YaHei UI. It does not contact a live account.
