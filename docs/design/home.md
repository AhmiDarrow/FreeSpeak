# Home: design

Status: accepted (November 2026). Drawing and the drag-and-drop editor wait
for the new FreeSpeak UI engine; everything below that is not drawing is
built first, so the engine only has to render it.

## What it is

Every space has a **Home**: the space's front page, laid out by its hosts.
It is the house; the text and voice rooms are places in it. A studio's Home
might be a banner, the latest patch notes with reactions and comments, a
server-status panel fed by their bot, a schedule of events, the links to their
store and wiki, and the room directory, all arranged as they like. A group of
friends might just have a welcome note and their three rooms.

Opening a space lands on Home, not in a room. Rooms are still one click away
(the room directory widget, and a compact room switcher the engine provides).

## Model

```
Home
  version          u64, bumped on every change
  theme            accent, background (colour or image), density, corner style
  pages[]          Home can have several pages (Home, Events, Rules, ...)
    id, title, icon, visible_to (roles)
    sections[]
      id, title (optional), background (optional), visible_to
      grid         columns (default 12), row height, gap
      blocks[]
        id         stable u64
        kind       built-in widget id, or "script:<id>"
        place      { col, row, w, h } on the section grid
        narrow     optional place for narrow (phone) layouts; default stacks
        visible_to roles (empty = everyone)
        config     typed settings for that widget kind (schema below)
```

The layout is a grid of blocks, so the editor only moves and resizes boxes,
and a phone layout falls out by stacking blocks in reading order.

Everything is data. A host can export Home as one file
(`home.fsh`, the same line format as settings) and import it into another
space, and share templates.

## Built-in widgets

| Kind | What it shows | Live data |
|---|---|---|
| `banner` | Image or colour, title, subtitle, buttons | |
| `text` | Rich text (the chat markdown, plus headings and lists) | |
| `feed` | Posts (updates, patch notes): title, body, image, tags; members react and comment | posts, reactions, comments |
| `links` | A set of buttons or cards to web pages, rooms, or other Home pages | |
| `rooms` | Room directory: chosen rooms or all, with who is in voice and unread counts | occupancy, unreads |
| `online` | Who is online, by role | presence |
| `events` | Upcoming events with time zones, RSVP, reminders | RSVPs |
| `poll` | A question with choices; one or several votes; results when or after | votes |
| `countdown` | Counts to a time (a launch, a match) | |
| `gallery` | Images, optional captions | |
| `faq` | Questions and answers that fold open | |
| `stats` | Numbers with labels (member count, or values a bot sets) | bot values |
| `feed-bot` | Key/value and list data a bot publishes (server status, leaderboards) | bot values |
| `script` | A custom widget (below) | its own |

Every widget kind publishes a **config schema**: fields with a type (text,
rich text, number, switch, choice, colour, image, room, role, time, list of
those), a label, a default and limits. The editor builds each widget's
settings panel from that schema, so a new built-in widget needs no editor
code, and custom widgets get settings panels the same way.

## Reactions and comments

Any item that people can respond to (a feed post, an event, a gallery image,
a script's item) is a **target**: `(block id, item id)`. Reactions use the
same tokens as chat reactions (Unicode emoji or `:name:`), one of each per
member, and comments are a small thread per target. Hosts choose per widget
whether reactions and comments are on, and which roles may use them.
Comments are moderated with the same permissions as chat.

## Permissions

New permissions (each its own switch in the role editor):

- **Edit Home**: change pages, sections, blocks and their settings.
- **Post to Home**: add, edit and remove feed posts and events, without
  editing the layout.
- **Add custom widgets**: install or update scripts (a separate switch,
  because a script runs on every member's device).
- Reacting, commenting and voting use the widget's own role lists.

## Protocol

Home is host-authoritative (like host policy), sent over the encrypted
connection, and readable by every member allowed to see it.

- `HomeSnapshot { version, home }` to a device when it opens Home, if its
  cached version is older.
- `HomeEdit { base_version, ops[] }` from an editor. Ops: add, move, resize,
  remove, configure a block; add, remove, reorder sections and pages; set
  theme. The host applies them if `base_version` is current, or rebases them
  when they touch different blocks, and answers `HomeChanged { version, ops }`
  to everyone watching Home.
- `HomeData { block, item, data }` for live data (posts, votes, reactions,
  bot values), sent only to devices watching Home, coalesced.
- `HomeAct { block, item, action }` from a member: react, unreact, vote,
  RSVP, comment. Rate-limited like chat.

Storage: `home/home.fsh` for layout and settings, and the message store
(see [large-spaces.md](large-spaces.md)) for posts, comments, reactions and
votes, so they page, retain and search like chat.

## Custom widgets

Custom widgets come in two layers, and most never need the second.

### Built in the editor, no code

A host builds a widget from the same elements a script returns (`column`,
`row`, `grid`, `text`, `image`, `button`, `progress`, `badge`, `list`, ...)
and binds their values and actions to data, in the editor:

- **Values**: a fixed text, a widget setting, Home data (member count,
  presence, a room's occupancy), or a value a bot publishes
  (`server.status`, `leaderboard[]`).
- **Lists**: repeat an element for each item of a list value.
- **Conditions**: show an element when a value equals, contains or passes a
  number.
- **Actions**: open a room, a Home page or a link (the member is asked
  first), react, vote, or ask a bot for fresh data.

A built widget is data (an element tree with bindings), not code, so it
runs nowhere and needs no sandbox. Most custom widgets (status panels,
leaderboards, link hubs, schedules) are this.

### Lua, when it needs logic

When a widget needs real logic, a host writes it in Lua, or opens a built
widget as Lua with one click and carries on from there (both produce the
same element tree).

A scripted widget is written in **Lua 5.4**, the reference Lua
from PUC-Rio (MIT licence, about 30 small C files). Game developers already
know it; it has been embedded in games and tools for decades.

Why not our own language: a language VM that runs code from strangers is
exactly the kind of component where a homemade one fails silently and
dangerously. Lua goes in architecture.md's irreducible table, vendored,
pinned and compiled from source by a thin in-house crate (`freespeak-lua`),
the same way libopus is, with no third-party binding crate in between.

Why Lua over the alternatives:

- **JavaScript** (QuickJS): more widely known, but the engine is about ten
  times larger, which is that much more to trust with code from strangers.
- **WebAssembly** (an interpreter such as wasmi): the strongest isolation,
  and any language compiles to it, but writing a widget would need a
  compiler toolchain. Too much for "add a small widget".
- **Rhai**: pure Rust and sandboxed, but few people know it.
- **Lua**: tiny, decades of use embedded in games and tools, quick to learn,
  and its own features are enough to sandbox it.

The sandbox is built from what Lua itself provides:

- Scripts are loaded as **source text only** (`load` mode `"t"`); compiled
  bytecode, the classic way out of a Lua sandbox, is refused.
- Only safe libraries are opened: base (without `load`, `loadfile`,
  `dofile`, `collectgarbage`, `rawset` on shared tables), `string` (without
  `string.dump`), `table`, `math` (with its own seeded random), `utf8`.
  No `io`, `os`, `debug`, `package` or `require`.
- **CPU**: a count hook (`lua_sethook` with `LUA_MASKCOUNT`) stops a call
  that goes over its instruction budget.
- **Memory**: FreeSpeak's own allocator (`lua_newstate` with a custom
  `lua_Alloc`) refuses to grow a widget past its cap.
- Each widget has its own Lua state; nothing is shared between widgets.

**Where it runs**: on each member's device, when they look at Home. The host
only stores and distributes the script source and its settings.

**What a script can do**:

- Read its own settings (from its config schema), the time, the member
  count, presence counts, and data the host or a bot publishes to it.
- Keep its own state (in memory while Home is open; a small per-widget
  key/value store the host keeps if the widget asks for shared state, written
  only through actions).
- Return a **view**: a tree of elements (`column`, `row`, `grid`, `text`,
  `image`, `button`, `progress`, `badge`, `divider`, `spacer`, `list`) with
  style keys from a fixed set (sizes from the skin's scale, colours from the
  skin's palette). The UI engine draws the tree. Scripts never draw pixels.
- React to events: `on_click(id)`, `on_data(key, value)`, `on_tick` (at most
  once a second).
- Ask for actions: react, vote, post a comment, open a room, open a Home page,
  open a web link (always shows the link and asks the member first).

**What a script cannot do**: files, network, other widgets' state, the chat,
keys, anything about members beyond what the widget is shown, or running
when Home is not open.

**Limits**: memory per widget (default 4 MiB, and 128 MiB for all running
widgets together), CPU per call (an instruction budget and 5 ms on the
thread's work clock, its top level included; a widget over budget is stopped
and shows "This widget stopped" until the member presses Start again), view size (elements per view), and how often
it may ask for actions. All are host settings with sensible defaults, and a
member can turn custom widgets off for themselves.

**Shape of a script**:

```lua
-- widget.lua
return {
  name = "Server status",
  settings = {
    { key = "region", type = "choice", label = "Region", choices = {"EU", "NA"}, default = "EU" },
  },
  view = function(ctx)
    local s = ctx.data["status." .. ctx.settings.region] or "unknown"
    return ui.column {
      ui.text { "Servers: " .. s, size = "large" },
      ui.button { id = "refresh", "Check again" },
    }
  end,
  on_click = function(ctx, id)
    if id == "refresh" then ctx.request("status") end
  end,
}
```

## Where it stands (November 2026)

Built: the model and its file (`freespeak-proto/src/home.rs`), the widget
catalogue with config schemas and checks, edits with versions and merging
(an edit against an older version lands when the edits since touched other
things), per-role views, the three permissions, the protocol (`APP_HOME_GET`,
`APP_HOME`, `APP_HOME_EDIT`, `APP_HOME_CHANGED`, `APP_HOME_REJECTED`; a
change is announced as its version, and devices showing Home fetch their
view), storage in `home/home.fsh`, import and export.

Live data (`freespeak-proto/src/home_data.rs`): feed posts and events
(Post to Home), reactions and comments on feeds (each a widget setting),
poll votes (one or several, closing time, results always, after voting or
after closing), RSVPs, and values the host and its bots publish (the values
block, shown by `stats` and `feed-bot` as `data:<key>`). Acts are checked,
stored per block in their own store (`home/data`), folded into each block's
state, and announced at most once a second (`APP_HOME_DATA_CHANGED`);
devices showing a block fetch its view (`APP_HOME_DATA_GET`/`APP_HOME_DATA`),
with which reactions, votes and answers are their own. Host bots post with
`post_home` and publish with `set_data`.

Custom widgets: the element tree (`freespeak-proto/src/widget.rs`) with
its fixed sizes, colours and gaps and its limits (500 elements, 16 deep,
4 KiB of text, 100 list items); **built** widgets, an indented outline with
values (`{data:…}`, `{setting:…}`, `{members}`, `{online}`, `{item.N}`),
lists and conditions, checked when saved and evaluated on devices; and
**Lua** widgets (`freespeak-core/src/widgets.rs`), kept in Home as scripts
(`PutScript`, needs Add custom widgets), sent only to members who can see a
block that uses them, and run on devices in the same sandbox as host bots,
returning the same tree, with `ctx.request`, `open_room`, `open_page`,
`open_link` (https only, and the member is asked), `react` and `vote`.

Red team (November 2026), fixed: each block's log is folded into one
snapshot record every 1000 acts, so its file stays small and a restart
reads little; comments, items and values have tighter caps, and a view stops
at 512 KiB so it always fits the wire; Home fetches and acts have their own
per-member limits, and visibility is checked without copying Home; built
widgets have a work budget that counts hidden elements and list items;
edits against a version from before a restart or an import are not merged;
a removed block's data goes with it; at most three different reactions per
member per item, which moderators can clear; and "data changed" notices go
only to members who can see the block. Published values are readable by
every member, by design: publish only what everyone may see.

Not yet: opening a built widget as Lua, a widget's shared state kept by
the host, and the per-member switch to turn custom widgets off (a setting
for the new interface).

## Built now vs. with the UI engine

Built now (freespeak-core and protocol): the model, storage, import/export,
the widget catalog and config schemas, the edit operations with versioning
and rebasing, live data and actions, permissions, the Lua sandbox and its
view tree, and tests for all of it.

With the UI engine: drawing Home and every widget, the editor (drag, drop,
resize on the grid, settings panels built from schemas, page and section
management, undo), and the script view renderer. The engine session has this
document.
