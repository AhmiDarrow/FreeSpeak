# Themes: whole ways of presenting FreeSpeak

Status: plan, to start once the RemedyUI port is merged (`remedyui` branch,
`PORT-CHECKLIST.md`: 429 of 430 ticked; only the macOS check is open).

## What a theme is

A theme is not a background or a palette. It is a complete **presentation** of
FreeSpeak: its own answer to *where are the rooms, who is here, who is talking,
what was said, and how do I act on it*. In the Studio theme people are channel
strips you fade and solo; in Radio you tune between rooms on a dial; in River the
conversation flows past as stones you can scroll back along; in Campfire the
voice rooms are fires people sit around.

Every theme drives the same FreeSpeak underneath: the same spaces, rooms,
encryption, permissions, settings and data. Switching theme never changes what a
person can do, only how it is shown and reached.

The interface we ship today becomes the theme **Traditional**, and stays the
default.

Three things are customizable, each on its own:

| Layer | What it changes | Made of | Exists today |
| --- | --- | --- | --- |
| **Skin** | colours, fonts, sizes, spacing, corners | `.fskin` / RemedyUI tokens | yes (`docs/skins.md`) |
| **Theme** | the whole presentation: metaphor, layout, interactions, art, motion, sounds | Rust (built-ins), or `.rui` + Lua 5.4 + assets (anyone) | no — this plan |
| **Tweaks** | shortcuts, toolbars, text | RemedyUI `customize` files | engine has it; not wired |

A theme may accept skins (Traditional, Studio, Metro…) or fix its own palette
(pixel-art themes), declared in its manifest. Contrast balancing applies either way.

## The 12 included themes (plus Traditional)

Concept pictures are in `docs/design/themes/`. They are AI-rendered concept art:
mis-spelled labels (“Push-to--talk”, “RNO”), duplicate “(you)” and invented
glyphs are artefacts, not spec. Every label comes from `lang`.

| Theme | Spaces / rooms are… | Voice presence is… | Messages are… | Controls are… | Picture |
| --- | --- | --- | --- | --- | --- |
| **Traditional** | the rail and room list | the ring | the chat column | the voice bar | (current) |
| **Treehouse** | treehouses on one great tree; text rooms are lanterns and a mailbox | figures inside a lit house | wooden signs nailed to the trunk | plank buttons | `treehouse.jpg` |
| **Harbor** | boats and a pier; AFK is a rowboat; the space is the lighthouse | people aboard the boat; the beam marks who talks | a notice board on the dock | dock bar | `harbor.jpg` |
| **Notebook** | coloured page tabs | doodled circle of names, scribbles when talking | handwritten lines on the page | inked boxes; wax seal for encryption | `notebook.jpg` |
| **Studio** | rack units | channel strips: fader = your volume for them, meter, mute, solo | clips on a timeline track | master section | `studio.jpg` |
| **Arcade** | the ROOMS menu | players on a stage with health-bar levels | the side screen | big cabinet buttons; joystick = volume | `arcade.jpg` |
| **Metro** | stations on coloured lines (voice, text, not-in-voice, add a room) | “Now boarding” list | a departures board | ticket-machine bar | `metro.jpg` |
| **Terrarium** | spaces as jars on a shelf; rooms as plants inside | creatures in the jar; sound waves when talking | a water drop | labelled mini-jars | `terrarium.jpg` |
| **Constellation** | spaces/rooms as constellations | members orbiting; ripples when talking | a speech bubble at the centre | one floating composer | `constellation.jpg` |
| **Radio** | stations on a tuning dial | VU meters per person | receipt tape with timestamps | toggles, big PTT, “scrambled” lamp | `radio.jpg` |
| **Campfire** | a top-down camp map; each fire is a voice room; AFK pond | sitting around the fire | a scroll | camp bar | `campfire.jpg` |
| **River** | branches of the river | figures on the pier; a live waveform | stones drifting along a timeline you scroll | floating composer | `river.jpg` |
| **Tabletop** | card decks on a desk | name tiles on the table | notes and polaroids pinned down | desk buttons; wax seal | `tabletop.jpg` |

### How each theme works

The pictures are direction for *behaviour*, not backdrops. Each theme below is
specified by how you move between spaces and rooms, how presence and talking
show, how messages live, and what its controls do. Art is drawn by FreeSpeak
itself (pixel art and vector shapes in code, `remedy_ui::stage`), not painted
images, so it scales, animates per state, themes and stays accessible.

**Treehouse** — *a space is a tree.*
- Voice rooms are treehouses on the branches. A house's windows light when
  people are inside, and their little figures show in the windows; pressing a
  house climbs in (joins).
- Text rooms are lanterns hanging from branches (brightness = unread) and a
  mailbox for the quieter rooms.
- Every room is listed down the left side, as in the picture: voice rooms with a
  little tree and the faces inside, text rooms with a lantern; pressing one
  climbs in or opens it.
- The name of whoever is talking is carved into the trunk while they talk.
- Messages are wooden signs nailed down the right side, newest on top, with
  reaction tokens under each; the composer is a plank at the foot of the tree.
- Plank buttons for Mic, Deafen, Push-to-talk, Share; the Invite sign hangs
  from a rope; the trust strip sits at the top.

**Harbor** — *a voice room is a boat.*
- The boat you are on fills the water; the people aboard stand on deck with
  their names over them, and the room's clock under its name.
- The lighthouse beam swings to whoever is talking.
- The left side, under the lighthouse (the space header), lists the voice
  rooms as boats (AFK is the rowboat; pressing one boards it), the text rooms,
  and the people not in voice, who wait on the dock. In AFK you sit in the
  rowboat on the open water.
- Messages pin to the notice board on the right, reactions with counts.

**Notebook** — *the space is a notebook.*
- Rooms are coloured sticky tabs down the page edge; turning to a tab opens it
  (voice tabs join).
- The voice room is a hand-drawn circle with people's doodles round it; while
  someone talks, scribble marks wiggle beside them; the clock in the middle.
- Messages are handwritten lines on the page, pictures as sketches; the
  composer is the ruled "write here" line.
- The invite is a paper clipped to the cover; encryption is a wax seal stamp.

**Studio** — *the voice room is a mixing desk.*
- Each person in your room is a channel strip: their avatar, a fader that is
  their volume for you, a live level meter, Mute (silence them for you only)
  and Solo (hear only the soloed people, for you only).
- The master section: Mic, Deafen, talk mode, Share, and a lit "E2E sealed"
  plate with the safety number; pressing it opens the full number and the
  host's fingerprint.
- Channel strips share the width between the rack and the master section, and
  scroll sideways when the room is too big for them.
- Rooms are rack units on the left, each with mini meters of its activity and
  a lamp for unread or occupied; pressing one switches to it.
- Messages are clips on a timeline track across the top, placed by time, with
  reactions as markers; scrubbing the track moves through the history.

**Radio** — *rooms are stations.*
- A tuning dial across the top with every room on it; drag, wheel or arrow keys
  move the needle, which snaps to stations; pressing, or resting half a second,
  joins (Decisions).
- People in the room are VU meters with their avatar on top, reading their live
  level.
- Messages print on receipt tape with timestamps, newest at the bottom.
- Preset buttons down the left are your spaces (switching space).
- A big round PTT, Mic and Deafen as toggles, a red "scrambled" lamp for
  encryption, and the safety number on a lit display; pressing the display
  opens the full number and the host's fingerprint.

**Arcade** — *a space is a cabinet.*
- A marquee with the space's name and the trust strip.
- The ROOMS menu (with counts) navigated by keys or presses like a game menu.
- People in your room are players on the stage, each with a level bar over
  their head that is their live voice level.
- The side screen shows the talk; big physical buttons: Mic, Deafen, PTT (hold),
  Share; the joystick sets the volume of whoever is selected (left/right picks
  the player, up/down the volume).

**Metro** — *rooms are stations on lines.*
- Lines by kind: voice (green), text (teal), people not in voice (purple), and
  "add a room" (orange) where pressing a station creates one.
- Stations show counts (people, unread); pressing goes there.
- A departures board shows the current room in display lettering and the
  latest messages with times; "Now boarding" lists who is in your voice room.

**Terrarium** — *spaces are jars on a shelf.*
- The shelf holds every space and friend (switching space); the jar in front
  is the one you are in.
- Inside, rooms grow as labelled plants and mushrooms; pressing one goes in.
- People are small creatures in the jar; sound waves ripple from whoever talks.
- The jar's lid says it is end-to-end encrypted with its safety number;
  pressing it opens the numbers to compare. A sign on the shelf says whether
  your microphone is on.
- The newest message floats in a water drop; little jars along the bottom are
  the controls (Mic, Deafen, PTT, VAD, Open mic, Share), each lit when on.

**Constellation** — *rooms and spaces are constellations.*
- Constellations round the edge are your other rooms and spaces; pressing one
  flies there.
- In the middle, the people in your room orbit the conversation; whoever talks
  sends ripples; the outer chain ring is the encryption seal, locked at the top
  with "sealed end to end", which opens the full safety number when pressed.
- The newest message is a bubble at the centre; one floating composer with
  emoji, GIF, attach and the microphone.

**Campfire** — *a space is a camp seen from above.*
- Each voice room is a fire with people sitting in a circle round it; pressing
  a fire walks your figure there and joins.
- Text rooms are signboards round the camp; the AFK room is the pond.
- Messages hang on a scroll; the bar along the bottom holds the controls.
- People not in voice stand at the trailhead by the tents. Board names that
  don't fit end in "…" (screen readers hear them whole).

**River** — *talk is a river through time.*
- Messages are stones flowing from the past (left) to now (right); scroll or
  drag the river to go back through history; a ruler and "now" mark the time.
- The live voice is a waveform on the water; your room is the pier at "now"
  with its people on it, each a slider of their volume for you.
- Other rooms are branches of the river; pressing one follows it.
- Going back far enough asks the host for older messages, which flow in as
  stones. On a phone the space uses Traditional's narrow form.

**Tabletop** — *a space is a desk.*
- Rooms are card decks; a deck's thickness shows its activity; pressing deals
  you into the room.
- People are name tiles on the table that light while they talk; dragging a
  tile closer or further sets their volume for you. A few sit on the diagonals
  round yours, as in the picture; a crowded table puts names under the
  pictures and counts the ones it has no room for.
- On a phone the decks run across the top and the table, seal and notes follow
  in one column.
- Messages are notes, pictures polaroids, stickers stuck on; the composer is
  "write a note"; the wax seal is the encryption and safety number.

Every theme also carries, in its own form: the trust strip (FreeSpeak's own),
Mic, Deafen, the talk mode, Share, the message box, Settings, the theme switch
and leaving — the conformance suite checks them by name.

### Feature gaps the themes surface

Most of what the pictures show is already in FreeSpeak. A few things are new
behaviour, not presentation, and go through the core first (each with its own
setting, per *configurable everything*):

- **Solo and per-person mute** (Studio): hear only the soloed people / silence
  one person, for you only. Client-side, built with Studio.
- **Every space at once** (Terrarium shelf, Radio presets, Constellation): the
  rail's spaces and friends as data a stage can show and switch between.
- **Tuning between rooms** (Radio): a dial that moves you between rooms; needs a
  “preview a room before joining” decision, or it simply switches rooms.
- **Walking between fires** (Campfire): if position should affect audio, that is
  spatial voice — a separate feature. Without it, clicking a fire joins the room.
- **Scrolling back along the timeline** (River): done; the river asks the host
  for older messages as it nears its oldest stone, in rooms that keep history.
- **Constellations of spaces**: needs every joined space's summary at once
  (Home already has most of this).

Each gap is its own item; a theme ships without the gap and gains it later.

## Architecture

### 1. Split the model from the presentation

Today `crates/freespeak-ui` mixes the model (`model.rs`, `logic.rs`, `fs.rs`)
with Traditional's screens (`views/`). Step one is to make the boundary explicit:

- **`freespeak-ui` core**: the model, signals and commands — the *Presentation
  API*. Everything a theme can read (spaces, rooms, members, speaking levels,
  messages, reactions, encryption state, permissions, voice mode, shares,
  unread counts, settings) and every action it can take (`join_room`,
  `send_message`, `toggle_mic`, `set_member_volume`, `react`, `start_share`, …).
  Versioned; additions are fine, removals bump the major.
- **Presentations**: each implements a small trait —
  `fn build(&self, ui: &Ui, api: &Api, screen: Screen) -> Option<El>` —
  returning `None` for a screen it does not draw.
- **Traditional** is the first presentation, built from today's `views/` with
  no visual change. Proof the split works: all Traditional tests and the shot
  tour stay green with zero picture diffs.

### 2. Which screens a theme must draw

A theme draws the **stage**: the space/room navigation, the voice room, the
chat, the composer and the voice controls — the screens people live in. For the
long tail (Settings, host admin, backup, first run, invite and key dialogs,
help) a theme may return `None` and FreeSpeak draws the Traditional screen,
in the theme's skin. A theme can take over more screens later.

### 3. Built-in themes are Rust; anyone's themes are data + Lua

- **Built-ins** (the 12 above): Rust modules over the Presentation API, full
  engine power, compiled, tested like Traditional.
- **People's themes**: a folder or `.fstheme` file:

  ```
  mytheme/
    theme.toml       # name, author, version, api version, accepts_skins, screens covered
    skin.fskin       # optional default palette
    screens/*.rui    # layouts, bound only to API signals ($rooms) and commands (!toggle_mic)
    scripts/*.lua    # Lua 5.4 (freespeak-lua): placement, motion, custom element trees
    art/ fonts/ sounds/
  ```

  `.rui` is data: it can bind only what the API exposes, never run code, read
  files or reach the network (`remedy-ui-rui`). Lua is for what markup cannot
  say — seats on an orbit, stones drifting down a river, which jar is lit. Lua
  returns RemedyUI element trees (the `remedy-ui-script` protocol), never raw
  drawing, so scripted themes stay themed, accessible and fast. The engine gets
  a Lua `ScriptEngine` adapter over `freespeak-lua` (no Rhai, no Luau).
- **FreeSpeak elements for themes**, registered with the markup and Lua:
  `scene` (layered art, named anchors, parallax within motion tokens), `sprite`
  (states: idle, speaking, muted, deafened, away), `seat` (a member, with the
  volume drag and keyboard control the ring has), `meter`, `message_card`,
  `composer`, `voice_controls`, and `trust_badge` (below).

### Quality bar and art slots

The built-in themes must look as good as the concept pictures. Each theme is
built on named **art slots** (backgrounds and layers, props, figures in each
state, buttons in each state, nine-slice frames, fonts, sounds), each with a
size, states and frame counts, listed in
`crates/freespeak-ui/assets/themes/<id>/ASSETS.md`. A slot uses a finished
picture from that folder when there is one and falls back to art drawn in
code. Decision: the built-in themes ship with art drawn in code only, polished
to the concept pictures' standard; the slots stay so a person or a space's
theme can bring its own pictures. What moves with the conversation (glows, beams, meters, ripples, flow,
positions) is drawn by code over the art either way. Pictures carry no text;
every word stays FreeSpeak's, translated and readable by screen readers.

### Parity: anyone can build what we build

The built-in themes are the reference, not a special case. Everything they use
is open to a space's own theme: every element (scenes, pixel art and sprites
with states, orbits, paths, dials, faders, timelines, physical buttons,
display lettering, FreeSpeak's own trusted parts), every asset kind (images,
sprite sheets, pixel art as data, fonts, sounds for FreeSpeak's events), and
behaviour in Lua (where rooms and people go, what a press, drag or scroll
does, per-room and per-person art, reactions to state). One built-in theme
also ships as a package and passes the same conformance suite, and a test
fails when a built-in uses something packages cannot. Hosts get a dev loop:
live reload, errors with file, line and column, and `freespeak theme check`
and `freespeak theme pack`. Our own themes' art is drawn in code and polished
to finish; others bring code, pictures, or both.

### 4. Safety rules no theme can bend

A theme decides how FreeSpeak looks, so a hostile one could try to lie.

- **Trust surfaces are drawn by FreeSpeak, never by a theme**: safety numbers
  and key verification, invite and join confirmations, permission and
  “allow this?” prompts, update dialogs, backup and restore. A theme places a
  `trust_badge` (encryption state + safety number); its contents and click
  action are FreeSpeak's. Themes can draw a lock picture in their art; they
  cannot change what the badge says or what verification shows.
- **Commands are the user's**: a theme can only call API commands in response
  to the user's own input (press, key, drag). No timers or scripts that send
  messages, join rooms, start shares or unmute on their own.
- **Required controls**: every theme must expose mic, deafen, leave room,
  message box, and a way to Settings and to change theme. The loader checks
  this; a theme that fails falls back to Traditional with a notice.
- **Always a way back**: `Ctrl+Shift+T` (rebindable) and `--theme traditional`
  on the command line return to Traditional; a theme that fails to load or
  crashes its script three times in a row is set aside until chosen again.
- **Untrusted by default**: themes from others load like any data from the
  network. Lua runs under `freespeak-lua` limits (ops, memory, time per frame);
  assets follow the skin rules with bigger limits (e.g. 32 MiB per theme,
  formats as skins plus `svg`, `ogg`). No URLs, no shaders.
- **Red-team before shipping** the people's-themes loader and the Lua adapter
  (an independent adversarial review, then a regression test per finding in
  `freespeak-lua`'s `red_team` module).

### 5. Accessibility, phones and speed

- Every theme's elements carry roles and names; the a11y tree must list rooms,
  members (speaking/muted) and messages in reading order, whatever the picture.
  The a11y test runs against every built-in theme.
- Reduced motion turns off ambient motion (lanterns, water, stars); text scale
  and contrast balancing apply as in Traditional.
- Each theme declares a narrow (phone) form or uses Traditional's narrow
  screens with its skin. Several metaphors (Campfire map, Metro lines) need
  their own phone design.
- Budgets: a theme idles at Traditional's frame cost when nothing changes,
  pauses animation when hidden, and its art loads at the size shown.

### 6. Choosing and making themes

- **Settings → Appearance → Theme**: a gallery with a live preview of each
  theme over the user's real space, and per-theme options (e.g. Studio: show
  meters; Campfire: ambient sound).
- **Import / open folder / edit live**: like skins; saving a file reloads it.
- Themes are **per space**: moving to another space switches to that space's
  theme; Home and spaces without one use the person's own choice.
- Docs: `docs/themes.md` (making a theme), the API reference generated from the
  Presentation API, and one example theme in `docs/examples/`.

### 7. The host's theme: required or optional

A host picks a theme for its space and how firmly (host setting, its own
permission to change it):

| Policy | What members see |
| --- | --- |
| **Off** | their own theme |
| **Optional** (default when a theme is set) | the host's theme, with “Use my own theme in this space” a click away; remembered per space |
| **Required** | the host's theme; the theme switch is hidden in that space |

**Getting the theme.** A built-in theme is already on every device, so only its
id and version travel. A custom theme the member does not have is **downloaded
from the host** when they join, over the space's existing encrypted connection:

- The host announces the package's SHA-256, size and API version; the client
  fetches it, checks the hash and size before unpacking, and runs the same
  loader checks as an imported theme (limits, required controls, conformance
  smoke). A package that fails is not used: Optional falls back to the person's
  own theme; Required shows why and offers to join with Traditional only if the
  host allows that fallback (a separate host switch, on by default).
- Cached by hash in `themes/downloaded/<hash>/`; a new version from the host is a
  new hash and downloads again. Packages no joined space uses are deleted.
- Size cap per package (32 MiB, see §4), downloaded at a lower priority than
  voice, with progress shown; joining is not blocked on it — the member sees
  Traditional until it is ready.
- A downloaded theme runs under every rule in §4. Its Lua runs in the client
  sandbox only, never on the host.

**What the member keeps, even under Required.** This is the line a host cannot
cross:

- Trust surfaces stay FreeSpeak's (§4), and a downloaded theme cannot act
  without the member's own input.
- Accessibility settings win over the theme: screen-reader names, reduced
  motion, text scale, high contrast and contrast balancing all apply. If the
  theme cannot meet them (fails the a11y check at the member's settings), the
  member gets Traditional in that space.
- A member setting **Downloaded themes: Allow / Ask first / Never** (default Ask
  first, which shows the theme's name, author, size and hash). *Built-in* themes
  are never “downloaded” and need no ask. With Never, a space that requires a
  custom theme says so before joining instead of half-joining.
- The way back (`Ctrl+Shift+T`) leaves a Required space's theme only for a
  theme that broke (failed to load, script stopped three times); otherwise it
  explains the host requires it.
- A host gets no report of what theme a member actually runs, beyond what
  joining already shows.

Red-team this path with the loader (§4): oversize and lying packages, hash
swaps mid-download, zip bombs and path tricks, a theme updated while members
are in voice, a host flipping Optional → Required to push a fresh package, and
themes that imitate trust surfaces in art.

## Order of work (revised: engine first, themes once)

Done: the stage API, theme resolution and host policy (Off / Optional /
Required, fallback), the gallery and host settings, the way back, the
conformance suite, RemedyUI's stage widgets, cached painting, shared art
slots, live voice levels, history paging.

1. **Effects in RemedyUI** (research: `themes-ws/research/effects.md`):
   additive blending and compositor-driven motion first; then an effect layer
   with its own clock, damage region and declared frame rate, paused when out
   of sight; then effect graphs over our own GPU kernels (noise, fire, water
   and caustics, glow and bloom, distortion, particles, beams), each with a CPU
   fallback; the `.rfx` text syntax over the same graphs.
2. **Ambient animation policy** (Full / Light / Still, slower in the
   background, still on battery) with measured budgets — in progress.
3. **Lua 5.4 as a RemedyUI language**: the sandbox moves into RemedyUI with its
   red-team tests, a script engine for widgets, scenes and themes, and a
   standard library for stages, effects and motion; FreeSpeak uses it.
4. **One authoring format** for built-in and people's themes: the package
   (manifest, `.rui` layouts, Lua, effect graphs, art, sounds), its loader,
   checks and host distribution.
5. **The 12 themes, built once** in that format, art in code, against the
   concept pictures; the paused first drafts and their findings
   (`themes-ws/findings/`) feed this.
6. **Languages**: the top ten in FreeSpeak and RemedyUI, right to left
   included, once the text is settled.

### Finished themes

All twelve built-in themes and Traditional are finished and held to the
conformance suite: `themes::FINISHED` in `crates/freespeak-ui/src/themes/mod.rs`.
A new built-in theme starts outside that list as a draft: conformance skips it
unless `FREESPEAK_THEME` names it, and its scene tests that fail are ignored with
`#[ignore = "draft theme"]`, so a red base never hides a real regression. When it
is finished against its concept picture, add it to `FINISHED` and remove its
ignores. `cargo test -p freespeak-ui --features test-host -- --ignored` runs the
ignored tests.

## Decisions (were open questions)

- **Skins on pixel-art themes:** no. Arcade, Notebook, Tabletop, Campfire,
  Treehouse, Harbor, Terrarium and River keep their own palette; contrast
  balancing, high contrast and reduced motion still apply, and states
  (speaking, muted…) are shown by shape or icon as well as colour.
  Traditional, Studio, Radio, Metro and Constellation take the person's skin.
- **Radio tuning:** the dial selects; pressing a station, or resting on it for
  about half a second, joins. Scrolling past does not hop rooms. Previewing a
  room before joining is a later core item.
- **Campfire:** clicking a fire joins its room. Spatial voice is a separate,
  later feature.
- **Required without fallback:** a host switch (`theme_fallback`), on by
  default.
- **People's themes:** Lua 5.4 (`freespeak-lua`) only; WebAssembly may follow.
- **Download cap:** 32 MiB per theme package.
