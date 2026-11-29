# Terrarium art slots

All art is drawn in code; a PNG here with a slot's name replaces that part (no text baked in;
transparent unless said). Sizes are design pixels; supply 2x for sharpness.

| Slot | Size | What |
| --- | --- | --- |
| `background` | 1000x640, opaque | the wall behind the jar and the shelf it stands on |
| `jar-back` | 660x572 | inside of the big jar: tinted glass, soil, moss (drawn behind rooms) |
| `jar-front` | 660x572 | the big jar's glass: reflections, rim light, condensation (over rooms) |
| `lid` | 440x76 | the lid with an empty name plate and padlock |
| `room-mushroom` | 124x168 | a voice room's mushroom, standing on the bottom edge |
| `room-plant` | 124x168 | a text room's plant |
| `creature-0` .. `creature-5` | 96x14 sheet of 6 cells 16x14 | idle, idle blink, speaking x2, muted, resting |
| `shelf-jar`, `shelf-jar-friend` | 74x88 | a small jar on the shelf (a space / a friend) |
| `shelf-plank` | nine-slice, inset 8 | a shelf board |
| `control-<mic, deafen, ptt, vad, open-mic, hold, share>-<on, off>` | 58x68 | control jars, lit and dark |
| `water-drop` | 300x300 | the drop the newest message floats in |
