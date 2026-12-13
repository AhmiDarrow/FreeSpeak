# FreeSpeak bot API

Bots are first-class members of a hub. They join the MLS group like a
person, so everything a bot sends or receives is end-to-end encrypted
with everyone else. The host is a ciphertext relay: it never gets a
plaintext side channel, and there is no central bot server.

This page is the short path from "I have an invite" to a working bot,
then the pieces you may want later. Threats, enforcement, and features
that were cut for safety are in [bot-threat-model.md](bot-threat-model.md).

## A working bot in a few lines

The host issues a bot invite (Host settings → Bots, or the CLI). Only
scopes the host explicitly ticks are granted; nothing is on by default.

Rust, after `cargo add freespeak-bot`:

```rust
use freespeak_bot::{Bot, WelcomeHandler};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut bot = Bot::join(data_dir, invite, Some("Dice".into()))?;
    bot.run(&mut WelcomeHandler::new());
    Ok(())
}
```

`WelcomeHandler` replies to `!help`, `!echo`, and `!roll`. Reconnect later
without the invite:

```rust
let bot = Bot::open(data_dir)?;
```

The same thing from the CLI:

```
freespeak bot --data ~/.freespeak/my-bot --invite 'freespeak-bot-invite:...' --name Dice
# later:
freespeak bot --data ~/.freespeak/my-bot
```

A complete example is `crates/freespeak-bot/examples/welcome.rs`. Polls,
moderation, and a voice playback sketch live next to it. Python and
JavaScript clients for the local API are in `python/` and `javascript/`.

## Local JSON API (optional)

`freespeak bot --listen 127.0.0.1:7421` binds **localhost only**. Remote
addresses are refused. The API speaks JSON, either as WebSocket text
frames after a standard HTTP upgrade, or as newline-delimited JSON over
a plain TCP socket. Every message is an object with an `op` field.

Protocol: `freespeak-bot-api/1`.

### The token

Reaching the port is not enough. Each time the bot starts listening it makes
a new random token and writes it to `bot-api-token` in the bot's data
directory, readable by your user only. A client must present it:

- **WebSocket:** send the header `Authorization: Bearer <token>` with the
  upgrade request. Without it the answer is `401`.
- **JSON lines:** the first line must be
  `{"op":"auth","token":"<token>"}`. The bot answers
  `{"op":"hello","ok":true,...}`. Any other first line, a wrong token, or no
  line within ten seconds gets `{"op":"hello","ok":false,"error":"token required"}`
  and the connection is closed.

Nothing a client sends before the token is acted on, and nothing the bot
heard before it is passed on. The token changes on every start, so a client
reads the file each time it connects.

### Events (server to client)

```json
{"ok":true,"op":"hello","protocol":"freespeak-bot-api/1"}
{"op":"message","room_id":1,"sender":"Joe","fingerprint":"...","text":"!roll 2d6"}
{"op":"command","name":"roll","prefix":"!","args":"2d6","room_id":1,"sender":"Joe"}
{"op":"callback","kind":2,"command":"","action_id":"vote-yes","room_id":1}
```

### Requests (client to server)

```json
{"op":"send","room_id":1,"text":"hello"}
{"op":"send_card","room_id":1,"title":"Poll","description":"Ship it?","text":""}
{"op":"register","commands":[{"name":"roll","description":"Roll dice"}]}
{"op":"join_room","room_id":2}
{"op":"start_voice"}
```

`room_id` is a whole number. `send` and `send_card` without one go to room 1;
a request whose `room_id` is not a room number (a string, a fraction, a
negative or too large number) is ignored rather than sent somewhere else.

Raw voice PCM is not accepted on this socket. Use the Rust SDK
(`ClientHandle::inject_pcm` / `try_recv_decoded` / `send_voice_pcm`) so
audio never crosses the localhost JSON port.

## Commands, cards, and callbacks

People can type a command with a `/`, `!`, or `?` prefix (`!roll 2d6`).
Registered commands also appear in the in-app command picker as you
type `/`. Options are typed (string, integer, boolean, user, node,
attachment, number).

A bot can send a **card** (title, fields, color, image, footer) and
rows of buttons, select menus, or forms. When someone uses a control,
the bot receives a **callback** with the `action_id` it chose. The same
channel carries message edits and deletes, reactions, and presence.

In Rust:

```rust
use freespeak_core::{Card, RegisteredCommand, RichMessage};

bot.register_commands(vec![
    RegisteredCommand::new("roll", "Roll dice"),
])?;
bot.send_card(room_id, "", Card::new().title("Rolled").description("You got a 6"))?;
```

The Python and JavaScript clients expose `send_text`, `send_card`, and
`register` over the local API.

## Permissions the host can see

Every scope starts off. The host ticks only what they want, at invite
time or later:

| Scope | What it allows |
| --- | --- |
| chat | Messages, cards, commands, reactions |
| voice | Join and speak in voice nodes |
| files | Attach files (executables from bots are blocked) |
| moderate | Kick, mute, or delete other people's messages (role bits still apply) |
| nodes | Create or edit nodes (role bits still apply) |

There is no scope for mass mentions (`@everyone` / `@here`): those are
always denied. The host can mute and remove a bot instantly (kill
switch). Every grant, denial, mute, and removal is written to a local
audit log on the host device.

## Labels, links, and files

A bot's **bot** label comes from its signed MLS credential. Clients do
not take the bot's word for it. Links from a bot (and from people this
device does not already know) show the real domain; punycode and
lookalike characters get a warning. Attachments from bots are flagged,
and executable names are blocked.

A direct message does not pass through a hub's host, so there is no host
scope for it. A bot can message a person directly only after that person
has allowed that bot on their own device; until then the person's device
refuses it.

## End-to-end design

The local API talks only to the bot process on the same machine. That
process is the MLS member. Other members decrypt bot messages the same
way they decrypt human messages. Inviting a bot still gives it the same
cryptographic read access as any member of that hub — see the threat
model for what that means, and what we do not claim.
