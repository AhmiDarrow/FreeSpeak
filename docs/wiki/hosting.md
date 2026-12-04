# Hosting a hub

When you host a hub, it runs on your own computer. Your computer passes the encrypted chat and voice between the people in it. There is no company server.

## Before you start

- Your computer must be on, with FreeSpeak running, while people use the hub. FreeSpeak can keep running in the tray when you close the window (see [Notifications and the tray](notifications.md)).
- FreeSpeak uses **port 7420**, for both TCP and UDP. A port is a numbered "door" on your computer that network traffic comes through.
- The Windows installer opens port 7420 in the Windows firewall for private networks. On a public network, Windows may ask you the first time the hub opens.
- For friends over the internet, FreeSpeak also runs a relay on **port 7430** (TCP). The installer lets FreeSpeak, and only FreeSpeak, take connections on that port on private networks. If you pick another relay port in Host settings, add a firewall rule for it, or Windows asks the first time someone connects.

## Create a hub

1. On Home, press **Host a hub**.
2. Leave **Listen address** as `0.0.0.0:7420` unless you know you need something else. This accepts people from your own network and, if your router allows it, from the internet.
3. Press **Create hub**.

FreeSpeak starts your hub and opens it. Your hub now appears under **Hubs you host** on Home.

## Choose where Home opens

For a game night, you might put the event schedule first. For a public workshop, you might start with a welcome page and put the project guides after it. Open the hub’s Home, select a page, and choose **Edit Home → Move page → Make hub’s starting page**. Use **Move earlier** and **Move later** to arrange the other tabs. Members see the first page they have permission to view.

Members can select another tab and choose **Start here on this device**. This applies each time they open this hub’s Home on that device. On their chosen tab, **Use hub’s starting page** restores the shared default. Reopening a hub can still resume a text node.

## Invite people

1. Open your hub.
2. Open the **Hub menu** (☰ above the chat) and choose **Invite**.
3. Press **Copy invite**.
4. Send the invite to the person in a way you already trust, like a message app you already use, or in person.

> Share an invite only with people you trust. Anyone who has it can join while it is valid. An invite never contains your conversation keys.

By default an invite works for 7 days and can be used 8 times. You can change these under Settings → Host.

## Check that it is really you

When someone joins, they see your **host fingerprint** and a **group safety number**. These are long codes that prove they reached your hub and not someone pretending to be you.

1. In your hub, press the **Safety number** chip in the bar above the chat.
2. Read the host fingerprint and safety number to the other person over a phone call, in person, or another channel you trust.
3. If they match on both sides, you are connected safely.

## Can people outside your home reach you?

Open Settings → Host and look at **Reaching this hub**. It tells you, in plain words, whether people can join from anywhere.

FreeSpeak tries these routes for you:

- **Your router**: FreeSpeak asks your router to open port 7420 (using UPnP or NAT-PMP, which most home routers support). Nothing to set up.
- **IPv6**: if your internet connection has IPv6, people with IPv6 can often join directly.
- **Your own network**: people in the same house or office can always join.
- **A relay**: a small helper program for when nothing else works. See below.

### If it says the router did not open the port

You can either:

- Add a relay (below), or
- Forward TCP and UDP port 7420 to your computer in your router's settings, then put your public address in Settings → Host → Advanced → **Advertise address (optional)**.

### If it says your provider shares your address

Some internet providers, and most mobile networks, share one address between many customers. Nobody outside can reach you directly. Use a relay.

## Using a relay

A **relay** is a small program that passes encrypted traffic between you and your members when they cannot reach you directly. It cannot read anything and cannot pretend to be your hub.

1. Someone you trust runs a relay on a computer the internet can reach, with `freespeak relay --allow <your hub's fingerprint>` (the host fingerprint `freespeak host` prints). A relay carries only the hubs it lists, unless it is run with `--open`.
2. In Settings → Host, type its address in **Relay (optional)**, for example `relay.example.org:7430`.
3. The change applies the next time the hub starts.

A relay can see when people connect and how much data passes, but not what is said. See [Privacy and security](privacy-and-security.md).

## Hosting on a server with no screen

For a machine that only hosts (a game studio's server, a home server, a
rented VPS), use **`freespeak-server`**. It is the same host as the app,
without a window and without a sound card: nothing to install but the
program itself.

```
freespeak-server --data /var/lib/freespeak --bind 0.0.0.0:7420
```

It takes the same options as `freespeak host` (`--advertise`, `--relay`,
`--no-router`, `--node`, `--invite-out`). When it starts it writes an invite
to `invite.txt` in its data folder (or the `--invite-out` file), and prints it
only when its output is a terminal or with `--print-invite`, so an invite does
not end up in a service log.
Type commands into it while it runs: `/invite`, `/members`, `/remove <id>`,
and for host bots `/bots`, `/recipes`, `/bot-add <file>`, `/bot-on`,
`/bot-off` and `/bot-remove` (`/help` lists them). Run as a service with no
input, it keeps serving; stop it with the service manager.
`freespeak-server relay` runs a relay (`--allow` the hosts it carries, or `--open` for any). `freespeak-server loadtest` measures what
a host can carry: it signs in simulated members (200 by default, `--members`),
has some of them talk (`--senders`, `--rate`), and prints how long joining and
signing in took, how many messages arrived and how quickly.

The host's own user cannot join voice from `freespeak-server` (there is no
sound card); members' voice passes through it as usual.

## Managing your hub

On Home, each hosted hub has a **···** menu with:

- **Rename**: change the name shown on this device.
- **Host settings**: open Settings → Host for this hub.
- **Stop hosting**: remove the hub from this device.

Press **Open** to go into the hub.

For nodes, roles and permissions, see [Nodes and roles](rooms-and-roles.md). For bots, see [Bots](bots.md).

## Host settings worth knowing

These are in Settings → Host. Switch between **Simple** and **Advanced** at the top to see more.

- **Host type**: what the hub is for: `chat`, `speak` (voice), `combined` (both, the default) or `game` (adds a file area for mods, maps and configs).
- **Largest attachment**: the biggest file people may send. 100 MiB by default. 0 means no limit.
- **Files kept for people who were away**: how much of the files in nodes that show older messages the hub keeps, encrypted. 2 GiB by default; past it the oldest go. 0 means no limit. See [Node history](rooms-and-roles.md).
- **Members can create nodes** and **Members can rename and delete nodes**: off by default.
- **Members can issue invites**: off by default.
- **Max members (0 = unlimited)**.
- **Send the whole member list up to** (2000 members): in a bigger hub, a device that signs in is told about members as it meets them, and the member list fills in as people scroll, instead of every device getting every member each time it connects. The safety number then covers only the members a device knows.
- **New members per minute** (60 by default) and **New members per minute through one invite** (20): how fast people can join. A leaked invite cannot fill your hub in moments; past the limit, joiners are told to try again in a minute. 0 means no limit.
- **Most people connected at once**: members online and people joining, together. 20 000 by default. Each connection costs the host a little memory and upload, not a thread, so a host on an ordinary server can hold thousands. Past the limit, new connections are turned away until someone leaves.
- **Chat retention (days, 0 = keep all)**: older messages are removed from the host's store each time the hub opens. The host keeps them encrypted; when a hub first starts on end-to-end encryption, the history it kept from before is erased for good after the host agrees (`freespeak-server` needs `--erase-old-history`). Messages saved before FreeSpeak 0.3.0 have no date and are kept. Each member's device keeps its own history (Settings → Chat → History).
- **Allow screen sharing** and **Highest share bitrate**: whether members may share screens in this hub, and the most data one share may use. Shares are relayed by the host, so this counts against your upload.
- **Log connections**: writes `connections.log` in the hub's folder, with when each member connects and leaves, their name and fingerprint. No addresses and no messages. Off by default.
- **Allow members to use online GIF search**: off by default.
- **Bots may use the web**: host bots may fetch web pages and check servers, each only on the sites its web list names. On by default; changing a bot's list needs Write bot scripts.
- **Bots may reach this computer and its network**: off by default, so nobody can use a bot to look around your home network. Turn it on only to watch a server on this computer or your own network.
