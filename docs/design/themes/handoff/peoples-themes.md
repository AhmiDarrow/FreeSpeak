# People's themes: status (paused for RemedyLua)

Commits: RemedyUI `0db074d` (script elements v2), FreeSpeak `ab6a1f3b` (core: package
and host-to-member trip) and `f3a0b16d` (registry, loader, download, UI, CLI, docs).

## Done
- `.fstheme` container (`freespeak-core/src/theme_pkg.rs`): strict, canonical,
  length-prefixed, sorted, no compression/links/climbing paths/duplicates. SHA-256 of
  the canonical bytes names it. Limits: 32 MiB, 512 files, per-kind caps, pictures
  checked by header (4096 px a side, 16 Mpx each, 64 Mpx in all). Manifest `theme.toml`
  is strict, with line numbers. Pixel art/sheets/WAV/notes are parsed. `effects/*.rfx`
  is reserved (accepted, not run).
- Host distribution: HostSettings `theme_sha256/size/name/author/version/api`,
  `theme_room_art`. The host serves an unchanging per-hash copy on `THEME,<sha>`.
  `FLAG_THEME` transfers are never auto-taken, have their own 32 MiB cap, and a
  member's file cannot pose as one.
- UI (`freespeak-ui/src/themes/custom/`):
  - registry with live rescan and errors at file:line:col;
  - `resolve_with` for `custom:`/`sha:` ids;
  - gallery tiles, Import, the themes folder;
  - host choice, "send latest version", per-room art;
  - download Ask (per space + package) / Allow / Never;
  - a manifest that must match what was announced;
  - cache + prune;
  - Ctrl+Shift+T always sets aside a theme a space sent;
  - theme event sounds;
  - FreeSpeak's own frame (trust strip, theme switch, Leave) above every people's theme;
  - `freespeak theme check|pack`.
- Docs: `docs/themes.md`, example `docs/examples/themes/lantern`, CHANGELOG.
- Red team: an independent review raised 15 findings. 1-9, 12 and 15 are fixed, with
  regression tests in `theme_pkg`, `custom/build.rs`, `download.rs` and freespeak-lua
  `red_team`. 10, 11, 13 and 14 were fixed later (2026-11-26): a theme that closes
  FreeSpeak while starting is set aside on the next launch (`custom::crashed_last_time`);
  a tuner's waiting join dies with its dial (`tests/custom_tuner.rs`); SVG is checked by
  its elements and attributes (`theme_pkg::check_svg`), still not rendered; the host hashes
  a theme or game file only for the announced or published key, and counts the attempt
  against the rate limit whether or not the file still matches. From `feat/themes-loose-ends`
  (2026-11-27): a theme's own palette is used only when the trust strip stays readable in
  it (`themes::readable`), SVG refuses CSS escapes, and a tuner's waiting join also dies
  when the dial is gone (held weakly).

## Test results (private worktree at HEAD + my patch, 2 jobs)
- freespeak-lua: 18 passed.
- freespeak-core lib: 150 passed, 1 failed. The failure is the new many-pictures budget
  test: its header-only PNG fixture is refused by the image reader. It was
  `#[ignore]`d; the fixture now ends in an empty data chunk and the test runs again. Core integration tests did not run after that
  failure. `tests/theme_download.rs` passed earlier (member downloads exactly the
  announced package; spoofed member file not relayed).
- freespeak-ui lib: 104 passed, 4 failed. All four are in other agents' WIP built-ins:
  - skin cyan muted
  - campfire kit
  - harbor
  - notebook
- freespeak-ui `tests/custom_themes.rs` (two devices: host's Required theme fetched and
  shown; Never keeps Traditional with reason): passed.
- freespeak-ui `tests/themes.rs` with `FREESPEAK_THEME=custom:lantern`: passed, wide and
  phone.
- Not run: the full `themes.rs` over all built-ins, clippy on freespeak-ui, and the
  lang template regeneration (`FREESPEAK_WRITE_LANG_TEMPLATE=1`).

## The seam left for RemedyUI's Lua and effects
- Lua adapter: `freespeak-ui/src/themes/custom/lua.rs`, one entry point,
  `engine(sink: Rc<dyn Fn(Call)>, offered: Rc<dyn Fn(&str) -> bool>) -> Rc<dyn ScriptEngine>`.
  What the replacement engine must do:
  - load `scripts/*.lua` source; the first line `--name: <path>` names the script for
    errors;
  - `render` calls `view(ctx)` and returns RemedyUI element protocol v2 via
    `describe_with(offered)`; `offered` is `api::offered_to_lua`, the elements minus
    `script` and the trusted parts;
  - `act_with(action, value)` runs `on(ctx, on_value, value)`;
  - `stage.*` calls reach the sink only while a handler runs (at most 4 per press);
    the list is `api::LUA_FUNCTIONS`.
- Mounting uses RemedyUI `board::mount_script` with `ScriptHooks` (picture, element
  builder, failures → 3 strikes set the theme aside).
- Element builders (`api::build`) take a `Props` trait, implemented for rui `Call` and
  for a script's `AppElement`, so a new engine reuses them.
- Theme API binding list: `api::ELEMENTS`, `SIGNALS`, `COMMANDS`, `LUA_FUNCTIONS`.
  The parity list (`COVERED`/`KNOWN_GAPS`) is checked by a test against every
  built-in's use of `stage::*`.
- `effects/*.rfx`: `FileKind::Effect`, text, 512 KiB cap; nothing reads it yet.
- Fonts and SVG are accepted in packages but not drawn: theme-scoped fonts are
  needed so trusted parts cannot be restyled, and resvg is not vendored.
