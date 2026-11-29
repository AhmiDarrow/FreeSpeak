# Brief for theme builders (shared by every theme agent)

You are building built-in FreeSpeak themes. The user's words: these are not flat
backgrounds — each concept picture is a different way FreeSpeak *operates and is
presented*. Do not do the bare minimum; exceed expectations. Art is drawn in code
(pixel art and vector shapes) and must be polished to beauty — it is the default
look people judge FreeSpeak by.

## Read first
- `FreeSpeak/docs/design/themes.md` — especially "How each theme works" (your spec;
  every bullet for your themes is a requirement), "Parity", §4 safety rules, Decisions.
- Concept pictures: `FreeSpeak/docs/design/themes/<id>.jpg` (Read them as images).
  They are AI concept art: garbled labels and duplicate "(you)" are artefacts.
  Match the mood, composition and interaction model, not the exact pixels.
- `FreeSpeak/crates/freespeak-ui/src/stage.rs` — the only API a theme reads and acts
  through: memos `rooms`, `people` (incl. `speaking`, `volume`, `muted_for_me`,
  `soloed`, `heard`), `now`, `lines`, `places`; commands `join_voice`, `open_text`,
  `enter`, `toggle_mic`, `toggle_deafen`, `ptt`, `set_mode`, `set_volume`,
  `toggle_mute_for_me`, `toggle_solo`, `send`, `react`, `go_to`, `open_settings`,
  `open_theme_picker`, `leave`; FreeSpeak's own parts `trust_strip`, `composer`,
  `chat`, `voice_bar`, `share_stage`, `share_controls`, `avatar`, `clock`.
- `FreeSpeak/crates/freespeak-ui/src/themes/mod.rs` (`ThemeInfo`: `tune` sets your
  palette/fonts/corners, `accepts_skins`, `narrow`, `stage`), `themes/common.rs`
  (`theme_button`, `settings_button`, `leave_button`).
- Traditional's views for how things are done here: `views/session.rs`,
  `views/voice.rs` (ring, seats, volume drag), `views/chat.rs`, `views/share.rs`.
- RemedyUI widgets for stages: `RemedyUI/crates/remedy-ui-widgets-stage/src/` (crate
  docs, with a Radio example), available as `remedy_ui::stage::*`: `scene` (design
  size, `Fit`, `pixel_perfect`, layers incl. `Layer::paint` in design coords,
  anchors, `place`, `place_at` with signal anchors, parallax), `sprite` /
  `pixel_art` (`PixelArt::new(palette).state(name, rows).animation(name, frames,
  fps)`, `SpriteSheet`), `orbit`, `path_layout` + `Route`, `knob`, `tuner` +
  `Station`, `fader` (with meter), `timeline`, `big_button` / `big_toggle`
  (`ButtonLook::{Round, Plate, Switch}`, `held` for hold-to-talk), `display_text`
  (`Board::{Led, SplitFlap}`, marquee). Known limits: one-frame lag on resize,
  Fill fixed at placement, LED letters proportional, tuner/knob not RTL-mirrored.
  Plus RemedyUI's normal widgets (`remedy_ui::widgets`, `viz::level_meter`, …).

## Rules
- Work in a local FreeSpeak checkout (branch feat/themes).
  Other agents work there too. Edit ONLY your theme files
  `crates/freespeak-ui/src/themes/<id>.rs` (you may split a theme into
  `themes/<id>/` submodules — then change only that `pub mod` line) and your test
  files `crates/freespeak-ui/tests/theme_<id>.rs`. Need something in stage.rs,
  mod.rs, common.rs, model.rs or RemedyUI? Message the main agent (SendMessage to
  "main") with exactly what and why; meanwhile keep going. A RemedyUI bug or gap you
  can prove with a test: describe it to main too.
- Commit only your files: `git add <your paths>`, check `git diff --cached --stat`,
  then commit. Messages end with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.
  Never `git add -A`, never push, never commit others' work.
- Build with your own target dir (given in your prompt) on every cargo command.
  Delete it when you are done. Bash is Git Bash; a hook rejects double backslashes.
- Text is FreeSpeak's: every visible string through `crate::lang::t` / `tf!`.
- Commands only from the person's own input. Trust strip is placed, never imitated
  (no theme-drawn "encrypted" text or safety numbers).
- Required in every theme (the conformance suite checks by accessible name):
  "End-to-end encrypted" + "Safety number" (use `stage::trust_strip`), a control
  whose name holds "Mic" (Mic on / Mic off), "Deafen", "Talk by" (mode), "Share"
  (`stage::share_controls`), the message box (`stage::composer`), every room's name,
  the "Theme" switch (`common::theme_button`). Screen-share watching must still work
  (`stage::share_stage`).
- Accessibility: real roles and names for everything you can press; keyboard
  reachable; speaking/muted/unread shown by shape or icon as well as colour;
  reduced motion stops ambient animation; contrast passes the audit (themes with
  their own palette: test `tune` colours with the balancing rules in docs/skins.md).
- Narrow windows (< 720 px): either draw a real phone layout (`narrow: true`) or
  leave `narrow: false` (Traditional's screen in your look) — say which and why.
- Many people: rooms with 0, 1, 5 and 40 people, long names, 20 rooms, RTL language
  — nothing overlaps or falls off; crowded rooms degrade gracefully (+N, scroll).

## Done means
1. `FREESPEAK_THEME=<id> cargo test -p freespeak-ui --features test-host --test themes`
   passes for each of your themes (desktop and phone sizes).
2. Your own `tests/theme_<id>.rs` proves the theme's *interactions* from the spec
   (e.g. pressing a boat joins that room; the fader sets that person's volume; Solo
   silences the others; the dial joins on rest; scrolling the river shows older
   messages), plus crowded/empty/RTL cases.
3. Screenshots: render each theme in a populated session (several members, one
   speaking, messages with reactions, a few rooms with people; desktop 1280x800 and
   phone 400x800) to `target/theme-shots/<id>-desktop.png`
   and `<id>-phone.png` (find how `tour.rs` / RemedyUI testing render frames; you
   may populate the model directly in a test). Look at them yourself (Read the PNG)
   and iterate on the art until it is genuinely beautiful and close in spirit to
   the concept picture.
4. `cargo clippy -p freespeak-ui --features test-host --tests` clean for your files.
5. Final report: per theme, what it does (interaction by interaction), the files,
   test names and results, screenshot paths, what you asked main for, and anything
   not done.
