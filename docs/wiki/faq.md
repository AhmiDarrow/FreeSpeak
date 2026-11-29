# Frequently asked questions

## Do I need an account?

No. FreeSpeak makes your keys on your own device. There is no sign-up, no email and no phone number.

## Is FreeSpeak free?

Yes. It is free and open-source software, under the AGPL-3.0-or-later licence.

## Who runs the servers?

Nobody, in the usual sense. Each hub runs on its host's own computer. FreeSpeak, the project, runs no service at all.

## Can the host read my messages?

If the hub runs in the FreeSpeak app on the host's computer, yes: the host's own member reads every node, including private ones, and every member is shown "The host reads this room". It still cannot forge or change anyone's messages. A hub run with `freespeak-server` reads none of them: messages and files are encrypted end to end to the people who may read each node. Either way the host sees who talks when, and can drop messages. Only use hubs hosted by people you trust.

The host cannot listen to a voice node unless they are in it, and cannot see screen shares.

## Can other members see my IP address?

No. Everything goes through the host, so members do not learn one another's addresses. The host, and a relay if the hub uses one, do see your address.

## What happens when the host turns off their computer?

The hub goes offline and the call goes silent. FreeSpeak shows that it is reconnecting and retries in the background. When the same hub is reachable again, members reconnect with their existing device identities and can rejoin the call. Audio spoken during the outage is lost.

FreeSpeak waits for the hub to confirm your previous voice room before sending audio again. If the room is unavailable, choose an available voice room to resume. Mute and deafen stay in effect across the reconnect.

## Can I host and join from the same computer?

Yes. Hubs you host and hubs you joined both appear on Home.

## How many people can be in a hub?

The host decides with **Max members**. By default there is no limit. In practice, it depends on the host's internet connection, because everything passes through it.

## What is a safety number?

A long code that both sides can compare to make sure nobody is listening in the middle. See [Privacy and security](privacy-and-security.md).

## Why does FreeSpeak give me a funny name?

So you can start without typing anything. The name, like "Sleepy Walrus", is made on your device. Press **Reroll** for another, or type your own in Settings → General.

## How do I change my picture?

Open Settings → General and press **Choose image…**. FreeSpeak crops it to a circle and removes hidden information (like where the photo was taken) before anyone else sees it.

## Can I use FreeSpeak on my phone?

There is an Android app. There is no iPhone app.

## Can I use the same identity on two computers?

Not at the same time. You can move your identity to a new computer with a backup. See [Backup and moving computers](backup.md).

## Does FreeSpeak update by itself?

No. You check and install updates in Settings → About. See [Updates](updates.md).

## Can I share my screen on Linux or macOS?

On Linux, yes: on X11 and on Wayland, with sound. It needs GStreamer with an H.264 encoder (see [Screen sharing](screen-sharing.md)). macOS cannot share yet.

## Does FreeSpeak keep running when I close it?

By default, yes. It stays in the tray so you stay in your call and your hosted hubs stay open. Use **Quit FreeSpeak** in the tray menu to close it fully. See [Notifications and the tray](notifications.md).

## Where are my files and settings stored?

In your data folder:

- **Windows**: `%LOCALAPPDATA%\FreeSpeak`
- **macOS**: `~/Library/Application Support/FreeSpeak`
- **Linux**: `$XDG_DATA_HOME/freespeak`, which is `~/.local/share/freespeak` unless you changed it

Settings → General shows the exact folder under **Data directory**. The command-line tools (`freespeak host`, `join`, `chat`, `voice` and `bot`) use a `freespeak-data` folder in the current folder instead, unless you give `--data`.

## Can I use FreeSpeak in my language?

English and ten other languages come with FreeSpeak: Spanish, Simplified Chinese, Hindi, Arabic, French, Brazilian Portuguese, Russian, Japanese, German and Bengali. Anyone can add a language as a plain text file. See [Appearance](appearance.md).

## Is FreeSpeak safe for secrets?

Not yet. FreeSpeak has had an internal security review but no independent audit. Do not rely on it for real secrets or against powerful attackers.
