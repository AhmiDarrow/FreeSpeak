# Stage update for theme builders (commit 86a0b7a3 on feat/themes)

Everything requested by the theme agents is in. Switch your stopgaps to these and
delete your private copies (studio.rs `slots`, terrarium.rs `art`, metro.rs `kit`).

- `stage::Person.level: f32` — live voice level 0..1 from the decoded audio
  (RMS on a speech scale, quick rise, linear fall over 600 ms). 0 when not heard
  (muted for me, soloed out, deafened). `stage::people` follows `revs.voice`,
  which ticks while anyone talks and while levels fall. Also `muted_for_me`,
  `soloed`, `heard`.
- `stage::create_room(fs, name, voice) -> bool` — checks can_create_rooms.
- `stage::message(ui, fs, &views::chat::TextLine) -> El` — FreeSpeak's own message
  body (emoji, links with real domain, spoilers, bot cards, reactions). Draw your
  paper/card/stone around it.
- `stage::older(fs)` — asks for ~50 older messages of the open text room (no-op
  while one is out, when the host said there's no more, or on the hosting device).
  The model now applies `SpaceEvent::History` (dedup by msg_id, time order).
  `stage::history_more(fs) -> Memo<bool>`.
- `stage::places(fs)` / `places_of(m)` / `go_to(fs, &Place)` — every space and friend.
- Art slots in `themes::common`:
  - `art(theme, slot) -> Option<Image>` — `<slot>.png` from `<data>/themes/<id>/`,
    then `<exe dir>/assets/themes/<id>/`, then `CARGO_MANIFEST_DIR/assets/themes/<id>/`.
    Checked (32 MiB file, 8192 px side, plain slot names), premultiplied, one cached
    `Image` per slot (misses cached too).
  - `art_sheet(theme, slot, cell_w, cell_h) -> Option<stage::SpriteSheet>`
  - `art_strip(theme, slot, frames) -> Option<Vec<Image>>` (horizontal strip)
  - `art_nine(theme, slot, inset) -> Option<[Image; 9]>` (nine-slice, row by row)
  PNG only for now. Put finished art in `crates/freespeak-ui/assets/themes/<id>/`
  and its brief in `ASSETS.md` there.

## Performance (user requirement: gorgeous but fast and cheap)

- In RemedyUI now (commit 937bf4d): `remedy_ui::view::rasterize(list, size, scale)`
  and `PaintCx::cached(key, |cx| ...)` — draw static art once into a picture, reused
  until `key`, size or scale change (put theme colours/seed/state in the key).
  `clear_paint_cache()` drops them. Use it for every backdrop, texture and frame.
- Coming (another agent, API in `themes-ws/AMBIENT.md` when ready): ambient animation
  with a policy (Full/Light/Still setting, slower when unfocused, paused when hidden,
  minimized or off-screen), `PaintCx::ambient()` for throttled loops,
  compositor-driven transform/opacity loops (no UI-thread work per frame) for sweeps,
  drifts, pulses and orbits, and cached effect helpers (noise, glow, shimmer).
- Until then: never `request_next_frame` unconditionally; animate only what moves,
  stop when `cx.reduced_motion`, and keep per-frame work tiny.
