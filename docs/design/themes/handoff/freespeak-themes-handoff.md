# FreeSpeak port and themes: handoff (checked 2026-11-25)

Task from the owner: RemedyUI is basically done; port FreeSpeak to it, including the new UI options (themes).

Paths are relative to the workspace containing FreeSpeak and RemedyUI.

## References
- Plan: `FreeSpeak\docs\design\themes.md`. This copy is untracked; `feat/themes` has a later one with "How each theme works" and "Decisions".
- 12 concept pictures: `FreeSpeak\docs\design\themes\*.jpg` (arcade, campfire, constellation, harbor, metro, notebook, radio, river, studio, tabletop, terrarium, treehouse). Today's interface becomes the 13th theme, Traditional, and stays the default. The pictures are AI concept art, so garbled labels are not spec.
- Notes: `docs/design/themes/handoff/` on `feat/themes-loose-ends` (start with README.md).

## State
- `origin/remedyui` (worktree `FreeSpeak-remedyui`): the port without themes. The first plan copy says 429 of 430 checklist items are ticked, macOS only open (not rechecked). It is 111 commits ahead of `origin/main` and 14 behind. Not merged. The behind commits include ten shipped languages.
- Theme branches (worktrees in `themes-ws`), all pushed and clean, all containing `feat/themes`:
  - `feat/themes` (`FreeSpeak`)
  - `feat/themes-loose-ends` (`FreeSpeak-rt`)
  - `feat/remedylua` (`FreeSpeak-rlua`): 15 commits on top of loose-ends, including Lua on RemedyLua.
- Theme code exists for all 12 plus a custom (people's themes) loader. The notes call the built-ins drafts, "paused for the engine-first decision"; some people's-theme red-team findings may still be open. Screenshots for only some themes are in `themes-ws\shots`.
- Nothing was built or tested during this check.

## Main gap
`feat/themes` path-depends on a RemedyUI copy next to it in `themes-ws` (`feat/themes` side checked: engine copy at ef2a1c3f, 2026-11-20). RemedyUI main is now at 6d3a0ff4 (2026-11-25), 1.0.0-rc.1, after the 16-crate consolidation. Expect crate, feature and API changes (e.g. the old `remedy-ui-widgets-stage` and `remedy-ui-devtools` paths).

## Suggested order
1. Take `feat/remedylua` as the base (check first that nothing newer exists), bring in `origin/main`.
2. Move it to current RemedyUI main.
3. Get Traditional green and merge the port.
4. Finish the themes one at a time against the concept pictures.

## House rules
One heavy build at a time (`CARGO_BUILD_JOBS=6`). FreeSpeak builds from `vendor/` and is hand-formatted, so no whole-crate `cargo fmt`. No Rhai or Luau in FreeSpeak themes (Lua 5.4 via freespeak-lua). Stop only processes you started.
