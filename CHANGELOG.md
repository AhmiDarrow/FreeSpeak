# Changelog

FreeSpeak follows `major.minor.patch`. A newer minor version can talk to the
one before it; where something only works when both sides are new, the entry
says so.

## Unreleased

### Fixes

- A member the host removes or bans is told so, and FreeSpeak stops trying to sign back in.
  Before, the notice was often lost and the app kept saying "Reconnecting" for good.
- Chat, voice and sign-ins over TCP no longer slow down after a while on a busy host. A
  rare race could leave a connection worker waking only on its timeout.
- Large messages and files move between host and members with far less copying.
- A microphone that records in stereo or at 44.1 kHz works on Windows. FreeSpeak asked
  every microphone for mono 48 kHz and fell back to silence when it said no.
- Sounds longer than a second play to the end.
- Dragging a slider in Settings or Host settings saves once it rests. Before, every move
  wrote the settings file, and on a host also told every member, which could make the
  window stutter.
- Host addresses and other host text are saved once you stop typing, not on every key.
- A file transfer no longer makes the whole window redraw many times a second.
- Key-changed and look-alike warnings, and notices from plugins, show at once.
- An edit that could not be sent stays in the box to try again.
- On a Mac, Command+F finds messages, Command and + or − change the size, and
  Command+End jumps to the latest message.
- A host keeping files for history rooms counts the space a half-sent file really takes,
  so a member cannot fill the disk past their share.
- A bot that sends an emoji written as an escaped JSON pair (as Python does by default)
  is understood.
- Watching a shared screen always shows the newest picture. When the viewer fell behind
  it could keep an older one, and a screen that then stayed still never caught up.
- Find shows at most 50 matches, newest first, each once, and leaves out messages you
  deleted. A common word in a long history no longer slows the window down.
- A chat that remembered your place at a message that is gone now opens at the latest
  message, instead of leaving "Jump to latest" on screen for good.
- A hub reached through a relay no longer misses a member who joins while the relay's
  line arrives in two pieces.
- An update download that is cut short or sent in chunks is caught before it is checked.
- An interrupted read no longer makes FreeSpeak take a saved log for a damaged one.
- Dragging a room's people limit tells the room's members once, when you let go.
- Restore turns on after you pick a backup file with Browse…, without typing in the box.
- The bar of hubs and friends shows new unread counts and new names as they change.
- In the quick switcher and Catch up, Enter opens the row you picked with the arrow keys,
  even when a new message arrives first.
- What you type into a plugin's form stays when the plugin updates its panel.
- Searching your GIF library no longer reads the folder again on every key.
- A bot that mutes someone for a time always unmutes them, even when many actions fall
  due at once or a script queues a great many.
- A display name in quotes, or with a space at either end, is kept as you typed it.
- A member sending a great many room keys can no longer make other members' devices hold
  more and more of them; the current keys are always kept.
- Empty files count toward the space a device keeps for files taken without asking.
- Volume, mute and solo you set for someone stay with them when they leave and come back.
- The microphone test in Settings plays back the whole recording, not only the first
  moment.
- Remove, Ban, Mute and Move in a member's menu act on that person even if someone left
  and their place was taken while the menu was open.
- Seats in a voice room show a new name as soon as someone changes it.
- A quiet hub or session uses less processor time while it waits.
- Uploads and downloads keep moving while a chat is busy. Before, they could stall until
  the room went quiet.
- A host that stopped while saving room keys keeps every key given after it starts
  again.
- Ending a screen share and starting a new one no longer lets a member send past the
  host's screen-share limit.
- "Keep history" now also clears old messages in quiet rooms. A room that never filled
  its first stretch of history kept everything, and search on your device still found
  messages past the limit.
- Scrolling back through a long room's history is lighter on the host.
- A bot that connects to the bot API and writes a moment later, or a few bytes at a
  time, is no longer turned away.
- Events reach bots at once instead of up to a quarter of a second late.
- A bot request with a room that is not a room number is ignored instead of posting in
  the first room.
- On Wayland, screen sharing is offered even if FreeSpeak started before the desktop's
  sharing service was ready.
- Sharing one window on Linux (X11) no longer does extra work on every key you type in
  it.
- `freespeak-server` exits with an error if its host stops, so a service manager can
  start it again.
- A plugin script that returns the same large text many times is stopped cleanly instead
  of using up memory.
- Home updates for a member as soon as their role changes, so blocks meant for a role
  show or hide without reopening Home.
- Polls, sign-up sheets and other live blocks load on every page of a big Home, and
  loading them no longer counts against how often you can vote or post there.
- Votes on a poll start over when its choices are reordered or removed, so no vote moves
  to a different choice.
- In `freespeak chat` and `freespeak voice`, a mistyped command prints the error and
  carries on. Before, it ended the session.
- A bot schedule with an unusual letter in its list of days is refused instead of stopping
  the host.
- The microphone test no longer hangs if the speakers are unplugged while it plays back,
  and records for a minute at most.
- A bot rule with a per-member cooldown no longer keeps a note of every member forever.
- Someone who drops out of voice and comes back is heard with a short delay again, not the
  longest one.
- Backups on Android leave out the downloaded update, staging space and built-in theme
  art, which the app makes again, so they are much smaller.
- Checking a downloaded update no longer holds the whole file in memory.
- The first message in a room with a long history no longer holds up chat and voice while
  the room's search copy is read.
- A file that is moved or deleted while it is being sent now fails with a reason, and the
  people receiving it stop waiting for it. Before, it stayed "sending" for good.
- On Linux (X11), changing the shared display's resolution or turning it restarts the
  share at the new size instead of ending it or sending only part of the screen.
- The host's text console keeps working after a line with characters it cannot read.
  Before, such a line closed the console and could stop the host.
- A relay keeps counting a hub's members when the hub reconnects, so its member limits
  hold.
- `freespeak-server loadtest` refuses a rate of 0, stops on time at low rates, and counts
  every message under heavy load.
- Scrolling back through a busy room shows the older messages. Before, the app could drop
  each older page as soon as it arrived and keep asking for the next one.
- A hub you leave and open again shows its current Home, not the one from your last visit.
- A very tall, thin picture in chat is shown at a sensible height instead of as a row
  taller than the window.
- A volume or "Mute for me" change made just before closing the window is kept.

### Languages

- The companion corner, its games, outings and postcards, is translated into all ten
  languages. Companions keep their names.
- Last-activity times on Home, emoji categories and plugin form errors are translated.
- A saved postcard says which language it is in.
- The push-to-talk and voice-activation labels on voice seats are translated.

## 0.8.0

### Animated backgrounds

- Settings, Appearance, **Animated backgrounds** can put a moving scene behind the whole
  app: Aurora (the default), Flames, Nebula, Silk, Clouds, Ocean, Starfield, Rain, Lava and
  Fireflies. **None** turns the scene off. The ten languages FreeSpeak already ships follow
  these names.
- **Backdrop quality** is Auto, High, Low or Off. Auto follows the graphics hardware (a
  lighter picture on a modest GPU, a still frame on a software adapter). Low uses a cheaper
  variant of the same effect.
- **Custom effect...** adds your own `.rfx` file. It is checked and run in a sandbox, a Low
  variant is made automatically, and a copy is kept in the `backdrops` folder of your
  profile.
- The scene keeps a still frame when the window is in the background or covered, and eases
  off if you have not touched the app for a while, so it does not keep the GPU busy for no
  reason.
- Small text stays readable over the scene: at least 4.5:1 on every theme with Aurora on, at
  narrow, normal and wide sizes, including Radio's receipt tape. Files stay on a solid card,
  and other panels and cards are a little more solid than a first cut would make them.

### RemedyUI 3.0.0

- FreeSpeak now runs on RemedyUI 3.0.0, which carries the backdrop engine. It also brings
  what 2.0.2 had: elements turned in 3D, fading that reaches every layer inside a faded
  element, faster and safer font hinting, and fixes to scripted widgets. Cards keep the
  padding they had.
- Two render fixes from later on RemedyUI 3.0.0's main line: a child moved in 3D stays
  inside a clipping parent, and a colour-matrix group under a blur no longer shows a
  tile grid.

### Fixes

- After you chose an animated backdrop, the Backdrop menu would not open again until you
  left Appearance and came back. It opens every time now, and so do the other menus on that
  page (quality, Custom effect..., and the font menu).
- A host bot or a plugin that hit a poisoned lock no longer takes the app down with it.
- A voice decoder that cannot start reports the error instead of crashing.

## 0.7.1

### See everything in a node

- Whoever can open a text node sees what is in it: older messages, pictures and files, also
  from before they joined or while they were away, and after a file's sender has left. The
  host keeps files encrypted, up to a size you set in Host settings. Both the host and your
  device need this version for files. New text nodes have it on, and each has a switch; nodes
  you already have keep what they had.
- A picture you send shows in your own chat too.
- Files can be accepted, saved and seen in every theme. Nine of them showed only the name.
- A file you sent says **Sent** once it is on its way, instead of offering Pause for good.

### Better on Android

- FreeSpeak stays connected while you are in a hub, so messages arrive with the screen off or
  another app open. The microphone is used only while you are in voice. A quiet notification
  shows it, and Settings, General can turn it off.
- Back puts FreeSpeak away and keeps you in the hub; **Leave hub** leaves it.
- Enter sends your message. **+**, **New line** starts another line. On a computer,
  Ctrl+Enter (Command+Enter) now starts one too, as Shift+Enter does.
- Menus open at their button and clear of the system's bars.
- An update that had to wait for your permission is not downloaded again, and its progress
  bar stays inside its pane.

### Your colors, and smoother themes

- Any colors work with any theme. Settings, Appearance, **Colors** sits with the theme
  picker, and the nine themes that kept their own colors now take yours. **Use the theme's
  own colors** puts a theme back as it was drawn. The theme and colors in use are marked.
- Campfire, Harbor, Treehouse and the other painted themes: glows fade out smoothly, without
  rings, and no pale box shows around what you can press.

### Also

- FreeSpeak looks for a newer version once a day and tells you. Nothing installs until you
  choose to, and Settings, About can turn the check off.
- An invite link opens the join screen even after an earlier invite failed. One that comes
  while you are in a hub is kept, and FreeSpeak says so.

## 0.7.0

### A cleaner FreeSpeak

- New **Clean** theme: floating panes of black glass, white on black, with the
  controls folded away until you need them.
- Any theme can use any mascot. Choose one for each theme in the Nook.
- Every theme now has icon voice buttons and a one-line message box, with files and
  GIFs under **+**. One lock holds what a node's encryption and safety number say.
- Hub, node and app menus show icons and shortcuts, group what belongs together, and
  scroll when the window is short. Small windows and phones have layouts that fit.
- Choose what to share from one set of screen and window tiles, see that you are
  sharing at a glance, and watch with a slim bar that stays out of the way.

### Voice you can rely on

- A microphone or headset that drops out is opened again by itself, and people who
  rejoin a voice node are heard at once.
- The microphone lights while your talk key is held, and is struck through when muted.
  A warning opens Voice settings when something is wrong with a call.
- Voice sent directly over a local network is now authenticated when the host and the
  member both have 0.7.0. With an older version on either side it works as before.

### Safer and steadier

- Removing someone, or taking away a permission or a node, takes effect at once.
  Hosts limit the memory, queues and disk space a member or bot can use.
- A hub cannot quietly swap the identity key of someone you know, even if your saved
  list of keys is damaged.
- Large files finish sending over poor connections. Saves and restores survive a power
  cut, and damaged history is kept aside instead of being lost.
- Bot rules and scripts have limits, so a faulty one cannot slow down the hub.

## 0.6.0

### Make FreeSpeak your own

- Each of the 13 built-in themes now has an animated companion. Visit the Nook to
  play, teach moves, adopt artwork, and join cooperative hub games.
- Save named workspaces, organize Home into personal collections, and pin or
  rename nodes for yourself. Set notification levels and snooze individual nodes.
- Resize or collapse chat and navigation panels. Customize conversation density,
  composer behavior, and sound cues on your device without host setup.

### Clearer hub controls

- Collapse the navigation rail or node sidebar on desktop and narrow screens.
  Compact voice controls and node action menus leave more room for the conversation.
- Hosts can style individual nodes and choose their media. Members with **Create
  nodes** can add a node using that permission.
- Improved reaction contrast and scrolling in crowded Notebook layouts. Fixed a
  mascot animation issue when collapsing and reopening navigation, and bounded
  invite input before decoding.

## 0.5.0

- Remember the last text node, drafts, unread counts, and reading position per hub.
- Move or pop out chat, screen sharing, and the node sidebar. Arrange Home widgets
  and personalize Home with an icon, backgrounds, and music.
- Opening a hub leaves voice idle until you join a voice node. Record keyboard and
  mouse bindings directly, and install compatible signed updates from Settings.

## 0.4.2

- Hub invite links can expire after an hour, a day, a week, or 30 days, or use the hub default. Permanent links remain available.
- Voice reconnects to the previous room and honors mute changes made while the hub is offline.
- The updater offers the newest signed release that has an installer for the current platform, architecture, and package format.
- Improved skin imports, widget isolation, search results, and push-to-talk release handling.

## 0.4.1

- Hub hosts can copy a permanent invite link from the Invite panel. The link can be
  reused without an expiry or use limit and can be revoked from the same panel.
- Invite links can be pasted into Join with invite. On Android, opening the link
  can also fill the invite without joining automatically.

## 0.4.0

### Hub Home and platform fixes

- Browse 30 configurable RemedyLua widgets for community hubs, streaming, roleplay,
  and utilities. The Home board and widget library are available across all 13
  built-in themes.
- Reopening a running hub restores its rooms and local draft. On small screens,
  the composer and Send button keep clear of the voice controls.
- Wayland screen sharing can cancel an open picker and releases its portal session
  when sharing stops or fails. Relay connections have enough stack for host verification.

### RemedyUI 1.3.1

- Update the UI engine to RemedyUI 1.3.1, including more efficient CPU rendering
  in browsers and more time for slow launches of isolated media decoders.

### End-to-end encrypted chat and files (protocol 3)

> **Upgrading a hub erases its old chat history from the host. This cannot be undone.**
> The first time a hub starts on this version, the chat history it kept from before is
> erased from the host for good. The app asks first; `freespeak-server` will not start
> until given `--erase-old-history` (or `erase_old_history=1` in its settings). Copies
> already on members' devices stay there, marked as from before end-to-end encryption.
> A friend chat's old history on the device that hosts it is erased the same way, without
> asking: both devices keep their own copies.

- Messages, edits, deletes, reactions, cards and files are sealed on the device to the
  people who read each node, and signed, so the host can neither read nor forge them.
  A headless `freespeak-server` reads nothing; a hub run from the desktop app reads every
  node as a member, and every member is shown "The host reads this room". In nodes of up
  to 2000 readers each new reader is said, and a host that lists itself as a reader on a
  hub that says it reads nothing is warned about.
- Bots read only nodes opened to them (a host setting members can see), and only from then
  on. Host bot rules that need a message's text (word filter, `!commands`, text conditions)
  work only in those nodes; setting one up says so.
- A message whose key has not arrived shows "Waiting for a key…" and opens once it does.
- Find searches only what this device holds: the host can no longer search for you.
- Both sides must update: this version refuses older apps and older hosts.


### Much lighter on the computer

- **The graphics card is used again after a stall.** One slow frame (for example while the
  computer was asleep or flat out) used to mark the graphics card as unusable for good, and
  every later start drew on the processor instead: up to fifteen cores busy in the busier
  themes. Such a mark now lasts a day, and old marks are cleared.
- **Animated backgrounds → Still really holds still**, and Light, the background window and
  battery power slow every theme's motion. Treehouse, Campfire and Harbor ignored the
  setting before.
- Voices and moving scenery are drawn at most 15 times a second, not on every frame the
  display shows, and clocks no longer keep the window drawing between seconds.

### Built-in themes

Settings → Appearance → Theme now offers twelve built-in themes besides Traditional, which
stays the default. Each one lays out the same rooms, people, chat and controls its own way:

- **Studio**: a mixing desk; everyone in your room is a channel strip with a fader, a meter,
  mute and solo.
- **Radio**: rooms are stations on a tuning dial; resting on a station joins it; people are
  VU meters and messages print on receipt tape.
- **Arcade**: a cabinet with a rooms menu, players on a stage with level bars, big buttons
  and a joystick for volume.
- **Metro**: rooms are stations on coloured lines; your room is a boarding list and messages
  are a departures board.
- **Notebook**: rooms are tabs in a notebook, your voice room a doodled circle, and messages
  are written on the page.
- **Tabletop**: rooms are card decks on a desk; people are name tiles you move closer or
  further to set how loud they are.
- **Campfire**, **Treehouse** and **Harbor**: pixel-art scenes where voice rooms are fires,
  treehouses or boats and people sit, stand or ride in them.
- **Terrarium**: spaces are jars on a shelf, rooms grow inside, people are little creatures.
- **Constellation**: rooms are constellations and your room's people orbit the
  conversation.
- **River**: messages are stones on a river you can scroll back along, fetching older ones
  from the host; your room is the pier.

Every theme keeps FreeSpeak's own trust strip, microphone, Deafen, talk mode, sharing,
message box, rooms, theme switch, Settings and a way to leave, works with a keyboard and a
screen reader, and lays out for narrow windows and right-to-left languages.

- **Animated backgrounds** (Settings → Appearance): Full, Light or Still, with switches to
  slow the scene down while FreeSpeak is in the background and to hold it still on battery.
  Reduce motion still holds every scene still.

### Settings and finding messages

- Settings: every part opens and folds under its title, with the everyday ones open. One
  Simple/Advanced switch at the top covers every tab; Simple hides the advanced parts and
  the Graphics tab. A search bar finds any setting, advanced ones too, and takes you to it.
- Find messages (Ctrl+F, or the search tile on the left in a hub): pick a text node, type
  words, and the messages holding every word show, newest first. Find searches the messages held on this device, including history it has already fetched.

### Plugins

- Settings → Plugins adds a plugin: one Lua file that can add slash commands, a panel on the
  left, its own settings and notifications. Before it is added you see, in plain words,
  everything it asks for (reading messages, sending as you, notifications, voice, web hosts),
  and it gets nothing else. It runs on your device in the same sandbox as widgets and host
  bots, with limits on time, memory and how often it may act, and it pauses itself if it
  misbehaves. It can only send a message when you use one of its commands or buttons, and
  it never sees direct messages.
- A plugin may also carry a host part, a script someone who manages a hub's bots can add
  there as an ordinary host bot.
- [Dice and watchwords](docs/plugins/dice-and-watchwords.lua) is an example
  of the plugin format.

### People's themes (a custom theme from a host needs the host and its members on this version)

Anyone can make a theme: screens in `.rui` markup, Lua 5.4 for what markup cannot say, and
art (pictures, pixel art and sprite sheets as text, fonts, event sounds). How-to, the theme
API's binding list, limits and safety rules: [docs/themes.md](docs/themes.md); an example:
[docs/examples/themes/lantern](docs/examples/themes/lantern/).

- **Your own themes** live in `<data>/themes/` as folders or `.fstheme` files and appear in
  Settings → Appearance → Theme beside the built-ins, marked as made by someone else, with
  author, version, size and hash. Import adds one; saving a file in a theme folder shows the
  change within a second, and a theme that does not load says why, by file, line and column.
- **`freespeak theme check <folder>`** and **`freespeak theme pack <folder>`** check a theme
  and make its single file.
- **A host's own theme**: Host settings → Theme of this space can pick one of the host's own
  themes, Optional or Required, and give rooms the theme's art. Members fetch it from the host
  over the space's encrypted connection, check its size and SHA-256 before reading it, and
  keep it by its hash; packages no joined space uses are deleted. Settings → Appearance →
  Themes a space sends: Ask first (default, showing name, author, size and hash), Allow, or
  Never. Joining never waits for it.
- **Safety**: every theme must place FreeSpeak's own trust strip, microphone, Deafen, talk
  mode, sharing, message box, rooms, theme switch, Settings and a way to leave; scripts act
  only from the person's own press and cannot send messages; a script that fails three times
  in a row sets its theme aside, and a theme that closes FreeSpeak while starting is set
  aside on the next launch; Ctrl+Shift+T is always the way back. SVG art is checked by its
  elements and attributes: no scripts, handlers, declarations or links outside the picture.
  The `.fstheme`
  container is FreeSpeak's own strict format (no compression, no links, no climbing paths, no
  duplicates, canonical so its hash names it), with a 32 MiB cap.

### Languages

- **Ten languages ship** besides English: Spanish (now complete), Simplified
  Chinese, Hindi, Arabic, French, Brazilian Portuguese, Russian, Japanese,
  German and Bengali, each listed in the language picker by its own name.
  They were written with machine help and wait for review by native
  speakers.
- **`direction = "rtl"`** marks a language written right to left (Arabic
  does), and the window lays out mirrored for it. A file that leaves it
  out takes its direction from its language code.
- **A test checks every language file** in `lang/`: it parses, has every
  text of the template and nothing else, keeps every `{}` of the English,
  names the plural rule its language uses, and gives every counted text all
  of that rule's forms.

### Large spaces (needs the host and every member on this version)

One host can now serve a space with tens of thousands of members.

- **Protocol 2.** Membership is the host's list of members, not a group
  every device has to update: when someone joins or leaves, nobody else does
  any work, and voice is no longer interrupted. Member ids are given out by
  the host and never reused. Messages, files and space state travel inside
  the encrypted connection to the host, which passes each one on to the
  members allowed to see its room. Nothing about who can read what changes:
  the host could always read every room, and still can; voice and screen
  shares stay end-to-end encrypted, and every voice key is now signed by the
  person it belongs to. See the [protocol implementation](crates/freespeak-proto/src/protocol.rs).
  **Not compatible with 0.3**: a 0.3 app that reaches an updated host is
  told "This space needs a newer FreeSpeak", and an updated app tells you
  when a host needs updating. Existing spaces, members and sign-ins carry
  over.
- **Connections.** The host holds its connections on a few threads instead
  of two per connection, and the limit (it was 64) is a host setting, **Most
  people connected at once**, 20 000 by default.
- **Faster at size.** Role, ban and mute lookups no longer scan lists, and
  chat history is written to disk in batches instead of one sync per
  message.

### Home (the data; drawing it comes with the new interface)

- Every space has a **Home**: pages of sections, each a grid of widgets
  (banner, text, feed, links, rooms, online, events, poll, countdown,
  gallery, questions, numbers, bot data, and custom widgets), with a theme.
  A new space starts with a welcome banner, a note, the rooms and who is
  online.
- Editing Home needs the new **Edit Home** permission; custom widgets also
  need **Add custom widgets**, and **Post to Home** is for posts and events.
  Admins get all three. Two people editing different parts at once both
  land; editing the same part asks the second to reload.
- Pages, sections and widgets can be shown only to some roles; members are
  sent only what their role may see.
- Every widget's settings are checked by the host; links may only point to
  rooms, Home pages or `https://` pages.
- On a server, `/home-export` and `/home-import` save and load Home as a
  readable file, to back up or share as a template.
- **Live Home**: feed posts and events (Post to Home), reactions and
  comments, poll votes and event RSVPs, each checked against the widget's
  settings, kept by the host and shown with counts; values the host and its
  bots publish (server status, leaderboards). Host bots post to Home and
  publish values from rules (`post_home`, `set_data`) and Lua
  (`bot.post_home`, `bot.set_data`).
- **Custom widgets**: built without code from an outline of text, pictures,
  bars, badges and buttons filled with values (a server's status, a
  leaderboard), or written in Lua for real logic. Lua widgets run on each
  member's device in the same sandbox as host bots, with no files or
  network, and limits on time, memory and size; adding them needs **Add
  custom widgets**.

### Large spaces: less traffic, room history

- A member connecting no longer resends the whole space state to everyone:
  the full rooms and roles go only to the device that connected, and others
  hear just where the new member sits. Room moves and role, ban, mute and bot
  changes travel as small changes. (Needs this version on the host and every
  member.)
- **Room history**: the host keeps each text room's messages in a store of
  its own, removing old ones as Chat retention says, while it runs. Members
  can read back a room's earlier messages where the host turned **history**
  on for that room (off by default; Manage rooms only).
- **Abuse controls**: **slow mode** per room (moderators and the host are not
  slowed); limits on **new members per minute**, for the space (60) and per
  invite (20), so a leaked invite cannot fill a space; per-member rate limits
  that a crowd cannot reset; and a new space's voice room has **25 seats**,
  with no one seated automatically past the limit.
- **Search** a room's history (where the room keeps history): messages
  with every word, newest first.
- **Members on demand**: past 2000 members (a host setting), a device that
  signs in is no longer sent every member; it learns about people as it
  meets them and pages through the member list. Smaller spaces are as before.
- **Unread counts instead of every message**: a device can say which rooms
  it is showing; for other rooms with history it gets only how many messages
  are unread and whether one mentions you, at most once a second, and fetches
  the messages when the room is opened. Rooms without history always come in
  full, so nothing is ever missed.

### Web access for bots

- Host bot scripts can fetch `https://` pages and check whether a server is
  up, only to the hosts on each bot's web list, a few a minute, small and
  quick, off the host's main loop. They can never reach the host's own
  computer or home network unless the host turns that on.
- **Server status** recipe: is a game server or website up? Published for
  Home widgets, and said in a room when it changes.
- **Feed** recipe: new items from an RSS or Atom feed, in a room or on a
  Home feed.

### Tickets and private bot messages

- **Tickets** recipe: a button opens a room only staff and the member see;
  `!close` closes it, and staff keep it as `closed-…`. Built on **room
  guests**: a member let into one room whatever their role (Manage rooms).
- Host bots can **whisper**: a message to one member alone, shown only if
  they allowed that bot to message them; the Welcome recipe can greet new
  members privately this way.

### Managing bots from any device

- Members with **Manage bots** can list, add, change, switch off and remove
  host bots from their own device (the screens come with the new
  interface). Bots with Lua scripts need the new **Write bot scripts**
  permission, which admins have; without it, scripts are not even shown.
  Nobody can give a bot a role that allows more than they may do.

### Headless server

- **`freespeak-server`**: host a space (or run a relay) on a machine with
  no screen or sound card. It links no window, GPU or sound library, keeps
  serving when run as a service, and has console commands for invites,
  members and host bots. See Hosting.
- The code is split into crates: `freespeak-proto` (the shared language,
  no I/O), `freespeak-audio` (sound, with the sound card optional) and
  `freespeak-server`, under `freespeak-core`.

### Host bots

- **Bots that run inside the host**: nothing to install, keep running or
  invite. A host bot is a member with the bot label, a role and scopes, and
  can do only what those allow; everything it does is in the bot audit log
  with the rule or script that did it.
- **Recipes**: Welcome, Auto role, Role buttons, Commands, Dice and picks,
  Announcements, Word filter, Levels, Polls and Giveaway, each a short form.
- **Rules**: when / if / do, saved as readable text, each with a summary in
  plain words and a way to try it on a pretend event.
- **Lua 5.4 scripts** in a sandbox with no file, system or network access,
  and limits on time, memory, actions per minute and saved data. A bot that
  keeps failing or goes over a limit is paused, and the host is told why.
- The screens for making them come with the new interface; for now they are
  made through the host's programming interface.

### Fixed

- **A refused join says why.** Joining with an invite that had no uses left showed
  "protocol error: expected JoinAccept". The host now answers with the reason, and the app
  shows it, also against a host that has not updated.
- **The window opens on the screen at 125% display scaling and above.** On a 1080p display
  set to 125% or more, FreeSpeak's first window was larger than the screen and its message
  box and voice controls opened below the bottom edge. A new window is now fitted to its
  screen.
- **The safety numbers box is smaller and can be hidden.** It opens by itself on a first
  join; it now takes three short lines and has a Hide button. The safety number chip opens
  it again.
- **River: a seat turned up stays on the pier.** A person set louder or quieter rode off the
  top of the pier, cut in half, with their name over the next person's. Seats on the pier now
  ride a shorter way and have room for it.
- **Notebook: the node's name fits inside its circle.** In a small circle the doodles at either
  side were drawn over the name and the clock; both are now written to fit between them.
- **Terrarium: the lid's label keeps inside its plate.** A small jar's lid shows the safety
  number alone instead of two lines running over its rim.
- **One "Jump to latest" button.** The chat showed two at once, one over the messages and a
  bar under them.
- **The side panel scrolls its nodes in a short window.** With several nodes, "Add a node"
  was pushed past the bottom edge of FreeSpeak's first window.
- **No error when a message is redrawn under the pointer.** Moving the pointer off a message
  that had just been redrawn raised an internal error.
- **Tabletop: every node fits the desk.** The decks shrink to fit the column before it
  scrolls, and the talking bars no longer cover the end of a name.
- **Messages sent after restarting FreeSpeak were lost.** The host, and every
  other member, dropped them as replays until the member had sent as many as
  in their previous session, or someone joined or left. Group messages are
  already protected against replay by the encrypted connection and by MLS;
  the extra check, which counted from the wrong place, is gone. Only the
  host needs this fix for messages to reach it; each member's own app needs
  it for messages from others who restarted.
- **Security: a new member could change a removed member's messages.** MLS
  gives a removed member's place in the group to the next person who joins.
  The host remembered who wrote each message by that place, so the newcomer
  could edit or delete the removed member's recent messages, and take over
  their unfinished file transfers. Authorship is now recorded by device
  fingerprint, and everything the host kept for a removed member's place is
  cleared when they are removed. Host-side fix.

### Faster voice

Voice now reaches the listener in about 25–40 ms on a good connection,
down from about 100 ms (and from about 160 ms over the TCP fallback),
measured with the new voice latency benchmark: send stamp to playout, over
a real host, release build, two runs. Nothing changes on the wire.

| Profile (speech with pauses) | Before | After (two runs) |
| --- | --- | --- |
| Clean UDP | 99 ms | 26–35 ms |
| Clean TCP | 159 ms | 25–39 ms |
| UDP with 10 ms jitter | 106 ms | 33–55 ms |
| UDP with 40 ms jitter | 115 ms | 47–76 ms |

A jittery network still needs some buffer: packets that arrive up to 40 ms
apart cannot be played much sooner than that without gaps. No frame was lost
in any profile without packet loss; with loss, every lost frame was
concealed.

Frames that were silently dropped on clean and slightly jittery paths (8–29
in ten seconds) are now all played.

- **The playout buffer follows the network.** It starts at one 20 ms frame
  and grows with the measured jitter, instead of never going under 80 ms.
- **It adapts both ways during a call.** A frame that arrives after its slot
  is played, and the delay moves up one frame. Delay is given back in the
  pauses between sentences, so no word is cut. Before, the delay was fixed
  when a call started and could only grow.
- **Frames are played from the middle of their slot.** Starting exactly on a
  frame boundary let a millisecond of timing wobble push a frame into the
  next slot, where it was played late or dropped.
- **Millisecond timers while in voice (Windows).** By default Windows wakes
  timers on a 15.6 ms grid, so the 20 ms voice tick fired late and in bursts
  on both ends.
- **The microphone queue no longer grows over a long call.** A sound card
  whose clock runs slightly fast built up a backlog that delayed everything
  sent; the excess is now dropped during silence.
- **Settings → Voice → Voice delay**: Lowest, Balanced (default) or
  Smoothest (the old 80 ms floor). The voice bar shows the current delay.
- **New process:** `tests/voice_latency.rs`, a benchmark across clean,
  jittery, lossy and TCP paths, with an opt-in trace of every playout
  decision. See CONTRIBUTING.md.

## 0.3.0

The first release since 0.2.0, covering about 110 changes. It focuses on
being easier to start with, look after and get help in.

### New

- **Guided first run.** Five short steps: language, your name, a look and
  interface size, your microphone (with a built-in test that tells you
  whether it heard you), then Host, Join or Look around. Every step has
  Back, and **Skip setup** keeps the defaults. Moving from another
  computer? The Welcome step can restore a backup.
- **Built-in guide.** Press **F1**, or the **?** at the bottom of the rail,
  for 18 pages of help with search, written for people new to FreeSpeak.
  The same pages are in [docs/wiki](docs/wiki/README.md).
- **Settings → Graphics.** It shows what is drawing the window (graphics
  card or software, the device and its OpenGL version). You can choose
  Automatic, Graphics card or Software, set vertical sync and a frame-rate
  limit, and turn hardware video decoding on or off. The screen-share
  encoder and bitrate moved here from Voice.
- **Hardware video decoding.** Shared screens you watch are decoded on the
  graphics card (Direct3D 11 / DXVA through Media Foundation) on Windows.
  If the card cannot decode, or fails mid-stream, the processor takes over
  by itself.
- **Edit, delete and reply.** Hover a message for Reply, Copy, Edit and
  Delete. Delete asks for a second click. Edited messages say so, and the
  Up arrow in an empty box edits your last message. These use the existing
  encrypted edit, delete and reply messages, so nothing new goes on the
  wire. Edits and deletes of plain messages need a 0.3.0 host to reach
  everyone. Older apps keep showing the original text.
- **Message formatting.** `**bold**`, `*italics*`, `~~strike~~`, `` `code` ``
  and `||spoilers||` (click to show). It can be turned off in Settings →
  Chat. A marker without a partner is shown as typed, so `2 * 3` and
  `snake_case` are never mangled.
- **Sounds.** Short chimes made by the app for mentions and direct messages,
  messages in other rooms (off by default), and people joining or leaving
  your voice room. Each has its own switch, and there is one volume and a row
  of buttons to hear each sound.
- **Identity backup and restore.** Settings → General → Backup saves your
  device keys, settings, friends and spaces to an `.fsbackup` file. The
  file is encrypted with AES-256-GCM, using a key derived from your
  passphrase with PBKDF2-SHA256 (600,000 rounds). Restoring keeps your old
  data in a `…before-restore` folder beside it.
- **Delete messages permission.** Deleting other people's messages is now
  its own permission in Settings → Host → Roles, instead of coming with
  Kick. Moderators have it by default, and roles saved by 0.2 that could
  kick keep it. The Advanced role view also gains the Invite switch.
- **Moderation from the room list.** Click a person's name to give them a
  role, mute them for everyone, move them to another voice room, remove
  them or ban them. Only what your role allows is shown, removing and
  banning take a second click, and the host checks every step again.
  Settings → Host → **Banned and muted** lifts a ban or a mute.
- **Give roles** is its own permission, apart from **Edit roles**, so
  someone can hand out roles without being able to change what roles may
  do. Roles saved before that could edit roles keep both.
- **More settings:** show the message text in notifications (off by
  default); how many days of chat history this device keeps; how many chat
  lines stay in memory; and, for hosts, allow screen sharing and its
  highest bitrate.
- **Interface size**, from 80% to 150%, in setup and Settings → Appearance,
  and with Ctrl + / Ctrl − / Ctrl 0 anywhere. It is remembered.
- **Microphone test** in Settings → Voice as well as in setup.

### Fixed

- Turning echo cancellation off now survives a restart. It was never
  written to the settings file.
- The window keybinds for mute and deafen (M and D by default) did nothing,
  and push-to-talk ignored its setting and always used Space. All three
  now follow Settings → General → Keybinds, and the box warns about a key
  FreeSpeak does not know.
- "Notify on a new message" did nothing. It now shows a desktop
  notification while FreeSpeak is in the background. The notification says
  who wrote and in which room, never the text.
- The chat font-size slider did nothing. It now sets the size of message
  text.
- Several switches were saved but never used. They now work, or are gone:
  - Host **chat retention** now removes old messages; new log entries
    carry their date.
  - **Log connections** writes a connection log.
  - **Write a diagnostic log file** writes `logs/freespeak.log`.
  - The user and host **log level** pickers had nothing to choose between
    and were removed.
- Screen sharing could be switched off for a space only by editing its
  settings file. It now has a switch in Settings → Host.

### Since 0.2.0, already merged

- **Reach a space from anywhere:** router port mapping (UPnP and NAT-PMP),
  relays, direct IPv6, routes in invites tried side by side, a place
  kept while the host answers, and a broken join tried again.
- **Encryption everywhere:** the device-to-host link is encrypted. Voice
  and screen-share keys are held only by the people in that room. The
  host's greeting is signed and the invite is sealed in the join request.
- **Screen sharing:** H.264 through Media Foundation, the computer's sound,
  sharing a single window, the mouse pointer, a share panel beside the room.
- **A design system:** every screen redone, 13 skins with Dark Forest as the
  default, a font picker with Inter, Atkinson Hyperlegible, OpenDyslexic
  and JetBrains Mono, and sharp text snapped to the pixel grid.
- **FreeSpeak's own emoji and stickers**, reactions, a GIF grid and opt-in
  GIPHY search.
- **Languages:** the whole app can be translated, with plural forms. Spanish
  is included.
- **Bots:** a token for the bot API, and scopes for voice, rooms and
  moderation enforced by the host.
- **Four security passes** with their findings fixed, and every open
  dependency advisory resolved through patched forks. See
  [AUDIT.md](AUDIT.md) and [docs/security-review.md](docs/security-review.md).

### Not yet

- Watching a shared screen still needs Windows.

## 0.2.0

See the [v0.2.0 release](https://github.com/AhmiDarrow/FreeSpeak/releases/tag/v0.2.0).
