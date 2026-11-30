# Getting started

FreeSpeak is a program for text chat and voice calls with people you know. There is no account to make and no company in the middle. One person runs a **hub** on their own computer, and everyone else joins it with an invite.

This page walks you through the first time you open FreeSpeak.

## Words you will see

- **Hub**: a place for a group of people, with text nodes and voice nodes. Like a small private server.
- **Host**: the person whose computer runs a hub. Their computer passes the encrypted messages and voice along.
- **Invite**: a piece of text that starts with `freespeak-invite:`. The host gives it to you so you can join their hub.
- **Friend**: one other person you talk to privately, one-to-one, outside any hub.
- **End-to-end encrypted**: locked on your device and only unlocked on the devices of the people it is for, so not even the host can read it. In FreeSpeak, messages, files, voice and screen shares are. A hub run from the FreeSpeak app reads its nodes as a member and says so; a hub run with `freespeak-server` cannot read them.

## Install FreeSpeak

- **Windows**: run `FreeSpeakSetup.exe` and open FreeSpeak from the Start Menu.
- **Linux**: use the AppImage or the `.deb` package.
- **macOS**: open the `.dmg`. It is not notarized yet, so macOS may warn you the first time.
- **Android**: install the APK.

## First-run setup

The first time FreeSpeak opens, it guides you through five short steps. A row of small bars at the top shows which step you are on. You can go **Back** at any time, and you can change everything later in Settings.

### Step 1: Welcome

1. Pick your **Language**. FreeSpeak starts in your computer's language if it has it.
2. Press **Get started** to go through the setup.

If you would rather skip it, press **Skip setup**. You keep the generated name and the default look and devices.

> Moving to a new computer? The Welcome step also offers **Restore a backup**. See [Backup and moving computers](backup.md).

### Step 2: Your name

This is how other people see you. FreeSpeak makes up a name on your device, like "Sleepy Walrus". It is not taken from your computer's name.

1. Press **Reroll** to get a different made-up name, or
2. Type your own name in **Or type your own**.
3. Press **Continue**.

Your picture is drawn from your key. You can pick a photo later in Settings → General.

### Step 3: Make it yours

1. Click a **Skin** tile to change the colours. The change shows at once.
2. Pick an **Interface size** from 80% to 150% if text is too small or too large.
3. Press **Continue**.

### Step 4: Your microphone

1. Choose your **Microphone** and **Speaker**.
2. Press **Test microphone**. Say something for three seconds, then listen. FreeSpeak plays it back and tells you whether it heard you.
3. Choose how you want to **Talk by** (see the list below).
4. Press **Continue**.

The three ways to talk:

- **Voice activation**: your microphone sends while you speak and stays quiet otherwise. Best for most people.
- **Push to talk**: hold a key to talk. Hub works while FreeSpeak has focus.
- **Open mic**: your microphone always sends while you are in a voice node. Use headphones.

### Step 5: You are ready

Pick what to do first:

- **Host a hub**: run a hub on this computer and invite people. See [Hosting a hub](hosting.md).
- **Join with an invite**: paste an invite someone sent you. See [Joining a hub](joining.md).
- **Look around first**: go to Home. You can host, join or add a friend from there at any time.

Press **Open the guide (F1)** to open this help.

## Home

Home is where you land after setup. It shows three lists:

- **Friends**: people you talk to one-to-one.
- **Hubs you host**: hubs that run on this computer.
- **Hubs you've joined**: hubs someone else invited you to.

At the top are the buttons **Host a hub**, **Join with invite** and **Add friend**.

## Finding your way around

- The narrow strip on the far left is the **rail**. It has Home at the top, then one tile for each hub and friend. Click a tile to open it.
- The **Settings** button at the bottom of the rail opens Settings. Press **Done** to close it.
- The **?** button at the bottom of the rail opens this guide. You can also press **F1** anywhere.
- The guide has a search box. Type a word to find the page you need.

## Next steps

- [Hosting a hub](hosting.md)
- [Joining a hub](joining.md)
- [Voice](voice.md)
- [Keyboard shortcuts](keyboard-shortcuts.md)

## Keeping hubs and friends handy

Right-click a hub or friend in the navigation rail and choose **Add to favorites**. Favorites appear first in their group and at the top of the quick switcher. FreeSpeak saves them on this device.

## Customize your personal Home feed

Open **Customize Home → Feed sections**. Show or hide **Online now**, **Friends**, **Hubs you host**, **Hubs you've joined**, **Favorites**, and **Unread conversations**. Drag sections in the editor or use their up and down arrows to change the order.

The feed uses the presence and unread information already available on this device. **Restore default feed** brings back the initial sections and order. You can change your Home background and music from the same panel.

Choose **Home views → Save current view** to keep a named copy of the current section order and visibility. For example, put **Unread conversations** and **Favorites** first in a view for catching up, and save another view for browsing hubs. Switch between them from **Home views**. Under **Manage Home views**, you can rename a view, update it from the current feed, or remove it. FreeSpeak saves up to 12 views on this device.

### Group friends and hubs into collections

Choose **Customize Home → New collection** and give it a name. Open a friend's or hub's menu, choose **Collections**, and check every group where you want it to appear. Uncheck a group to remove that entry. The options beside each collection let you rename, reorder, or remove it. Removing a collection keeps the friends and hubs in your roster.

Your collections are saved on this device. Use **Feed sections** to move or hide the **Collections** section, and use **Home views** to save layouts with or without it.
