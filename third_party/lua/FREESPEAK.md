# Lua 5.4.7, vendored for FreeSpeak's tests

The reference Lua from PUC-Rio (MIT licence, see `LICENSE`). FreeSpeak does not
ship it: scripts (custom Home widgets, host bots, people's themes) run on
RemedyLua, Lua 5.4 in safe Rust, through `crates/freespeak-lua`. This copy is the
test oracle only: RemedyLua's `remedy-lua-oracle` crate builds it (by default from
`FreeSpeak/third_party/lua/src` beside a RemedyLua checkout, or from `LUA_SRC`) so its
differential tests compare every result with C Lua. No normal FreeSpeak build
compiles it, so building FreeSpeak needs no C compiler for Lua.

- Source: https://www.lua.org/ftp/lua-5.4.7.tar.gz (released 2024-06-13)
- SHA-256 of that archive: `9fbf5e28ef86c69858f6d3d34eccc32e911c1a28b4120ff3e84aaa70cfbf1e30`
  (as published on https://www.lua.org/ftp/), checked when it was vendored.
- `src/` is the archive's `src/` folder unchanged, without `lua.c` and
  `luac.c` (the standalone interpreter and compiler) and the `Makefile`.

Nothing here is modified.
