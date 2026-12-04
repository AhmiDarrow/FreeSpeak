# Nodes and roles

A hub holds **text nodes** for writing and **voice nodes** for talking. **Roles** decide what each person in the hub is allowed to do.

## Nodes

A new hub starts with a text node and a voice node, both called **General**. These two cannot be deleted.

### Add a node

If the host allows you to add nodes, you see **Add a node** at the bottom of the node list.

1. Type a name in **Node name**.
2. Press **Chat** for a text node, or **Voice** for a voice node.

### Rename or mark a node as read

Right-click a node, or focus it and press **Shift+F10** or the **Menu** key. The menu lets you copy the node name or mark an unread text node as read while keeping your place in the conversation.

If you have permission to edit nodes, choose **Rename node** or press **F2** while the node is focused. The old name is selected. Type the new name and press **Enter** to save, or **Escape** to cancel.

### Delete a node

Hover over the node in the list and press the small cross at the end of the row (**Delete this node**). You only see it if you are allowed to edit nodes.

### Give each node its own colour and sound

In **Hub settings → Appearance → Node colours**, hosts can choose Ocean, Forest, Plum, or Amber for each text or voice node. In the Traditional interface, the colour marks the node in the sidebar, the heading of an open text node, and the ring of a joined voice node.

For an exact brand colour on a headless hub, stop the host and edit `host-settings.txt` in its data folder. For example, `node_colour=2,ce902f` gives node 2 an amber accent after restart. Use one line per node with its ID and six hexadecimal RGB digits.

Open the options button beside a node, or right-click its name. Under **Colour on this device**, pick your own accent, use the hub colour, or use your skin colour. Under **Node chime volume**, choose 100%, 40%, or 0% of your usual event volume. For text nodes this controls messages and mentions. For voice nodes it controls the sounds when people join or leave. Speech volume, unread badges, and desktop notifications keep their own settings.

FreeSpeak saves your choices on this device for each hub. You can change a voice node’s options before joining it.

### Node backgrounds and sound themes

Open **Hub settings → Appearance → Node backgrounds and sounds**. Each text and voice node has two independent choices. For example, a planning node can have the drafting marks of **Workshop** behind the chat and the low chimes of **Tidepool** for new messages. **Observatory** adds a star pattern or bright bell tones. A voice node shows its pattern behind the voice ring and uses its sound theme when people arrive or leave.

Select **Choose background image** for a PNG, JPEG, or WebP, or **Choose WAV chime** for a PCM WAV up to three seconds long. Inspect the picture or press **Play**, then select **Share with everyone in this hub** to publish a compact copy. Everyone in the hub receives shared media, including files assigned to restricted nodes.

Members can use **Preview hub file** from the node’s background or sound menu. To replace it, choose a file in that menu and select **Use on this device**. Closing the preview keeps the current choice. A personal file stays available under **Custom file** when you switch to **Off** or follow the hub again. **Remove my file** clears that saved copy.

In the options beside a node, open **Node background** or **Node sound theme** to choose a personal preset, select **Off**, or return to **Follow hub setting**. The choices stay on this device. **Default** sound uses your current interface’s event sounds. Chimes respect your global sound switches and node chime volume. **Stronger contrast** hides the decorative backgrounds.

For a headless host, the corresponding line in `host-settings.txt` is `node_theme=2,tidepool,workshop` for node 2, a Tidepool background, and Workshop chimes. Use `default`, `off`, `tidepool`, `observatory`, or `workshop` in either position.

### Who may add and change nodes

The host decides, in Settings → Host → **Nodes**:

- **Members can create nodes**: off by default.
- **Members can rename and delete nodes**: off by default.

### Private nodes and user limits

In Settings → Host → **Node override**, the host can pick a node and:

- Tick **Private node** so only some roles can see it. Private nodes show ", private" after their name.
- Set a **User limit (0 = none)** for a voice node. The node list then shows how full it is, like `3/5`.

### Node guests

A member can be let into one node whatever their role: they may see it, join it, send and attach files there, and nothing more. Bots use this for support tickets: the Tickets bot makes a node only staff can see and lets the member who asked in as its guest. Letting someone in or out of a node needs **Manage nodes**. Everyone can see a node's guests, as they can see who has which role.

### Node history

Whoever can open a text node sees what is in it: its older messages, pictures and files too, also from before they joined and while they were away. The host keeps them encrypted, so only the node's readers can open them, for as long as **Chat retention** in Host settings says (0 keeps everything).

Each text node has a switch for this. On Home, open the hub's **More** menu, then **Hub settings → General → Nodes**: the switches are under **Show older messages and files to everyone who can open the node**. The same place in Settings → Host sets it for new hubs. It is **on** for text nodes made with FreeSpeak 0.7.1 or newer. Nodes from before keep what they had, which was off unless it was turned on. While it is off the host keeps nothing said there, and a new member sees only what comes after they join. Turning it on later does not bring back what was said before.

Files take space on the host: **Files kept for people who were away**, under **Host type** beside it, limits it (2 GiB; one member may use a quarter of it). Past the limit the oldest files go, and a file larger than a member's share is not kept: it reaches whoever is there while its sender is. Only someone with **Manage nodes** can change a node's switch. "Members can rename and delete nodes" does not include it.

On a server, type `/room-history <room> on` (or `off`) into `freespeak-server`. Deleting a node deletes its history.

**Find** (Ctrl+F) searches the messages your device holds. The host cannot search for you: it cannot read what it keeps.

### Slow mode

**Slow mode** makes each member wait between messages in a node: one message every so many seconds, up to six hours. Use it for busy nodes such as a launch-day general chat. Anyone whose role may **delete other people's messages** in that node is not slowed, nor is the host. Messages sent too soon are not delivered. Only someone with **Manage nodes** can change it. On a server: `/room-slow <room> <seconds>` (0 turns it off).

### Voice seats

A new hub's voice node has **25 seats**; change the **User limit** to allow more, or 0 for no limit. Opening a hub keeps you in text. Choose a voice node when you want to join, or choose another if it is full.

## Roles

Every hub has three built-in roles:

- **Owner**: the host. Always has every permission.
- **Admin**: trusted helpers.
- **Member**: everyone else.

The host can add more roles with their own names.

### What a role can be allowed to do

The host ticks these for each role in Settings → Host → **Roles and permissions**:

- **View**: see a node.
- **Join**: join a voice node.
- **Speak**: talk in a voice node.
- **Send**: write in a text node.
- **Attach**: send files.
- **Add nodes**: create nodes.
- **Edit nodes**: rename and delete nodes.
- **Delete messages**: delete other people's messages. Everyone can always delete their own. Nobody can edit someone else's message.
- **Kick**: remove someone from the hub.
- **Ban**: remove someone and keep them out.
- **Mute**: silence someone.
- **Give roles**: give a member a role. You can only give roles below your own, and only roles whose permissions you hold yourself.
- **Edit roles**: add, rename and delete roles, change what each may do, and set node overrides.
- **Bots**: manage bots.
- **Move**: move people between voice nodes.
- **Invite**: make invites for the hub (Advanced only; the Simple view has a shortcut for members).

Moderators can delete messages by default. A hub made before FreeSpeak 0.3.0 gives this permission to every role that could kick, because deleting came with kicking before.

### Add a new role

1. Open Settings → Host.
2. Switch to **Advanced** at the top.
3. Under **Roles and permissions**, type a name next to **New role**.
4. Press **Add**.
5. Tick the permissions it should have.

To delete a role you made, press **Delete** next to it (in Advanced). Built-in roles cannot be deleted.

## Moderating people

Click a person's name in the node list to see what you may do to them. Only the actions your role allows appear, and only for people whose role is below yours. Nobody can act on the owner.

- **Role**: give them a different role.
- **Mute for everyone** / **Let them speak again**: a hub-wide mute. Their voice is not passed on to anyone.
- **Move to**: move them to another voice node (from a voice node's list).
- **Remove from hub…**: they leave now and can come back with a new invite. You confirm it in a second step.
- **Ban…**: they leave now and cannot come back, even with an invite. You confirm it in a second step.

The host checks every one of these again, so a changed copy of FreeSpeak cannot get around them.

### Lift a ban or a mute

Open Settings → Host → **Banned and muted**. Each banned or muted person has an **Unban** or **Unmute** button.

### Change a role for one node

Sometimes you want a node that only some people can see, or where only some can talk.

1. Open Settings → Host → **Node override**.
2. Pick the **Node** and the **Role**.
3. Tick the permissions that role should have in that node.
4. Press **Clear override** to go back to the hub's normal rules.

## What the host can always see

A hub run from the FreeSpeak app reads every node as a member, including private ones, and says so. Private nodes keep things from other members, not from that host. A hub run with `freespeak-server` reads no node. See [Privacy and security](privacy-and-security.md).
