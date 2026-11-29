# FreeSpeak app icon

Chosen 2026-11-19: the pixel "chain break" design. A mint speech bubble with a grinning mouth, a chain snapping across it, and an open padlock dropping away. Speech set free.

Since 2026-11-28 the icon is the bubble alone: no tile behind it, fully clear (alpha 0) around it, trimmed so the bubble fills the square with a small even margin. Every pixel of every file is either fully clear or fully opaque, so there is no soft fringe or dark halo on any background.

- `freespeak-icon-source.png` is the master: the bubble cut from the original drawing (its rounded dark tile and the tile-coloured fringe round the outline removed), trimmed to the bubble and kept at the drawing's own pixels (681 x 638). The drawing with its tile is in git history before this change.
- `freespeak-icon-<size>.png` are square PNGs from 16 to 1024 px, and `freespeak.ico` the Windows icon (16 to 256 px, the same PNGs).
- `freespeak-icon-foreground.png` and `freespeak-icon-monochrome.png` (1024 px) are the bubble and its white silhouette laid out as the 72 dp a launcher shows of Android's 108 dp adaptive layer, for `cargo remedy package`.

## How the sizes are made

`python3 branding/icon/icons.py` makes every size, the `.ico` and the two Android pictures from the master; then `python3 branding/icon/android.py` makes the Android launcher icons. Needs Pillow.

The drawing is pixel art, but not on one regular grid: the outline steps are about 20.7 px of the old 1024 px master (roughly 49 cells across) while the chain, teeth and lock are drawn at about half that and do not line up with it. So it is not resampled onto a grid (that would lose the chain and teeth); instead:

- Larger than the master (1024 px) it is scaled by nearest neighbour.
- Smaller, each pixel is the average of the master pixels it covers (premultiplied, so the clear background never darkens the edge), and a pixel is opaque when at least half of it is covered.
- At 48 px and below every pixel then takes the nearest of the drawing's own eleven colours (`PALETTE` in `icons.py`), so nothing is muddy.
- 24 px is drawn 2 px smaller and given a 1 px black outline, which averaging otherwise loses.
- 16 px is drawn by hand (`FIXED` in `icons.py`: the script leaves it as it is). Edit it pixel by pixel if the drawing changes.

## The Home mark

The rail's Home button shows a pixel-art house with the bubble inside (the owner's design, 2026-11-28). `freespeak-home-source.png` is the house alone: the design rebuilt on its own grid (11 px cells of the 1408 px drawing, 128 cells across), every cell one of the house's five colours, cut to the house (96 x 104 cells) with the white around and inside it made clear. `icons.py` writes `freespeak-home-<size>.png` at 40, 48, 50, 60, 64, 70 and 80 px: the house scaled to the size and snapped to its colours, with the app icon's own bubble (drawn 2 px smaller and outlined, as the 24 px icon is) where the design has its bubble. `crates/freespeak-ui/src/icon.rs` embeds them and `home_mark` (`views/glyphs.rs`) shows, for the screen's scale, the largest drawn size or whole multiple of one that fits its 40 px, so the pixels stay square (100 px is 50 twice over, 120 px is 60 twice over).

## Where it is used

This is FreeSpeak's only app icon; every place uses the size made for it, and any other size is scaled by nearest neighbour, never smoothed.

- Window, taskbar, tray and notifications: `crates/freespeak-ui/src/icon.rs` hands RemedyUI every size from 16 to 256 px as one pixel-art icon; RemedyUI shows the picture made for each size and scales any other by nearest neighbour.
- Windows executable: `crates/freespeak-cli/build.rs` puts `freespeak.ico` in as its icon resource, with the version information (RemedyUI's `remedy-ui-build`, no resource compiler needed); the installer (`pack/freespeak.iss`) uses the same file.
- `cargo remedy package`: `crates/freespeak-cli/remedy.toml` names the sizes (`icon_scaling = "pixel"`) and the Android layers. Its adaptive icon still gets a gradient background, because `[android] icon_background` only takes an opaque colour.
- Linux: `pack/linux/build.sh` installs every size as a hicolor icon.
- macOS: `pack/macos/build.sh` makes the iconset from the sizes.
- Android (`pack/android`): `android.py` writes into `pack/android/app/src/main/res/` the legacy `ic_launcher.png` mipmaps (the icon on a clear background), and the adaptive icon: a clear background layer, the bubble as the foreground, and its white silhouette as the monochrome layer (themed icons and the status bar). The bubble is as large as fits inside Android's 66 dp safe circle and inside a house-shaped mask (Lawnchair's), so circle, squircle, teardrop and house masks never clip it. Run it again after changing the icon.
