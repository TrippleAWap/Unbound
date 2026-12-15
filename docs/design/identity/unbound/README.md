# Unbound: name and icon

The editor is called **Unbound**: build and upload VRChat avatars with no Unity in the loop. The mark is a closed chain link next to an open one that has broken off its axis (picked as U0 in `../round2/sheet.png`; the alternatives are kept there and in `../app.html`).

## Files

Everything here except this README and `check.html` is written by `build.py` (`python -I build.py`; needs Pillow and Microsoft Edge). Change the geometry or colours there, never in the outputs.

| File | Use |
| --- | --- |
| `mark.svg` | Canonical mark, `currentColor`, 48-unit grid. Use this in the app: the title bar draws it in the text colour (white in the dark theme, like the icon), not the accent. |
| `mark-accent.svg`, `mark-white.svg`, `mark-dark.svg` | One-colour forms: accent, reversed (on dark), and dark (on light). |
| `app-icon.svg` | App-icon master, 1024 px: dark tile with a white mark. Used for 32 px and up. |
| `app-icon-small.svg` | Small master for 16–24 px: bigger mark, links 3 units further apart, stroke 4.4. |
| `png/unbound-<n>.png` | 16, 20, 24, 32, 40, 48, 64, 96, 128, 256, 512, 1024 px, transparent corners. |
| `unbound.ico` | Windows icon: 16, 20, 24, 32, 40, 48, 64, 256. |
| `check.html` / `check.png` | Size rail on dark and light, 4x zoom of the small sizes, title bar and taskbar. |

## Geometry

On the 48-unit grid, stroke 4, no fill:

- Closed link: `rect x=4 y=18 w=24 h=14 rx=7`.
- Open link: `M30.09 18.02 L35.43 16.69 A7 7 0 0 1 38.81 30.28 L33.48 31.61`, round caps and joins. This is a 14×14 half-stadium rotated −14° about (37, 22), then moved down 1 unit to centre the ink.
- Ink spans about x 2–46 and y 14–34. The mark is wide (about 2.3:1), so in a square slot it sits as a band across the middle; in a title bar, crop it with `viewBox="0 10 48 28"`.

## App icon

- Tile: 1024 square, corner radius 22% (225), fill `#1a1d22`, 8 px hairline `#3a3f49` so the tile keeps an edge on a dark taskbar. The user chose a dark tile over the accent.
- Safe area: the mark's 48-unit box fills the middle 60% of the tile (80% in the small master). Nothing else goes on the tile.
- Raster: Edge renders each master once at 1024 px with a transparent background; every size is a box (area-average) downsample of that, so edges get exact coverage anti-aliasing.

## Palette

| Role | Value |
| --- | --- |
| Mark in the app | text colour: `#e6e8eb` dark theme, dark text in the light theme |
| Accent (UI only, not the mark) | `#4c8dff` dark, `#2f6fe0` light |
| Tile | `#1a1d22` |
| Tile edge | `#3a3f49` |
| Mark on the tile | `#ffffff` |
| Dark one-colour form | `#16181c` |

## Type

The name is set in the platform UI font as live text: Segoe UI Semibold on Windows. There is no outlined wordmark: Segoe UI is licensed with Windows and not ours to redistribute or outline. If a standalone lockup is needed (website, store page), pick an OFL font and record it here.

## Known risks

- **Accidental reading:** at a glance the mark reads as the common hyperlink icon. The user picked it knowing this.
- **Trademark not cleared.** "Unbound" is crowded in software: the Unbound DNS resolver, the Need for Speed Unbound game, and several registered marks (e.g. USPTO 90577063, 85842795, "UNBOUND ML" 98175817). Nothing VRChat-specific was found. Before a public release, get clearance or add a qualifier (e.g. "Unbound Avatar Studio").
