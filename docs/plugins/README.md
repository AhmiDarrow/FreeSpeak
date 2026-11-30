# Writing a FreeSpeak plugin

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

### Native components

Use `ui.component("composer")` inside a panel's `view` tree. Declare the
corresponding permission in the manifest. Each control uses FreeSpeak's
own labels, current hub role checks, and normal interaction. Text entered
in the composer and media captured by the native controls stay in FreeSpeak.
Message and voice event access have their own grants.

| Panel permission | Component names |
|---|---|
| `ui.chat` | `composer`, `chat`, `timeline` |
| `ui.voice` | `voice_bar`, `mic_button`, `deafen_button`, `talk_mode`, `hold_to_talk`, `clock`, `knob`, `fader`, `tuner` |
| `ui.share` | `share_controls`, `share_stage` |
| `ui.hub` | `settings_button`, `hub_sidebar`, `trust_strip`, `rooms`, `room`, `people`, `seat`, `avatar` |
| `ui.stage` | `scene`, `orbit`, `path`, `image`, `sprite`, `big_button`, `big_toggle`, `display` |

The combined `voice_bar` also needs `ui.share` because it includes sharing.
Pass theme component properties in a second table, such as
`ui.component("room", { room = 4, look = "tile" })`. Put children in its
array entries. Supply ranges as `"0,2"`. An `on_press` string routes a
press to the plugin's ordinary `on_button` handler. Art paths resolve
within the active theme package.

For example, a plugin declaring `permissions = { "ui.voice" }` can
return `ui.row { ui.component("mic_button"), ui.component("deafen_button") }`
from its view.

### RemedyUI layouts and forms

`ui.markup(source, bindings)` takes a RemedyUI layout and optional
initial values. Declare `ui.stage`. Use RemedyUI's standard markup
elements, including text areas, cards, tabs of segmented choices, sliders,
steppers, switches, and selection lists. Each layout has a private scope.
A command calls the panel's `on_button(id, ev)` and supplies its form's
text, flags, numbers and zero-based choices in `ev.fields` as strings.
For list bindings, separate the initial items with newlines.

```lua
view = function()
  return ui.markup([[
    column {
      text_input(label: "Poll question", value: $question)
      button(label: "Preview poll", on_press: !preview)
    }
  ]], { question = "What should we play?" })
end,
on_button = function(id, ev)
  if id == "preview" then app.say(ev.fields.question) end
end,
```

### Permissions

A plugin asks for what it needs; the member sees each one in plain words
and approves them on install. Under Settings → Plugins they can revoke or
restore each declared permission and each web host.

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

In Hub settings → Plugins, the host can choose a Lua file directly or
select the host part of an installed device plugin. Select its scopes
and install it as a Member of that hub. The same page enables, disables
or removes installed hub plugins.

Voice events report changes in visible voice nodes of the current hub to
plugins granted `voice`.
