# The Nook

Select the animated mascot in the FreeSpeak rail to visit its habitat. Thirteen of the fourteen bundled themes have their own resident; Clean has none until you choose one. Any theme can use any mascot: choose it in the Nook under **Mascot for each theme**. A custom theme starts with Echo until you assign a companion. The Nook is personal to this FreeSpeak data directory. Care history stays on this device. If you host a hub and select a custom resident for roaming, members receive a small animation of that resident.

Choose a toy, play the resident's game, share a snack, or settle it for a nap. After three toy choices, the resident puts a keepsake on the shelf. Favorite toys follow your choices. Rest restores energy over time, including while FreeSpeak is closed. Residents also take short naps and play on their own. A resident in the rail can perk up during a voice conversation. Reduced motion shows a still pose.

Use **Invite to shared shelf**, then visit another resident to see the two together. **Use for this theme** assigns the selected mascot to the active theme. **Take everywhere** keeps it in the rail across themes. **Restore theme resident** clears the global choice and the active theme's assignment.

## Teaching a move

Open **Teach a move** in a residentâ€™s habitat. Draw one continuous stroke or use **Left**, **Up**, **Right**, and **Down** to place points. Name the trail, choose a tempo, and select **Remember this move**. The resident performs it immediately. Each resident can remember six named moves.

**Perform** cues two passes. An awake resident occasionally chooses one of its moves while idle. Select **Only perform when asked** to turn that off. A companion also traces its learned moves in the rail. Reduced motion keeps the route diagram and controls available without moving the portrait.

On an outing, an awake host mirrors the visiting residentâ€™s performance. Choose **Teach â€¦ to the host** to let the host remember it independently. The move keeps the name of the resident that created it.

Open **Teach a move** to export or forget a saved move, or to import a movement score into the editor. You can rename an imported move and change its tempo before saving. A `.nookmove` file carries just the title, duration in milliseconds and a trail of coordinate pairs between 0 and 255. Try the [Firefly eight score](examples/firefly-eight.nookmove).

## The garden gate

Select **Open the gate** and choose a first stop. Your resident shares the scene with its host and wanders to the next habitat every seven minutes, even across app restarts. **Stay here** pauses the route, **Resume wandering** continues it, and **Come home** ends the outing. Settling your resident for a nap also brings it home.

**Call over** invites a resident to the front of the habitat. **Keep a postcard** saves the two residents, the backdrop and a discovery from that visit. On another circuit the same habitat can have a different discovery. Each resident keeps its 24 most recent distinct postcards. **Save postcard as HTML** makes a self-contained card that opens offline in a browser. Built-in residents animate unless the viewer prefers reduced motion. Imported artwork is rendered as a still image to keep its file metadata private.

## Adopt artwork

Choose **Adopt a custom mascot** and select a PNG, JPEG, animated WebP, GIF, APNG, or FreeSpeak vector sticker (`.fsa`). The file name becomes its name. FreeSpeak copies the artwork into the Nook, so the original file can move. Individual images can be up to 8 MiB and 2048 pixels per side.

For a named habitat and separate poses, place the following JSON in a UTF-8 file named `Pebble.nook` beside your artwork. An omitted play or sleep pose uses the idle artwork. Each pose can be animated.

```json
{
  "name": "Pebble",
  "habitat": "Moonlit cove",
  "idle": "pebble-idle.webp",
  "play": "pebble-hop.webp",
  "sleep": "pebble-asleep.fsa",
  "backdrop": "moonlit-cove.png",
  "gait": "creep",
  "discoveries": ["The tide left a green marble.", "The smallest shell hums at dusk."]
}
```

The optional `backdrop` is local artwork displayed behind the residents. Choose `hop`, `glide`, `waddle`, `creep`, or `perch` for the gait. Supply up to twelve discoveries, each up to 160 characters, for visitors to find on successive circuits.

Pixel artists can import a FreeSpeak `.sheet` directly. For the example below, put `moth.sheet` beside an `art` directory containing the sprite atlas. Cells are numbered from zero, left to right and then down. The number after `@` sets frames per second. Give the sheet an idle state and optionally a play and sleep state.

```text
image = art/moth.png
cell = 32x32
state idle = 0,1,2,1 @ 4
state play = 3,4,5,4 @ 8
state sleep = 6,7 @ 2
```

The care journal is stored in `nook.json` and imported artwork in `nook/` under the FreeSpeak data directory.

### Let a resident roam across a hub

Hubs start with roaming off. As host, visit the Nook, choose a resident, and select **Let [name] roam in this hub**. Back in the hub, each resident follows a curved route at its own pace. Each bundled resident has its own 16-frame stride and 16-frame pivot. Footfalls follow the distance traveled. Wickâ€™s lantern trails its step, Lyra gathers its hind legs for a bound, and Dewey takes a long pause before setting off. Their routes reflect their habits, too. Echo retraces its steps, Wick patrols the perimeter, Hertz listens near the top of the hub, and Purl makes a four-stop patrol. Open a residentâ€™s Nook to read its personality. A sleepy resident slows to a stop and resumes from the same spot when it wakes. In the Nook, feeding or waking a resident blends into its next animation while its habitat stays in place. You can click through it to use chat or voice. Sleeping residents stay put, and reduced motion gives the mascot a still portrait.

Click or tap a roaming mascot once to pet it in place. Tap it again within two seconds to play a round with its favorite toy. The result goes in its Nook journal and counts toward its keepsake. When it crosses a message or control, that part of the hub takes the input. You can also select **Pet** beneath its portrait in the hub rail. **Call over** brings it alongside the controls. **Pet mascot** and **Play together** invite it to stay for a stroke or its favorite game. You can change activities mid-visit. It then turns back toward its route and resumes roaming. Each member interacts locally. With reduced motion, the portrait appears beside the controls and returns to its spot when you close them.

For a longer game, open **Pet** and choose **Start game** beside the name of the residentâ€™s favorite game. A small board opens in the hub. Take turns at your own pace while keeping chat and voice open. You move first. Your mascot reads the resulting board and picks its own move from the same controls. The board shows its choice, applies it when the mascot touches the piece, then hands the turn back to you. Either partner can finish the round. Riffle saves power for long skips, Bonus tries to bank a lit ramp, and Hertz follows the audible signal. A move that changes nothing lets you try again. On a win it celebrates before easing back into the hub. Reduced motion places it at the piece immediately. **Close game** lets it go early. Completed games go in the Nook journal.

Under **Hub settings â†’ Appearance â†’ Roaming mascot**, pick a specific resident, follow each memberâ€™s theme companion, or turn roaming off. Custom residents selected in the Nook share a small animation with members who do not have the pack installed. Anyone can choose **Hide roaming mascot on this device** in the Nook and show it again later. Each hub remembers that choice separately. Direct messages have no roaming mascot.


### A resident notices the hub

When a new member arrives, the resident slows down to greet them. When a peer starts speaking in the voice room you are listening to, it pauses to listen. Echo flicks an ear, Wick swings its lantern, and Purl salutes with its sword. Each resident has its own idle movement, greeting, listening gesture and timing for returning to its route. A sleeping resident keeps sleeping. Several arrivals or voices close together produce one reaction, so a busy conversation still leaves time to roam.

These gestures use the active residentâ€™s existing sprite sheet, roster updates and playback meter. Roaming uses one visibility-aware timer, capped at roughly 30 updates per second in motion and eight at rest. Reduced motion keeps a still portrait.
