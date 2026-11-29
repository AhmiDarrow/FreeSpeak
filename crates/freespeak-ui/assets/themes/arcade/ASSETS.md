# Arcade art slots

Arcade keeps its own palette (midnight purple, violet neon, red and violet buttons, yellow
headings); art must match it. Pixel art at whole-number scales, drawn for nearest-pixel
sampling. No text in pictures. Level bars, the cursor, glows and the joystick's lean are code.

| Slot | Size (px) | Kind | What it shows |
| --- | --- | --- | --- |
| `cabinet` | 1280x800, opaque | stretched | Cabinet sides: dark purple with neon trim and diagonal side-art stripes. |
| `panel_frame` | 128x128 | nine-slice, inset 16 | A raised bezel with corner bolts and a violet edge (marquee, deck). |
| `menu_frame` | 128x128 | nine-slice, inset 16 | The ROOMS menu's bezel. |
| `stage` | 640x400, opaque | stretched | Night sky with stars, city silhouette, glowing horizon, checkered floor in perspective. |
| `screen_frame` | 128x128 | nine-slice, inset 16 | The side screen's CRT: dark glass, scanlines, neon edge. |
