# Voice

Hubs have voice nodes where you can talk out loud. Voice is end-to-end encrypted: the host passes it along but cannot listen, unless the host is in the node too.

## Join a voice node

1. Open a hub.
2. In the list at the left, look under **Voice**.
3. Click a voice node to join it.

The node you are in is boxed, with the people in it listed underneath. Click a different voice node to move.

## The ring

While you are in a voice node, the people in it sit around a **ring** above the chat. A seat lights up while that person talks.

- **Hide ring** puts it away. You stay in the node.
- **Show ring**, in the bar above the chat, brings it back.

## The voice bar

The bar at the bottom of a hub has your voice controls:

- **Mic on / Mic off**: turn your microphone on or off. Its lamp shows the warning colour while the microphone is off.
- **Deafen**: stop hearing everyone. Your microphone is not changed.
- **PTT / VAD / Open mic**: how your microphone turns on (see below).
- **Hold to talk**: appears in push-to-talk mode. Hold it with the mouse to talk.
- **Share screen**: see [Screen sharing](screen-sharing.md).

## Three ways to talk

- **Voice activation** (VAD, the default): your microphone sends while you speak and stays quiet otherwise. Best for most people.
- **Push to talk** (PTT): hold **Hub** to talk while FreeSpeak has focus and you are not typing. You can also hold the **Hold to talk** button.
- **Open mic**: your microphone always sends while you are in a voice node. Use headphones, or others may hear themselves.

You can change this in the voice bar or in Settings → Voice → **Voice mode**.

> Want push-to-talk while playing a game? Set a global key in Settings → General → **Background and gaming**. See [Keyboard shortcuts](keyboard-shortcuts.md).

## Make someone louder or quieter

This changes only what you hear. Nobody else is affected.

- Drag a person's seat on the ring up or down, or
- Click their name in the node list and move the **How loud they are for you** slider.

## Pick your microphone and speakers

1. Open Settings → Voice.
2. Under **Devices**, choose your **Microphone** and **Speaker**.

To check your microphone, use **Test microphone** in Settings → Voice (it is also in the first-run setup). It records three seconds, plays them back, and tells you whether it heard you. You cannot run the test while you are in a voice node.

## Voice delay

Voice always arrives a moment after it was spoken: the time to cross the network, plus a small buffer that smooths out packets arriving unevenly. FreeSpeak keeps that buffer as small as the connection allows. On a good network you hear people about 20 to 40 ms after they speak; on a wobbly one the buffer grows, and it shrinks again in the pauses between sentences, so no word is cut to save time.

While you are in a voice node, the line above the node shows **delay** in milliseconds: how far behind the talkers you hear them right now. Your sound card and theirs add a little more on top.

Settings → Voice → **Voice delay** lets you choose:

- **Lowest**: hear people as soon as possible. On a wobbly connection you may hear more small gaps.
- **Balanced**: the default. As little delay as the connection allows.
- **Smoothest**: always keep at least 80 ms in hand. The fewest gaps on a poor network, with more delay.

**Poor connection** (below) uses its own deeper buffer instead.

## Sound clean-up

In Settings → Voice → **Sound**:

- **Reduce background noise (RNNoise)**: on by default. Removes fans, typing and other noise.
- **Cancel speaker-to-mic echo (AEC3)**: on by default. Stops others from hearing themselves through your speakers.
- **Poor connection**: uses less data and holds more audio in reserve, for bad Wi-Fi or mobile data. Voice gets a little more delay.

This clean-up runs on your own computer. Nothing is sent anywhere to do it.

If a call sounds choppy, FreeSpeak may suggest: "This call looks lossy. Turn on Poor connection in Settings?" Press **Enable** to turn it on, or **Dismiss**.

The bar above the chat shows **voice loss** while you are in a call. It is the share of voice packets that did not arrive. Under 5% is fine.

## Advanced voice settings

In Settings → Voice, switch to **Advanced** to see:

- **Poor connection details**: bitrate, FEC strength (extra data that repairs lost sound) and jitter buffer (how much sound is held back to smooth gaps). They only apply when Poor connection is on.
- **Voice transport**: **UDP (default)** or **TCP fallback**. Try TCP only if voice does not work at all on your network.

## Voice while FreeSpeak is in the background

If you close the window, FreeSpeak can keep running in the tray and keep you in the call. The tray menu has **Mute mic** and **Deafen**. See [Notifications and the tray](notifications.md).

On Android, FreeSpeak shows a notification with **Mute** and **Deafen** while you are in a call.
