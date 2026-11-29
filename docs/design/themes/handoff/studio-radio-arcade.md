# Findings: Studio, Radio, Arcade (paused work in progress)

State when paused: all three stages written in full in Rust over `crate::stage`
(`themes/studio.rs`, `themes/radio.rs`, `themes/arcade.rs`, ~1000 lines each), a shared kit
(`themes/studio/kit.rs`), a test rig (`themes/studio/demo.rs`, `test-host` only) and
interaction tests (`tests/theme_{studio,radio,arcade}.rs`). Studio compiled cleanly in an
isolated worktree, and so do Radio, Arcade and all three test files (no warnings; commit
a7d3a139 on feat/themes). **No test was run and no screenshot was taken.** The shared workspace
kept breaking builds (other agents' WIP in FreeSpeak, then the in-progress RemedyUI ambient
work), so I moved to an isolated worktree pair (`themes-ws/iso/{FreeSpeak,RemedyUI}`), where a
cold build takes ~15 min at 2 jobs.

## What each theme does (as written)

- **Studio** (`narrow: false`): rack units for rooms (brushed-metal 1U panels with ears and
  screws, an LCD name window, a lamp: green here / amber occupied / diamond for unread, and mini
  LED meters per occupant from `Person.level`); a transport bar framing `trust_strip`; a
  `timeline` track of message clips (laid out by time with silences compressed, a colour band per
  author, reactions as pin markers that react on press, scrub by drag/wheel/keys, "Back to now",
  `stage::older` near the oldest); channel strips (avatar in a lit frame, a talk lamp with a
  sound-wave shape, a `fader` 0-200 % synced both ways with `set_volume`, an LED meter as an a11y
  Progress, MUTE/SOLO plates); a master section (LED `display_text` with room and clock,
  Mic/Deafen plates, a `knob` "Talk by", hold to talk, share controls, a stereo room meter).
- **Radio** (`narrow: true`, stood on end): a custom tuning dial (glass window, arced scale,
  frequencies 88-108, a glowing needle that glides; drag, wheel, keys, a11y); a 500 ms rest timer
  joins, turning past does not; equal-width station keys under the marks join at once; dial and
  keys scroll sideways together when crowded; presets = `stage::places`; VU columns (avatar,
  segmented meter, a slider for their volume); receipt tape (fixed paper and ink, torn edges,
  perforations, mono timestamps, stamp reactions); console with switch-look Mic/Deafen, mode keys,
  a round PTT, a padlock lamp and `trust_strip` on a lit display.
- **Arcade** (`narrow: true`, upright cabinet): its own palette (tested against the balancing
  rules); a marquee (`display_text` in big red letters with a halo, the pixel icon, the trust strip
  in a bezel); the ROOMS menu with a pixel cursor and game-menu keys; a stage with star sky, city
  and perspective checker floor (cached); players with pixel health-bar level meters and a bracket
  cursor; a CRT side screen with scanlines using `stage::message`; round cabinet buttons; a
  joystick (drag tilt, left/right picks a player with wrap, up/down sets volume continuously while
  held, keys nudge the stick).

## Engine and stage gaps hit

1. **The contrast audit only sees style backgrounds, not painted ones.** Text over painted art
   (paper, glass, LCD) must also carry a `StylePatch` background of the same colour, or the audit
   compares it with the theme's bg. Want: an element can declare its effective backdrop (or the
   painter reports it).
2. **`stage::message` uses FreeSpeak's sheet variants** (`muted`, `small`, `quote`) whose colours
   assume the skin's surfaces. On fixed surfaces (Radio's paper) they fail contrast, so Radio
   prints plain text and loses rich bodies (cards, links, spoilers). Want `message(.., surface)` or
   every variant inheriting the foreground.
3. **No reaction picker in the stage API** (`ChatAction::PickReaction` not exposed): themes can
   toggle reactions but not add a new one.
4. **The `tuner` widget's station labels are painted, not a11y names**, and it can't tell a press
   from a scroll, so Radio has its own dial plus separate named station keys. A tuner with
   per-station child slots and a `settled(after)` callback would cover it.
5. **`fader` lists Increment/Decrement but has no `on_accessibility_action`** (unverified whether
   the engine maps those to keys).
6. **Big buttons can't change variant reactively** (`variant(&'static str)`), so a Mic that should
   be red when off and green when on can only change `lit`.
7. **`PaintCx::cached` clips to the element's box**: shadows and outer glows drawn in a cached
   painter are lost, so every panel is split into an uncached shadow and a cached face.
8. **No front overlay on plain elements**: CRT scanlines or a vignette over text need a layer in
   front of children (scenes have one; ordinary elements don't).
9. **Shared mutable workspace**: building was the real bottleneck. Agents need a pinned engine
   commit or their own worktree pair by default.
10. **Test rig**: a hosted session refreshes members from the host every 400 ms, wiping made-up
    people; the rig pushes `last_member_refresh` into the future. A fake-roster hook in the model
    for tests and screenshots would be cleaner.

## Effects wanted but not drawable cheaply or well on the CPU path

- **Real bloom** on LEDs, lamps, neon trim and the radio needle. Faked with zero-offset `Shadow`
  items and stacked translucent strokes; it looks flat. Needs additive blur of bright pixels
  (screen blend), a GPU post effect.
- **Glass** (dial window, CRT): refraction-like distortion, Fresnel edge light, inner shadow,
  slight chromatic edge. Only gradients and a reflection band were possible.
- **Brushed metal and grain**: thousands of 1 px rects per panel (cached). Fine once, costly to
  rebuild on resize. A seeded procedural noise shader with anisotropic streaks is the right tool.
- **CRT**: scanlines are rects; no curvature, phosphor glow, flicker or roll. Want barrel distort
  + scanline + vignette over a subtree, text included.
- **Ambient motion**: twinkling stars, marquee chase lights, idle needle drift, VU ballistics with
  peak hold. Per-frame repaint of big painters is too expensive; wants compositor/shader loops
  with a policy (the AMBIENT work).
- **Blend modes** (add, screen, multiply) for LED halos on metal, light leaks, ink on paper.
- **Text effects** on real text: glow/outline (neon marquee), emboss (panel captions), LCD ghost
  segments. Only painted text can do any of it, and painted text isn't accessible.
- **Soft shadows under arbitrary paths** (the joystick ball, players on the floor): only filled
  ellipses with alpha.

## Art techniques that worked

- A seeded `noise(u32)` hash for stable procedural detail (grain, stars, city windows, torn
  edges, waveform ticks): the same every frame and every run.
- `kit::once(cx, name, seed, ..)`: `PaintCx::cached` keyed by name, seed and every skin colour,
  so skin changes repaint and static art costs nothing per frame.
- Layering: shadow, then cached face, then live overlays (lamps, meters, selection rings) driven
  by memos; live parts repaint only when `Person.level` or `speaking` change.
- One segmented LED meter helper (`kit::leds`) with zone colours, unlit segments tinted toward
  their zone and a small glow per lit segment; it reads well and all three themes reuse it.
- A theme sub-palette derived from skin roles (`desk()`, `set()`) with `ensure_contrast` for text,
  so Studio and Radio stay legible on every skin.
- Shape as well as colour for states: a slashed ring for silenced, a diamond lamp for unread,
  sound waves for talking, bracket corners for the selected player.

## What an effects language needs

Per-element or per-layer shader passes: blur and bloom, blend modes, procedural noise (value,
simplex, anisotropic), distortion (barrel, ripple), masks from the element's own alpha or text,
a time uniform under the ambient policy, and parameters bound to signals (level, speaking,
selected). Results cacheable as pictures by key. It must apply over children, text included,
without taking them out of the accessibility tree.

## What scripting needs

Bindings to every `stage` memo and command; the kit-level helpers (rebuild on keys, the volume
control, press with name and checked); the stage widgets with all their options; timers that
start only from the person's input (rest-to-join); per-element paint callbacks with `cached`.
The Radio dial and the Arcade joystick are the kind of custom control a script must be able to
define: pointer, wheel, keys, a11y actions and semantics.

## Code worth keeping

- `studio/kit.rs`: art-slot drawing (`slot`, cached `nine`), gradients, glow, screw, brushed
  metal, `leds`, `noise`, `once`/`key`, `who`/`state_words`, `room_leaves`, `one`, `rebuild`,
  `volume` (drag, wheel, keys, a11y slider), `press`, mode names, `msgs`/`plain`/`hms`, emoji
  helpers. It should become shared (common or a stage kit), not live under Studio.
- `studio/demo.rs`: the test rig (host, made-up people/rooms/messages/levels, a11y find and act,
  PNG shot). Worth promoting to a shared test helper.
- The Radio dial (`band`, `paint_dial`, the rest timer) and the Arcade joystick (`joystick`,
  `step_player`): self-contained custom controls and good references for scripted ones.
- Studio's track layout (`lay_out`: time with compressed silences) and its timeline use.
- The tests: they encode the spec (the fader sets volume, Solo silences the others, resting
  joins and turning past doesn't, the joystick picks and sets volume, the menu walks by keys),
  plus crowded and RTL cases. Not yet run.

No screenshots exist yet.
