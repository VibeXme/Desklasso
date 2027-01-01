# Security and protocol

What Desklasso 8 does, taken from its source code. File names point to the code that does it. Known limits are listed with the rest, not left out.

## Two computers, one room

A host opens a room for up to four guests. Every guest goes through the same steps:

1. **Find the host.** The invite link carries the host's address card (its public key and how to reach it) and a random 32-character room key. A short code is only a lookup for that address card, and the lookup never gets the room key (`public_invite` in `net/hybrid.rs`).
2. **Encrypted handshake.** QUIC with TLS 1.3, through the iroh library.
3. **Permission.** The room key, a one-time link, or a yes from the person at the host (`accept_peer`).
4. **Direct path.** Both sides exchange addresses inside that encrypted connection and test them.
5. **Stream.** Over the direct path where one opens, over a relay otherwise.

## Encryption

| Path | Used when | Protection |
| --- | --- | --- |
| Direct link (`net/hybrid/raw.rs`) | A direct path opened: home network, mesh or internet | ChaCha20-Poly1305 for every packet. Each direction has its own key, made from 32 random bytes that only crossed the encrypted handshake. Repeated and old packets are refused (window of 1,024) |
| WebRTC (`net/hybrid/rtc.rs`) | No direct link, browser guests, relays | DTLS and SRTP. The certificate fingerprints cross the encrypted handshake |
| Legacy QUIC (`network.rs`) | Chosen by hand in Settings | TLS 1.3. Each side checks the other's certificate against a SHA-256 fingerprint |
| **Legacy Raw UDP** (`network.rs`) | Chosen by hand in Settings | **None.** For trusted networks only |

Test packets that look for a direct path carry an HMAC-SHA256 made with the same random keys, so a stranger can't answer one (`net/hybrid/setup.rs`).

## Who is checked, and how

- **The guest checks the host.** The invite carries the host's public key, and the handshake fails with any other key. The host makes a new key each time hosting starts.
- **The host checks the guest by what the guest holds:** the room key, a one-time link, or a person's yes. A guest's own key is new each time, so the host does not recognise a person by it. Names prove nothing either: a friend is let in with a one-time link that carries that friend's limits. The older connections have no such links, so friends get the full link there.
- **In legacy QUIC mode both sides pin certificates.** Each side's certificate must match the fingerprint it was given beforehand. A guest with only a code gets that fingerprint from the lookup server, so there the server has to be trusted.
- **Matching numbers.** When someone joins with only a code, both screens show six digits that each side works out from their own encrypted connection. If someone sits in between, the numbers differ. Compare them before you allow anyone.
  - *Limit:* someone who runs the code lookup and has a lot of computing power could force a match. A full link has no such gap.
- **One-time links** end after the time you choose and belong to the first guest who uses them, until hosting ends.
- **After you remove a guest,** everyone who wants to join needs your yes, also with the full link.

## What a guest may do

The host checks permissions on its own computer, for each guest: mouse, keyboard, controllers, and changing the shared screen. A changed guest program can't give itself more. A file only arrives after the person it was sent to accepts it. The shared clipboard is one switch, off until you turn it on. Text chat is open to every guest. The host can take control back at any time (Ctrl+Shift+Backspace on every desktop system).

## Guests in a browser

The host serves a small page from its own computer. Browsers allow pointer lock, controllers and the clipboard only on `https` pages, so the page comes through a temporary Cloudflare address (`internet.rs`, `net/hybrid/web.rs`). The address opens when you make a browser link and closes when hosting ends.

- **Picture, sound and input do not go through Cloudflare.** They go directly between the browser and the host, encrypted by WebRTC.
- **Cloudflare carries the page and the first handshake, and can read both.** Whoever controls that address could change the page and take the guest's place. You trust Cloudflare here in a way you don't with the app. For anything sensitive, use the app on both sides.
- **The six digits are weaker here.** The host picks them and sends them to the page. They tell two waiting guests apart; they don't prove that nobody is in between.
- The key sits behind the `#` in the link, which browsers don't send when they load a page. The page sends it when it joins.
- The page loads nothing from other sites. Other websites can't use its connection, since the host checks where a request comes from.
- Browser guests follow the same permissions, approval and one-time rules as app guests, in the same code.

## Relays

A relay passes packets it cannot read. What it does see: both IP addresses, times and amounts of data.

| Relay | When |
| --- | --- |
| iroh's public relays (n0) | To find each other, and for streams with no other way |
| Your own TURN service (Cloudflare, Metered, Turnix) or `desklasso-relay` | When you set one up on the host |

`desklasso-relay` needs a shared secret unless it runs with `--open`. Tries per address are limited, and `--max-mbps` limits what one host may use. It never looks inside a packet (`relay-server/`). **Direct only, never relay** turns relays off.

## Packet priority (QoS)

Off unless you turn it on in Settings, Network. Routers and Wi-Fi can then see which packets are urgent, and nothing else about them. The code is in `src-tauri/src/qos.rs`.

| | Voice, input, control | Picture |
| --- | --- | --- |
| Linux, Android | DSCP 46 (EF) | DSCP 34 (AF41) |
| Windows, as administrator | 46 (EF) | 34 (AF41) |
| Windows otherwise | 56 (CS7), fixed by qWave | 40 (CS5), fixed by qWave |

- One iroh connection carries voices, a stream's sound, chat and files, so all of it counts as voice. So do the two legacy protocols. On Windows a mark belongs to a whole connection, so a host's own control packets go out with the picture's mark.
- Relayed packets are not marked.
- A new connection is measured for 5 seconds before its packets are marked. If it gets clearly worse in the 30 seconds after that, Desklasso offers to turn marking off, or does so itself if you chose that.

To see the marks, capture on the sending computer's network card, or better on the receiving one, as routers may remove them:

```bash
sudo tcpdump -ni any -v 'udp and (ip[1] & 0xfc == 0xb8 or ip6[0:2] & 0x0fc0 == 0x0b80)'
```

That shows EF. For AF41 use `0x88` and `0x0880`. In Wireshark the display filter is `udp && (ip.dsfield.dscp == 46 || ipv6.tclass.dscp == 46)`, with 34, 56 or 40 for the others. Nothing of Desklasso's may match once QoS is off.

## What Desklasso connects to

No analytics, no crash upload, no usage counters. These are all the outside services in the code:

| Service | Why | When |
| --- | --- | --- |
| STUN servers: Cloudflare, Google, Twilio | To learn this computer's public address | Hosting or joining |
| iroh relays and address lookup (n0) | To find the other device | Hosting or joining |
| Desklasso's code lookup | To turn a short code into an address card | Codes |
| Cloudflare tunnel | Browser guests and internet links | When you make such a link |
| GitHub | Updates | At start and now and then; can be turned off |
| Google Firebase and Google sign-in | Account and settings sync | Only signed in |
| The relay provider you chose | Relaying, and its remaining free amount | Only when set up |

See [PRIVACY.md](PRIVACY.md) for what each of them receives.

## Secrets on the computer

- **Windows:** the device key, relay keys and sign-in token are sealed for your Windows user (DPAPI).
- **Linux:** files that only your user can read, without further encryption.
- **Relay keys you sync** are encrypted on your device with a key made from your Sync PIN (PBKDF2-SHA256), before upload.

## Reports and tests

`--self-test` lists the system, graphics cards, encoders, how the screen is captured and, on Linux, missing packages with the command that adds them. On X11 it also records the screen for a moment to try the encoder. It prints to the terminal, saves nothing and sends nothing.

`--benchmark` films this screen for eleven seconds (on Wayland a test picture), streams it to itself and prints times. The pictures never leave the program.

**Copy diagnostics** makes a text report and puts it on the clipboard. Before that, `report.rs` replaces every IP and MAC address, invite, code, key, web address, email address, computer name, user name and home folder. Nothing is sent. Read it before you post it.

## Updates and downloads

- The updater takes files only from this project's GitHub releases, over HTTPS, and checks size and SHA-256 (`updater.rs`). That catches damaged files. It does not protect against someone who controls the GitHub account.
- Each release from version 8 has a `SHA256SUMS.txt`. In the folder with your download: `sha256sum -c --ignore-missing SHA256SUMS.txt`. In PowerShell, compare with `Get-FileHash .\Desklasso-Setup.exe`.
- Windows files are not signed yet. [SIGNING.md](SIGNING.md) says what is prepared.

## Reporting a problem

Please don't open a public issue for a security problem. [SECURITY.md](SECURITY.md) says how to report it privately.
