# Joining a hub

To join someone's hub, you need an **invite** from its host. An invite is a long piece of text that starts with `freespeak-invite:`.

## Join with an invite

1. Copy the whole invite the host sent you.
2. On Home, press **Join with invite**.
3. Paste the invite into the box.
4. Press **Join**.

FreeSpeak connects to the host and opens the hub. It also appears under **Hubs you've joined** on Home.

> The Join button stays grey until FreeSpeak recognizes the invite. An invite token starts with `freespeak-invite:`. If it does not light up, check that you copied the whole invite.

Links that start with `freespeak://join/` or `freespeak:` work too. FreeSpeak turns them into a normal invite for you.

## Share an invite link

Open a hub you host and choose **Invite** in its **Hub menu**. Set **Invite link expiration** to your hub
default, 1 hour, 1 day, 7 days, 30 days, or **Never**. Choose **Copy invite link** or
**Share invite link**. Older builds show **Copy permanent invite link** for a link
with no expiry.

Recipients can paste the link into **Join with invite**. On Android, opening a supported
link also fills the invite for them to review.

Expiring links use your hub's limit for new invites. Links set to **Never** have unlimited
uses. **Revoke all invites** revokes previously shared links and codes.
If your hub's network address or relay changes, copy a new link that includes the current address.

## Check the fingerprint

After you join, FreeSpeak says: "Connected. Compare the host fingerprint and safety number with the host."

This check makes sure you reached the real host, and not someone in between.

1. Press the **Safety number** chip in the bar above the chat.
2. Read the **Host fingerprint** and **Group safety number** with the host, by phone, in person, or over another app you already trust.
3. If they match, you are safe. If they do not, leave the hub and ask the host for a new invite.

> A nickname is only a label. The fingerprint is what proves who someone is.

## Coming back later

You do not need the invite again. On Home, find the hub under **Hubs you've joined** and press **Rejoin**. You can also click its tile on the rail at the left.

## Leaving a hub

1. On Home, open the **···** menu on the hub's card.
2. Press **Leave**.
3. Confirm with **Remove**.

This only changes what is stored on your device. There is no server to tell.

You can also **Rename** a hub from the same menu. The new name is only shown on your device.

## If joining does not work

- **"Paste an invite first."**: the box is empty.
- **The host is offline**: the host's computer must be on with FreeSpeak running. Ask them to check.
- **It keeps saying Connecting… or Reconnecting**: the host may need a relay or an open port. Send them to [Hosting a hub](hosting.md).
- **The invite is old**: invites expire (after 7 days by default) and have a limited number of uses. Ask for a new one.

More help is in [Troubleshooting](troubleshooting.md).

## When the connection drops

If your connection to the host breaks, FreeSpeak tries again by itself. The bar above the chat shows "Reconnecting, try 2" and so on, then "Reconnected" when it is back. You do not need to do anything.
