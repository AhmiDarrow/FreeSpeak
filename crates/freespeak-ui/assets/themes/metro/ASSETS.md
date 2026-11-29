# Metro art slots

Optional PNGs that replace Metro's code-drawn art (it draws every slot itself when the
file is absent). Transparent PNG, no text baked in, drawn for 2x (sizes below are 1x).

| Slot | Size | What |
| --- | --- | --- |
| `backdrop.png` | any, stretched | the map's background behind everything (opaque) |
| `roundel_voice.png`, `roundel_text.png`, `roundel_idle.png`, `roundel_add.png` | 60x60 | each line's roundel sign (green, teal, purple, orange) |
| `station.png`, `station_here.png` | 36x36 | a station's dot; the one you are at |
| `board.png` | nine-slice, 24 px corners | the departures and boarding boards' frame (opaque, near black) |
| `machine.png` | nine-slice, 16 px corners | the ticket-machine bar |

Live parts stay code: line colours, counts, the sound marks, the meters, the glow of the
station you are at, the split-flap letters.
