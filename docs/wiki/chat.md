# Chat

Every hub has text nodes. Each message is encrypted on your device before it is sent.

## Send a message

1. Click a text node in the list at the left (under **Text**).
2. Type in the box at the bottom.
3. Press **Enter** or **Send**.

Press **Shift + Enter** or **Ctrl + Enter** (**Command + Enter** on macOS) to start a new line without sending. On a phone, the keyboard's Enter key sends too: use **+ → New line**.

If you usually write several paragraphs, turn on **Settings → Chat → Enter starts a new line**. Enter then adds a line to your draft. Press **Ctrl + Enter** (**Command + Enter** on macOS) or click **Send** when you're ready. The same keys work when replying or editing. This preference is saved on your device for every hub.

## Format your messages

You can style text with simple marks. Type this:

```
**bold**
*italics*
~~strikethrough~~
`code`
||spoiler||
```

What each one does:

- Two stars on each side make text **bold**.
- One star on each side makes text *italic*.
- Two tildes on each side cross the text out.
- One backtick on each side shows text as `code`.
- Three backticks on each side work the same way as one, so you can paste text that has a backtick in it.
- Two bars on each side make a **spoiler**. It stays hidden until someone clicks it. Click again to hide it.

To turn formatting off, go to Settings → Chat and switch off **Format messages**. It is on by default.

## Pin your regular text nodes

Choose **Pin this text node** from the node's menu. In an open chat you can also find it in the **Hub menu** (☰ over the chat) under **Text nodes**. Pinned nodes appear first in the text-node list and in **Go to text node**, where each has a **Pinned** label. The hub's order is kept within each group.

Use **Alt + Shift + Down** or **Next pinned text node** to cycle through your pins. To remove one, open it and choose **Unpin this text node**. Pins are saved in this hub's encrypted workspace on your device.

## Give docked chat more space

Open the **Hub menu** (☰ over the chat), then **Chat panel options**, and choose **Move panel left** or **Move panel right**. Under **Settings → Appearance → Panel layout**, adjust **Docked chat width** for wide windows or **Stacked chat height** for narrow ones. For example, you can keep chat slim beside a screen share on a monitor and give it half the window on a phone.

FreeSpeak remembers both sizes on this device. The defaults are 300 pixels wide and 34% of the available height. When chat and screen sharing share a dock, they use the same column. With panels on opposite sides, FreeSpeak limits their size to keep the hub visible.

## History

Settings → Chat → **History** has two settings:

- **Keep chat history on this device (days, 0 = keep all)**: older messages are removed from this device's message logs when FreeSpeak starts. Messages saved before 0.3.0 have no date and are kept.
- **Chat lines kept in memory per conversation**: how far back you can scroll while FreeSpeak runs. 5000 by default.

## Reply, edit and delete

Hover over a message to see its actions at the right of it:

- **Reply**: answer that message. Your reply shows a short quote of the message it answers.
- **Copy**: copy the message's text, without formatting marks.
- **Edit**: change a message you sent. Edited messages show "(edited)".
- **Delete**: remove a message for everyone. Click **Delete**, then **Delete for everyone?** to confirm.

Edit only appears on your own messages. Delete appears on your own messages, and on everyone's messages if your role has the **Delete messages** permission in that node. See [Nodes and roles](rooms-and-roles.md).

Clearing all the text while editing does not delete the message: use **Delete** for that.

Handy keys:

- **Esc** cancels an edit or a reply.
- **Up arrow** in an empty message box edits your last message.

> Delete removes the message for everyone in the hub whose app has it. People still on an older version of FreeSpeak, or in a hub whose host has not updated, may keep seeing the original or the old text of an edit.

## Emoji and stickers

- Press **Emoji** next to the message box to open the picker. It has search, recent emoji and skin tones.
- Type `:` and a name, like `:smile`, then press **Tab** to complete it.
- Stickers are in the same picker. To keep a sticker someone sent, right-click it and choose **Add to my stickers**.

FreeSpeak draws all its emoji and stickers itself. Nothing is downloaded.

## Reactions

Hover over a message and click the small smiley at the right to **Add a reaction**. Click a reaction that is already there to add yours, or click your own again to take it back.

## GIFs

Press **+** next to the message box and choose **GIFs**.

- **My library** holds GIFs you imported. Import a file, or paste or drag a GIF into the chat. Star your favourites.
- The host may also share a GIF pack.
- Online search with GIPHY is **off** by default, because it sends your search words and IP address to GIPHY. To use it, see [Privacy and security](privacy-and-security.md).

## Send a file

- Press **Attach** and pick a file, or
- Drag a file onto the window.

The host sets the largest file allowed (100 MiB by default).

## Receive a file

Settings → Chat → **Files other people send** decides what happens:

- **Take pictures, ask for the rest** (default): pictures up to 8 MiB show in the chat by themselves. Other files wait for you.
- **Ask every time**.
- **Take everything**.

In a node that shows older messages, pictures and files are there for you also when you were away or joined later, and when their sender has left: the host keeps them, encrypted. Elsewhere a file comes from its sender, who has to be connected.

A file you have not accepted is not stored on your device. Press **Accept** to receive it or **Decline** to refuse it. When it has arrived, press **Save** to keep it somewhere of your choosing. On the device hosting the space, received files are removed from FreeSpeak's data folder after 7 days by default.

Files taken without asking (pictures, or everything under **Take everything**) have a limit too: 2 GiB in all, and a quarter of that from any one person. Past it, new ones are refused until old ones are removed. A file you accept yourself is always taken. A host can change both numbers for the files its members send it (`received_files_max_bytes` and `received_files_days` in `host-settings.txt` in its data folder; 0 means no limit).

> A file marked **program** can run code on your computer. Open it only if you trust who sent it. Programs sent by bots are blocked.

## Links

Links show their real web address. Look-alike addresses get a warning. Link previews are off by default; see [Privacy and security](privacy-and-security.md).

## Bot commands

If the hub has bots, type `/` to see the commands they offer. See [Bots](bots.md).

## Unread messages

A text node with new messages shows a count next to its name. Friends with unread messages show a mark on the rail.

## Drafts and saved messages

Unsent text is kept per conversation. The draft and your saved-message references are sealed on this device. Use **Save message** in a message's actions and switch **Find messages** to **Saved** to return to it. When a message is deleted or is no longer in the local history, its reference does not show a copy of its text.

Find can also show attachments. Use the sender and date filters to narrow the messages or attachments held on this device.

## Chat settings

In Settings → Chat you can also turn on or off:

- **Show timestamps** (on by default)
- **Compact message list**
- **Show pictures in the chat** (on by default)
- **Play animated GIFs** (on by default)
- **Reduce motion**: keeps animations on their first frame
- **Sounds**: see [Notifications and sounds](notifications.md)
