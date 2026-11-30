# Bots

A **bot** is a small program that joins a hub like a person does. A bot can welcome new people, run polls, roll dice, play music, or help moderate.

Bots in FreeSpeak are members of the hub like people, on the same encrypted connection. There is no central bot server.

## Using a bot

- A bot shows a **bot** label next to its name. The label comes from the bot's own key, so a bot cannot pretend to be a person, and a person cannot pretend to be a bot.
- Type `/` in the message box to see the commands bots in this hub offer. Bots may also answer commands that start with `!` or `?`, like `!roll 2d6`.
- Bots can send **cards** with buttons, menus and forms. Click them like any other button.
- Files from bots are marked **from a bot**. Programs from bots are blocked.
- A bot can never mention everyone at once.

## Adding a bot to your hub (hosts)

You need a bot program. FreeSpeak includes example bots and libraries for Rust, Python and JavaScript in its repository. Whoever runs the bot needs a **bot invite** from you.

1. Open your hub.
2. Open Settings → Host and find **Bots**.
3. Under **Scopes for the next invite**, tick only what this bot should be allowed to do (see below).
4. Press **Add bot**.
5. Copy the invite with **Copy invite** and give it to the bot program. It works once.

> Every scope starts off. Tick only what you need.

### Scopes

A **scope** is one thing a bot is allowed to do:

- **chat**: send messages, cards and commands, and react.
- **voice**: join and speak in voice nodes.
- **files**: send files. Programs are still blocked.
- **moderate**: kick, mute, or delete other people's messages. The bot's role still applies.
- **nodes**: create or edit nodes. The bot's role still applies.

## Managing bots

### Build a branching tour or story

A **card trail** lets members explore a hub guide, game or story by pressing buttons in chat. Each choice posts the next card in the same node. Two people can choose different buttons on the opening card and follow both branches.

To try it, copy `docs/examples/lantern-ferry.bot` from the FreeSpeak repository into your host console's working folder and run `/bot-add lantern-ferry.bot`. Open the text node to the bot using the node setup described below, then type `!ferry`. Take the lantern route to find a return trip, or steer into the reeds for an ending.

To make your own, change `set.command` and edit these two lists in the bot file. Separate entries with a literal `\n`.

- In `set.pages`, write each card as `key | title | text`. The first card opens the trail. Give each card a unique key such as `pier` or `night-market`.
- In `set.paths`, write each button as `from key | button label | destination key`. Buttons appear in the order you list them. Link back to an earlier card for a loop, or leave a card without outgoing buttons for an ending.

### Make a prompt deck for your hub

Hosts can write a deck of up to 64 distinct cards for an art challenge, game night, or conversation starter. With the default settings, members type `!draw` to draw from the node's shared deck. Typing `!draw me` draws from their own deck, which follows them across nodes. Both commands reply in the node where the member asked. Each deck deals its cards in random order and starts a fresh round when empty.

For example, save this as `sketch.bot` and run `/bot-add sketch.bot` in the host console.

```ini
name=Sketchbook
recipe=prompt_deck
set.command=sketch
set.cards=Draw a street from memory.\nTurn a kitchen utensil into a character.\nSketch the view from an imaginary window.
```

Open the text node to the bot so it can hear `!sketch`. On a headless host, stop the server, add a `room_bot=<node id>,<bot id>` line to `host-settings.txt` in the host data folder, then restart. The console prints the bot ID when you add it. Members can then use `!sketch` together or `!sketch me` for a personal draw.

In the settings file, separate cards with a literal `\n`. Set `set.deal=node` for shared rounds only or `set.deal=member` to give every member their own round. Changing the card list starts a new round on the next draw.

### Manage invited bots

Under **Bots in this hub** in Settings → Host:

- Each bot is listed, with its scopes. Tick or untick a scope to change what that bot may do.
- Press **Stop** next to a bot to stop it at once.
- **Recent bot actions (this device)** lists what bots were allowed or refused, kept only on your computer.

## Bots and direct messages

A bot can only send you a direct message after you have allowed that bot on your own device. Until then, your device refuses it.

## What a bot can see

A bot is a member like anyone else, but it reads only the nodes the host opened to it (members see "Bot X reads this room"), and only from then on. Host bot rules that need a message's text (word filter, `!commands`, text conditions) work only in those nodes. Only add bots you trust, and only to hubs where that is fine.

## For bot makers

The technical guide is in the FreeSpeak repository: `docs/bot-api.md`. It covers the Rust library, the local JSON connection for Python and JavaScript, commands, cards and callbacks.

To run a bot from the command line:

```
freespeak bot --data my-bot-folder --invite 'freespeak-bot-invite:...' --name Dice
```

After the first run, start it again without the invite:

```
freespeak bot --data my-bot-folder
```
