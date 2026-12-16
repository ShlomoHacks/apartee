# Apartee — logo guidelines

**The idea:** the conversation is the bubble; Apartee is the small window docked just outside it — the aside only you see. (*Aparté*: an aside spoken beside the scene. *Repartee*: the quick answer.)

## 1. The parts

| Part | File (in `masters/`) | Use |
|---|---|---|
| Symbol | `apartee-symbol-*.svg` | App icon, avatar, favicon, anywhere the name is already present |
| Symbol, small cut | `apartee-symbol-small-*.svg` | **Any size ≤ 32 px** (favicons, menu bar, tabs). Thicker frame, wider gaps |
| Horizontal lockup | `apartee-horizontal-*.svg` | Default: website header, docs, decks, email signature |
| Stacked lockup | `apartee-stacked-*.svg` | Square or tall spaces: splash screen, social cards, merch |
| Wordmark | `apartee-wordmark-*.svg` | Only when the symbol already appears nearby |
| App icon | `apartee-app-icon.svg`, `png/apartee-app-icon.png` | macOS app (824 px tile on a 1024 canvas, Apple grid) |

Variants for each: `colour` (on light), `reversed` (on dark or on blue: white frame, red aside, white word, drawn 2 units thinner to offset irradiation), `black`, `white`, `blue` (one-colour).

Construction (256-unit grid): frame stroke 36, gap 16, aside square 72 with r 20, outer corner radius 56, inner 20, tail at 30°. Small cut: stroke 44, gap 24, aside 80.

## 2. Colour

| Name | Role | HEX | RGB | CMYK (approx.) | Pantone (nearest, verify) |
|---|---|---|---|---|---|
| **Aside Blue** | Frame, primary brand colour | `#2B2BD9` | 43 43 217 | 80 80 0 15 | 2728 C |
| **Signal Red** | The aside — accent only | `#FF4D2E` | 255 77 46 | 0 70 82 0 | Warm Red C |
| **Ink** | Wordmark, text, dark backgrounds | `#14142B` | 20 20 43 | 53 53 0 83 | 5255 C |
| **Paper** | Warm light background | `#F2EFE6` | 242 239 230 | 0 1 5 5 | 9224 C |

Proportion: mostly white/Paper, Blue as the brand colour, Ink for text, **Red small and rare** — it means "the aside", so it should stay the one bright spot.

Contrast (WCAG): Blue on white 8.6:1 · Ink on white 18:1 · Red on Ink 5.5:1 · Red on white 3.3:1 (graphics/large text only, never body text) · Red on Blue 2.6:1 — fine for the icon's accent (hue separates it), but never put red text on blue.

CMYK values are plain conversions; for print, convert from the RGB masters with your printer's ICC profile and check Pantone matches against a physical swatch book.

## 3. Clear space and minimum size

- **Clear space:** keep a margin equal to the **aside square** (72/256 of the symbol height) on all sides of any version.
- **Minimum sizes:** symbol 16 px (use the small cut up to 32 px) · horizontal lockup 96 px wide / 25 mm · stacked 64 px wide / 18 mm · wordmark 64 px wide.

## 4. Backgrounds

- White, Paper, light greys → `colour`.
- Ink, black, dark photos → `reversed`.
- Aside Blue → `reversed` (white frame + red aside), as on the app icon.
- Busy or mid-tone photos → one-colour `white` or `black`, whichever contrasts more.

## 5. Don't

- Recolour the parts (red frame, blue aside), or add a third colour.
- Move, resize or attach the aside to the frame — the gap *is* the idea.
- Put the aside inside the bubble.
- Flip the mark (tail must stay bottom-left) or rotate it.
- Use the large symbol below 32 px (use the small cut).
- Add shadows, gradients, outlines or effects; stretch or skew.
- Retype the wordmark in a font — always use the outlined files.
- Use Signal Red for long text or as a background colour.

## 6. Typography

- **Wordmark:** custom-spaced outlines from **Manrope** (weight 720), SIL Open Font License 1.1 — logo use allowed.
- **Product UI:** keep the system stack (SF Pro); **marketing:** Manrope for headlines, SF Pro / Inter for body.

## 7. Files

```
masters/        SVG masters (colour, reversed, black, white, blue) — the source of truth
png/            transparent PNGs: lockups 1600 px wide, symbols and app icon 1024 px
web-icons/      favicon.ico, favicon.svg, PNG icon set, apple-touch, maskable, site.webmanifest, head-snippet.html
```

Tauri app icon: `bun tauri icon brand/apartee/png/apartee-app-icon.png` regenerates every size, `.icns` included.

## 8. Open items

- Trademark search for "Apartee" (classes 9 and 42) before launch — not done here.
- The wordmark is lightly customised (weight and spacing only); a bespoke letter detail is optional later.
- Pantone and CMYK values are nearest matches, not press-proofed.
