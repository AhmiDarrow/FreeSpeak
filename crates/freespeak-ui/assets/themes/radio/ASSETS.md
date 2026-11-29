# Radio art slots

Radio is drawn in code; each slot may be replaced by a PNG of the same name here (or in
`<data>/themes/radio/`). No text in pictures. The needle, the glow on the selected station,
the VU segments, the lamps and the tape's printing are always drawn by code.

| Slot | Size (px) | Kind | What it shows |
| --- | --- | --- | --- |
| `cabinet` | 1280x800, opaque | stretched | The radio's moulded body with a speaker grille behind the meters. |
| `dial_glass` | 900x124, transparent corners | nine-slice, inset 24 | The tuning window: curved dark glass, bevel, top reflection, red band-end lamp. Leave the scale out: code draws it per station. |
| `tape` | 380x600, opaque | stretched | Receipt paper with fibres and torn top and bottom edges. |
| `console` | 1200x150 | nine-slice, inset 24 | The control console's moulded panel. |
