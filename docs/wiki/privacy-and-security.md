# Privacy and security

This page explains, in plain words, what FreeSpeak protects and what it does not.

> FreeSpeak has had an internal security review but no independent audit yet. Do not rely on it for real secrets or against powerful attackers.

## What FreeSpeak does not have

- No accounts. Your keys are made on your own device.
- No official service. Hubs run on their hosts' own computers.
- No telemetry. FreeSpeak does not report what you do.
- No kill switch. Nobody can turn your copy off.

## What is encrypted

**Everything is encrypted on the way.** The connection between your device and the host is encrypted, and your device checks that it is talking to the real host (the one whose key is in your invite) before it sends anything. Nobody on the network can read or change what passes.

**End-to-end encrypted** means locked on your device and only unlocked on the devices of the people it is for, so even the host only sees scrambled data. These are end-to-end encrypted:

- Voice
- Screen shares, picture and sound

Messages, files and pictures in a hub are encrypted end to end to the people who may read each node, and signed by their author, so nobody can forge or change them. In nodes that show older messages the host keeps them all, encrypted, and whoever is let into the node later can read what was there before: see [Node history](rooms-and-roles.md). A hub run from the FreeSpeak app reads every node as a member, and every member is shown "The host reads this room"; a hub run with `freespeak-server` reads none. Names and avatars are signed but not encrypted. The host still sees who writes when, in which node, and whom a message mentions, and can drop messages. When a hub was upgraded to this, its old chat history was erased from the host; copies on members' devices stay there. Choose hosts you trust.

A **friend** chat (one-to-one) runs on one of your two computers, so only the two of you can read it.

## Who can see what

- **Members of a hub** can read the nodes they are allowed to see, like in any group chat.
- **The host** owns the hub. Run from the FreeSpeak app, its computer reads every node, including private ones, and says so. Run with `freespeak-server`, it reads none (unless a node is opened to one of its bots, which members see).
- **The host and voice**: the host passes voice along but cannot hear it, unless the host joins that voice node.
- **The host and screen shares**: the host passes them along but cannot see or hear them.
- **Other members do not learn your IP address.** Everything goes through the host.
- **A relay** passes encrypted traffic along. It cannot read anything or pose as the host. It can see who connects, when, from which address, and how much data passes.
- **Someone watching the network** sees encrypted traffic to the host, and how much and when.

When someone leaves a voice node, the people still in it get new keys. Someone who left cannot listen to what is said next. Every voice key is signed by the person it belongs to, so the host, which passes keys along, cannot hand out a key in someone else's name.

## Check fingerprints and safety numbers

A **fingerprint** or **safety number** is a long code that proves who you are talking to. Comparing it is the only way to be sure nobody is in the middle.

- In a hub, press the **Safety number** chip above the chat to see the host fingerprint and group safety number.
- With a friend, open **···** on their card on Home and press **Safety number**.

Compare these in person, or over a channel you already trust, like a phone call. A nickname is only a label.

## Things that are off by default

Some features contact other services. They stay off until you turn them on.

### Online GIF search (GIPHY)

Searching GIPHY sends your search words and your IP address to GIPHY. To use it, all of these must be true:

1. You turn on **Enable online GIF search with GIPHY** in Settings → Chat → **Privacy**.
2. You choose **Route search through**: **Direct** (GIPHY sees your IP address) or **My proxy**.
3. The host of the hub allows it.

FreeSpeak uses its own GIPHY application key.

When you send a GIF from GIPHY, your device downloads it and sends it encrypted. The people you send it to never contact GIPHY.

### Link previews

A link preview means fetching the web page a link points to. That shows your IP address to that website. In Settings → Chat → **Link previews**:

- **Off (default)**: no previews.
- **I fetch, then send the preview**: your device fetches it and sends the preview. People who receive it never fetch anything.

### Attachment scanning

FreeSpeak can check files you receive with ClamAV, a free virus scanner you install yourself. Turn on **Scan inbound attachments with ClamAV** in Settings → Chat. It runs on your device after the file is decrypted. Nothing is uploaded.

Each file then shows **clean**, **flagged**, **not scanned** or **scan error**. You choose whether a flagged file is blocked or only warned about.

## Files that can run code

A file that can run as a program is marked **program**. Open it only if you trust who sent it. Programs sent by bots are blocked.

## Links from strangers

Links show the real web address. Addresses that only look like a famous one get a warning.

## Your device

- Your settings stay on your device. They are never uploaded.
- Your keys are stored in your data folder on this device. Protect your computer with a password, so others cannot get at them.
- Make a [backup](backup.md), and keep it safe.

## Bots

Bots are members of a hub like people. A bot reads only the nodes the host opened to it, from then on, and members see which. A host should only add bots they trust. See [Bots](bots.md).
