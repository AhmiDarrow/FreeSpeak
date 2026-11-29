# Bots for everyone: design

Status: accepted (November 2026). The editors wait for the new UI engine;
the runtime, the model and the scripting are built first.

## Today

A bot is a separate program (Rust, or Python and JavaScript over the local
JSON connection, `docs/bot-api.md`) that someone writes, keeps running on a
computer, and joins with a one-time bot invite. That stays, for people who
want it. But it needs a programmer and a machine, which most hosts do not
have.

## Four ways to make a bot, one engine

Like Home widgets, every level produces the same thing underneath, and each
can be opened one level up:

1. **Recipes** (no code): pick one from a gallery, fill in a short form.
2. **Rules** (no code): *When* something happens, *if* conditions hold, *do*
   actions. Built by clicking.
3. **Lua** (code): the same engine as custom widgets, with event handlers.
   Any recipe or rule opens as Lua with one click.
4. **External programs**: the existing SDKs and JSON connection, for
   anything else (a bot that is also a game server, a bridge, AI).

Levels 1 to 3 are **host bots**: they run inside the host, so there is
nothing to install, keep running or invite. A host bot is a member of the
space like any other bot (its own member id, name, avatar, `bot` label,
role and scopes), so everything about bots (permissions, scopes, the audit
log, stopping a bot) applies the same way.

## Recipes

A recipe is a ready-made rule set or script with a settings form (the same
schema system as widget settings in [home.md](home.md)). First set:

| Recipe | What it does |
|---|---|
| Welcome | Greets new members in a room, or by direct message, with your text and buttons |
| Auto role | Gives new members a role (after they accept the rules, if you like) |
| Reaction roles | People pick roles by reacting to a message, or with a card's buttons |
| Commands | `!rules`, `!ip`, `/schedule`: your own commands with your own answers |
| Polls | `/poll`, with choices, one or many votes, a closing time |
| Dice and picks | `!roll 2d6`, `!pick a b c`, coin flips |
| Announcements | Posts on a schedule (every Friday at 18:00, in your time zone), to a room or the Home feed |
| Word filter | Removes or holds messages with words or links you list, and tells moderators |
| Slow mode helper | Turns a room's slow mode on when it gets busy, off when it calms |
| Server status | Checks a server's address and port and publishes up/down and how long it took for Home widgets; says in a room when it goes down or comes back |
| Feed | Posts new items from a web feed (RSS or Atom) into a room, a Home feed, or both |
| Giveaway | Enter with a reaction or button, pick winners at a time, announce them |
| Levels | Points for taking part, ranks with roles, a leaderboard widget for Home |
| Tickets | A button opens a private room with the moderators, closed and archived when done |

## Rules

```
When   a message is posted · a member joins or leaves · a reaction is added
       · a button or menu on a card is used · a command is typed
       · it is a time (once, daily, weekly, every N minutes)
       · a webhook is called · someone joins or leaves a voice room
       · a Home widget is used
If     the room is … · the author has (or lacks) a role · the text contains,
       starts with or matches … · a value compares to … · chance N%
       · not within N seconds of the last time
Do     send a message or a card · reply · react · direct-message
       · give or remove a role · move to a room · delete or hold a message
       · time out or mute · post to the Home feed · set a Home widget's data
       · call a web address (only addresses the host allowed) · wait
       · set a value · run another rule
```

Values (text, numbers, lists) can be kept per member, per room or for the
whole space, and used in messages (`{member.name}`, `{value.points}`).
Every rule shows a plain-language summary ("When someone joins, if they do
not have Member, send them the rules card") and a test button that runs it
on a pretend event without touching the space.

## Lua host bots

The same `freespeak-lua` engine as widgets (Lua 5.4, see [home.md](home.md)
for the sandbox), with a host-side API:

- Events: `on_message`, `on_join`, `on_leave`, `on_reaction`, `on_button`,
  `on_command`, `on_timer`, `on_webhook`, `on_voice`.
- Actions: everything a rule can do, as functions.
- `store`: a small key/value store per bot, saved by the host.
- `web`: `web.get(name, url)` and `web.check(name, host, port)`, answered
  later in `on_web(r)`; only to the hosts on the bot's **web list**. See
  "Web access" below.
- Limits: CPU per event (instruction budget), memory, actions per minute,
  stored bytes. All host settings, with defaults.

## Safety

- A host bot can only do what its **scopes** and **role** allow, like any
  bot. It cannot read rooms its role cannot see.
- New permissions, each its own switch: **Manage bots** (add, configure,
  stop) and **Write bot scripts** (Lua runs on the host's computer, so it is
  separate).
- Web access is per bot, only to the hosts on its web list, and never to
  the host's own computer or network unless the host turns that on.
- Every action a bot takes is in the bot audit log, with which rule or
  script line did it.
- A bot that keeps failing or hits its limits is paused, and the host is
  told why.

## Where it stands (November 2026)

Built (`crates/freespeak-core/src/hostbots/`): host bots as members, the
engine (events in, actions out), rules and their text format, ten recipes
(Polls and Giveaway as Lua), the Lua host API (`bot`, `store`, `timer`),
limits and pausing, the audit log, `HostHandle::put_host_bot`,
`remove_host_bot` and `host_bots`.

Since then: host bots post to Home feeds (`post_home`, needs Post to Home
on the bot's role) and publish values Home widgets show (`set_data`).

Managing bots from a member's device (`APP_BOTS_GET`/`APP_BOTS`,
`APP_BOT_PUT`, `APP_BOT_REMOVE`, `APP_BOT_ENABLE`, `APP_BOT_RESULT`): Manage
bots lists, adds, changes, switches and removes host bots; **Write bot
scripts** (its own permission, admins have it) is needed for any bot with a
script, and to see scripts at all. Nobody gives a bot a role that allows
something they do not hold, or that ranks above theirs.

Host bots also **whisper** (a message to one member alone, needing the
bot's DM scope; shown only if that member allowed the bot on their device;
held until they connect if they are away, a day at most) and run
**tickets**: a room hidden from every role that cannot manage messages,
with the member let in as a **room guest** (`ModOp::SetRoomGuest`, Manage
rooms), closed with `!close` into `closed-…`, which staff keep. The
Tickets recipe is built on these.

### Web access

A bot reaches the web only through the host, and only to the hosts on its
**web list** (`web=example.com play.example.net:25565` in its settings, at
most 16; a recipe adds what its settings name). Changing a bot's web list
needs **Write bot scripts**, like its code. What a request can do:

- `https://` GET only, no redirects, at most 256 KiB back (and no more than
  a quarter of the script's memory), 10 seconds (curl is killed after
  that), sent as `FreeSpeak-bot`. curl reads no config file, uses no proxy
  and expands no `[1-9]` or `{a,b}` patterns in the address. A check only
  opens a TCP connection and closes it.
- 12 requests a minute per bot, 2 waiting per bot, 120 a minute for all
  bots together, 64 waiting for the whole host, on 4 threads of their own:
  the host's main loop never waits, and no number of bots makes the host a
  way to hammer someone else's server.
- **The host's own network is off limits**: the name is looked up by the
  host (5 seconds at most), every address it has is checked, and curl
  connects to that checked address only (`connect-to`), so a name cannot
  change between check and use. Refused: loopback, private, carrier-grade
  NAT, unique-local and other non-public addresses (also inside IPv6 forms
  that carry an IPv4 address), this computer's own addresses, everything
  on its IPv6 /64 (its home network has public IPv6 addresses), and the
  public addresses its invites give out (through the router, those reach
  the home network too). Names that only look like numbers (`0x7f000001`,
  `0177.0.0.1`, `127.1`) are refused, since systems read them differently.
- **Bots may reach this computer and its network** (`bot_web_local`, off by
  default) lifts that, for a game server on the same machine, say. Only the
  host's own settings can change it. Link-local addresses (where cloud
  servers keep their secrets, `169.254.169.254`) stay refused even then.
- A script hears only "could not reach …" when a host is refused or does
  not answer, so it cannot map the host's network; the reason is in the
  audit log.
- The host can turn web access off for every bot (`bot_web`).
- Every request is in the bot audit log; a refused one is too, and the
  script hears why in `on_web` (`r.error`).

Not yet: the screens.

## Built now vs. with the UI engine

Now (freespeak-core): host bots as members, the event bus and action runner,
the rule model and its storage, the recipe set, the `freespeak-lua` crate
(shared with widgets) and its host API, limits, permissions, tests.

With the UI engine: the recipe gallery and forms, the rule builder (click to
add a when, an if, a do), the Lua editor with errors shown on the line, the
test runner, the audit view.
