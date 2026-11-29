# ADBoard logo

A command prompt (`>_`) on a rounded green tile, and the name set in Space Grotesk: **ADB** in bold, *oard* in medium. The prompt stands for the ADB shell the app runs on the host.

## Colours

| Use | Colour |
|---|---|
| Tile | ADBoard green `#3DCC8A`, the same as the app's live dot (`--pc-signal` in the default theme) |
| Prompt on the tile | ADBoard paper `#0E141B` |
| Light backgrounds | paper tile `#0E141B`, green chevron, light underscore `#F2F5F7` |
| Wordmark | `#F2F5F7` on dark, `#0E141B` on light; in the app it takes the theme's ink colour |

The mark keeps these colours in every app theme, so it is recognisable everywhere.

## Files

| File | Use |
|---|---|
| `logo-dark.svg`, `logo-light.svg` | Mark and name side by side, for dark and light backgrounds |
| `logo-mono-black.svg`, `logo-mono-white.svg` | One-colour versions |
| `wordmark-dark.svg`, `wordmark-light.svg` | The name alone |
| `mark.svg` | The mark, 48 px and up |
| `mark-32.svg`, `mark-16.svg` | Heavier strokes for 17–32 px and for 16 px |
| `mark-on-light.svg` | Dark tile for light backgrounds |
| `mark-mono-solid.svg`, `mark-mono-white.svg`, `mark-mono-outline.svg` | One-colour marks |
| `mark-maskable.svg` | Full-bleed square with the prompt inside the safe zone (Android adaptive icons) |
| `mark-512.png`, `ADBoard.ico` | Raster mark; Windows icon with 16–256 px images |
| `social-preview.png` | 1280 × 640 link preview |

The name in the SVG files is drawn as outlines, so they look the same without the font installed. In the app, `src/components/brand/brand-logo.tsx` draws the same shapes (`BrandLogo` in the desktop header, `BrandMark` in the `/m` header).

## Where it is used

- Browser tab: `src/app/favicon.ico` (16, 32, 48 px) and `public/icons/icon.svg`.
- Home Screen and installed app: `public/apple-touch-icon.png`, `public/icons/icon-{180,192,512}.png`, `public/icons/icon-maskable-{192,512}.png`, listed in both web manifests.
- Windows: `crates/adboard-agent/assets/ADBoard.ico` is built into `ADBoard.exe` by `crates/adboard-agent/build.rs` (MinGW `windres`).
- Website: `site/assets/logo.svg` and `site/assets/social-preview.png`.

## GitHub link preview

GitHub does not read the preview image from the repository. To use it, open the repository's **Settings → General → Social preview**, choose **Edit → Upload an image** and pick `docs/brand/social-preview.png`.

## Spacing and sizes

- Keep clear space around the logo of at least a quarter of the tile's height.
- In the side-by-side logo the gap between tile and name is 20/88 of the tile's height, and the name's cap height is centred on the tile.
- Smallest sizes: the mark at 16 px (use `mark-16.svg`), the side-by-side logo at 20 px tall.
- Do not recolour the tile per theme, stretch it, add shadows or outlines, or set the name in another font.
