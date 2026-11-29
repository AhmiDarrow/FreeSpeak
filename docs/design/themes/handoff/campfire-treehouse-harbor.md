# Findings: Campfire, Treehouse, Harbor (paused work in progress)

Status when paused: all three themes are written (layout, art, interactions, tests). The
code compiles and checks (see the compile note below). No screenshots were rendered yet:
the shared tree did not build because of other agents' half-finished edits, so I built in
my own worktree (`themes-ws/wt-c`), and the pause came before the first picture.
Committed files (my own only):

- `crates/freespeak-ui/src/themes/campfire.rs`, `campfire/kit.rs` (the shared pixel-art kit)
- `crates/freespeak-ui/src/themes/treehouse.rs`, `harbor.rs`
- `crates/freespeak-ui/tests/theme_campfire.rs`, `theme_treehouse.rs`, `theme_harbor.rs`,
  `tests/pixel_world/mod.rs` (a populated space: peers joining over loopback, speaking,
  unread, reactions; press by name; audit; snapshot to PNG)
- `crates/freespeak-ui/assets/themes/{campfire,treehouse,harbor}/ASSETS.md` (slot lists)

The theme tests have not been run yet.

## What each theme does (as written)

- **Campfire**: top-down camp, laid out from the rooms (grid of clearings that grows with
  voice rooms; rows of signboards for text rooms; AFK room as the pond; trailhead with
  tents for people not in voice). Fires flicker (8 cached frames), sparks rise, fireflies,
  pond shimmer, warm light pools screened over the ground. Pressing a fire walks your
  figure along a lerp (about 0.3 to 1 s) and then joins; under reduced motion it joins at
  once. Ten seats a fire, the tenth a "+N" seat whose screen-reader label names everyone
  else. Seats above the fire face you, those below show their backs. Boards show an unread
  notice (a red-sealed paper with "!") plus the count on their plate, and a lamp for the
  open room. Messages are on a scroll (rods painted at top and bottom).
- **Treehouse**: one great tree, taller as there are more voice rooms. Houses alternate
  left and right on branches. Lit windows with the occupants' faces (two windows and the
  door), "+N" on the porch, a flag on your house. Lanterns hang from the porch ends and the
  low boughs: lit with a red "!" flag while unread. Rooms past the hooks go in the mailbox,
  which flies its flag while any is unread and lists them in a popover. Its accessible name
  lists every room inside, so the names stay reachable. The speaker's name is carved on a
  smoothed bark patch (a text element styled as carving, read as "X is talking"). Signs
  are newest first, with nails.
- **Harbor**: sky, moon, clouds, hills with town lights; the sea with drifting shimmer
  and a moon path. A lighthouse on the rocks; its beam (a screened gradient triangle) eases
  toward whoever talks on your boat, then on a moored boat, and sweeps while nobody does.
  Your boat is big, with people on deck at twice the size, name plates over them, and the
  room name and a 1 s clock. Moored boats for the other voice rooms (your own berth shows
  empty ripples), a rowboat for AFK, people on the dock. The left panel holds the
  lighthouse header, the text rooms (unread badge) and the dock list. The right panel is
  the notice board with pinned notes.
- **Shared** (`campfire/kit.rs`):
  - A `Canvas` (rect, dither, Bayer gradient, ellipse, line, blit, selective outline, rows
    of characters to pixels) turned once into cached `Image`s.
  - Seeded noise.
  - **Figures from the fingerprint**: skin, hair, five hair styles including a cap, shirt,
    pants, and bots with an antenna. Poses: stand, walk ×2, sit, sit-back. Mouth open
    while talking.
  - State marks drawn as shapes: sound arcs plus a light ring for speaking, a crossed mic,
    crossed headphones, a screen for sharing, a gold arrow for you.
  - Faces for cards and name tags.
  - Pine, bush, rock, grass clusters, flowers, stars, fireflies, lantern.
  - Hotspots: transparent buttons with the theme's focus ring and a hover signal the art
    lights.
  - Plank buttons: a solid face for contrast, painted grain and nails, and a lamp while on.
  - The shell: a wide or phone layout, top bar with the trust strip, controls bar, and a
    "Volumes" popover with per-person volume and Mute for me.
  - Message cards using `stage::message`.
  - `rebuilt()`: rebuilds the scene only when room ids, names or kinds change.
  - Every art piece goes through `kit::slot` / `slot_frame`, so a PNG override works
    through `common::art`.

## Engine and stage gaps I hit

1. **No pixel font in scene labels.** `TextPaint` has no family, and the user's UI-font
   setting is applied after `tune`, so a theme cannot put Ahmi Pixel on its own labels or
   plates. Wanted: a text family (or a role such as "display") a theme can set per element
   or per `TextPaint`, separate from the body font.
2. **No subtree theme.** Parchment (light paper, dark ink) is impossible around
   `stage::message`, because the message body takes the window's text colour. So the scroll,
   the signs and the notes are all dark paper. Wanted: a theme or colour override for a subtree.
3. **Ambient time.** I wrote my own throttled ticker on `ui.after`. It stops when the
   stage is removed, under reduced motion and when occluded, but it is not off-screen aware
   and repaints the whole live layer at about 9 fps. AMBIENT.md (throttled loops,
   compositor-driven transform and opacity) would replace it. The beam sweep and the bob
   should be compositor transforms, not repaints.
4. **Glow as an ellipse.** There is no elliptical radial brush, so I push a scale transform
   around a circular radial gradient inside a Screen layer. It works, but it is a
   workaround, and I don't know if the CPU renderer does Screen well (not seen yet).
5. **Hotspots.** To get a clickable region with no fill, the theme's focus ring and hover
   feedback, I had to set local style on a `button` element and track hover in a signal so
   the art could light it. A stage-level "hit region" element would help: a named rect or
   polygon, button semantics, focus ring drawn as an outline around the art shape.
6. **Letterboxing with `pixel_perfect`.** Scale floors to a whole number, so there are
   wide bands round the art. I draw the backdrop 200 px past the design on every side so
   the bands show forest, sea or sky. A "bleed" option on scene (draw past the design up
   to the box), or Fit::Cover with safe-area anchors, would make this explicit. Below
   scale 1 (phones), the pixel art scales smoothly and loses crispness. A 0.5 step, or
   per-size art, is needed.
7. **Labels over art and contrast.** The audit measures text against the ancestors'
   style backgrounds, not the art, so every label over art needs its own plate background.
   That is fine for legibility, but a text shadow or outline style would allow lighter,
   prettier labels (like the concept's white names with a dark edge).
8. **Missing commands.** None blocked me. `stage::message` covers reactions. The one I
   lacked was a reaction picker for a message (`ChatAction::PickReaction`), which is not in
   `stage`.
9. **Shared tree.** One agent's broken file stops everyone's build. A worktree per agent,
   synced on commit, is how I got builds.

## Effects I wanted but could not draw well or cheaply in code/CPU art

- **Fire.** Wanted: a layered flame with a heat-shimmer distortion above it, additive
  core, embers with motion trails, and light that flickers on the nearby ground and faces
  (light falling on figures from the fire's direction). Got: 8 precomputed frames from a
  height-field ramp, a few spark pixels, and a screened radial pool. It looks fine but
  flat: no distortion, no lighting on sprites, and the frames loop visibly.
- **Light and shadow.** The concepts are lit scenes: firelight rim light on people,
  lanterns lighting branches, moonlight. CPU pixel art can only pre-bake one light. Wanted:
  a light pass (2D point lights over a normal or height hint, or just multiply-darken plus
  additive lights) so night scenes get dynamic light pools.
- **Water.** Wanted: animated reflections (boats and lamps mirrored and broken by
  ripples), a moving moon glitter path, foam at hulls. Got: drifting light dashes and a
  few hard reflection lines. A displacement or ripple shader over a reflected copy of the
  layer is the real fix.
- **Lighthouse beam.** Wanted: a volumetric cone with soft edges, dust or mist texture,
  brightening where it hits, sweeping at 60 fps on the compositor. Got: a hard-edged
  gradient triangle eased per tick.
- **Fireflies and lanterns.** Wanted: soft bloom and a gentle bob on the compositor.
  Got: a radial glow per firefly per frame (16 to 22 gradient fills each repaint).
- **Bloom in general.** A cheap post-bloom over bright pixels would sell every lamp,
  window and fire.

## Pixel-art techniques that worked

- Limited ramps per material (grass 4, dirt 4, bark 5, leaves 5) with hue-shifted
  shadows (`dark()` mixes toward blue-purple, `light()` toward warm yellow).
- Selective outline: dark on the sides and bottom, a lighter line on the lit top.
- Clustered texture: patches plus tufts for grass, clumps in the canopy. Never per-pixel
  noise.
- Ordered (Bayer 2×2) dithering for sky gradients and the moon halo.
- All static art drawn once into an `Image` keyed by the layout. Per frame there are only
  a handful of images, glows and sprites.
- Characters as row strings with a palette; outline added in code.
- Faces read at 7×6 pixels.

## What an effects language would need (for these three)

- Additive and screen blending, bloom, 2D point lights with falloff, and a
  multiply-darkness layer.
- Distortion (heat haze, water ripple) sampling the layer below.
- Particle emitters (sparks, embers, fireflies, leaves, mist) with spawn rate, lifetime,
  velocity, gravity, colour over life and size over life. They should run on the GPU or
  compositor, be throttled by the ambient policy, and freeze to one frame under reduced
  motion.
- Animated parameters bound to stage data: the beam angle to the speaker's position, glow
  intensity to a voice level (`Person.level`), window light to occupancy.
- Palette quantisation, so effects stay inside the theme's pixel palette (optional
  dithering).

## What scripting (Lua) would need

- Layout from room and people lists (these themes' `camp()`, `tree()` and `harbour()`
  are pure functions of rooms: an ideal Lua fit).
- Painting into a cached canvas (the kit's `Canvas` API), plus a per-frame live layer.
- Hotspots, plates and screen-reader-only labels (`said`), and seat helpers (`seat()`,
  "+N" with names).
- Timers for walk-then-act, gated so a command still comes from the press.

## Worth keeping

- The pixel kit's `Canvas`, ramps and outline, noise, and the cached-image pattern.
- **Figures from fingerprints** (`look`, `figure`, `face`, marks): the same person looks
  the same in every pixel theme. A good candidate for a stage-level part.
- The layout functions and their tests (fires, seats, tree, harbour), `seat`/`seat_words`
  (crowding with names for screen readers), `room_words`/`person_words`.
- `pixel_world` test helper (a real populated space for any theme's tests and shots).
- The plank button and shell, if themes keep a FreeSpeak-drawn chrome.

## Compile note

The themes compiled against HEAD `ab6a1f3b` in my worktree (`cargo check -p freespeak-ui
--features test-host`). Final check: lib and tests compile with no errors or warnings. Committed as `0ab8ff43`. The shared tree did not
build at that moment, because of other agents' in-progress edits in `views/voice.rs`,
`themes/custom/*` and other themes.
