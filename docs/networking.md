# Reaching a hub from anywhere

A hub lives on the host's computer. Members anywhere in the world reach
it in one of four ways. An invite carries every route that works, separated
by commas, in the order below. A device tries them side by side, each a
quarter of a second after the one before, and keeps the first that answers
with the host's signed greeting, so a route that leads nowhere barely
delays the one that works.

1. **The host's address on its own network**, for people in the same house
   or office.
2. **The host's IPv6 address.** IPv6 has no address translation: a
   computer's global IPv6 address is reachable as it is, if the router's
   firewall lets the traffic in. The host listens on IPv6 as well as IPv4
   (same port). A hub open to the internet (below) puts its global address
   in invites and, when it may ask the router, asks it (UPnP IGD v2,
   `WANIPv6FirewallControl`) to let TCP and UDP to that port in. A hub for
   this home network only does neither: some routers let anyone reach a
   global IPv6 address, so it is not handed out. Many mobile networks and providers that share IPv4 addresses give
   every device IPv6, so this often works where a forwarded port cannot. The
   address is checked every minute, since computers change temporary IPv6
   addresses, and the opening follows it.
3. **The host's public address.** While the hub may ask the router (Friends
   over the internet in the app; `freespeak-server` unless `--no-router`),
   the host asks it to forward port 7420 (TCP and UDP) to it, by UPnP or
   NAT-PMP, which most home routers support, and learns its public address
   from the router. Nothing to set up. Voice goes straight over UDP. Only
   the default gateway counts as the router: where the system does not say
   which device that is, no answer to the UPnP search is taken.
4. **A relay** (`relay://host:port`), for everyone the others cannot
   serve: a host on a mobile network, behind a provider's shared address
   (carrier NAT) without IPv6, or behind a router or firewall that does not
   open ports.
   The host keeps one connection out to the relay; a member connects out to
   it too, and the relay joins the two. Neither side needs an open port.
   Voice crosses a relay inside the session's connection.

Settings > Host > "Reaching this hub" shows which of these work right now.
The invite on screen is made again when it is opened if the routes changed
since (the router or relay answered after the hub opened), and the share
panel warns when an invite has only this network's addresses.

A member keeps the routes the host lists in its settings (the last `routes=`
line of the host policy, sent on every sign-in and whenever the routes
change), ahead of those it knew. So a phone that joined at home, with an
invite made before the port or relay was open, comes back over mobile data
later. A route to an unspecified, broadcast, multicast or link-local
address, or to the member's own device (unless the host is on it), is not
kept. Once the host lists a way in from outside again, the routes it no
longer lists are dropped. When
no route answers, the member is told whether its routes were all on the
hub's own network, and what the host can do about it.

## Home network only, or friends over the internet

Each hub has one switch, **Friends over the internet** (Settings > Host >
"Reaching this hub"). A new hub starts with it off.

- **Off (a family hub):** the hub works on this home network only. FreeSpeak
  asks the router for nothing and nothing on the PC is open to the internet
  for it. Invites carry only this network's addresses (no IPv6 address), and
  the share panel says "works on this home network only". A hub's settings
  are saved before it first opens, so it never starts with anything open.
- **Turned off later:** the router's forwarding and any IPv6 opening are
  taken back at once, the public and IPv6 routes leave the invites, and
  members connected through this PC's relay are let go within a second or
  two; nobody new gets in that way.
- **On:** the first time, a popup says what opens (the relay's port and the
  hub's port), who can connect (anyone can knock; only people with an invite
  get in), what they can see (only encrypted traffic), that the router or
  provider may still block it, and how to turn it off. The host chooses
  "Allow friends over the internet" or "Only my home network".

### This PC's relay

The app runs one relay for every hub it hosts for friends over the internet:
one port (7430 unless changed), however many hubs. It is the same relay as
`freespeak relay`, run inside the app, with two differences:

- it takes registrations only from this machine and only for this app's own
  key, so it never carries anyone else's hubs;
- each hub registers its own slot (a hash of the key and the hub's space id),
  and its relay route names that slot: `relay://203.0.113.7:7430/<slot>`. All
  of one app's hubs sign with the same key; the slot keeps them apart, and a
  member still checks that the greeting is signed by the key in its invite.

The router is asked to forward the relay's port, TCP only (UPnP or NAT-PMP,
its own switch), or the host forwards it by hand and enters the public
address.
"Reaching this hub" shows whether people outside can reach it, the hubs on
it with how many are connected through it, and a button per hub that
disconnects everyone in it (they reconnect; removing one person is in the
member list). Turning a hub's switch off takes it off the relay; when no hub
needs the relay, it stops and the router's forwarding is taken back.

Invites then carry, in this order: this network's address, the IPv6
address, the hub's own forwarded port (if any), this PC's relay, a relay
someone else runs (if set).

**Inviting:** Share invite or Copy invite works from anywhere (email, any
app); the friend pastes it into Join with invite, on a PC or a phone. For a
phone in the room, the first QR code is a link that opens only on this home
network. "Show a code for a phone on another network" shows a QR code of the
invite itself, which FreeSpeak on a phone opens from anywhere; a camera that
does not know FreeSpeak may offer a web search instead, which the friend
should refuse.

**What nobody on this PC can fix:** when the network refuses outside
connections (the router will not forward, the provider shares one address
among many homes, and there is no IPv6), nothing on the host's PC can open
it. FreeSpeak says "people outside your network can't reach you" with what
to do: forward the port by hand, ask the provider for a public address, or
use a relay someone else runs on a machine the internet can reach (the Relay
field below the switch).

**Voice** rides the session's own connection through a relay (no UDP),
which adds the relay's distance to the delay. On this PC's relay that is no
extra distance at all; directly reached hubs (LAN, IPv6, forwarded port)
use UDP when it gets through.

## What a relay can and cannot do

A relay is a small program anyone can run on any machine the internet can
reach (a home server with an open port, a cheap rented server):

```
freespeak relay --allow <host fingerprint>[,<another>]   # listens on 0.0.0.0:7430
freespeak relay --allow-file hosts.txt                   # one per line, # for comments
freespeak relay --open                                   # any host at all
```

A relay carries only the hosts it is told to: each by its fingerprint (as
`freespeak host` prints it) or its public key, in hex. `--open` carries any
host that signs in, which makes it usable by anyone to reach a program
behind a firewall; it says so when it starts. Each joined member's traffic
is held to 8 MiB a second each way. `freespeak-server relay` takes the same
options.

A host adds it in Settings > Host > Relay, or with
`freespeak host --relay relay.example.org:7430`. Each hub registers in its
own slot there, as on this PC's relay, and invites name it
(`relay://relay.example.org:7430/<slot>`).

The relay does not need to be trusted:

- It cannot read anything. What crosses it is the host's signed greeting,
  then a channel encrypted between the device and the host
  (ChaCha20-Poly1305, keys from a secret only the host can open), and inside
  that the group's own end-to-end encryption.
- It cannot pose as the host. A device checks the greeting's signature
  against the host key in its invite before it sends anything.
- Nobody can register at a relay as another host: the relay asks the host
  to sign a fresh challenge with its identity key, together with the slot
  and the relay address the host dialled. A relay a host uses cannot pass
  that proof on to register the host at another relay. So a relay reached
  at an address other than its own (a port forwarded to it, a container)
  must be told that address: `--public 203.0.113.7:7430`.
- What a relay answers when it refuses is never shown as it is: the member
  and the host see one of the reasons a relay gives.

What a relay does see: that a host with a given key is connected, when
members connect to it, from which addresses, and how much traffic passes.
It does not see the host's own settings: members are sent the host's policy
without where the host listens, its relay, its logging or the ban list.
It can also refuse to pass traffic. Use a relay you or someone you trust
runs; a hub can change relays at any time, and any relay works.

The relay tells the host which address each member came from, as a direct
connection would. The host uses it only to hold each address to its own
share of the places for connections that are still joining, so one machine
flooding the relay cannot keep everyone else who comes that way out.

## When the router cannot help

The host says so instead of handing out an address that does not work:

- **"Your provider shares this connection's address"**: the router's own
  public address is private or in the shared range of carrier NAT
  (100.64.0.0/10). Opening a port there reaches nobody. Use a relay.
- **"Your router did not open the port"**: no UPnP or NAT-PMP router
  answered, or it refused. Use a relay, or forward TCP and UDP port 7420 to
  the host on the router by hand and put the public address in
  Settings > Host > Advanced > "Advertise address".

For IPv6 the host says whether the router opened its firewall, or that its
IPv6 firewall is off, or that this could not be confirmed (no UPnP router,
or one without IPv6 firewall control). An unconfirmed IPv6 address still
goes into invites: it works wherever the router lets traffic in, and costs
nothing where it does not.

A forwarding or firewall opening the host asked for lasts an hour and is
renewed while it is wanted. It is removed when its switch goes off and when
the hub closes; quitting waits up to 3 seconds for the router to hear that.
After a crash it runs out within the hour. A router that keeps only
forwardings with no end is not given one: it counts as not opening the port.

## Firewalls

The Windows installer opens port 7420 (IPv4 and IPv6) for private networks
when it is run for all users. On a public network, or a per-user install, Windows asks the
first time the hub opens; a relay someone else runs works either way, because
the host only makes outgoing connections to it.

This PC's own relay (friends over the internet) takes connections in, so the
installer also adds "FreeSpeak relay (TCP)": TCP port 7430, private networks
only, for the installed FreeSpeak.exe only. A relay port changed in Host
settings needs a firewall rule of its own, or Windows asks the first time
someone connects. Uninstalling removes the rules.
