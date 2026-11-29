# Findings: Terrarium, Constellation, River

State when paused (commit f87868a9 on feat/themes): all three stages written in full
(layout, interactions, a11y names, code art) and the tests written. The lib and the three
test files compile clean (no warnings in these files), checked against FreeSpeak HEAD and
RemedyUI 937bf4d in isolated worktrees, because the shared trees did not build (other
agents' in-progress `views/voice.rs`, `themes/custom/*`, `harbor.rs`, and RemedyUI's
`bridge-windows` power changes). Nothing has been run or rendered: no tests executed, no
screenshots, so none of the art or layout is visually verified.

Files (committed as work in progress):

- `crates/freespeak-ui/src/themes/terrarium.rs`, `themes/terrarium/kit.rs` (shared by all
  three), `themes/constellation.rs`, `themes/river.rs`
- `crates/freespeak-ui/tests/theme_terrarium.rs`, `theme_constellation.rs`, `theme_river.rs`,
  `tests/theme_terrarium/support.rs` (a populated hosted space, presses by a11y name, audit,
  RTL switch, window pictures)
- `crates/freespeak-ui/assets/themes/{terrarium,constellation,river}/ASSETS.md` (slot lists)

## How each one is built

- **Terrarium**: column of trust strip / row(shelf of place jars, scene, newest-message
  drop panel) / control shelf. The jar is a `scene` (1000x640 design, `Fit::Contain`) rebuilt
  when the room/occupant shape changes; rooms are `Anchor::rect` children that scale with
  the jar (plants and mushrooms painted per room into their own box); creatures are
  `sprite` pixel art (per-person hue, states idle/speaking/muted/resting) with painted
  sound-wave arcs while `level > 0`; creatures are volume sliders. Up to 10 rooms in two
  rows, the rest in a "+N rooms" seed packet; 4 creatures per mushroom then a "+N" pebble;
  idle people rest on the shelf beside the jar. Control jars: Mic (switch), Deafen,
  PTT/VAD/Open mic (radio group "Talk by"), Hold to talk (hold), Share (FreeSpeak's
  `share_controls` in a box), Settings, Leave.
- **Constellation** (takes skins): stack of a cached sky, a twinkle layer and the content.
  Left/right scroll columns of constellations (rooms then other places, seeded star shapes,
  people as a dot ring, unread as a comet); centre = `orbit` (2 rings: 12 + 20, the rest
  counted) of avatar "planets" with ripples, a chain ring with a padlock under the trust
  strip, the newest message as a bubble at the orbit's centre; floating dock with the
  composer, a round Mic, and Deafen / Talk by / Hold / Share / Earlier / Settings / Leave.
- **River**: ruler (ticks + times of stones in view + "now"), far bank of branches, the
  water with a `timeline` of stones (virtual time: spaced by stone width plus up to 120 px
  for long gaps, so stones never overlap), a waveform in the timeline's lead space from
  `Person.level`, near bank of branches, the pier at "now" with your voice room's people.
  `on_near_oldest` calls `stage::older`; an empty river asks once when the room opens.
  "Back to now" appears when scrolled back.

## Gaps hit in the engine / stage

1. **Scene children don't scale with the stage unless they fill a rect.** Point-anchored
   children keep their size, so text tags and creatures overlap when the jar shrinks. I used
   `Anchor::rect` with `Place::Fill` for everything that must scale; labels then need a
   minimum size. Wanted: an anchor option "scale with the stage" (transform the child, keep
   text crisp by re-laying it out at the scaled size).
2. **No clip to a path.** Soil/moss inside the jar had to clip to a rounded rect instead of
   the jar outline (shoulders). Wanted: `PushClipPath(Path)` (and soft-edged masks).
3. **No blur / no backdrop effects.** Glass refraction, frosted panels, soft shadows of
   arbitrary shapes, bloom on glow lines: all faked with stacked translucent strokes and
   radial gradients. Wanted: gaussian blur of a layer, backdrop blur, additive/screen blend
   per item (only Normal/Multiply/Screen exist on layers, not per path).
4. **Gradients are linear/radial only, no gradient along a stroke, no conic.** Glowing
   constellation lines and the waveform's colour-by-speaker needed many overlapping
   strokes. Wanted: stroke brushes that follow the path, conic gradients, per-vertex colour.
5. **No noise/procedural fills on the GPU.** Nebula, soil strata, water ripples, caustics,
   wood grain were generated per pixel on the CPU into small textures (`kit::tex`) once and
   stretched. They look soft (low resolution) and cannot animate (caustics and water flow
   should move). Wanted: a fragment-effect language (noise, fbm, domain warp, time uniform)
   rendered on the GPU into a layer, with a CPU fallback.
6. **Animation cost.** Ambient motion = repainting the element and re-recording its whole
   display list (`Ticker` repaint). Spores, twinkles, water streaks and leaves are cheap
   shapes but the loop still runs on the UI thread. Wanted (being built, AMBIENT.md):
   compositor-driven transform/opacity loops and `PaintCx::ambient()`. Also wanted:
   particle systems (spores, fireflies, foam, drifting leaves) as one GPU primitive.
7. **`PaintCx::cached` under a scene transform** rasterizes at design size, then the scene
   scales the bitmap: blurry when the stage is scaled up. Wanted: cache at the final device
   size (pass the current transform scale into the key/raster).
8. **Rotated items need PushTransform per item** (chain links): fine, but a "stamp a shape
   along a path" primitive would make chains, dashed glows and rope cheap.
9. **History paging** was missing in stage (asked; main added `stage::older`,
   `history_more`). The timeline only calls `on_near_oldest` once it has an item, so an
   empty room needs its own first request.
10. **Clock text** needs a 1 Hz tick: wrote `kit::seconds` on a `Ticker`. A stage-level
    `clock signal` would avoid every theme doing this.
11. **Focus indicator / contrast audit for custom-painted controls**: the audit reads
    style backgrounds only, not painted art, so text over painted art is judged against the
    theme background. Real art behind text is not checked. Wanted: the audit sampling the
    rendered frame under each text run.
12. **RTL in tests** needs a language file; I write a minimal `he.flang` in the test data
    folder. A test hook to force direction would be simpler.

## Effects I wanted and could not draw well with CPU code art

- **Glass jar**: real refraction (the moss bent at the edges), a fresnel rim that brightens
  at grazing angles, frosted condensation that blurs what is behind, specular streaks that
  follow the curve. Code art gives flat translucent fills plus white strips: reads as
  "drawing of glass", not glass.
- **Moss and soil**: needs many small instanced shapes with lighting (thousands of tufts),
  layered strata with noise displacement. CPU path count got high; textures were low-res.
- **Mushroom caps**: subsurface glow and a spotted texture mapped on the dome; gills lit
  from below. Gradients get close but no texture mapping onto a shape.
- **Starfield/nebula**: depth needs many stars with bloom and slow parallax, nebula with
  domain-warped fbm and additive colour. CPU texture at 480x300 stretched looks smeared.
- **Glowing constellation lines**: want additive bloom along a path with dash animation.
- **Water**: flowing normal-mapped ripples, animated caustics, foam along banks and around
  stones, reflections of the pier. Only static textures plus moving streaks were possible.
- **Waveform**: smooth, per-speaker coloured, glowing; currently polygons + many strokes.

## What an effects language should offer

- Fragment effects over a rect or a path's coverage: uniforms (time, size, pointer, theme
  colours, seed, per-item values like level), noise/fbm/voronoi built in, sampling of
  textures and of the backdrop (for refraction/blur), output blended by mode.
- Particles: emitter, lifetime, velocity field (noise), size/alpha over life, instanced
  sprites; fully GPU, paused under reduced motion.
- Path effects: stroke with gradient along length, glow/bloom radius, dash animation,
  stamp shape along path.
- Caching rules: static effects rendered once per size; animated ones on the compositor,
  throttled by the ambient policy.

## What scripting (Lua) needs to make these themes

- Placement callbacks (where each room/person goes given counts and the stage size),
  reactive to the stage memos; per-item art choice; press/drag/scroll handlers calling stage
  commands; access to `timeline`, `orbit`, `scene` anchors; a stable seeded RNG and noise.

## Worth keeping

- `themes/terrarium/kit.rs`: `press` / `switch` / `radio` / `hold` (named, keyboard and
  screen-reader reachable drawn controls), `seat` (volume slider semantics + drag + keys for
  any drawn person), `said` (short form of the open room's lines with keys/times),
  `rebuild`, `seconds`, `pen` (vector helpers: rounded paths, Catmull-Rom smooth curves,
  leaves, ellipses, glows), `tex` (value noise, fbm, grain; cached per-pixel textures),
  `places_list`.
- River's virtual-time spacing for the timeline (no overlapping stones, compressed gaps)
  and the ruler that follows `timeline.back()`.
- The creature pixel art with per-person hue and states; the mushroom/sprout/fern/rosette
  generators (seeded variety); constellation shapes seeded from names; chain ring drawing.
- `tests/theme_terrarium/support.rs`: populated hosted space with made-up people that
  survive host room updates (re-seating occupancy), RTL switch, pictures; and the two-device
  history-paging test in `theme_river.rs`.
