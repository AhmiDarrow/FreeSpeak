# Plugins: design

Status: built (November 2026). The runtime is in
`crates/freespeak-core/src/plugins.rs`; the screens are in
`crates/freespeak-ui/src/views/plugins.rs`.

## Why

Custom widgets draw a block on Home, and host bots act in a space from the
host's computer. Neither lets a member change their own app: a command
only they use, a panel beside the chat, a notification when a word they
care about is said. Other chat apps do this with plugins (TeamSpeak's Lua
and C plugins, Slack apps, Discord bots). FreeSpeak's plugins are the same
idea, built on the pieces it already has:

- the same sandbox as widgets, host bots and people's themes
  (`freespeak-lua`, Lua 5.4 on RemedyLua: safe Rust, no C, limits on every
  call);
- the same element tree as custom widgets (`ui.column`, `ui.text`,
  `ui.button`, …), so a plugin's panel looks like the rest of the app in
  every theme;
- the same host bots, for the part of a plugin that has to act for the
  whole space while you are away.

## Three layers

1. **App plugins** (new): a Lua script a member installs in their own app.
   It hooks what happens (a message, a mention, voice), adds slash
   commands, a settings page and a panel drawn with RemedyUI. It runs on
   that member's device, with that member's view of the space and nothing
   more.
2. **A host part** (built on host bots): a plugin may carry a host bot
   script. A member who may manage bots and write bot scripts in a space
   can add it there; it is then an ordinary host bot (its own member, role,
   scopes, limits, audit log).
3. **Outside bots** (built): programs that join with a bot invite and
   speak the JSON API over a WebSocket or the local connection
   ([bot-api.md](../bot-api.md)). Still missing: incoming webhooks (the
   *When a webhook is called* rule).

Audio work (noise suppression, a soundboard's mixing) stays native Rust:
Lua is too slow for the audio path. A plugin can be given a control for
such a feature later, never the samples.

## A plugin

One `.lua` file that returns a table. Everything outside the handlers is
read once, without running any handler, and shown before install.

```lua
return {
  id = "dice-and-watchwords",          -- letters, digits and - ; unique per app
  name = "Dice and watchwords",
  version = "1.0.0",
  about = "Roll dice with /roll, and hear about words you watch for.",
  permissions = { "messages", "notify", "send" },
  web = { },                            -- hosts it may reach, each asked for
  commands = { { name = "roll", about = "Roll dice, like /roll 2d6" } },
  settings = { { key = "words", type = "text", label = "Words to watch" } },
  panel = "Dice",                       -- the panel's title, if it has one

  on_load = function() end,
  on_command = function(ev) end,        -- ev.command, ev.args, ev.room
  on_message = function(ev) end,        -- needs messages
  on_voice = function(ev) end,          -- needs voice
  on_button = function(id, ev) end,     -- a button on its panel
  on_timer = function(name) end,
  on_web = function(r) end,             -- needs web
  on_settings = function() end,         -- the member changed a setting
  view = function() return ui.column { ... } end,

  host = { name = "Dice keeper", script = [[ ... host bot Lua ... ]] },
}
```

### Permissions

A plugin asks for what it needs; the member sees each one in plain words
and approves them together, once, on install. Nothing is on by default.

| Permission | What the member is told |
|---|---|
| `messages` | Read messages in the hub nodes you can see |
| `send` | Send messages as you, when you use its commands or buttons |
| `notify` | Show you notifications |
| `voice` | See who is in voice and who is talking |
| a `web` host | Reach *api.example.com* on the web |

Without asking, a plugin has: the commands it declares (it sees only what
is typed to them), its panel, its settings, a small store of its own,
timers, and `app.say(text)`, a line only the member sees.

Rules the runtime enforces, whatever the script does:

- A permission that was not granted is never there: the plugin hears none
  of its events, and calling one of its functions stops the call with
  "this plugin was not given *permission*". Granting more than a plugin
  asked for gives it nothing extra.
- **`send` only follows the member.** `app.send` works only inside
  `on_command` and `on_button`, at most 3 messages for each, into the node
  the command was typed in (or the node open when the button was pressed).
  A plugin can never post on its own from `on_message`, a timer or the
  web, so it cannot turn someone into a spam bot.
- **Direct messages are never shown to plugins** in this version, nor
  files, safety numbers, keys, or anything from another plugin.
- Web access goes through the same fetcher and checks as host bots
  (https GET only, size and time caps, nothing on the member's own
  network, only the hosts approved).
- An update that asks for more (a new permission or web host) asks again
  and stays on the old version until approved. An update that asks for
  nothing new still says it changed.

### Limits

Per call: 1 million instructions, 4 MiB memory, 100 ms of processor time
(the host bots' watchdog). Per minute: 120 messages and voice changes
(more are skipped until the next minute), 20 notifications, 12 web
requests. A store of 64 KiB, 16 timers, the shortest repeat 10 seconds.
A call that runs too long or uses too much memory pauses the plugin, as do
10 failures in a row, and Settings > Plugins says why; turning it on again
clears it.

Plugins run on a thread of their own, never the one that draws, so a slow
plugin cannot stall the app.

### What the app shows

- **Settings > Plugins**: installed plugins with on/off, permissions, the
  plugin's own settings (the same fields as widget settings), *See the
  code*, *Remove*. *Add a plugin* opens a `.lua` file. Plugins can be
  turned off for good in one switch.
- **Commands** appear in the composer's `/` list with the plugin's name.
- **Panels** open from the rail, one per plugin, drawn from its `view`.
- **Notifications** go through the app's own, named for the plugin.

## The host part

`host = { name =, script =, web = }` becomes a host bot
(`BotKind::Script`) with that name and web list. Only a member with
**Manage bots** and **Write bot scripts** can add it, through the same
`APP_BOT_PUT` as any bot, and they choose its role; the plugin cannot. The
app part and the host part talk the way any member and bot do: commands,
cards, and the values a bot publishes (`set_data`), which the app part
reads with `app.data(key)` (next).

## Built now vs. next

Now: the plugin file and its checks, permissions, the runtime (events in,
actions out, limits, pausing), the plugin thread, installed plugins kept on
disk, Settings > Plugins and the install card, commands in the composer,
panels on the rail, notifications, the host part as a `BotConfig`, tests,
and an example (`docs/plugins/dice-and-watchwords.lua`).

Next: voice events from the session, adding a plugin's host part from the
hub's bot page, `app.data`, and incoming webhooks for host bots.

## RemedyLua changes

None needed: plugins use `freespeak-lua` as widgets and host bots do.
