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
