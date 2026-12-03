# Screen sharing

You can show your screen, or one window, to the people in your voice node, or to one person. You can share your computer's sound too.

> Screen sharing works on **Windows** and **Linux**. macOS and Android cannot share or watch yet.
>
> On Linux with Wayland, your desktop's own dialog asks which screen or window to share when you press **Start sharing**. Screen sharing on Linux needs GStreamer with an H.264 encoder: install `gstreamer1.0-plugins-ugly` (or `-bad`, or `-vaapi` for the graphics card), and `gstreamer1.0-pipewire` on Wayland. If none is installed, FreeSpeak says so.

## Share your screen

1. Join a voice node.
2. Press the **Share screen** icon in the voice bar. A window opens with a tile for each display and each open window.
3. Pick the tile to show. The list scrolls when you have many windows open.
4. Under **Who sees it**, pick your voice node, or one person in it.
5. Turn on **Share sound** if you want others to hear what your computer plays.
6. Pick the picture size and frame rate.
7. Press **Start sharing**.

While you share, a line over the chat shows what is shared, the size, the rate and how much data it uses. Press **Stop sharing** there to end it.

Your own share is not shown back to you.

## Sharing one window

- Only that window is sent, never what is in front of it.
- It follows the window if you move it, even to another screen.
- On Windows, a coloured border may be drawn around it while it is shared.
- If you minimize the window, the share pauses. Viewers see the last picture with "Paused: the shared window is minimized". It goes on when you restore the window.
- If the windows look out of date, press the **Refresh** icon at the top.

## Sharing sound

**Share sound** is off each time until you turn it on. It sends what your computer plays: a video, a game, music.

FreeSpeak's own sound is always left out, so the voices you hear in FreeSpeak are never sent back to the node.

Sharing sound needs Windows 10 version 2004 or newer. On older Windows, the share starts without sound and says why. On Linux it needs a sound server (PulseAudio or PipeWire), which nearly every desktop has.

## Previewing your own share

While you are sharing, press the eye, **Preview my share**. The preview shows the picture from your capture on this device. Choose **Hide my preview** to close it while the share continues.

## Watching a share

The shared screen has its own viewer above the chat. Drag the horizontal handle under the picture to resize it, or focus the handle and use **Up** and **Down**. FreeSpeak remembers the size. The arrow at the end of its bar docks the sharing panel to either side or puts it in its own window.

- With more than one share, click a name along the top to pick which one you see.
- **Pop out** puts the share in a window of its own. **Full screen** opens that viewer full screen. **Back to the node** puts the share back in the hub.
- **Stop watching** stops showing it on your device. The eye in the voice bar, **Watch**, starts it again.
- If the share has sound, press the speaker to mute it on your device, and use the slider beside it to set how loud it is, up to twice as loud.
- Deafening yourself also silences the share's sound.

## Who can see it

- The people you picked see the picture, and hear the sound if you shared it.
- The share is encrypted on your device. The host passes it on but cannot see or hear it.
- Viewers are not told the title of a window you share, only the picture.

## Quality and speed

The encoder settings are in Settings → **Graphics**:

- **Screen-share encoder**: the screen's own graphics card, a specific graphics card, or the processor. The processor is slower but works everywhere.
- **Share bitrate**: how much data a share may use each second. The host can set a lower limit for its hub.

See [Graphics and performance](graphics.md).

The host can turn screen sharing off for its hub.

## If sharing does not work

- **"No display was found to share."**: FreeSpeak could not find a screen. Try restarting FreeSpeak.
- **The share stops by itself**: if Windows takes the screen away for 30 seconds (for example the lock screen), the share stops and says why.
- **The picture is choppy**: pick a smaller picture size or a lower frame rate, or lower the bitrate in Settings → Graphics.
- **Someone cannot see your share with sound**: they may be on an older FreeSpeak. Ask them to update, or share without sound.
