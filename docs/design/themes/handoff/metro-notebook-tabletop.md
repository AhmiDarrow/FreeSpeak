# Findings: Metro, Notebook, Tabletop

State at pause: commit `091f88ee` on feat/themes. All three themes compile and run.
`notebook_desktop` passes (interactions + audit). `metro_desktop` failed its first run on a
test-data problem (joining refreshes occupancy from the host and wipes the made-up people),
which I fixed but did not re-run. The phone, crowded, empty and RTL tests are written but
were never run. Tabletop was never rendered, so I have no screenshot of it. Screenshots:
`findings/metro-notebook-tabletop-shots/` (metro-desktop, notebook-desktop).

## What is built (and worth keeping)

- **Interaction models** (keep): Metro stations on lines, with a row per N stations and the
  line curving on to the next row. The add-a-room line opens an inline name form and calls
  `stage::create_room`. The board is newest first. "Now boarding" rows set volume by dragging
  sideways. Notebook tabs use `Role::Tab`. Notebook doodles sit on a circle and set volume by
  vertical drag. Tabletop decks get thicker as rooms get busier. On the Tabletop, a tile's
  distance from yours *is* its volume: `distance_for`/`volume_for` map both ways, and a dragged
  tile stays where it is dropped. Each theme has an "All messages" toggle that swaps in
  `stage::chat`, which keeps every chat feature available (replies, edits, files, pickers).
- **`themes/metro/kit.rs`** (keep, then move to common):
  - `voice_controls(deco)`: Mic on/off, Deafen with checked state, Talk by, hold to talk and
    Share, each dressed by the theme.
  - `volume_slider`: arrows plus a11y Increment/Decrement on any element.
  - `rebuild(holder, memo, make)` and `person(memo, leaf)`.
  - `line_words`, `hhmm`, `in_my_room`.
  - Hand-drawn primitives: seeded `jitter`, `hand_rect`, `hand_circle`, `blob`, `ink`,
    `dashed`, `glow`, `vgrad`, `shadow`.
  - `draw_nine`/`art_frame`: slot hooks with cached cuts.
- **Test support** (`tests/theme_metro/support.rs`, keep): starts a hosted space in a TestApp
  and fills it without network peers. It adds members (holding off the 400 ms refresh),
  occupancy, messages, reactions and speaking/levels. It also has press/slide/drag through the
  a11y tree and pointer, plus `shot()` and `audit()`. Any theme can use it.
- **Contrast rule that worked**: the audit reads *style* backgrounds, not painted art. So every
  surface carrying text gets its base colour as a real style background (page, tab, board,
  note, plate), and painters only add ornament on top. Line colours on a skin go through
  `ensure_contrast(c, bg, 4.5)`.

## Art techniques that worked

- Seeded jitter for hand-drawn wobble. It stays the same from frame to frame and costs
  nothing. The double pass ("pen goes round again") makes boxes and circles read as ink.
- `PaintCx::cached` for page fibres, rules, the desk planks and grain, and the wax seal: it is
  drawn once per size.
- The wax seal: a blob with a radial gradient lit from the top left, a rim stroke darker below
  and lighter above, and the padlock sunk the same way. It reads well at 78 px.
- Split-flap `display_text` for the board, and scan lines plus a glass sheen on the board
  frame.

## Where code/CPU art fell short (what an effects system should give)

1. **Rotation of live content.** Sticky notes, polaroids, the invite paper and tabs should sit
   at ±1–4°. The concept pictures get much of their charm from this. I could only fake tilt
   with asymmetric shadows and crooked tape. Needed: a transform on an element subtree whose
   hit testing and a11y bounds follow the transform. `set_layer_transform` exists, but it only
   works on isolated layers, and input does not follow it.
2. **Paper and wood texture.** Fibres as about 2,400 stroked paths, and wood grain as
   polylines, look thin and "vector". Real paper needs multi-octave noise with soft
   anisotropic fibres, a little colour variation and a slight emboss on the rules. Wood needs
   ring and grain noise with figure, sheen under the lamp and knots with flow lines around
   them. The fix is a GPU noise/texture effect (fbm, domain warp, normal-mapped light),
   parameterised by seed and colours and cached.
3. **Lighting.** Lamplight on the desk is a radial gradient. It needs a real falloff that also
   lights the *objects*: warm tint and shadows cast away from the lamp by decks, tiles and
   notes. That requires shadows with direction and length from a light position (soft drop
   shadows parameterised by a light), not fixed offsets.
4. **Ink and pencil strokes.** Strokes are uniform width. Handwriting and doodles need
   pressure-varying width, tapered ends, slight pooling at stroke starts, and pencil grain
   (stroke with a noise texture mask). Needed: a stroke brush with width along the path and a
   texture or alpha mask.
5. **Wax relief and sticky-note curl.** A curl needs a shaded bend (a gradient along a curved
   strip). I approximated it with two quads. Wax wants a height-map emboss (bevel/emboss
   effect from a path), which would also give card edges, brass rims and the split-flap seam
   real depth.
6. **Glows and blooms.** Station glows, lit tiles and the bulb are radial gradients. A cheap
   additive bloom/blur effect on a layer (Screen/Add blend plus a Gaussian) would look far
   better. `Blend` has only Normal/Multiply/Screen, and there is no blur of arbitrary content.
7. **Pixel-art roundels and avatars.** The Metro concept uses pixel art with glowing outlines.
   I drew vector roundels instead, because a pixel-art pipeline with outline glow (nearest
   sampling plus an outer glow effect) wasn't there.
8. **Text on paths and per-element fonts.** Handwritten text cannot use a family per element
   (only theme-wide `font_families` or `mono`). Notebook sets the whole theme to AhmiPrint.
   Tabletop routes notes through `mono_families = AhmiPrint`, which is a hack: code spans in
   notes become handwriting too. Needed: `StylePatch::font_family`. Notebook titles
   truncate badly ("M..."): there is no shrink-to-fit text.
9. **Inherited text colour inside `stage::message`.** On a light note inside a dark theme (and
   the black Metro board under a light skin), the message body's own variants (`muted`,
   `small`, reaction chips) take theme colours and can fail contrast. Needed: a way to give
   FreeSpeak's message body a local surface (colour scope), so its variants are balanced
   against the note's paper and not the theme's background.
10. **Ambient motion.** Scribbles, station pulses and sound arcs use `request_next_frame` only
    while someone talks. A compositor-driven loop (wiggle, pulse) with a policy, as AMBIENT.md
    plans, is what's wanted.

## Engine / stage gaps hit

- `stage::create_room` and `stage::message` were added on request (done).
- The art loader is PNG only. `art_strip`/`art_nine` crop on every call, so I cached the cuts
  in kit; the loader should cache them itself.
- Inline `.style()` overrides state rules, so a custom button loses hover and press styling.
  I painted state from `cx.states` in painters instead. Wanted: state-keyed inline style
  (`style_when(States, patch)`) or a per-theme stylesheet.
- No per-theme stylesheet hook: `tune` can only set tokens, not rules.
- path_layout centres a child on the route point. Stations with a label under the dot need an
  anchor offset; I faked it by drawing the line myself at an offset.
- A real join refreshes occupancy from the host. Test-only made-up people vanish, so tests must
  re-add them after a join.
- The shared working tree broke the build whenever another agent was mid-edit. I built in a
  private worktree (`wt-b`, synced by script). Per-agent worktrees should be the default.
- Builds at 2 jobs and Idle priority take about 3–5 minutes per test-file iteration. That makes
  "three visual rounds per theme" very slow.

## From an effects language I would want

Layered effects per element, cached by key:

- **Texture and light:** noise/fbm/warp with palette mapping; light-directed shadow, bevel and
  emboss from a path or alpha; bloom/glow/blur.
- **Strokes:** brushes with width profile and texture mask.
- **Transform and blend:** element rotation/skew with correct hit testing; blend modes (add,
  overlay, soft-light).
- **Masks and gradients:** masks from paths or text; gradient along a path (curls, ribbons).

All of these should be animatable by the compositor (time uniforms) and respect reduced motion.

## From scripting I would want

- Bindings to the stage memos and commands as in `stage.rs`, plus `rebuild`-style keyed lists.
- The `kit` helpers (voice_controls, volume_slider, person lookups) exposed as script
  elements, so people's themes do not re-implement Mic, Deafen and Talk by.
- Layout callbacks with the element's size (circle seats, table tiles) and pointer drag with
  start, move and end in local coordinates.
