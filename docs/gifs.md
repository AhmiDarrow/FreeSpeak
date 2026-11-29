# GIFs

FreeSpeak has two ways to find a GIF: your local library, and online search
through GIPHY. The library never leaves your device. Online search is off
until you turn it on.

## Local library

The GIF picker (the GIFs button under the message box) shows your own
library and any pack the host of the hub has curated. Import a file, or
paste or drag one into the chat. An import must be a real GIF of at most
8 MiB that FreeSpeak can decode; a renamed or broken file is refused. You can
star favorites and remove GIFs from your own library.

## Online search with GIPHY

Online search sends your search words and your IP address (or your proxy's)
to GIPHY, a third-party service. Because of that it is off by default, and
four things must all be true before FreeSpeak contacts GIPHY:

1. You turned on **Enable online GIF search with GIPHY** in Settings > Chat,
   under Privacy, where the warning is shown.
2. You chose a route: **Direct** (GIPHY sees your IP address) or **My proxy**
   (the GIF search proxy, or else the HTTP proxy for opt-in features; for
   example `socks5h://127.0.0.1:9050` for Tor). Searching through the host is
   not available yet.
3. You saved your own GIPHY API key.
4. The hub's host allows online GIF search (Settings > Host, off by
   default). In a direct message, or in a hub you host, there is no other
   policy to follow.

When any of these is missing, the GIPHY tab of the picker says which one and
sends nothing.

### Getting a key

FreeSpeak has no service of its own and ships no API key. To get a free one:

1. Sign in, or create an account, at
   [developers.giphy.com](https://developers.giphy.com/dashboard/).
2. Choose **Create an App**, pick **API**, and give it a name.
3. Copy the API key and paste it in Settings > Chat > **Your GIPHY API key**,
   then **Save key**.

A new key starts as a rate-limited beta key, which is plenty for one person.
Each user uses their own key; do not share a key in a public place.

The key is stored on this device only, in `giphy-key.bin` in the data folder,
encrypted with your local identity the same way the update token is. It is
never written to `settings.txt`, and it is sent only to GIPHY's API. **Remove
key** deletes the file.

### What is sent

- Search: `https://api.giphy.com/v1/gifs/search` with your key, the search
  words, the page (`limit`, `offset`) and the content rating. Trending: the
  same at `/v1/gifs/trending` without search words.
- Thumbnails: small still GIFs from GIPHY's media hosts, for the results you
  see.
- The GIF you pick, from GIPHY's media hosts.

Nothing else. FreeSpeak sends no analytics or "pingback" requests, no random
user id, and strips GIPHY's tracking query strings from media addresses.
Requests are https only, run off the window's thread, and are time-limited
and size-capped (2 MiB for a page, 1 MiB for a thumbnail, 8 MiB for a GIF).

### Content rating

Every request carries GIPHY's `rating`: G, PG, PG-13 (the default) or R. Pick
it in Settings > Chat.

### Sending

When you pick a result, your device downloads the GIF (the largest rendition
under 8 MiB), checks it exactly as a library import is checked, and sends it
end-to-end encrypted like any other GIF, as `giphy-<id>.gif`. No GIPHY link
is sent, so the people you send it to never contact GIPHY.

### Attribution

Results are labeled as coming from GIPHY, and the picker shows "Powered by
GIPHY" as GIPHY's API terms require.

## Tenor

Tenor is not offered. Google stopped issuing Tenor API keys on 2026-01-13 and
shut the Tenor API down on 2026-06-30.
