# Keyboard shortcuts

These are the keys FreeSpeak understands. Most can be changed in Settings → General.

## Anywhere in FreeSpeak

- **F1**: open this guide.
- **Ctrl and +**: make everything bigger.
- **Ctrl and −**: make everything smaller.
- **Ctrl and 0**: put the size back to 100%.
- **Tab** and **Shift + Tab**: move between buttons and boxes.
- **Space** or **Enter**: press the button in focus.

- **Ctrl + K** (**Command + K** on macOS) opens the quick switcher. While typing, use **Up** and **Down** to choose a match and **Enter** to open it. Enter opens the first match if you haven’t chosen one.
- **Ctrl + Shift + K** (**Command + Shift + K** on macOS) opens Catch up. Use the checkmark beside a node to mark it as read while keeping your place.

In the quick switcher, use **Show** to choose a destination type. With **All destinations** selected, start your search with `*` for hubs, `@` for friends, `#` for text nodes, or `!` for voice nodes. Node results are from the open hub.

## Writing messages

- **Enter**: send by default; **Shift + Enter** or **Ctrl + Enter** (**Command + Enter** on macOS) adds a line. With **Settings → Chat → Enter starts a new line** turned on, Enter adds a line and **Ctrl + Enter** (**Command + Enter** on macOS) sends.
- **Shift + Enter**: new line.
- **Tab**: finish an emoji name you started with `:`.
- **Up arrow** in an empty message box: edit your last message.
- **Esc**: cancel an edit or a reply.
- **/** at the start: show bot commands.

## Nodes

- **Up** and **Down** move between node rows in Treehouse and Arcade. **Home** and **End** go to the first or last row.
- **Shift + F10** or the **Menu** key opens the menu for the focused node.
- **F2** renames the focused node if you have permission to edit it.

### Personal node shortcuts

On a text or voice node, open the context menu and choose **Personal shortcuts**. **Pin node** puts it at the top of Quick Switcher. **Personal label** gives it a searchable name on this device. Quick Switcher still shows the hub's name for the node alongside your label. Select **Pinned nodes** to see only your pins in the open hub.

## Text nodes

- **Alt + Up** switches back to the previous text node.
- **Alt + Down** opens the next unread text node.
- **Alt + Shift + Down** opens the next text node you pinned in this hub.
- **F6** focuses the message box.

Open the **Hub menu → Text nodes** for the node picker, draft and unread indicators, and draft actions.

## Voice, while FreeSpeak is in front

These work while you are in a voice node, the FreeSpeak window has focus, and you are not typing in a box.

- **Space**: push to talk (hold it). Only in push-to-talk mode. You can also hold the **Hold to talk** button.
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
4. Click **Push to talk (hold)**, press the shortcut or mouse button, then choose **Save**.

The recorder accepts combinations such as **Ctrl+Shift+M**, function keys, and middle or side mouse buttons. Choose **Clear binding** and **Save** to turn a shortcut off.

> Global hotkeys never steal a key from your game. The game still gets the key too.

Global hotkeys work on Windows, and on Linux with X11. On Linux with Wayland they do not work, because Wayland does not let any app see keys pressed in other apps (keys typed into apps running through XWayland are still seen). They do not work on macOS yet.

## Tips

- Pick a global push-to-talk key your games do not use, like a side mouse button.
- If a key does nothing, check that another program is not using the same combination.
