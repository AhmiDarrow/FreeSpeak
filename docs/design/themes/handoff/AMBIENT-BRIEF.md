# Ambient motion for themes: the API

How to make a theme's background move beautifully and cheaply in RemedyUI. Read this before you
animate anything in `crates/freespeak-ui/src/themes/<id>.rs`.

The rules the engine enforces for you:

- Ambient motion runs at the window's **ambient rate** (30 fps focused, 10 fps in the
  background, 15 fps and "light" on battery by default), never every vsync.
- It **stops completely** (zero frames, zero timers) while the window is minimized, hidden or
  covered, while the element is scrolled out or clipped away, while the user picked "Still",
  and under reduced motion. It resumes on its own.
- FreeSpeak sets the policy from Settings > Appearance > Animated backgrounds (Full, Light,
  Still), "Slow down while FreeSpeak is in the background" and "Still on battery". You never
  read those settings yourself: just use the API below.

So: **never call `request_next_frame` for decoration, never start your own timers.** Use one of
the three tools below, cheapest first.

## 1. Static art: draw once, keep the picture

Anything that does not move (sky, hills, the tree, the harbor wall, the room) goes in a painter
with `PaintCx::cached`. It is rasterized once into a picture at device resolution, uploaded to the
GPU once, and reused until the key, size or scale changes.

```rust
let backdrop = ui.el("backdrop").fill().paint(move |cx| {
    let night = is_night();
    cx.cached(key(("campfire-backdrop", night)), |cx| draw_hills_and_sky(cx, night));
});
```

Put everything the drawing depends on in the key (theme colors, a variant, a seed).

**Keep moving things out of that element.** Put each moving thing in its own small element on
top (a child or sibling placed over the backdrop). Then a firefly's tick re-records and
re-rasters only the firefly, never the backdrop. (Parents are no longer re-recorded when a
child repaints.)

## 2. Pure transform or opacity: a compositor loop (no UI-thread work at all)

A lighthouse beam turning, a lantern glow breathing, clouds drifting, a sign swaying, a star
pulsing: if the art does not change and only moves, rotates, scales or fades, describe the loop
once. The compositor runs it on its own. Nothing is painted again and nothing is re-rastered;
only the layer's screen area is presented.

```rust
use remedy_ui::view::AmbientLoop;            // also remedy_ui_view::AmbientLoop
use std::time::Duration;

// Beam: drawn once (pointing right from its pivot), turned by the compositor.
let beam = ui.el("beam").fill().pass_through()
    .paint(|cx| fx::light_cone(cx.list, pivot, 0.0, 900.0, 0.35, warm))
    .ambient_loop(AmbientLoop::spin(pivot, Duration::from_secs(12)));

// Glow breathing between 60 % and full every 3 s, this lantern a third of a cycle in.
let lantern_glow = ui.el("glow").width(160.0).height(160.0)
    .paint(move |cx| fx::glow(cx.list, Point::new(80.0, 80.0), 80.0, amber, 1.0))
    .ambient_loop(AmbientLoop::pulse(0.6, 1.0, Duration::from_secs(3)).phase(1.0 / 3.0));

// Clouds drifting 40 px right and back over 30 s.
clouds.ambient_loop(AmbientLoop::drift(Vec2::new(40.0, 0.0), Duration::from_secs(30)));
```

Loops: `spin(center, period)` (full turns), `sway(center, from_rad, to_rad, period)`,
`drift(by, period)`, `pulse(from_opacity, to_opacity, period)`,
`breathe(center, from_scale, to_scale, period)`; `.phase(0..1)` offsets one, `.wave(Wave::Saw)`
or `Wave::Sine` picks the curve; several `.ambient_loop(..)` calls compose. Coordinates are the
element's own. `el.set_ambient_loops(vec![..])` replaces them later (an empty vec stops them).
The element gets a compositor layer of its own, **clipped to its box**: size the element to
cover everything the motion reaches (for a beam, the whole scene).

Paused: loops hold where they are. Reduced motion: they rest at their start (phase 0); design
phase 0 to be a good still frame.

## 3. Art that changes: an ambient painter

Fire shapes, particles, fireflies wandering, a river's surface, VU needles fed by the theme:
anything whose drawing changes. Call `cx.ambient()` in the painter:

```rust
let fire = ui.el("fire").width(120.0).height(160.0).paint(move |cx| {
    match cx.ambient_at(15) {                     // a flame needs at most 15 fps
        Some(tick) => {
            let t = tick.t.as_secs_f32();
            let n = if tick.light { 6 } else { 18 };  // light mode / battery: fewer embers
            draw_flame(cx, fx::flicker(t, 1), n);
        }
        None => draw_flame(cx, 0.9, 6),           // still frame: paused, Still, reduced motion
    }
});
```

- `cx.ambient() -> Option<AmbientTick { t, dt, light }>`: `None` means draw a good still
  frame. `t` is the frame time (sample curves with it; it is continuous, so pure functions of
  `t` resume exactly), `dt` is the time since this element's last tick (capped at 0.25 s; use it
  if you integrate motion), `light` asks for a lighter drawing.
- `cx.ambient_at(fps)`: the same, never more often than `fps` (the policy's rate is the other
  cap).
- The element is drawn again at the ambient rate while it is seen, and gets its own compositor
  layer (clipped to its box), so its repaint re-rasters only itself. Keep these elements
  **small** (one per lantern, a strip for the river), not window-sized.
- `cx.request_frame_in(Duration)`: one repaint later (a blink, a timed change), seen-only.
- Keep heavy static parts inside `cx.cached(...)` within the same painter, or better in a
  separate element under it.

## 4. Effect helpers: `remedy_ui_widgets_stage::fx`

All deterministic, all cheap. Combine with the three tools above.

| Helper | What for |
|---|---|
| `fx::flicker(t, seed)` | Fire brightness, 0.72..1, irregular flutter over a slow swell |
| `fx::twinkle(t, seed)` | Star brightness, 0.25..1, each seed at its own pace |
| `fx::breathe(t, period)` | 0..1..0 eased |
| `fx::noise1(t, seed)` | Smooth 1D noise, 0..1 |
| `fx::rand(seed, i)` | Stable random 0..1 for item i (star positions, sizes) |
| `fx::value_noise / perlin / fbm(x, y, ..)` | 2D noise, 0..1 |
| `fx::noise_image(&NoiseSpec::new(w, h, cells, color).octaves(4).seed(7).ramp(stops))` | A tileable noise texture, made once and shared (GPU uploads it once) |
| `fx::blur(&image, radius)` | A picture blurred once and kept: bloom, haze, soft shadows |
| `fx::glow(list, center, radius, color, strength)` | Additive radial glow (light pools, lantern halos, embers) |
| `fx::light_cone(list, apex, angle, length, spread, color)` | Additive beam with soft edges |
| `fx::scroll_tiled(list, &image, rect, offset, tile)` | A texture drawn tiled at any offset: moving water, mist, clouds |
| `fx::shimmer(list, &image, rect, t, speed, strength)` | Two-layer additive water shimmer from one cached texture |

`Blend::Plus` (additive) is new in `remedy_ui_paint`: push
`Item::PushLayer { opacity, blend: Blend::Plus }` ... `Item::PopLayer` around light so glows stack
like light instead of muddying (prefer it over `Blend::Screen` for light).

### Recipes

- **Starfield**: stars as a cached picture of dim dots (backdrop), plus a few dozen bright ones in
  one small ambient painter drawing `fx::twinkle(t, i)` per star, or each bright star as a tiny
  element with `AmbientLoop::pulse(0.3, 1.0, period).phase(fx::rand(seed, i))` (zero UI work).
- **Campfire**: logs and stones cached; a flame element (`ambient_at(15)`, `fx::flicker`) with
  embers as particles (pure functions of `t` and `i`: spawn = `fx::rand(seed, i)`, rise with age,
  loop); a glow element over it with `AmbientLoop::pulse`.
- **River / harbor water**: water body cached; a strip element with
  `fx::shimmer(cx.list, &img, rect, t, speed, 0.4)` where
  `img = fx::noise_image(&NoiseSpec::new(256, 128, 8, pale).octaves(3))` (made once).
- **Lighthouse**: tower cached; beam element covering the scene with `fx::light_cone` and
  `AmbientLoop::spin` about the lamp.
- **Fireflies / treehouse lanterns**: each lantern glow a small element with `AmbientLoop::pulse`
  (different `.phase`); fireflies in one ambient painter over the canopy area (`light` halves the
  count).
- **VU meters (studio)**: `remedy_ui_viz` meters are live data, not decoration: they keep moving
  in Still mode, slow down in the background and stop when hidden.

## 5. Stage widgets already obey the policy

`sprite`/`pixel_art` frame animation (stepping only as fast as the sprite's own fps), `orbit`
turning, `display_text` marquee and split-flap flips: all run at the ambient rate, stop when
unseen, paused or Still, and resume. `timeline` flow and `viz` meters are live: they slow in the
background and stop when hidden, but keep working in Still mode.

## 6. Checking your theme's cost

- `ui.ambient()` is the window's current rate (`None` = paused); `ui.ambient_waiting()` counts
  painters scheduled and parked.
- `ui.last_frame_stats().repainted` lists what repainted in the last frame: during an ambient tick
  it should be only your moving elements, never the backdrop.
- The benchmark `cargo test -p remedy-ui --test ambient_budget` (RemedyUI) shows the budgets the
  engine holds itself to; run your theme under `remedy_ui_view::Ui` the same way to check yours.

## API at a glance

| Where | API |
|---|---|
| App | `App::set_ambient_policy(AmbientPolicy)`, `App::ambient_policy()` |
| Policy | `AmbientPolicy { mode: AmbientMode::{Full, Light, Off}, fps, light_fps, unfocused_fps, power_saving_fps: Option<u32>, follow_reduced_motion }`, `AmbientPolicy::default()`, `AmbientPolicy::off()` |
| Ui | `ambient() -> Option<AmbientRate { interval, light }>` (tracked), `tick_interval(TickKind)`, `set_ambient_policy`, `set_power_saving`, `is_power_saving`, `ambient_waiting()` |
| PaintCx | `ambient()`, `ambient_at(fps)`, `request_frame_in(d)`, `cached(key, f)` |
| El | `ambient_loop(AmbientLoop)`, `set_ambient_loops(vec)`, `is_seen()`, `resume_when(TickKind, f)` |
| Compositor | `AmbientLoop::{spin, sway, drift, pulse, breathe}`, `.phase()`, `.wave()`; `Compositor::set_ambient` |
| Effects | `remedy_ui_widgets_stage::fx::*`, `remedy_ui_paint::Blend::Plus` |
| Timers | `remedy_ui_viz::Ticker::ambient(el, clock, step)` for decoration loops, `Ticker::new` for live data |
