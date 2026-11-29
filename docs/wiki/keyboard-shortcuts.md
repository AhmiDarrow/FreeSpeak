# Keyboard shortcuts

These are the keys FreeSpeak understands. Most can be changed in Settings → General.

## Anywhere in FreeSpeak

- **F1**: open this guide.
- **Ctrl and +**: make everything bigger.
- **Ctrl and −**: make everything smaller.
- **Ctrl and 0**: put the size back to 100%.
- **Tab** and **Shift + Tab**: move between buttons and boxes.
- **Hub** or **Enter**: press the button in focus.

- **Ctrl + K** (**Command + K** on macOS): open the quick switcher for hubs, friends, and nodes in the open hub. Enter opens the first match.
- **Ctrl + Shift + K** (**Command + Shift + K** on macOS): open Catch up.

## Writing messages

- **Enter**: send.
- **Shift + Enter**: new line.
- **Tab**: finish an emoji name you started with `:`.
- **Up arrow** in an empty message box: edit your last message.
- **Esc**: cancel an edit or a reply.
- **/** at the start: show bot commands.

## Voice, while FreeSpeak is in front

These work while you are in a voice node, the FreeSpeak window has focus, and you are not typing in a box.

- **Hub**: push to talk (hold it). Only in push-to-talk mode. You can also hold the **Hold to talk** button.
- **M**: mute or unmute your microphone.
- **D**: deafen or undeafen.

To change them, open Settings → General → **Keybinds**.

## Global hotkeys

**Global hotkeys** work even while a game or another program is in front. They are on by default.

- **Ctrl + Shift + M**: mute or unmute your microphone.
- **Ctrl + Shift + D**: deafen or undeafen.
- **Push to talk**: off until you set a key.

### Set a global push-to-talk key

1. Open Settings → General.
2. Find **Background and gaming**.
3. Make sure **Global hotkeys** is on.
4. Type a key in **Push to talk (hold)**.

Examples of keys you can type: `Ctrl+Shift+M`, `Mouse4` (a side mouse button), `F13`, or the backtick key (the one left of 1). Leave a box empty to turn that hotkey off. If FreeSpeak does not understand what you typed, it shows "not a key".

> Global hotkeys never steal a key from your game. The game still gets the key too.

Global hotkeys work on Windows, and on Linux with X11. On Linux with Wayland they do not work, because Wayland does not let any app see keys pressed in other apps (keys typed into apps running through XWayland are still seen). They do not work on macOS yet.

## Tips

- Pick a global push-to-talk key your games do not use, like a side mouse button.
- If a key does nothing, check that another program is not using the same combination.
