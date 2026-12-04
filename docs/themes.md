# Making a theme

Each bundled theme has an animated resident. Visit [the Nook](nook.md) to care for it or import a custom mascot.

A FreeSpeak **theme** is a whole way of presenting a hub: where the nodes are, how people
and talk are shown, and how you reach the controls. FreeSpeak ships fourteen (Traditional
and thirteen more); anyone can make their own from **markup** (`.rui`), **RemedyLua** and **art**,
and a hub's host can send theirs to everyone who joins.

A theme changes how FreeSpeak looks and is reached, never what a person can do or what
FreeSpeak's own safety parts say. Those rules are at the end, under [Safety](#safety).

[Preview the fourteen built-in themes](theme-gallery.md).

## The quick start

1. Settings → Appearance → Theme → **Open the themes folder** (it is `<data>/themes/`).
2. Copy [`docs/examples/themes/lantern/`](examples/themes/lantern/) into it and rename the
   folder and its `id`.
3. Pick it in Settings → Appearance → Theme. Edit any file and save: FreeSpeak shows the
   change within a second. If something is wrong, the theme list shows the error with its
   file, line and column, and FreeSpeak keeps showing your last choice that works.
4. `freespeak theme check <folder>` runs every check from the command line;
   `freespeak theme pack <folder> [out.fstheme]` makes the single file you share or import
   (Settings → Appearance → Theme → **Import**).

## What is in a theme

```
mytheme/
  theme.toml        the manifest (required)
  skin.fskin        its own colours, used when accepts_skins = false (optional)
  readme.md         shown to people choosing it (optional; license.txt too)
  screens/
    session.rui     the session: rooms, people, talk, controls (required)
    narrow.rui      the same on a phone (optional; else Traditional's, in this theme's look)
  scripts/*.lua     what markup cannot say: arrangement, art per room, reactions
  art/              pictures (.png .jpg .webp .gif .svg), pixel art (.pixel), sprite sheets (.sheet)
  fonts/            .ttf .otf
  sounds/           .wav (and .ogg, accepted for later)
  effects/*.rfx     effect graphs (reserved: accepted and size-checked, not run yet)
```

Paths are lower-case letters, digits, `-`, `_` and `.`; folders nest at most three deep.

### `theme.toml`

```toml
id = "lantern"                 # lower-case letters, digits, - and _ (48 at most)
name = "Lantern Night"
author = "You"
version = "1.0"
api = 1                        # the theme API it is written for (this page is API 1)
description = "One line people see when choosing."
license = "CC-BY-4.0"
accepts_skins = false          # true: takes the person's skin; false: its own skin.fskin, until the person picks colours
screens = ["session", "narrow"]
font = "My Font"               # reserved: fonts/ are accepted; theme-scoped fonts come with the engine

[sounds]                       # its own sounds for FreeSpeak's events
join = "523@0+80 784@80+160"   # notes: hertz @ start ms + length ms ...
leave = "sounds/leave.wav"     # or a WAV (PCM 8/16-bit, mono/stereo, 3 s at most)
# also: message, mention, mute, unmute

[room_art]                     # art a host may give each room: art/rooms/<id>.(pixel|sheet|png...)
house = "Tree house"
lantern = "Paper lantern"
```

Unknown keys are errors (with the line), so a typo never silently does nothing.

## Screens (`.rui`)

A screen is RemedyUI markup: elements with named arguments and children. It can use
RemedyUI's own elements (`column`, `row`, `wrap`, `card`, `scroll`, `section`, `spacer`,
`divider`, `text`, `heading`, `badge`, `button`, `link`, `switch`, `check`,
`toggle_button`, `chip`, `lamp`, `select`, `radio_group`, `segmented`, `slider`, `stepper`,
`progress`, `spinner`, `empty_state`, `text_input`, `text_area`; every element also takes
`gap`, `padding`, `grow`, `fill_width`, `variant`, `align`, `justify`, `visible`), the
FreeSpeak elements below, and the API's signals (`$name`) and commands (`!name`). Nothing
else: no expressions, no files, no network.

```
column(grow: 1) {
    row(grow: 1) {
        rooms(kind: "voice", look: "tiles", art: "art/house.pixel")
        script(src: "scripts/orbit.lua", label: @t("Who is here"))
    }
    chat()
    row { mic_button()  deafen_button()  talk_mode()  share_controls()  settings_button() }
}
```

### FreeSpeak's frame

Above every people's theme FreeSpeak draws its own frame: the **trust strip** (encryption,
the safety number and its panel, the connection, the invite), the **theme switch** and
**Leave**. A theme cannot place, cover, move, restyle or hide them, so they are not
elements of the API.

### Required in every session screen

A screen must place these FreeSpeak elements **in its markup** (so they never depend on a
script running). A binding on another element does not count: the controls are FreeSpeak's.

| What | Any of |
| --- | --- |
| the microphone | `voice_bar`, `mic_button` |
| Deafen | `voice_bar`, `deafen_button` |
| how the microphone turns on | `voice_bar`, `talk_mode` |
| sharing | `voice_bar`, `share_controls` |
| the message box | `chat`, `composer` |
| the nodes | `rooms`, `tuner`, `script` |
| Settings | `settings_button` |

Required elements may not have `visible:` on them or around them, nor sit inside `scene`,
`orbit`, `path` or `scroll` (where a theme places and clips freely). FreeSpeak's own parts
are placed at most once each, and a screen runs at most eight scripts.

## The binding list (API 1)

### Signals (`$name`)

| Name | Kind | What |
| --- | --- | --- |
| `space_name`, `space_sub` | text | the hub's name and the line under it |
| `voice_room`, `text_room` | text | the voice node you are in, the open text node |
| `safety_short` | text | the short safety number (display only; `trust_strip` verifies) |
| `clock` | text | time in the voice node |
| `talking` | text | who is talking now |
| `theme_name` | text | this theme's name |
| `in_voice`, `ptt`, `is_host`, `can_create_rooms` | flag | |
| `someone_talking`, `someone_sharing`, `narrow`, `reduced_motion` | flag | |
| `mic_on`, `deafened` | flag | **you can change**: a switch bound to them acts |
| `people_count`, `voice_count`, `unread_total` | number | |
| `talk_modes`, `voice_rooms`, `text_rooms`, `people_names`, `here_names` | list | |
| `talk_mode`, `voice_room_index`, `text_room_index` | choice | **you can change**: joins, opens, switches |

### Commands (`!name`)

`toggle_mic`, `toggle_deafen`, `mode_ptt`, `mode_vad`, `next_voice_room`,
`prev_voice_room`, `next_text_room`, `prev_text_room`, `open_settings`,
`open_theme_picker`, `leave`. Each runs only from the person's own press.

Open mic is never a theme's to pick: there is no `mode_open`, and choosing "Open mic" in
`talk_mode` from a theme changes nothing. The person turns it on in FreeSpeak's own voice
bar or settings.

### FreeSpeak elements

Trusted parts (FreeSpeak draws all of it; a theme only places it, in markup):
`composer`, `chat`, `voice_bar`, `mic_button`, `deafen_button`, `talk_mode`,
`hold_to_talk`, `share_controls`, `share_stage`, `settings_button`, `clock`.

| Element | Arguments | What |
| --- | --- | --- |
| `rooms` | `kind` (voice, text, all), `look` (list, tiles, tabs), `art`, `size` | every node; pressing one enters it |
| `room` | `room` (id), `art`, `look`, `size`; children | one node |
| `people` | `room` (here, voice, all), `look` (list, seats, faders), `art`, `size` | people |
| `seat` | `person` (id), `art`, `size`, `name` | one person, their state by shape |
| `avatar` | `person`, `size` | a person's picture |
| `image` | `src`, `alt`, `width`, `height` | a picture from `art/` |
| `sprite` | `art`, `state`, `of`, `label`, `scale` | pixel art or a sheet in a state |
| `scene` | `label`, `design` ("WxH"), `layers`, `places`, `fit`, `pixel_perfect`, `parallax`; children | a stage of art; children at places |
| `orbit` | `label`, `rings`, `period`, `start`, `center`; children | children on a circle |
| `path` | `label`, `points`, `design`, `smooth`, `closed`, `line`; children | children along a line |
| `knob`, `fader` | `label`, `person` or `value`, `range`, `vertical` | a person's volume for you (with their voice as the meter), or a number |
| `tuner` | `label`, `shape` (line, arc) | a dial of the voice nodes; resting on one for half a second joins it |
| `timeline` | `label`, `newest` (right, left) | the open node's messages on a track you scrub |
| `big_button` | `label`, `on_press`, `look` (round, plate, switch), `size`, `lit` | a big physical button |
| `big_toggle` | `label`, `on`, `look`, `size` | a latching one bound to a flag |
| `display` | `text`, `board` (led, split_flap), `marquee`, `cells` | board lettering that stays real text |
| `script` | `src`, `label` | a Lua script's elements (markup only) |

**States**: a sprite's `of` follows live state without the script running again. `me` and
`person:<id>` give `speaking`, `muted`, `deafened`, `away` (not in voice) or `idle`;
`room:<id>` gives `here`, `unread`, `occupied` or `empty`. A state the art does not have
shows its first. `seat`, `people` and node tiles use the same states for their art.
**Per-node art**: a host gives a node one of the theme's `[room_art]` ids (Host settings →
Theme of this hub); node tiles then show `art/rooms/<id>.*`, and scripts see it as
`room.art`.

## Art

- **Pictures**: PNG, JPEG, WebP, GIF; 4 MiB and 4096 pixels a side at most. SVG is
  accepted and shown by its description until FreeSpeak's build carries RemedyUI's SVG
  renderer. An SVG must be UTF-8, and is refused if any element (with or without a
  namespace prefix) is `script`, `foreignObject`, `image`, `feImage`, `a`, an animation
  (`animate`, `set`, ...) or an embedded document; if any attribute is an `on...` handler;
  if an `href` or `src` points anywhere but inside the picture (`#id`); if a `url(...)` does;
  or if it holds a `<!DOCTYPE>`, entity or processing instruction (only the leading XML
  declaration is allowed), `@import`, `javascript:` or a backslash (a CSS escape).
- **Pixel art** (`art/<name>.pixel`), crisp at whole-number scales:

  ```
  -- comments start with two dashes
  palette
  . clear
  r #d04020
  a accent          -- a theme colour: bg panel text muted accent ok warn alarm border accent_text
  state idle 0      -- a state and its frames per second (0: still)
  .rr.
  rarr
  state speaking 6
  .aa.
  aaaa
  frame             -- the next frame of this state
  .rr.
  rrrr
  ```

- **Sprite sheets** (`art/<name>.sheet`): `image = art/fire.png`, `cell = 16x16`,
  `state idle = 0,1,2,3 @ 6` (cells, at frames per second).
- Motion stops under reduced motion (animation holds its first frame, parallax and orbits
  stand still), and art is never the only sign of a state: seats and nodes also say it in
  text and to screen readers.

## Lua

A script (`scripts/*.lua`) is Lua 5.4 in FreeSpeak's sandbox (no files, network, `load`,
`os`, `io`, `debug`; limits on instructions and memory). It returns a table:

```lua
return {
  view = function(ctx)          -- what to show, from ctx
    local kids = {}
    for _, r in ipairs(ctx.rooms) do
      if r.voice then kids[#kids + 1] = ui.room { room = r.id, on = { go = r.id },
        ui.sprite { art = "art/fire.pixel", of = "room:" .. r.id, label = r.name } } end
    end
    kids.rings = "1"
    kids.label = "Fires"
    return ui.orbit(kids)
  end,
  on = function(ctx, value, arg)   -- an element with on / on_... was used
    if value.go then stage.enter(value.go) end
  end,
}
```

- `ui.<kind>{...}` makes any element: RemedyUI's script elements (`column`, `row`, `text`
  with `style` body/muted/strong/heading, `button` with `on`, `link`, `progress`,
  `divider`, `image`) and every FreeSpeak element above except `script` and the trusted
  parts (those a screen places). Positional text is the element's text or label; positional
  tables are its children; `on` and `on_...` are handlers.
- `ctx` holds `rooms` (id, name, voice, here, unread, people, max, private, state, art),
  `people` (id, name, node, you, bot, sharing, volume), `me` (voice_room, text_room, muted,
  deafened, mode, is_host), `space` (name, sub), `reduced_motion` and `narrow`. Speaking is
  not in `ctx`: use `of` so art follows it live.
- `stage.enter(room)`, `stage.join_voice(room)`, `stage.open_text(room)`,
  `stage.mute()`, `stage.toggle_mic()`, `stage.toggle_deafen()`,
  `stage.set_volume(person, 0..2)`, `stage.open_settings()`, `stage.open_theme_picker()`,
  `stage.leave()` work **only inside `on`** (that is, only because the person pressed
  something), at most four per press. Scripts cannot send messages.
- A handler runs on any press, whatever the button says, so a script can only make the
  microphone quieter: `stage.mute()` and `stage.toggle_mic()` both mute and never unmute,
  a voice node joined from a script (`stage.enter`, `stage.join_voice`) is joined muted, and
  there is no way to choose how the microphone turns on (`stage.set_mode` was removed).
- A script describes itself again when nodes or people change and after each handler. A
  script that fails three times sets the theme aside for this run (Traditional is shown,
  with why); choosing the theme again tries again. Errors name the file and line.
- **The rendering seam.** Lua here runs through a small adapter
  (`crates/freespeak-ui/src/themes/custom/lua.rs`, one function: `engine(sink, offered)`
  returning a RemedyUI `ScriptEngine`) over FreeSpeak's sandbox. RemedyUI is gaining Lua as
  a first-class script language and an effects system; when they land, packages keep this
  format (`scripts/*.lua`, `effects/*.rfx`) and the adapter gives way to RemedyUI's engine.
  What the seam expects from an engine: load `scripts/*.lua` source (with a `--name: <path>`
  first line for error messages), render a `view(ctx)` to RemedyUI's element protocol v2
  (`describe_with`, offering the kinds `api::offered_to_lua` accepts), run `on(ctx, value,
  arg)` only from `ScriptWidget::act_with`, and deliver `stage.*` calls to the sink only
  while a handler runs.

## Limits

| | |
| --- | --- |
| package | 32 MiB, 512 files |
| text files | 512 KiB each |
| pictures | 4 MiB, 4096 px a side, 16 Mpx |
| fonts | 8 MiB each |
| sounds | 4 MiB, 3 seconds |
| all pictures together | 64 megapixels |
| a script | 8 MiB of memory, 3 million instructions and the time limit a call (the top level too); 8 scripts a screen, 32 in a package; only scripts a screen names are run |

## Themes from a hub's host

A host picks a theme in Host settings → Theme of this hub: a built-in, or one of their own
(`custom:<id>`). For their own, FreeSpeak keeps an unchanging copy of the package and
announces its name, author, version, size and SHA-256 to members. **Optional** lets members
use their own theme in the hub; **Required** hides the switch there.

Members choose in Settings → Appearance → **Themes a hub sends**: *Ask first* (the default:
FreeSpeak shows the theme's name, author, size and hash and asks, once per hub and
package), *Allow*, or *Never*. A member fetches only the announced hash over the hub's
encrypted connection, checks the size and hash before reading it, checks that its name,
author, version and API are the ones announced, runs every check above, and keeps it in
`<data>/themes/downloaded/<hash>/`; packages no joined hub uses are deleted. Joining never
waits: the member sees their own theme or Traditional until it is ready. With *Never* (or
when it cannot be used), a Required hub shows Traditional if its host allows that, and
otherwise says why.

## Safety

- **Trust surfaces are FreeSpeak's.** A theme places `trust_strip`; it never draws the
  encryption state, safety number, invites, permission prompts, update or backup dialogs.
  Art may show a lock; it cannot change what verification says.
- **Commands are the person's.** Markup commands and two-way signals act only when the
  person uses the element; script `stage.*` calls work only in handlers run by a press.
  Scripts cannot send messages, start shares or run on timers.
- **Required controls** are checked when a theme loads; one that fails is not offered.
- **Its own colours only when readable**: a theme's `skin.fskin` is used only if text keeps
  4.5:1 contrast on the background, panels and cards (3:1 for muted text, the accent, its
  labels and the state colours) and nothing is see-through; otherwise the person's skin
  stays.
- **Always a way back**: `Ctrl+Shift+T` and `--theme traditional`. Under a Required hub
  theme, the way back leaves a built-in only if it broke; a theme the hub sent is always
  set aside for the run (the hub then shows Traditional, or says why when its host does
  not allow that).
- **Untrusted by default**: packages are read by a strict container reader (no compression,
  no links, no paths that climb, no duplicates), pictures are checked by their headers before
  decoding, scripts run sandboxed on the member's device only, never on the host.
- **Accessibility wins**: names and roles for screen readers, reduced motion, text size and
  contrast apply in every theme; state is never shown by colour alone.

## Not yet in the API

Built-in themes are the reference: a test fails when one uses a stage function packages
cannot reach, unless it is listed here as a known gap to close: Home's places (`places`,
`go_to`), muting someone for yourself and solo (`toggle_mute_for_me`, `toggle_solo`),
creating nodes (`create_room`), scrolling back through history (`older`, `history_more`)
a single message card (`message`), and a trust strip without its encryption labels
(`trust_strip_bare`), which built-in themes use when they show the
safety number in their own art; a package's frame always carries the full strip.

## The API's versions

API 1 is this page. Additions keep the number; a removal or a change in meaning raises it,
and a theme asking for a newer API is refused with "Updating FreeSpeak may bring it".
