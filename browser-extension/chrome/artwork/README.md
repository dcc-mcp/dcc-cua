# Browser artwork provenance

These store assets derive from the repository's native vector **Voxy × DCC-CUA**
brand mark (`assets/brand/dcc-mcp-voxy-mark.svg`), and promo-source.svg, rendered via
`resvg` on 2026-12-12. They are original brand artwork, not product screenshots
or evidence of store approval.

| Source | SHA-256 |
| --- | --- |
| `browser-icon-source.png` | `aad29b150e2656027870d222cd00bd20a4bc443d2dd949af584965b5f6860c42` |
| `promo-source.png` | `f946134968a6e12bae76d6a227f49e68f2c961d264206613432df8de6bf4a51f` |

The icon source uses the rounded deep-navy Voxy × CUA squircle on a transparent
canvas. The 128px packaged variant adds 16px of real transparent padding; it does
not use a painted transparency grid. The promotional tile has no product UI,
testimonials, or approval badges.

Render the two source PNGs using Node.js and the locked renderer in a
[Studio artwork checkout](https://github.com/dcc-mcp/artwork/tree/2651d268dfa0aba4408db74a895cc45fac1dd5bd)
after running `npm ci` there. Run the following from that checkout with
`CUA_ROOT` pointing to the local dcc-cua repository. This uses the SVGs
shipped here and disables system font discovery.

```sh
node --input-type=module <<'JS'
import { readFileSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { Resvg } from '@resvg/resvg-js'
const root = process.env.CUA_ROOT
const art = 'browser-extension/chrome/artwork/'
for (const [src, dest, width] of [
  ['assets/brand/dcc-mcp-voxy-mark.svg', 'browser-icon-source.png', 1024],
  [art + 'promo-source.svg', 'promo-source.png', 880],
]) {
  const renderer = new Resvg(readFileSync(join(root, src)), {
    fitTo: { mode: 'width', value: width }, font: { loadSystemFonts: false },
  })
  writeFileSync(join(root, art, dest), renderer.render().asPng())
}
JS
```

Then regenerate the packaged and store PNGs from the dcc-cua repository root:

```sh
uv run --python 3.13 --with pillow==11.3.0 python -B browser-extension/chrome/scripts/generate_store_artwork.py
```

Pillow is needed only to regenerate artwork. Normal builds copy the checked-in
PNGs; packaging verifies their declared dimensions and exact source bytes.
Store-only artwork stays outside the installable browser ZIP.
