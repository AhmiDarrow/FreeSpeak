# Notifications, sounds and the tray

This page covers how FreeSpeak gets your attention, and how it keeps running in the background.

## Sounds

FreeSpeak can play short sounds when things happen. The sounds are made by the app itself. Nothing is downloaded.

To change them:

1. Open Settings → Chat.
2. Find **Sounds**.

You can choose:

- **Play sounds**: the master switch. Off silences every sound below.
- **Volume**: how loud the sounds are.
- **Mention or direct message**: a sound when a message mentions you or a friend writes to you. On by default.
- **Every message in other nodes**: a sound for every new message in a node you are not looking at. Off by default.
- **Someone joins or leaves your voice node**: on by default.

To hear what each one sounds like, use the buttons after **Hear them:** under the switches. The sounds play on the speaker chosen in Settings → Voice.

## Personal melodies

Open **Settings → Chat → Personal melodies**. Choose **Mention**, **Message**, **Joins**, or **Leaves**, then tap notes from C to B. Each note or rest takes one of eight beats. For example, give mentions a rising **C E G** and voice departures a falling **G E C**. Press **Play** to hear the selected melody.

Each change saves on this device and applies across hubs. **Remove last beat** undoes the last note or rest. **Use usual chime** restores the selected event's theme or node sound. Muted nodes stay quiet, and event switches and volume controls still apply to incoming events.

## New-message notice

Settings → Chat → **Notify on a new message** is on by default.

While FreeSpeak is in the background or hidden in the tray, a new message shows a desktop notification. By default it says who wrote and in which node, not what they wrote, because notifications can show on a locked screen and are kept by the system. To see the message itself, turn on **Show the message in the notification** under it. If many messages arrive at once you get one notification, not one for each.

## Choose alerts for a text node

Right-click a text node, or focus it and press **Shift+F10**, then open **Notifications**.

- **Follow notification settings** uses the app-wide settings.
- **Mentions and replies only** limits alerts to messages that mention you or reply to one of your messages.
- **Quiet** silences desktop notices and message sounds from that node.
- **Snooze for 1 hour** temporarily silences those alerts, then restores your previous mode. **Resume notifications** ends the snooze early.

These choices are saved on this device for each hub and text node. The app-wide sound and desktop notification switches still apply. Quiet and snoozed nodes keep their unread counts, mentions, and replies in Catch up.

## Unread marks

- A text node with new messages shows a count next to its name.
- A friend with unread messages has a mark on their tile in the rail. Hover over the tile to see how many.

## Catch up

Open **Catch up** from the rail to see unread nodes, mentions, replies, and unread friend conversations. Choose a filter to narrow the view. **Jump to first unread** scrolls to the first unread message held in the open timeline. A hub you left is listed by its hub name only. Rejoin to check which unread nodes you can still open.

Use **Mark unread** in a message's actions to return to it later. Unread markers and filters stay on this device.

## Running in the tray

The **tray** is the row of small icons near your clock (Windows calls it the notification area).

When you close the FreeSpeak window, it keeps running in the tray by default. This keeps you in your voice call and keeps the hubs you host open. The first time, FreeSpeak tells you it is still running.

Right-click the tray icon for:

- **Open FreeSpeak**
- **Mute mic**
- **Deafen**
- The voice node you are in, or "Not in a voice node"
- **Quit FreeSpeak**

To quit for real, use **Quit FreeSpeak** from the tray menu.

## Background settings

In Settings → General → **Background and gaming**:

- **Closing the window keeps FreeSpeak running in the tray**: on by default.
- **Start minimized to the tray**: off by default.
- **Start FreeSpeak when I sign in**: off by default.
- **Global hotkeys**: keys that work while a game or another app is in front. See [Keyboard shortcuts](keyboard-shortcuts.md).

> If you host a hub, people can only use it while FreeSpeak is running. Keeping it in the tray, and starting it when you sign in, keeps your hub open.

## Platforms

- **Windows**: tray icon, global hotkeys and start at sign-in all work.
- **Linux with X11**: tray icon, global hotkeys, desktop notifications and start at sign-in all work. The tray icon shows in panels that support status icons (KDE, GNOME with the AppIndicator extension, Xfce, Cinnamon, MATE) and in older system trays (stalonetray, trayer and window-manager trays).
- **Linux with Wayland**: tray icon (in panels that support status icons), desktop notifications and start at sign-in work. Two things Wayland does not allow any app to do:
  - **Global hotkeys** do not work, because Wayland does not let an app see keys pressed in other apps. Keys typed into apps that run through XWayland still reach them.
  - **Hiding the window** is not possible, so closing the window minimizes it instead of hiding it. FreeSpeak keeps running either way; bring it back from the tray icon or your taskbar.
- **macOS**: no menu-bar icon or global hotkeys yet.
- **Android**: while you are in a call, a notification with **Mute mic**, **Deafen** and **Quit FreeSpeak** keeps the call going. Tap it to go back to the app.
