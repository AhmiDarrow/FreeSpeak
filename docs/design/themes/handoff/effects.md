# Visual effects for themes: fire, water, glow, light, particles

Research for RemedyUI + FreeSpeak themes. Date: 2026-11-19. Status: recommendation, no code changed.

## Summary (read this first)

**The problem.** Themes need moving fire, water, caustics, glow and bloom, heat shimmer, light pools,
beams, starfields and embers. Today the display list can't express them. The engine has no blur or
filter items in code yet, the CPU path would be slow, and untrusted themes may not ship shaders.

**The recommendation, in four lines:**

1. **Every theme, built-in or untrusted, uses one effect description that is data, not code**: a small
   typed graph of nodes (noise, flow, gradient, glow, distort, particles, blend) that the engine maps
   onto a **fixed library of our own optimized GPU kernels**. Untrusted themes can't run their own code
   on the GPU, so the GPU-hang, driver-bug and side-channel risks don't apply to them.
2. **Built-in themes use the same graph.** Rust code may also add new kernels to the library, written in
   plain WGSL and compiled at start-up like the other pipelines. Every kernel we add becomes available to
   everyone, which keeps the "anyone can build what we build" parity rule.
3. **Don't create a new language now.** The graph *is* the language's IR. If a gap later turns up that no
   kernel covers, add a short text syntax for the same IR (sketched in §6). It compiles straight to
   naga IR for the GPU and to a Rust evaluator for the CPU. It has no loops beyond small constant ones, no
   memory access and a static cost. **Raw WGSL from untrusted sources: never.** naga validation proves
   memory safety, not cost, and a single slow shader can reset the GPU (Windows TDR) or bug-check the
   machine.
4. **Cheap by construction.** Most of the concept art (lantern glow, light pools, lighthouse beams,
   twinkling stars) needs **no shader at all**: radial gradients plus a new additive (`Plus`) blend mode,
   animated by the compositor. Shader kernels run in their own small layer at reduced resolution, at a
   declared ambient frame rate (30, or 15 on battery), only while visible, and they degrade to a still
   frame under budget pressure, reduced motion or the CPU renderer.

**What to do first (Phase 0–1, small):** add `Blend::Plus`, add an *effect layer* to the compositor that
ticks on its own clock with damage limited to its bounds, and ship 6 kernels (noise-fire, water/caustics,
bloom/glow, distortion, analytic particles, light/beam). Then wire FreeSpeak's `scene` element to
effect graphs in `.rui`/Lua.

| Need | Built-in themes | Untrusted themes |
|---|---|---|
| Glow, light pools, beams, star twinkle | Display list: gradients + `Plus` blend + compositor animation | Same |
| Fire, water, caustics, shimmer, bloom, particles | Effect graph over kernel library | Same graph, same kernels |
| Something no kernel can do | Write a new kernel in WGSL (trusted, reviewed, shipped in the engine) | Ask for a kernel, or later the restricted language (§6), off by default |
| Raw WGSL | Allowed for engine/app code (already in 04-rendering.md) | Never |
| CPU renderer | Low-res Rust kernel or still frame | Same |

---

## 1. What RemedyUI has today (evidence from the code)

- **Display list** (`remedy-ui-paint/src/lib.rs`, `Item`): `FillRect`, `Border`, `Shadow`, `FillPath`,
  `StrokePath`, `Glyphs`, `Image`, `Video`, `Texture`, clips, `PushLayer{opacity, blend}`, transforms.
  `Blend` is only `Normal | Multiply | Screen`. **No `Filter` / `BackdropFilter` / blur item exists
  in code**, although `04-rendering.md` lists them as built-in. That is a doc/code gap to close
  either way.
- **GPU renderer** (`remedy-ui-render-gpu`): everything is drawn through `vello_gpu` 0.4 with the
  same `Painter` as the CPU renderer (`renderer.rs`). The doc's "uber-shader" set doesn't match the code.
  The one hand-written pipeline is **video conversion** (`video.rs`): a small WGSL render pass into an
  RGBA texture that the vello scene then samples as an external texture. **That is the template for
  effect kernels.** `Item::Texture` + `GpuContext::register_texture` (`external.rs`) already let GPU
  content made outside vello be placed in a display list. `catch_errors` already wraps foreign GPU
  work in wgpu error scopes.
- **CPU renderer** (`remedy-ui-render-cpu`): `vello_cpu` with the u8 pipeline. `Item::Texture` can't be
  drawn there; it is read back and drawn as an image.
- **Compositor** (`remedy-ui-compositor`): layer tree with `content_version` (bump re-rasters tiles),
  256/512 px tiles, a `Damage` rect set, and compositor-owned transform/opacity/scale animations
  (`animate_opacity`, `animate_offset`, `animate_scale`). `set_reduced_motion` exists. The host has
  `Occluded(WindowId, bool)` (`remedy-ui-host/src/lib.rs:983`), and `01-threads-and-frames.md` says
  hidden windows present nothing and an idle window costs zero wakeups.
- **GPU timing** (`gputime.rs`): two timestamp queries per frame, read back asynchronously, **only while a
  trace records**. It's per-frame, not per-pass. It already needs `TIMESTAMP_QUERY`.
- **Backends:** D3D12, Vulkan, Metal, **GL 3.3 / GLES 3.0 and WebGL2**. Those last three have
  **no compute shaders**, so every effect must have a vertex+fragment path. Compute can only be an
  optional speed-up.
- **No power-source API** in the bridges (grep found none), so "on battery" must be added per bridge.
- **FreeSpeak** (`docs/design/themes.md`): built-ins are Rust, people's themes are `.rui` + Lua 5.4 +
  assets, "No URLs, no shaders". The `scene` element has layered art and parallax. Reduced motion turns
  off ambient motion. Budget: "idles at Traditional's frame cost when nothing changes, pauses animation
  when hidden". The Lua sandbox has an instruction budget (5M/call) and 4 MiB memory
  (`freespeak-lua/src`). Lua returns element trees, never raw drawing, and that rule should hold for
  effects too.

## 2. Why the problem is hard

Three different costs get mixed up under the word "effects":

1. **Pixel cost.** Per-pixel noise (fire, water) at full resolution over a 2560×1440 window is
   3.7 M pixels × ~100–300 ALU ops each frame. That's trivial for a discrete GPU, real for an integrated
   GPU on battery, and impossible on the CPU at 60 fps. Soft effects (glow, fire, fog) look the same
   at 1/2–1/4 resolution, upsampled with bilinear filtering. That cuts cost 4–16×.
2. **Frame cost.** An effect that animates makes the window redraw every frame. Without a separate
   layer, that re-rasters the whole page through vello every frame. This is the real battery killer, more
   than the shader itself.
3. **Trust cost.** Code from strangers that runs on the GPU can hang the GPU (OS-level reset), hit driver
   compiler bugs, and act as a timing side-channel. §5 has the evidence.

A good design attacks all three: low-resolution kernels, an isolated effect layer with its own clock and
damage, and no stranger code on the GPU.

## 3. Options compared

### Option A — Our own restricted shader language compiled to WGSL

**What it would need**

- Pure function per pixel: `(uv, px, time, uniforms, ≤N declared textures) → color`. No storage
  buffers, no atomics, no writes, no pointers, no derivatives in divergent control flow.
- Loops only `for i in 0..K` with constant `K ≤ 16` (Skia's runtime effects enforce the same
  "ES2 loop" structure and reject recursion; [Skia loop rule commit][sksl-loops],
  [SkSL unrolled-size check][sksl-size]). No recursion.
- A **static cost model**: count ops after unrolling (ALU = 1, transcendental = 4, texture sample =
  8, an arbitrary but calibrated table), reject over budget, and multiply by the layer's pixel area at
  its resolution scale to get a per-frame estimate. Skia does exactly this for its CPU backend
  ("program is too large" when unrolled size exceeds the cap; [sksl-size]).
- Two backends from one IR: naga `Module` built directly (never via WGSL text), validated by
  `naga::valid::Validator`, then handed to wgpu. Plus a Rust tree-walking evaluator for the CPU path
  at low resolution, or a still frame.
- A GPU-time watchdog: measure, then demote over budget (see §8).

**Prior art**

- **Skia SkSL runtime effects / Android AGSL**: GLSL-like source, uniforms + child shaders only
  (`.eval()`, no raw texture access), strict ES2 mode (bounded loops, no recursion, size cap)
  ([skia.org SkSL][sksl], [SkRuntimeEffect.h][skre], [AGSL][agsl]). This is the closest prior art to a safe
  runtime effect language. Note that it is aimed at *app developers*, not hostile content.
- **Flutter FragmentProgram**: GLSL fragment shaders only, compiled at **build time** by the Flutter
  tool, no UBO/SSBO, only `sampler2D`, no unsigned ints/bools, no vertex shaders. Skia compiles at load
  time "which can be expensive" ([Flutter shaders][flutter]). Lesson: restrict hard, compile ahead
  of time.
- **Godot shading language**: own GLSL-like language with stage-specific built-ins (`TIME`,
  `UV`, `TEXTURE`), transpiled per backend ([Godot canvas_item][godot]). Lesson: an own language mostly
  buys controlled built-ins and portability. It is not a sandbox.
- **Shadertoy**: shows that pure `(fragCoord, iTime) → color` functions can express fire, water,
  caustics and starfields. It also shows how trivially one shader can take 50 ms/frame. Its safety is the
  browser's (WebGL/ANGLE validation + GPU process watchdog), not the language's.
- **Bevy materials** and **Unity Shader Graph**: trusted developer tools. Graphs compile to shader
  source, with no adversarial model.

**Verdict.** It's feasible and the safest form of "code". But it is a compiler, a cost model, a CPU
evaluator, docs, an editor story and a red-team, about a quarter's work done properly. It also doesn't
remove GPU-side risk entirely: a correct, within-budget program still reaches the driver's compiler.
**Not first. Possibly later, as the text form of the Option C IR (§6).**

### Option B — WGSL directly, validated with naga (a subset checker)

- naga validates types, uniformity and resource bindings, and wgpu adds bounds checks on buffer and
  texture access by default. WebGPU's model relies on "robust buffer access" plus implementation
  workarounds ([WebGPU spec, security][webgpu-sec]).
- **Infinite loops**: wgpu/naga gained `force_loop_bounding` for SPIR-V, because infinite loops are UB
  downstream and let driver compilers drop bounds checks. Dawn has the same "loop hardening" transform
  ([wgpu loop bounding][naga-loop], [Dawn loop hardening][dawn-loop]). A bounded loop of 2³²
  iterations is still a hang, though.
- **What validation can't give you**: a cost bound. You'd need a subset checker on naga IR that
  rejects storage, atomics, non-constant loops, recursion (WGSL already forbids it) and counts ops.
  At that point you have written Option A's checker, with a worse surface: WGSL invites authors to write
  things the checker then refuses. Error messages come out in WGSL terms, and there's no CPU fallback
  path.
- `04-rendering.md` already allows **app** (trusted) WGSL effects, validated by naga. Keep that for
  apps and engine code. **Don't extend it to untrusted themes.**

**Verdict**: right for trusted code (built-in kernels, apps); wrong for strangers.

### Option C — Declarative effect graph over a fixed kernel library (recommended)

An effect is **data**: a small DAG of typed nodes with parameters, bound to theme signals
(`$speaking`, `$level`, `$room_count`). The engine maps each graph onto **pre-built, pre-compiled
pipelines** (an uber-shader per kernel family, specialised by uniforms). It never compiles anything at
theme-load time.

- **Safety**: nothing executes. The parser is a fuzzed data parser, like `.rui`. Each parameter has a
  type and a range, clamped at load. Costs are known per kernel, so a graph's cost is the sum of its
  nodes × its area × its resolution scale × fps, computed at load and checked against a budget. The GPU only
  ever sees our shaders, which we test on our CI matrix.
- **Speed**: our kernels are hand-optimised (half-res, separable blurs, dual-filter bloom, analytic
  noise with baked lookup textures). The pipelines are made at start-up from the persistent cache,
  matching the "nothing compiles after start-up" rule in 04-rendering.md.
- **CPU fallback**: every kernel has a Rust implementation at low resolution (or a declared still
  frame). They are tested against the GPU output with the same tolerance the golden tests use.
- **Prior art**: **Lottie / After Effects effects** and **Rive** ship effects as parameterised
  data interpreted by a fixed renderer. Rive's vector feathering is a renderer-level effect instead of
  per-file shaders, and it needs Rive's own renderer, which shows the price of the fixed-library path:
  each effect is renderer work ([Rive feathering][rive]). **bevy_hanabi** builds particle behaviour
  from an expression graph that is generated into WGSL compute shaders ([hanabi][hanabi]): the
  graph-to-generated-shader pattern, still for trusted authors. **SVG/CSS filters**
  (`feTurbulence`, `feDisplacementMap`, `feGaussianBlur`, `feComponentTransfer`) are the web's long-lived
  version of exactly this: a declarative graph over fixed primitives that is safe to load from strangers.
  It also cautions that filters which sample *other people's pixels* leak them through timing (§5).
- **Limit**: expressiveness is whatever kernels exist. That's acceptable because the theme brief lists
  a closed set of looks (fire, water, glow, beams, stars, rivers, ripples). Each new look is a kernel we
  write once and everyone gets.

**Verdict**: best for untrusted themes, and good enough for built-ins once built-ins can add kernels.

### Option D — The cheapest tier: no new shaders at all

Light pools, lantern glows, lighthouse beams (a rotating cone gradient), star twinkle (per-star
opacity), sound ripples (expanding stroked circles) and parallax drift are **gradients + transforms +
opacity**. Two things are missing:

- `Blend::Plus` (additive / "linear dodge"). Glows stack correctly with it, and without it they muddy
  through `Screen` or `Normal`. vello's `peniko` `Compose::Plus` exists, so this is a mapping change in
  `Painter` for both renderers, with no new shader.
- A way to animate gradient parameters without re-recording display lists. Today it's done through
  compositor opacity/transform on a small layer per light, which is enough for most lights.

Do this first. It covers maybe half of the concept-art motion at ~zero cost, and it works on the CPU
path at full quality.

### Scorecard

| | A: own language | B: WGSL + naga | C: graph + kernels | D: display list |
|---|---|---|---|---|
| Safe for untrusted | Good (with cost model + watchdog) | Weak (no cost bound; driver surface) | **Best** (no code) | **Best** |
| Expressive | High | Highest | Medium, grows per kernel | Low |
| Speed | Good | Author-dependent | **Best** (our tuned kernels) | Best |
| CPU fallback | Interpreter, slow | None | Rust kernel or still frame | Native |
| Works on GL3.3/WebGL2 | Yes (fragment only) | Yes if fragment only | Yes | Yes |
| Engineering cost | High | Medium + ongoing risk | Medium, per kernel | Small |
| Start-up/compile hitch | Compile per theme | Compile per theme | **None** | None |

## 4. Particles and procedural animation: GPU vs CPU

- **Scale reality**: UI ambience is hundreds to a few thousand particles (embers, fireflies, dust,
  snow, sparks), not millions. Simulating 2,000 particles on the CPU costs microseconds. **The cost is
  drawing them** (overdraw of soft sprites), not simulating them.
- **Recommendation: stateless (analytic) particles.** Each particle's position, size, colour and alpha
  are a pure function of `(id, seed, t)`: spawn time = hash(id), path = emitter + velocity·age +
  ½·gravity·age² + curl-noise wobble, then it loops. The **vertex shader** evaluates that on instanced
  quads. That means no state buffer, no compute pass, it works on GL 3.3/GLES 3.0/WebGL2 (no compute
  there), and it can be paused or scrubbed for free (time is the only input). This is what most
  ambient UI particle systems actually need. Stateful compute simulation (Hanabi-style
  [hanabi]) only adds value with collisions or interaction. Keep it as a later, compute-only, optional
  kernel.
- **CPU fallback**: the same Rust function emits up to N circles (`FillPath`/`FillRect` with radial
  gradient) into the effect layer's display list at low fps, or the layer shows its still frame.
- **Procedural animation of the scene itself** (stones drifting down the river, seats on an orbit)
  stays in Lua/Rust → element positions → compositor transform animations. Lua sets *targets and
  parameters* at event rate, never per frame. The compositor interpolates, which matches
  themes.md's rule that Lua returns element trees, not drawing.

### Integration with compositor layers, damage and tiles

1. **New layer kind: effect layer.** Add `Layer.effect: Option<EffectInstance>` (graph id + parameter
   block + resolution scale + fps). Like video, it is "content on its own clock" (04-rendering.md's
   layer table already lists videos and animated images there).
2. **Rendering**: the GPU renderer keeps one offscreen RGBA8 texture per effect layer, sized
   `bounds × device scale × res_scale` (0.25–1.0), and renders the kernel chain into it in passes
   like `video.rs` does. Placement follows the existing `Item::Texture` / external-texture path,
   so vello samples it with bilinear filtering. **No vello re-encode and no tile re-raster** of the
   surrounding page. The effect layer isn't tiled (effects are bounded to their element, and if large
   they're rendered at reduced scale anyway).
3. **Damage**: on an effect tick the compositor adds only the effect layer's screen bounds to `Damage`.
   With `Present1` dirty rects etc., the OS composites just that region.
4. **Ticks**: `FramePlan.animating` is true while any visible effect layer is due. Effects declare an
   fps (default 30 for ambient, 60 only for direct-manipulation feedback). The compositor coalesces
   effect ticks onto vsync and **skips vsyncs** between ticks, so a 30 fps effect on a 120 Hz display
   wakes 30 times a second, not 120.
5. **Backdrop-sampling kernels** (heat shimmer/refraction over the scene, bloom of the scene,
   frosted glass) need the pixels beneath. That's the existing "elements with a backdrop filter get a
   layer" rule. Restrict their sources to **theme art layers only, never the chat/message layers** (see
   §5 side-channels).
6. **CPU renderer**: an effect layer becomes either a low-res Rust render into an `Image` at reduced
   fps, or its still frame (first frame at `t = poster_time`, rendered once and cached).

## 5. Risks for untrusted GPU code (why untrusted themes get data, not shaders)

- **GPU hangs → OS reset.** On Windows, a GPU task that doesn't finish or preempt within **2 s** is
  reset by TDR. All video memory is purged, and **5 TDRs within a minute bug-checks the machine** by
  default ([Microsoft TDR][tdr]). A hostile theme's one heavy shader could crash the *whole PC*, not
  just FreeSpeak. RemedyUI's present watchdog only notices after the fact.
- **Driver compiler bugs**: WebGPU's spec says implementations must carry driver-bug workarounds and
  disable WebGPU on drivers with known unworkable bugs ([WebGPU security][webgpu-sec]). Browsers pay for
  a GPU process plus a watchdog ([Chromium GPU watchdog][watchdog]). RemedyUI renders in-process, so
  a driver crash takes the app with it.
- **Timing and pixel-stealing side-channels**: filters whose run time depends on pixel values leaked
  cross-origin pixels in browsers. Constant-time code wasn't enough: **GPU.zip** (hardware graphics
  compression) and **Hot Pixels** (DVFS frequency/power) leaked pixels from "constant-time" SVG
  filters on all major GPU vendors ([GPU.zip][gpuzip], [Hot Pixels][hotpixels]). In FreeSpeak's terms, a
  theme effect that samples the **message area** plus any timing channel back to the theme could read
  messages. Rules:
  - Untrusted effects may only sample **textures they supplied** (their art) and the theme-art
    backdrop, **never** layers holding messages, names, keys or trust surfaces.
  - Nothing flows back: no readback of effect output, and Lua gets no frame-time, GPU-time or
    high-resolution clock (only coarse animation time it already receives). FreeSpeak themes have no
    network, so even a leak would have no exit. Keep it that way.
- **Resource exhaustion**: textures and offscreen targets are sized by the engine from element bounds
  (bounds-from-need, 08-security), not by the theme. The count of effect layers is limited by a
  per-window GPU-time budget, not a magic number.
- **Fixed-library residual risk**: parameters are data, so the main risk is our own kernels misbehaving
  at extreme parameter values. Clamp at load, fuzz the graph parser, and include extreme-parameter cases
  in the GPU test matrix.

## 6. If a language is ever warranted: sketch

Only build this when a real look can't be made from the kernels. It's the **text form of the same graph
IR**, so nothing is thrown away. Working name `.rfx` (Remedy effects).

```
// ember_glow.rfx  — one effect = one pure per-pixel function + optional particle emitter
effect ember_glow(
    color heat = #ff7a1a,          // uniforms: typed, ranged, bindable from .rui ($speaking, $level)
    float intensity = 0.8 in 0..1,
    texture2d mask,                // only textures the theme ships; never the screen
) {
    let n   = fbm(uv * 3.0 + vec2(0, -time * 0.6), octaves: 4);   // built-in, cost-tabled
    let f   = smoothstep(0.35, 0.9, n * mask.sample(uv).a);
    let g   = glow(f, radius: 0.08);                               // maps to the bloom kernel
    out     = heat * (f + g) * intensity;                          // premultiplied, Plus-blended
}

particles embers(count: 300 max 2000, life: 2.5) {               // stateless: f(id, seed, t)
    pos   = emitter.point(seed) + vec2(curl(seed, age) * 0.02, -age * 0.3);
    size  = mix(3.0, 0.5, age / life);
    color = heat * (1.0 - age / life);
}
```

**Safety rules (enforced by the compiler, not by convention):**

1. Pure expressions only. No assignment to anything but locals and `out`, no storage, no atomics,
   no pointers, no derivatives inside branches.
2. Loops: none in user code. Iteration exists only inside built-ins (`fbm(octaves ≤ 8)`, blur radius)
   whose cost is tabled. No user functions calling themselves (no recursion), and inlining is bounded.
3. Inputs: `uv`, `px`, `size`, `time` (coarse, wraps hourly like Godot's `TIME` [godot]), declared
   uniforms, and ≤ 4 declared textures from the theme package. No screen, backdrop or other-layer access.
4. Static cost = Σ op weights after inlining. Reject above budget at load, with file:line:col errors like
   `.rui`. The runtime watchdog (§8) also applies.
5. Compiled to **naga IR directly**, validated, then compiled off-thread at theme install (never mid-frame),
   and cached in the pipeline cache keyed by IR hash. A Rust evaluator for the same IR gives the CPU path
   (low res) and the still frame.
6. Off by default for untrusted themes. It's a per-theme user switch, like 07-styling's "shaders
   refused unless the user turns them on". The graph/kernel path always works.

## 7. Integration plan

**Crates**

| Crate | Change |
|---|---|
| `remedy-ui-paint` | `Blend::Plus`. New `effect` module: `EffectGraph` (data, `serde`), node enum, parameter types with ranges, cost table. `Item` stays exhaustive (effects live on layers, not items, so no major break) |
| `remedy-ui-compositor` | `Layer.effect`, effect clocks in `FramePlan` (per-effect fps, vsync skipping), effect damage, pause on `Occluded`/hidden/reduced motion, per-window effect GPU budget and degrade ladder |
| `remedy-ui-render-gpu` | `effects.rs`: kernel pipelines made at start-up from the cache (video.rs pattern), per-layer offscreen targets, placement via the external-texture path, per-pass timestamps in `gputime.rs` (sampled, not only while tracing) |
| `remedy-ui-render-cpu` | `effects.rs`: Rust implementations of each kernel at low res, still-frame render |
| new `remedy-ui-effects` (optional) | Kernel library + graph-to-pass planner shared by both renderers, if `paint` gets crowded |
| bridges | `PowerSource` signal (on battery / low-power mode): Windows `GetSystemPowerStatus` + power-throttling, macOS IOKit power sources + Low Power Mode, Linux UPower, Android `PowerManager` |
| FreeSpeak `freespeak-ui` | `scene` layers accept `effect:` graphs. `.rui` binding of effect params to `$signals`. Lua may set params at event rate |
| FreeSpeak loader | Graph validation, cost check, red-team cases (`freespeak-lua` `red_team` style) |

**Kernel library v1** (each with WGSL + Rust CPU implementation + still frame):

1. `noise_field`: fbm/value/curl noise with flow offset, the base for fire, smoke, water and
   fog (noise from a baked tiling texture where the backend is weak).
2. `fire`: noise + gradient ramp + mask texture (campfire, lanterns, braziers).
3. `water`: scrolling normal map + caustics (two offset Voronoi lookups, max-blended) + shoreline
   foam from mask (river, harbor, terrarium, AFK pond).
4. `glow` / `bloom`: threshold + dual-filter downsample/upsample chain on the effect layer or theme art
   only. It also provides the missing blur/backdrop-blur that 04-rendering.md promises.
5. `distort`: displacement of a theme-art texture by a noise field (heat shimmer, water refraction).
6. `particles`: stateless instanced sprites (embers, fireflies, stars, snow, sparks).
7. `light`: cone/beam/pool with falloff and soft edge (lighthouse, spotlights), cheaper than a
   gradient stack when many overlap.

**Phases**

- **Phase 0 (days)**: `Blend::Plus` on both renderers; doc fix (04-rendering lists filters that the code
  lacks). Prove lantern glow, light pools, beams and star twinkle with display list + compositor animation
  only, and measure.
- **Phase 1**: effect layer in the compositor (clock, damage, pause, vsync skipping); renderer offscreen
  targets; kernels `glow/bloom`, `particles`, `light`. Benchmarks: an idle theme costs the same as
  Traditional; one ambient effect at 30 fps is under 0.5 ms GPU on a reference iGPU.
- **Phase 2**: `noise_field`, `fire`, `water`, `distort`; CPU implementations; still frames; golden
  tests GPU vs CPU within tolerance; graph format in `.rui` + Lua param binding; FreeSpeak Campfire,
  Harbor, River and Constellation use it.
- **Phase 3**: people's themes get graphs (loader, cost check, fuzzing of the graph parser, red-team).
  Built-in parity test: a built-in can't use a kernel the package format can't name.
- **Phase 4 (only if a gap is proven)**: `.rfx` text syntax over the same IR (§6), user-switched for
  untrusted themes.

**How the CPU fallback works**

- Every effect layer has three quality levels: **live** (GPU kernel), **reduced** (CPU Rust kernel at
  1/4–1/8 resolution, ≤ 15 fps, only if the per-frame CPU budget allows), and **still** (one frame,
  rendered once, cached as an image).
- The CPU renderer picks reduced or still from a measured budget (like `RasterBudget` does for zoom).
  Reduced motion and "hidden" always pick still/paused. Display-list-only effects (Phase 0) run at full
  quality everywhere.

## 8. Battery, thermal and frame pacing

- **Zero cost at rest**: effect layers only tick while visible. `Occluded`, minimised and fully covered
  windows (already in 01-threads-and-frames) pause effect clocks. Effects scrolled off-screen don't tick.
  Reduced motion → still frame.
- **Ambient fps**: declared per effect (default 30, ambient max 30 on battery → 15, lower again under OS
  low-power mode or thermal pressure). Apple's guidance is the model here: slow, small animations use
  15–24 Hz frame-rate ranges, and refresh rate drives power ([Apple frame-rate range][apple-fps],
  [WWDC22 10083][wwdc]). On ProMotion/VRR displays, request the lower rate so the panel itself drops.
- **Resolution scale**: soft effects default to 0.5 or 0.25. Sharp effects (particles' sprites) get full
  resolution but small area.
- **Measure, then degrade**: extend `gputime.rs` from per-frame-while-tracing to **per-effect-pass,
  sampled** (e.g. one frame in 30 gets timestamps around each effect pass; zero overhead otherwise; only
  where `TIMESTAMP_QUERY` exists, else use the frame's CPU-side present interval). Keep a moving
  average per effect. If the window's effect GPU time exceeds its budget (e.g. 15% of the frame interval),
  step down the ladder: lower resolution → lower fps → still frame. Log the reason (the same pattern
  as "an effect that takes too long is disabled with a logged reason" in 04-rendering.md). Never feed these
  timings back to theme code (§5).
- **No shader compile hitches**: every kernel pipeline comes from the persistent cache at start-up.
  Graphs only change uniforms.

## 9. Risks of the recommendation

- **Kernel library as a bottleneck**: theme authors want something we don't have. Mitigation: kernels
  are generic (noise + ramp + mask covers a lot), there's a public request path, and Phase 4 exists.
- **vello coupling**: effect output goes through the external-texture path, so vello changes to
  `ImageSource::external_texture` affect us. vello's sparse-strip renderers are still marked
  experimental, and custom shaders/effects are only a stated direction there ([vello sparse
  strips][vello]). Keep kernels outside vello (own passes, like video), which avoids waiting on upstream.
- **GL 3.3 / WebGL2 rung**: no compute, fewer texture formats. v1 kernels are vertex+fragment only.
- **CPU parity**: Rust and WGSL versions can drift. The golden GPU-vs-CPU tests per kernel at fixed `t`
  catch that.
- **Doc/code drift**: 04-rendering.md describes filters, uber-shaders and app WGSL effects that the code
  doesn't have yet. Decide whether app WGSL effects stay in scope before building them, since this plan
  doesn't need them.

## Sources

- [sksl]: Skia, *SkSL & Runtime Effects* — https://skia.org/docs/user/sksl/
- [skre]: Skia, `SkRuntimeEffect.h` (strict ES2 flag) — https://api.skia.org/SkRuntimeEffect_8h_source.html
- [sksl-loops]: Skia commit, "In runtime effects, verify that loops conform to ES2 rules" — https://skia.googlesource.com/skia/+/77ba8103d34fc821bdbba9f2a54a7d7371d1d56f%5E%21/
- [sksl-size]: Skia, `SkSLCheckProgramUnrolledSize.cpp` — https://skia.googlesource.com/skia/+/f260a297c68d490e4ebdb954038ea057bddfd0b9/src/sksl/analysis/SkSLCheckProgramUnrolledSize.cpp
- [agsl]: Android, *AGSL quick reference* / *Using AGSL* — https://developer.android.com/develop/ui/views/graphics/agsl/agsl-quick-reference , https://developer.android.com/develop/ui/views/graphics/agsl/using-agsl
- [flutter]: Flutter, *Writing and using fragment shaders* — https://docs.flutter.dev/ui/design/graphics/fragment-shaders
- [godot]: Godot, *CanvasItem shaders* — https://docs.godotengine.org/en/4.4/tutorials/shaders/shader_reference/canvas_item_shader.html
- Shadertoy — https://www.shadertoy.com/ (prior art for pure per-pixel effects; no citation of specific code)
- [webgpu-sec]: W3C, *WebGPU* Candidate Recommendation Draft, Security considerations — https://w3.org/TR/2025/CRD-webgpu-20250320
- [naga-loop]: wgpu, `force_loop_bounding` for SPIR-V (PR #7080) — https://github.com/gfx-rs/wgpu/pull/7080
- [dawn-loop]: Dawn, "[ir] Add loop hardening transform" — https://dawn.googlesource.com/dawn/+/d9e2d1f718678ebee0728b999830576c410cce0a
- [tdr]: Microsoft, *Timeout detection and recovery (TDR)* — https://learn.microsoft.com/windows-hardware/drivers/display/timeout-detection-and-recovery
- [watchdog]: Chromium, `gpu_watchdog_thread.h` — https://chromium.googlesource.com/chromium/src/+/main/gpu/ipc/service/gpu_watchdog_thread.h
- [gpuzip]: Wang et al., *GPU.zip: On the Side-Channel Implications of Hardware-Based Graphical Data Compression* (2023) — https://www.hertzbleed.com/gpu.zip/GPU-zip.pdf
- [hotpixels]: Taneja et al., *Hot Pixels: Frequency, Power, and Temperature Attacks on GPUs and Arm SoCs* (USENIX Security 2023) — https://ar5iv.labs.arxiv.org/html/2305.12784
- Mozilla bug 1336622 (SVG filter timing via subnormals) — https://bugzilla.mozilla.org/show_bug.cgi?id=1336622
- [rive]: Rive, *Vector feathering* and *Feature support* — https://rive.app/docs/editor/fundamentals/vector-feathering , https://rive.app/docs/feature-support
- [hanabi]: bevy_hanabi (expression graph → generated WGSL compute) — https://github.com/djeedai/bevy_hanabi , https://docs.rs/bevy_hanabi
- [vello]: Vello sparse strips README (experimental status) — https://skia.googlesource.com/external/github.com/linebender/vello/+/refs/heads/main/sparse_strips
- [apple-fps]: Apple, `preferredFrameRateRange` — https://developer.apple.com/documentation/quartzcore/cametaldisplaylink/preferredframeraterange
- [wwdc]: Apple WWDC22 session 10083, *Optimize for variable refresh rate displays* — https://developer.apple.com/videos/play/wwdc2022/10083
- Local: `RemedyUI/docs/design/04-rendering.md`, `07-styling-and-customization.md`, `08-security-and-privacy.md`,
  `01-threads-and-frames.md`; `RemedyUI/crates/remedy-ui-paint/src/lib.rs`, `remedy-ui-render-gpu/src/{renderer,video,external,gputime}.rs`,
  `remedy-ui-compositor/src/{layer,damage,tiles,compositor}.rs`, `remedy-ui-host/src/lib.rs`;
  `FreeSpeak/docs/design/themes.md`, `FreeSpeak/crates/freespeak-lua/src`.

Not verified: exact per-kernel GPU costs (the numbers in §7 are targets, not measurements); Unity
Shader Graph/VFX Graph and Slint internals (no source checked; not relied on); that vello's `peniko`
`Compose::Plus` maps cleanly through both `vello_gpu` 0.4 and `vello_cpu` 0.4 `push_layer` (check
before Phase 0).
