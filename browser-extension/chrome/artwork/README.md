# Browser artwork provenance

These store assets derive from the repository's native vector **Voxy × DCC-CUA**
brand mark (`assets/brand/dcc-mcp-voxy-mark.svg`), rendered deterministically via
`resvg` on 2026-12-03. They are original brand artwork, not product screenshots
or evidence of store approval.

| Source | SHA-256 |
| --- | --- |
| `browser-icon-source.png` | `a1e4159e0d0016b042ecaf95303e85afad86671c17b8becaafd8b48ea42a8505` |
| `promo-source.png` | `ea87f047b834d5398fda76da5ea8ff572680474f2c097fd33a29da7cf00c8d74` |

The icon source uses the rounded deep-navy Voxy × CUA squircle on a transparent
canvas. The 128px packaged variant adds 16px of real transparent padding; it does
not use a painted transparency grid. The promotional tile has no product UI,
testimonials, or approval badges.

Regenerate the checked-in PNGs from the repository root:

```sh
uv run --python 3.13 --with pillow==11.3.0 python -B browser-extension/chrome/scripts/generate_store_artwork.py
```

Pillow is needed only to regenerate artwork. Normal builds copy the checked-in
PNGs; packaging verifies their declared dimensions and exact source bytes.
Store-only artwork stays outside the installable browser ZIP.
