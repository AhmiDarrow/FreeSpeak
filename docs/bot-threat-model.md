# Bot threat model

Bots join FreeSpeak hubs as MLS members. Reading text also requires the key
for the individual text node. The host controls which external bots can
receive those keys.

## What we assume

- The person hosting the hub chooses which bots to invite and which
  capabilities to grant. A bot is like a person you let into the node:
  only invite ones you trust with the conversation.
- Device keys stay on the machine that runs the bot. Anyone with that
  data directory can act as the bot.
- Other members' clients are honest about display: they show the signed
  bot label and the real destination of a link. A malicious *client*
  could lie to its own user; it cannot change what everyone else sees.

## What a bot can do if you let it join

The host explicitly opens individual nodes to a bot. Its role and guest
permissions still apply. The chat scope controls sending messages and
reactions. Node access controls reading. Hosts can close a node to the
bot or remove the bot with the kill switch.

## Deny by default

A newly issued bot invite grants no capabilities. The host must tick
each one they want to allow:

- **Chat** — send messages, cards, reactions, and commands
- **Voice** — join and speak
- **Files** — attach files (executables are still blocked)
- **Moderate** — kick, mute, or delete other people's messages (also
  needs the matching role permission)
- **Nodes** — create or edit nodes (also needs the matching role)
- **DMs** — message a person who has also opted in on their device

The host can mute, kick, or use the kill switch (mute + ban) at any
time. Every notable bot action is written to a local audit log on the
host device. That log never leaves the device.

## Attacks we defend against

| Attack | Response |
| --- | --- |
| Joining as a bot with a regular invite, or as a person with a bot invite | Rejected: the bot flag is signed into the MLS credential and must match the invite |
| A bot changing its name to look like a person and dropping the bot tag | The tag comes from the signed credential, not the display name. Clients always show it |
| `@everyone` / `@here` from a bot | Always denied. There is no permission that turns this on |
| Flooding the hub | The host rate-limits the bot and drops excess frames. The host can mute or kill it instantly |
| Sending a `.exe` (or similar) attachment | Blocked when the sender is a bot |
| Link that looks like a known site (punycode or mixed-script lookalike) | The UI shows the real domain and a warning, for bots and for people this device does not already know |
| A bot DMing someone who did not ask for it | Blocked unless the host granted DMs *and* that person opted in |
| Oversized cards, too many buttons, junk payloads | Rejected by size caps on encode and decode |
| A bot granting itself more scopes | Scopes are host-authored in RoleState. The host ignores RoleState from anyone else |

## What we cut or restricted, and why

- **Mass mentions** — not a grantable permission. Too easy to abuse.
- **Private replies** need a separate encrypted DM. A display hint in a
  shared node leaves the message readable to people and bots with that node's key.
- **Read-only bots** can receive keys for nodes opened to them while their
  chat scope is off.
- **Bot DMs** — off unless the host and the recipient both agree.
- **Executable attachments from bots** — blocked, not just warned.
- **Raw voice over the localhost JSON API** — still not exposed on the
  unauthenticated socket. Voice stays in the Rust SDK on the same
  machine.
- **Default scopes** — nothing is on until the host ticks it. Existing
  bots need the host to approve chat (or whatever they need) again.

## What we cannot stop

- A bot can keep a copy of messages it received while it had node access.
- A compromised bot data directory is the bot.
- A modified client on *your* machine can hide warnings from you.

If a bot misbehaves, use the kill switch, then read the audit log.
