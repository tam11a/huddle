# huddle brand kit

huddle's logo is an **h whose shoulder is a card sliding onto the next column**: every task on its way to done. The symbol is huddle Violet, and the custom wordmark is built from the same blocks.

![huddle logo](review/huddle-horizontal.png)

## Files

| Folder | What's in it | Use it for |
|---|---|---|
| [`logo/`](logo/) | SVG masters: symbol, small-size symbol, symbol on dark, wordmark, horizontal and stacked lockups, each also `-on-dark` | Everything; start here |
| [`exports/symbol/`](exports/symbol/) | Black, white, violet, square, favicon and app-icon SVGs, with PNGs at 64, 256, 512 and 1024 px | Avatars, social profiles, app stores |
| [`exports/horizontal/`](exports/horizontal/), [`exports/stacked/`](exports/stacked/) | One-colour black, white and violet lockups, SVG and PNG | Print, single-colour uses, partners |
| [`exports/web/`](exports/web/) | `favicon.ico`, `favicon.svg`, 16/32/48 px PNGs, Apple touch icon, 192/512 px and maskable icons, `site.webmanifest`, `head-snippet.html` | A docs site or landing page |
| [`board/`](board/) | Presentation board (`huddle-board.html`) and its slides as PNGs | Showing the identity to others |
| [`concepts/`](concepts/) | The three explored directions and every iteration | History; not for use |
| [`review/`](review/) | Renders used to check the final artwork | Previews in docs like this one |
| [`tools/build_logo.py`](tools/build_logo.py) | The generator for every master in `logo/` | Changing the geometry or colours |
| [`tools/build_readme_art.py`](tools/build_readme_art.py) | The generator for the README's banner, flow and architecture pictures in `docs/assets/readme/`: dark cards with a violet glow, Lilac as the one accent | Changing those pictures; don't edit the SVGs by hand |

To change the logo, edit `tools/build_logo.py` and run it; don't edit the SVGs in `logo/` by hand. Exports are then rebuilt with the logo-design skill's `export_variants.py` (commands at the end).

## Versions

| Version | File | When |
|---|---|---|
| Horizontal (primary) | `logo/huddle-horizontal.svg` | Default: README header, website header, slides |
| Stacked | `logo/huddle-stacked.svg` | Square-ish spaces: social cards, posters, stickers |
| Symbol | `logo/huddle-symbol.svg` | Where the name is already present, or space is tight |
| Symbol, small sizes | `logo/huddle-symbol-small.svg` | 32 px and below: favicons, tab icons, tiny avatars |
| Wordmark | `logo/huddle-wordmark.svg` | Running text and places where the symbol would repeat |
| On dark | `*-on-dark.svg` | Any of the above on Night or another dark background |

The small-size symbol has heavier stems and a wider gap, so the card still separates at 16 px. The on-dark symbol is drawn 1 unit thinner on every edge, because light shapes on dark look heavier than they are.

## Clear space

Keep clear space equal to **the width of the symbol's stem** on every side. It scales with the logo. The SVG lockups already include a margin of about half that; add the rest around them.

## Minimum size

| Version | Screen | Print |
|---|---|---|
| Horizontal | 120 px wide | 30 mm wide |
| Stacked | 80 px wide | 20 mm wide |
| Symbol | 24 px (16 px with the small-size file) | 6 mm |

## Colour

| Name | Role | HEX | RGB | CMYK (approx.) |
|---|---|---|---|---|
| huddle Violet | The symbol on light backgrounds; app-icon tile; links and accents | `#8839EF` | 136 57 239 | 43 76 0 6 |
| Night | Wordmark and text on light; the dark background | `#1E1E2E` | 30 30 46 | 35 35 0 82 |
| Lilac | The symbol on dark backgrounds | `#CBA6F7` | 203 166 247 | 18 33 0 3 |
| Cloud | Wordmark and text on dark | `#CDD6F4` | 205 214 244 | 16 12 0 4 |

The palette comes from Catppuccin, the theme huddle's terminal board already uses: Violet is Catppuccin Latte's mauve, Night is Mocha's base, Lilac is Mocha's mauve and Cloud is Mocha's text. CMYK values are straight conversions; for print, have the printer match the HEX colours on a proof. No Pantone match has been chosen yet.

**Contrast:** Violet on white 5.4:1 · white on Violet 5.4:1 · Night on white 16.4:1 · Lilac on Night 8.1:1. Violet on Night is only 3.0:1, so use Lilac there instead.

**Approved pairs:** full colour on white or a light grey · on-dark version on Night · white on Violet (the app icon) · one-colour black on white · one-colour white on a photo's calm, dark area.

## Typography

- **The wordmark is custom-drawn** as paths; there is no font to install, and it should never be retyped in a font.
- **Code and terminal accents:** JetBrains Mono (SIL Open Font License), falling back to Cascadia Code, Consolas, then `monospace`.
- **Body text:** the platform's system UI font.

## Don'ts

- Don't stretch, squash, rotate or skew any version.
- Don't close the gap between the card and the leg, or move the card.
- Don't recolour outside the palette, or put Violet on Night (use Lilac).
- Don't add shadows, outlines, gradients or effects.
- Don't rearrange or resize the symbol and wordmark within a lockup.
- Don't type "huddle" in a font in place of the wordmark.
- Don't place the logo on a busy background without a solid area behind it.

## Using it in the README

```markdown
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="brand/logo/huddle-horizontal-on-dark.svg">
  <img alt="huddle" src="brand/logo/huddle-horizontal.svg" width="320">
</picture>
```

## Web icons

Copy the contents of `exports/web/` to the site's root and paste `head-snippet.html` into the page's `<head>`. It links `favicon.ico`, `favicon.svg`, the Apple touch icon and the web manifest, and sets the theme colour to Violet.

## How it was made and checked

- **Brief:** friendly, focused, honest, terminal-native; read as an h at 16 px; avoid the category's clichés (kanban columns, checkmarks, speech bubbles, people silhouettes, blue).
- **Explored:** three directions, in [`concepts/concepts.png`](concepts/concepts.png): Moving h (chosen), Lean-in (four cards around huddle's ◆) and Morning face (the terminal intro's smile).
- **Construction:** a 256-unit grid; 48-unit stems; corner radius 12 throughout, except 16 on the card's leading top corner and 6 below it; a 14-unit gap between card and leg. Wordmark: 24-unit stems, 30-unit outer and 6-unit inner radii on every bowl, 22 units between straight sides and 18 next to round ones.
- **Tests passed:** the logo-design skill's SVG audit (100/100 on symbol, small symbol, wordmark and lockup: no live text, rasters, filters or near-miss angles); 16, 24, 32 and 64 px renders; one-colour black and white; reversed on dark; squint blur, mirror and 180° rotation on the concept round; mockups in a README, terminal, app icon, website, sticker and social profile.

## Open items

- **Trademark:** no search has been done. Run one (trademark databases and a reverse image search) before registering or printing at scale.
- **Print masters:** only SVG and PNG exist. Make PDF or EPS masters in a vector editor if a printer asks for them.
- **Pantone:** not chosen; match on a printed proof.
- **Wordmark spacing:** set by eye at display size. Check it again if the wordmark is used below 120 px wide.

## Rebuilding the exports

With Python 3 and the logo-design skill installed, from `brand/`:

```powershell
python tools/build_logo.py
python $HOME/.claude/skills/logo-design/scripts/export_variants.py logo/huddle-symbol.svg --out-dir exports/symbol --name huddle-symbol --title huddle --mono "#8839EF" --icon-bg "#8839EF" --favicon-source logo/huddle-symbol-small.svg --png 64 256 512 1024
python $HOME/.claude/skills/logo-design/scripts/export_variants.py logo/huddle-symbol.svg --out-dir exports/web --name huddle --title huddle --icon-bg "#8839EF" --favicon-source logo/huddle-symbol-small.svg --web-icons --only favicon app-icon
python $HOME/.claude/skills/logo-design/scripts/export_variants.py logo/huddle-horizontal.svg --out-dir exports/horizontal --name huddle-horizontal --title huddle --only black white mono --mono "#8839EF" --png 1200
python $HOME/.claude/skills/logo-design/scripts/export_variants.py logo/huddle-stacked.svg --out-dir exports/stacked --name huddle-stacked --title huddle --only black white mono --mono "#8839EF" --png 800
```
