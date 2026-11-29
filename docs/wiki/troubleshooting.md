# Troubleshooting

Find your problem below. Each one has steps to try, in order.

## FreeSpeak will not open, or the window is blank

The window may not be drawing because of your graphics driver.

1. If you can see Settings, open Settings → **Graphics** and set **Renderer** to **Software**.
2. Close FreeSpeak completely (use **Quit FreeSpeak** in the tray menu) and open it again.
3. Update your graphics driver from your graphics card maker's website.

On Windows, FreeSpeak already falls back to its own software renderer by itself when the graphics card cannot be used. See [Graphics and performance](graphics.md).

## Text is too small or too large

Press **Ctrl and +** or **Ctrl and −**. **Ctrl and 0** puts it back to normal. Or pick an **Interface size** in Settings → Appearance.

## Nobody can hear me

1. Look at the voice bar. If it says **Mic off**, click it so it says **Mic on**.
2. If you use push to talk, hold **Hub** (or **Hold to talk**) while you speak. Hub does not work while you are typing in a box.
3. Open Settings → Voice and check that the right **Microphone** is chosen.
4. Check your system's microphone permission. On Windows: Settings → Privacy & security → Microphone. Make sure desktop apps may use it.
5. Check that your microphone is not muted by a switch on the headset or cable.
6. Make sure the person is not deafened, and has not turned you down on their side.

## I cannot hear anyone

1. Check that **Deafen** is off in the voice bar.
2. Open Settings → Voice and check the **Speaker**.
3. Check that the person's seat on the ring is not dragged all the way down. Dragging a seat changes how loud that person is for you.
4. Check your computer's volume.

## People hear an echo of themselves

- Use headphones, or
- Make sure **Cancel speaker-to-mic echo (AEC3)** is on in Settings → Voice.
- Avoid **Open mic** without headphones.

## Voice is choppy or robotic

1. Turn on **Poor connection** in Settings → Voice.
2. Move closer to your Wi-Fi router, or use a cable.
3. Close programs that use a lot of internet, like downloads or video streams.
4. If voice does not work at all, try **Voice transport** → **TCP fallback** (in Settings → Voice → Advanced).

## I cannot join a hub

1. Check that you copied the **whole** invite, starting with `freespeak-invite:`.
2. Ask the host if their computer is on and FreeSpeak is running.
3. Ask the host for a fresh invite. Invites expire and have a limited number of uses.
4. Ask the host to look at Settings → Host → **Reaching this hub**. If it says people outside cannot reach it, the host should set up a relay. See [Hosting a hub](hosting.md).

## People cannot join my hub

1. Open Settings → Host and read **Reaching this hub**.
2. If it says **"Your router did not open the port"**: turn on UPnP in your router's settings, forward TCP and UDP port 7420 by hand, or add a relay.
3. If it says **"Your provider shares this connection's address"**: you need a relay.
4. If Windows asked about the firewall, allow FreeSpeak.
5. Make sure your computer does not go to sleep while people use the hub.

## It keeps saying "Reconnecting"

FreeSpeak keeps trying by itself. If it does not come back:

- Check your own internet connection.
- Ask the host if their computer is still on.
- Close the hub and open it again from Home.

## The host fingerprint does not match

Do not use the hub. Someone may be in the middle. Leave the hub, and ask the host for a new invite over a channel you trust.

## Screen sharing does not work

- Screen sharing works on Windows and Linux.
- On Linux, if FreeSpeak says no H.264 encoder is installed, install `gstreamer1.0-plugins-ugly` (or `gstreamer1.0-plugins-bad`, or `gstreamer1.0-vaapi` for the graphics card). On Wayland, also install `gstreamer1.0-pipewire`. If the desktop's dialog never appears, install your desktop's xdg-desktop-portal (for example `xdg-desktop-portal-gnome` or `xdg-desktop-portal-kde`).
- Try **Processor** as the **Screen-share encoder** in Settings → Graphics.
- If watched shares do not show, try turning off **Hardware video decoding** in Settings → Graphics.

See [Screen sharing](screen-sharing.md).

## A file will not download

- Press **Accept** on the file. Files from others wait for you unless they are small pictures.
- The file may be larger than the host allows.
- Programs sent by bots are always blocked.

## GIF search says it is off

Online GIF search needs four things: you turned it on, you chose a route, you saved your own GIPHY key, and the host allows it. The GIPHY tab tells you which one is missing. See [Privacy and security](privacy-and-security.md).

## I lost my computer

If you made a backup, restore it on a new computer. See [Backup and moving computers](backup.md). Without a backup, your identity cannot be recovered. Start fresh and ask your friends and hosts for new invites.

## Still stuck?

- Turn on Settings → General → **Diagnostic log** → **Write a diagnostic log file**, then restart FreeSpeak. It writes `logs/freespeak.log` in the data folder: problems and warnings, never messages, voice or files. It can help someone find the problem.
- Check the [FAQ](faq.md).
