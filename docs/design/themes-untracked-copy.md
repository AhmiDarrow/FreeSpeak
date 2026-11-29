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

### Feature gaps the themes surface

Most of what the pictures show is already in FreeSpeak. A few things are new
behaviour, not presentation, and go through the core first (each with its own
setting, per *configurable everything*):

- **Solo** (Studio): hear only this person, locally. Small, client-only.
- **Tuning between rooms** (Radio): a dial that moves you between rooms; needs a
  “preview a room before joining” decision, or it simply switches rooms.
- **Walking between fires** (Campfire): if position should affect audio, that is
  spatial voice — a separate feature. Without it, clicking a fire joins the room.
- **Scrolling back along the timeline** (River): needs history paging the
  presentation can drive (`feat/room-history`).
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

## Order of work

1. **Split** model and presentation; Traditional as the first presentation;
   zero-diff shot tour. Theme setting + gallery with one entry.
2. **Conformance suite**: drive any theme through join, talk, mute, deafen,
   PTT, react, send, share, open Settings, verify safety number, leave — via
   the a11y tree (`remedy-ui-automation`). Run for every theme in CI, plus the
   shot tour per theme.
3. **Theme elements** (`scene`, `sprite`, `seat`, `meter`, `trust_badge`, …)
   and the safety rules (trust surfaces, user-initiated commands, way back).
4. **First built-ins, layout-led**: Studio, Radio, Arcade, Metro, Notebook,
   Tabletop. Mostly arrangement and their own controls; little scene art.
5. **Scene built-ins**: Campfire, Treehouse, Harbor, Terrarium — layered pixel
   art, anchors and sprites.
6. **Motion built-ins**: Constellation, River — the most animation; River waits
   on history paging.
7. **People's themes**: `.fstheme` loader, `.rui` bindings, Lua adapter,
   red-team, docs and example. Built-ins stay Rust.
   Then the host's theme (§7): policy setting and permission, per-space
   switching, download from the host, cache, member settings, red-team.
   (Host policy for *built-in* themes can ship earlier, right after step 4,
   since nothing is downloaded.)
8. Core gaps (solo, tuning, history scrub, spatial voice) as their own items,
   each switched on in its theme when it lands.

Art for each built-in is drawn for real (pixel art at fixed scales, our own or
commissioned, licence in `THIRD_PARTY.md`); the concept pictures are only
direction.

## Open questions

- Should pixel-art themes accept skins, or keep their own palette only?
- Radio tuning: preview a room's activity before joining, or switch outright?
- Campfire: spatial voice later, or just “click a fire to join” for good?
- Under Required, should the host be able to switch off the Traditional
  fallback when a member's device cannot run the theme (so they cannot join)?
- Do people's themes also get WebAssembly, or Lua only?
