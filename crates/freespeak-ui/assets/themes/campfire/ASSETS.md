# Campfire art slots

FreeSpeak draws all of this in code. A PNG named `<slot>.png` here (or in the data
folder's `themes/campfire/`) replaces a slot. One art pixel is one design unit; the stage
scales it up by whole numbers. No text in pictures. Night palette, light from the fires.

| Slot | Size (px) | Frames | Transparent | What |
| --- | --- | --- | --- | --- |
| `ground` | camp width + 400 by camp height + 400 (460 x 520 for one fire) | 1 | no | The whole camp floor at night: grass, clearings with stone fire pits and log benches, paths, pond, signboards, tents, forest margin. Drawn with its top left 200 px outside the design. |
| `flames` | 208 x 34 (8 frames of 26 x 34) | 8 | yes | One fire's flames, base at the bottom middle. |
| `notice` | 9 x 9 | 1 | yes | A paper notice with a red seal: unread messages on a board. |
| `lamp` | 7 x 11 | 1 | yes | The lit lamp on the open room's board. |

People are drawn from each person's key and are not slots.
