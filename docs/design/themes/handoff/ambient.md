# Ambient animation: status (paused for RemedyLua)

## Done and committed

- RemedyUI `70aecc3` (feat/themes):
  - `AmbientPolicy`: Full, Light or Off; 30 fps focused, 10 in the background, 15 on battery. It follows reduced motion. Set it with `App::set_ambient_policy`.
  - `PaintCx::ambient()`, `ambient_at(fps)` and `request_frame_in`. Unseen painters park instead of asking for frames, `request_next_frame` included.
  - `El::ambient_loop(AmbientLoop::…)` runs loops on the compositor. The runner wakes it at the ambient rate.
  - The viz `Ticker` and the stage widgets follow the policy.
  - A child's repaint no longer re-records its ancestors.
  - `Blend::Plus`.
  - `stage::fx` effect helpers.
  - `SystemSettings::power_saving` on Windows and Linux.
  - Docs: `docs/design/09-performance-and-resources.md` (Ambient motion), `04-rendering.md`, `CHANGELOG.md`.
  - Tested: compositor, view (`tests/ambient.rs`, 12 tests), viz, stage. `cargo check -p remedy-ui --features full` passed.
- FreeSpeak `7ba5ecf1`: the `animated_backgrounds`, `backgrounds_slow_unfocused` and `backgrounds_still_on_battery` settings, with a round-trip test. `cargo test -p freespeak-core --lib settings` passed.
- `themes-ws/AMBIENT.md` is the API guide for theme authors. Main was told.

## Not done (saved, not compiled)

- `ambient-remedyui-unverified.patch`, for RemedyUI:
  - CPU compositing limited to the damaged area: `remedy-ui-render-cpu/src/composite.rs`, plus a test that checks the partial frame matches a full one.
  - `tests/ambient_budget.rs` with budget asserts, and its scene in `tests/ambient_scene/mod.rs`.
  - `examples/ambient_bench.rs`: a real-window run that reports per-process CPU time.
- `ambient-freespeak-unverified.patch`, for FreeSpeak:
  - `app.rs`: the `ambient_policy()` mapping, applied in `follow_model`, with a test.
  - New lines in `lang/template.flang`.
- `ambient-freespeak-appearance-snippet.rs`: the Settings → Appearance → Animated backgrounds section. `appearance.rs` also holds another agent's uncommitted work, so this is kept as a snippet rather than a patch.
- Not run yet: remedy-ui's own test suite (`request_next_frame` parking may affect runner tests), clippy, `cargo xtask docs-index`, and the freespeak-ui tests.
- No real-window measurement has been taken yet.

## Measurements so far

Headless runner, debug build, 800×600, CPU renderer, 50 sprites plus a beam across the whole window:

| Case | fps | ms per frame (debug) |
|---|---|---|
| Idle window | 0 | 0 |
| Ambient API, focused | 30.0 | ~488 |
| Ambient API, in the background | 10.0 | ~528 |
| Ambient API, minimized | 0 | 0 |
| Naive (repaint every frame), focused | 60.0 | ~488 |
| Naive, minimized | 0 | 0 |

The frame counts already meet the budgets. The time per frame does not: `CpuCompositor` composites the whole window on every present, so the ambient and naive cases cost the same per frame. The unverified patch composites only the damage. The next step is to apply it and re-measure.
