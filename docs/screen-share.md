# Screen sharing

You can share one display or one window with everyone in your voice node,
or with one member, with or without your computer's sound. This page says
how it works, what leaves your device, and what is not built yet. The bytes
on the wire are described in [wire-format.md](wire-format.md#screen-share).

## Using it

- In a session, press **Share screen** in the voice bar. A panel opens at the
  right of the node, under the ring. Pick who it is for (your voice node, or
  one person), what to show (a display, or **One window…** and a window from
  the list), whether to **Share sound**, the picture size and the frame rate,
  then **Start sharing**. While you share, the same panel shows what is
  shared, the size, the rate, the data used and what is encoding it. **Stop
  sharing** ends it. Your own share is not shown back to you.
- The window list shows the open windows of other programs by title and
  program. FreeSpeak's own windows, hidden windows, tool windows and dialog
  boxes are left out. The **Refresh** button beside the list looks for windows again.
- **Share sound** is off until you turn it on, each time. It sends what your
  computer plays (a video, a game, music) except FreeSpeak's own sound: the
  voices you hear in FreeSpeak are never sent back out.
- A share from someone else takes the larger part of the node, above the
  chat, and the ring moves beside it, small. With more than one share, the
  names along the top pick which one is shown. **Pop out** puts a share in a
  window of its own and **Back beside the ring** returns it. **Stop
  watching** stops decoding on your device; **Watch** in the voice bar starts
  it again.
- A share with sound has a **Sound** button along the top (and in its
  popped-out window) that mutes it on your device, and a slider beside it
  for its level, up to twice as loud. The level is kept for that person's
  later shares in the same session. Deafening yourself silences it too.
- Settings → Voice → Screen sharing sets what encodes your screen (the
  display's own graphics card, a card you name, or the processor) and the
  bitrate.

## What happens to the picture

1. **Capture.** Windows hands FreeSpeak each new desktop frame of the display
   you picked (DXGI desktop duplication). Nothing is captured before you
   press Start or after you press Stop. Nothing is written to disk. The mouse
   pointer is drawn into the picture. When Windows takes the screen away for
   a moment (a full-screen game starting, a resolution change, the lock
   screen), capture starts again by itself and viewers keep the last
   picture. If the screen stays away for 30 seconds the share stops and says
   so.

   A window is captured with Windows.Graphics.Capture, which hands over the
   window's own content: windows in front of it are not in the picture, and
   it follows the window when it moves, even to another display. Windows
   may draw a coloured border around the window while it is captured;
   FreeSpeak asks it not to, and some versions insist. The picture keeps the size
   the window had when the share started (scaled to the size you chose); if
   the window is made larger or smaller later, it is fitted into that
   picture without changing its shape, with black around it. When the window
   is minimized the share pauses: your panel says so, viewers see the last
   picture dimmed with "Paused: the shared window is minimized", and it goes
   on when you restore the window. When the window is closed the share stops
   and says why.
2. **Scale and encode.** The frame is scaled to the size you chose and
   encoded as H.264 by the graphics card you picked, through Windows Media
   Foundation. If that card has no encoder, any other card is tried, then
   Windows' own encoder on the processor. The voice bar shows which one is
   in use.
3. **Encrypt.** Each encoded picture is encrypted on your device with a key
   only the members of the hub can derive (from the group's MLS state, one
   key per share, replaced whenever membership changes).
4. **Relay.** The host passes the encrypted parts on to the people the share
   is for: the members in your voice node, or the one member you named. The
   host checks that you announced the stream, that sharing is on for the
   hub, and that you stay inside the hub's bitrate limit. It cannot
   decrypt the picture.
5. **Decode.** Each viewer decrypts, decodes with Windows' H.264 decoder, and
   shows the picture. A viewer who joins late or loses a part asks the sharer
   for a stand-alone picture; one is also sent every three seconds.

   Someone who comes into the node (or the hub) while a share to the node
   runs is told about it again by the sharer, gets the share's key sealed to
   them like everyone already there, and watches from the next stand-alone
   picture. When someone leaves the node the share gets a new key for those
   who stay, so only the people in the node can open it, and the host never
   can. A sharer on a version before this one does not announce again: a
   latecomer then sees that share only once it restarts. Nothing else changes
   for older versions.

### On Linux

The stream is the same as from Windows, so Windows and Linux watch each other.
Only capture and encoding differ.

- **X11.** FreeSpeak lists the displays itself (RandR monitors, under the
  graphics card that drives them) and reads the one you picked through the X
  server's shared memory (MIT-SHM; plain GetImage where there is none, as over
  a remote connection). A window is read through Composite: its own picture,
  never what covers it. Like on Windows, it keeps its starting size, pauses
  while it is minimized, and the share stops when it closes. The mouse pointer
  (XFixes) is drawn in. Nothing is read before Start or after Stop.
- **Wayland.** Only the desktop may show a program the screen. When you press
  Start, the desktop's own ScreenCast dialog (xdg-desktop-portal) asks which
  screen or window to share, and its sharing indicator stays up while you
  share. The picture arrives over PipeWire with the pointer drawn in, where the
  desktop offers that. Stopping the share from the desktop's own controls ends
  it like **Stop sharing** does.
- **Encoding.** H.264 through the system's GStreamer, opened while FreeSpeak
  runs (never bundled): the graphics card's encoder first (VA-API's
  `vah264enc`, `vah264lpenc` or `vaapih264enc`; NVIDIA's `nvh264enc` first
  when the card you picked is NVIDIA's), then `x264enc` or `openh264enc` on the
  processor. If none is installed, the share does not start and says which
  packages to install (gstreamer1.0-plugins-ugly, -bad or -vaapi). Sharing
  from Wayland also needs gstreamer1.0-pipewire.

## What happens to the sound

1. **Capture.** With **Share sound** on, FreeSpeak records what the computer
   plays with WASAPI process loopback, set to leave out FreeSpeak's own
   process and everything it starts. That is how the voices you hear are kept
   out of the share. Process loopback needs Windows 10 version 2004 or newer;
   on an older Windows the share starts without sound and says why. It never
   falls back to recording everything, which would send the node's voices
   back to it. Recording starts with the share and stops with it.
   On Linux, FreeSpeak records each other program's playback stream on its own
   through the sound server (PulseAudio, or PipeWire through its PulseAudio
   server) and mixes them. FreeSpeak's own streams are not recorded, so the
   node's voices stay out here too. Without a sound server, the share starts
   without sound and says why.
2. **Encode.** The sound is mixed to one channel at 48 kHz and encoded as
   Opus in 20 ms packets at 96 kbit/s, set for music rather than speech. One
   channel, because the playback side of FreeSpeak is one channel: a second
   one would cost bits that nobody hears. Digital silence is not sent at all.
   The picture's bitrate is lowered by what the sound needs, so the two stay
   inside the host's limit together.
3. **Encrypt and relay.** Each packet is one part of the share, flagged as
   sound, sealed with the same share key as the picture, and relayed by the
   host to the same people in the same way. Sound has its own packet counter
   and a nonce of its own (see [wire-format.md](wire-format.md#screen-share)),
   so a sound part and a picture part never use the same nonce.
4. **Play.** Each viewer opens the packet and hands it to the voice engine,
   which decodes it and mixes it with voice, at the level the viewer chose.
   Echo cancellation, when it is on, knows about it like it knows about
   voice, so a viewer's microphone does not send the share's sound back.

**How well sound and picture keep together.** Both travel the same
encrypted connection in order, so they arrive together. The viewer holds 60
ms of sound before playing and never more than about 140 ms (older sound is
dropped to catch up), while a picture is shown as soon as it is decoded. So
the sound is behind the picture by roughly the sound buffer plus the sound
card's own delay, typically 60 to 150 ms, which is inside what most people
notice for speech. There are no timestamps that line the two up exactly.

## Who can see what

| Who | Sees |
|---|---|
| The people the share is for | The picture, and the sound when it is shared |
| Other members of the hub | That you are sharing, whether with sound, the size and frame rate. They do not hold the share's key, so they could not open the parts even if they obtained them. |
| The host | That you are sharing, with whom, whether with sound, the size, frame rate, how much data, and which parts are sound (one small part every 20 ms while something plays). Not the picture and not the sound. |
| The network between you and the host | Encrypted traffic to the host, and its volume and timing |

Every share has its own random key, which the sharer seals to the people it
is for (see [security-review.md](security-review.md)). The host relays parts
it cannot open, and only to those people. That sound is being sent, and
when it starts and stops, can be told from the size and rhythm of the
parts; what it is cannot.

A window's title is shown only in your own panel. Viewers are not sent the
title or the program's name, only the picture.

## Limits

- One encoded picture is at most 4 MiB, sent in parts of at most 48 KiB.
- One sound packet is at most 1500 bytes, in one part. Viewers play at most
  16 shares' sound at once.
- The host limits each sharer to the hub's `screen_max_kbps` (12,000 by
  default). FreeSpeak encodes at your chosen bitrate or 85% of that limit,
  whichever is lower.
- A host can turn sharing off for its hub (`screenshare_enabled`).
- A viewer follows at most 16 shares at once.
- The largest picture is 4096 pixels on a side; larger screens are scaled.

## Speed

Measured on one PC (GeForce RTX 3080, its H.264 encoder), converting and
encoding a moving test picture, not counting capture:

| Picture | Time for one | Pictures a second |
|---|---|---|
| 1920×1080 | 5.3 ms | 189 |
| 2560×1440 | 8.5 ms | 117 |
| 3840×2160 | 17.8 ms | 56 |

To see a real share in the app without clicking through it, run the picture
tour with `FREESPEAK_TOUR_SHARE=1` (Windows): a second member shares this
PC's screen and the tour saves `29-share-stage.png`. That picture shows
whatever is on your screen, which is why it has to be asked for. Without the
switch a still picture stands in and the file is named
`29-share-stage-stand-in.png`.

To measure your own: `cargo test --release -p freespeak-video speed_of -- --ignored --nocapture`.

## Not built yet

These are known gaps, not hidden ones.

- **Sound and versions.** A share with sound announces it in its start
  message. Versions before this one refuse such a start, so a host or viewer
  that has not been updated does not see a share with sound at all (a share
  without sound is unchanged and works with them).
- **Sound is one channel.** Stereo would need stereo playback, which voice
  does not have yet.
- **One window, not one program.** A program's other windows (a second
  window, a menu that opens as a window of its own) are not in the picture.
- **Windows and Linux only.** macOS and Android can neither share nor watch yet.
- **Direct (peer-to-peer) sending is not built.** Every share goes through
  the host. A direct route would be faster for two people, and would show
  each one the other's network address, so it will be something you turn on.
- **Colour conversion runs on the processor.** The encoder runs on the
  graphics card, but turning the captured frame into the encoder's format and
  scaling it are done on the processor. Moving both to the graphics card is
  the next speed step, most useful above 1080p at 60 frames a second.
- **H.264 only.** AV1 has a codec number reserved and no encoder behind it.
