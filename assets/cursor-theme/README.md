# DCC CUA cursor theme

`dcc-cua.cua-theme` is the compiled CUA v2 theme embedded by `dcc-cua` and
installed as `com.dcc-mcp.cursor` in CUA's standard per-user theme store.
It reuses CUA's canonical 12-state vector cursor and applies the DCC CUA purple
palette; application identity remains the real executable icon in the dynamic
control banner.

Palette and motion tokens come from
`assets/cursor-theme/dcc-cua-theme.json`. Do not
hard-code a second accent in this builder or in a platform presenter.

Rebuild from a compatible CUA v2 `.lottie` source:

```powershell
python scripts/build-dcc-cursor-theme.py <cua.default.lottie> --output assets/cursor-theme/dcc-cua.lottie
cua-cursor-theme build assets/cursor-theme/dcc-cua.lottie --output assets/cursor-theme/dcc-cua.cua-theme
cua-cursor-theme validate assets/cursor-theme/dcc-cua.cua-theme
```

The source design and this derivative are MIT licensed. See the repository and
upstream CUA license notices.

## Shared Buddy state-driven cursor contract

`artwork-cursor-contract.json` pins the merged immutable `dcc-mcp/artwork`
source contract (`studio/cursors/contract.json`) by commit SHA and SHA-256
digest. Profiles and approved portrait variants are loaded dynamically by
`dcc_cua_core::buddy_cursor_contract` without hard-coding a role registry.

- **Preferred path**: transparent source raster artwork anchored at logical
  hotspot `(4, 4)` inside a `32x32` logical canvas.
- **Compatible vector fallback**: `dcc-cua.cua-theme` (`cua-driver-actions-v2`)
  remains an approximate vector representation and is not pixel-identical to
  the raster source.
- **Invariants**: `takeover` hides the Agent portrait and preserves native
  user cursor ownership; `done` and `failed` require confirmed runtime
  readback; authorization, Stop, and routing remain unchanged.
