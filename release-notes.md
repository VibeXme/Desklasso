## Desklasso 8.7.1

- An account sign-in that is no longer valid no longer shows "Firebase error: TOKEN_EXPIRED" again and again. Desklasso tells you that it has expired and lets you sign in again. On 8.7.0, press Sign out in Settings > Account and sign in again.
- New and off unless you turn it on: "Quality of Service (High Packet Priority)" in Settings > Network asks your router and Wi-Fi to send Desklasso's voice, input and stream packets first. Some routers and providers drop or slow down marked packets. Desklasso then warns you, or turns it off by itself if you choose that.

Checked in automatic tests only. We have not seen the new sign-in message with a really expired sign-in, and packet priority has not been tried between two homes. Invite links did not change.

## Desklasso 8.7.0

**Less waiting on the host's PC, and you can see where the delay comes from.** Checked in automatic tests on one Windows PC, not yet between two PCs, on a real Linux PC or on a phone. If something got worse, please report it.
- Windows hosts: the mouse pointer is drawn into the picture on the graphics card. In our tests that takes 0.04 ms per picture instead of about 0.4 ms, without the pauses of up to 60 ms it had now and then.
- One guest with a slow connection no longer makes the host leave out pictures for everybody else.
- If the graphics card's encoder fails, Desklasso tells you that it uses the processor instead, and goes back to the graphics card when it can.
- Plugging in a controller no longer holds up the mouse and keyboard for a moment.
- Playing sound asks for no new memory while it runs, which leaves fewer chances for a crackle on a busy PC.
- "All measurements" in the stream menu and the diagnostics report show each part of the delay (capture, encode, network, smoothing, decode, drawing) and the sum. The capture time only shows when the host is a Windows PC with 8.7.0.
- Hosting through your own regional relay works again. The relay needs the new version from this release too.
- Many places that could close the app on something unexpected now handle it.

Invite links did not change, and 8.7.0 still connects with 8.6.0.

## Desklasso 8.6.0

- Voice chat stays clear when a screen share fills the connection. It used to slow itself down whenever packets got lost, so voices came late and with gaps. In our tests over simulated bad links, voices that came 0.6 to 0.8 seconds late now come 0.1 to 0.3 seconds late, and fewer words are lost on the worst ones.
- On a direct connection, a stream's sound and the voice chat inside a stream now travel apart from the video. Everyone needs Desklasso 8.6.0 for it. Through a relay they still travel together.
- Android: the microphone works in a voice chat when no stream is open. It always failed there before.
- Android: the microphone stays on while another app is in front. A notification shows that you are in a voice chat.

The Android changes have not been tried on a real phone yet. If your microphone still does not work, please report it.

Video and voices still share one internet connection. Keep the bitrate on Adaptive: Fixed does not lower the video to make room.

## Desklasso 8.5.0

**A new layout for voice chats, previews of shared screens, right-click menus, and a stream that keeps playing in a corner.** Checked in automatic tests and with two copies of the app on one Windows PC, not yet between two homes, on a real phone or on a real Linux PC.
- New layout: voice chat, friends and your own buttons (mute, deafen, share screen, settings, leave) in a side bar, and a panel on the right that you can close, with everyone's volume and connection.
- Stream previews: a small picture of a screen shared in a voice chat, refreshed every 12 seconds. Point at the name to see the program, size, frame rate and who may control, and press "Watch stream". Nothing is streamed to you before that. The sharer can turn it off with "Disable stream previews" in the voice settings. A screen shared from Linux shows these facts without a picture.
- Right-click almost anywhere for a menu: refresh, sound, sharing, more options, advanced and shortcut keys. Right-click a person for their volume. While you watch a stream, right-click opens its menu; while you control the other PC, hold Ctrl+Shift and right-click, because a normal right-click goes to that PC.
- Mini-player: keep watching in a small window inside Desklasso that you can move and resize, with its own mute, full size and leave buttons. Not on Android, and not with Linux's built-in player.
- Text chat in voice chats, with files, small pictures, replies, reactions, "is writing", mentions, links and coloured code. Everyone needs Desklasso 8.5.0 for it; the voice chat itself still works with 8.3 and 8.4.
- Stream volume from 0 to 200%, separate from people's voices.
- Shortcut keys: Ctrl+K jumps to anything, Ctrl+/ lists all keys, and Ctrl+Shift+F9 mutes your microphone, also from inside a game. The tray menu can mute too.
- While you share, choose for each guest: voice only, viewer or controller. Your own PC enforces it.
- New installations start with a plain dark gray look. Yours stays as it is.
- The new texts are in English only for now.

## Desklasso 8.4.0

**Joining from a browser is much easier, friends keep to the limits you set, and Desklasso is open source.** Checked in automatic tests and with Chrome's engine on one Windows PC, not yet on a real iPhone, in Firefox or Safari, or between two homes.
- Browser guests see what they may use: controller, mouse, keyboard, or only watching. If they can only watch, they can ask you for control, and you say yes or no.
- Browser guests can read and write in the chat.
- Someone who closed the tab can open the same link again. Before, it said the link was already used.
- Phones stay awake while they watch, and a phone that was locked connects again when you come back to it.
- The browser page says in plain words how good the connection is, and what to do when a browser or network can't join. The detailed numbers are one click away.
- On an upright phone, Back and Start no longer hide under the sticks.
- Friends join over the Auto connection with a link made for them alone, which carries the mouse, keyboard and controller limits you chose. Before, friends got the full invite link, which has no limits of its own. Older connection types still send the full link.
- Calls: a new ringtone that is easier to hear and stops the moment you answer. Whoever calls now hears it ringing too, and is told when nobody answers.
- The voice and chat panel beside a stream is tidier: one line for each person, their volume behind a button, large mute, deafen and leave buttons, and nobody is listed twice.
- The tray menu's "Copy Quick Invite Link" and "Toggle Hosting" work.
- Desklasso is now open source under the GPL-3.0. Code for an old sign-in service that nothing used is gone.

## Desklasso 8.3.1

**Voice chat any time, with or without a stream, one-click invites for friends, and notifications while Desklasso is in the background.** Checked in automatic tests and on one Windows PC, not yet between two homes or on a real phone.
- New Voice page: start a voice chat and send the link, or join one. Up to 8 people talk directly to each other. Everyone needs Desklasso 8.3.1.
- A proper call screen: a tile for each person in their own colour, a ring around whoever is speaking, connection bars, and one row of buttons for mute, deafen, sharing, settings and leaving. It fits phones and every theme.
- A volume from 0 to 200% for each person, push to talk or automatic. If someone's connection breaks, they come back by themselves. Your mute is remembered for the next voice chat.
- Friends can see and join a voice chat you started, and you can call a friend who is online. You can turn this off under the invite.
- "Share screen" in a voice chat: the others click Watch. Hosting for someone else stays private until you press it.
- Clearer voices: background noise and echo removed, volume evened out. Each can be turned off. Four quality levels up to 128 kbps; the normal one is now 96.
- Closer to the original voice on a good connection, and the first sound of a word is no longer cut off. Extra repair data is only sent when packets really get lost.
- The stream gets quieter while someone talks. Change how much, or turn it off, in the voice settings. Games running on your own PC are not lowered.
- Whoever watches from a voice chat can only watch until you allow more. They see "View only" and can ask for control; you allow it, refuse it or take it back with one click. Ctrl+Shift+Backspace takes it back from everyone.
- "New guests watch first" on the Host page does the same for normal invites and friends. It is off, so those work as before.
- The stream's Performance tab shows the voice chat's delay, lost sound and data use.
- Friends page: "Invite to my PC" starts hosting and asks your friend to join. "Call" asks them to a voice chat. Your friend needs 8.3.1 to see an invite to a PC.
- Notifications on Windows and Linux when Desklasso is not in front of you: a friend invites or calls you, someone wants to be friends, and someone is connected to this PC. Phones do not get them while Desklasso is closed.
- Voice chats have sounds of their own for joining, leaving, muting, deafening, sharing and being called. They play on the speaker you picked, and one switch turns them off.
- One kind of switch on every page, calmer texts, and friends in their own colour.
- A new installation starts with the original dark look, which is now also marked in Appearance.

## Desklasso 8.2.0

**A smoother and sharper picture, many new looks, and the old name VmaX is gone.** Checked in automatic tests, on simulated networks and on one Windows PC, not yet on real phones or real weak connections.
- New "Smoothness" choice in Settings: "Smoothest picture" hides most stutters on weak Wi-Fi and mobile data, but controls react a little later. On a simulated 5G link, stutters fell from 20-26 to 2-4 a minute. "Fast controls" stays the default.
- Sharper picture for less data when the host has an NVIDIA card: 22 to 35% less data in our measurements.
- 8 new themes, 11 ready-made looks, 6 backdrops, 2 fonts and a "Surprise me" button, with Undo for looks, pictures and CSS.
- The stream preview now shows the same bar, menu layout and touch controls you get in a stream, and fits on phones.
- Android: the picture can wait up to 100 ms for late frames instead of 50, which hides more stutters.
- Accent colours stay readable on light themes, and the accent you picked no longer changes when you open Appearance again.
- Windows: the program, its service and its start entry are now called Desklasso. The new setup also moves an installed copy out of the old VmaX folder. If you pinned the old icon to the taskbar, pin it again after that.
- Linux: the package is now called `desklasso` and replaces `vma-x`. The command is `desklasso`; `vmax` still works. On Arch, download the new PKGBUILD and `desklasso.install` together.
- Old invite links and look codes keep working.
- Versions up to 7.13.0 can't update to this one by themselves: download it once from this page.

## Desklasso 8.1.0

**Steadier sound, and a phone, tablet or laptop as an extra display.** Checked with simulated networks and a real browser on one Windows PC, not yet on real phones, Linux or bad Wi-Fi, and not yet with a second screen over a cable.
- Sound keeps playing when Wi-Fi loses packets. It is now compressed, and each packet carries a copy of the sound just before it. Update both sides for this.
- Playback follows the connection: a short wait on a calm network, a longer one on a shaky one. Long stops in the connection can still be heard.
- Guests in a web browser now hear the PC's sound. Before, they got none.
- Extra display (Windows host): a viewer's device becomes one more screen of the PC while it watches. Turn it on on the Host page. It replaces "Virtual display", and needs the free Virtual Display Driver and Desklasso running as administrator.
- Use a cable for it if you like: USB with USB tethering turned on for an Android phone or tablet, or a LAN, USB4 or Thunderbolt cable between two computers. An ordinary USB cable can't join two computers.
- With both a cable and Wi-Fi between two devices, Desklasso picks the cable.
- Voice chat recovers better from lost packets.

## Desklasso 8.0.0

**Friends can join from a web browser, without installing anything.** Checked in automatic tests and on one Windows PC, not yet between two real PCs.
- Browser guests: on the Host page open "One-time link", choose "Browser (no install)" and send the link. Made for Chrome, Edge, Firefox and Safari, also on iPhone, iPad and Mac. So far only tried in Chrome's engine. Your permissions, your approval and the link's end time work as they do for the app.
- Picture and input go directly to the browser guest. The page itself comes through Cloudflare, so use the app on both sides for anything sensitive.
- Ctrl+Shift+Backspace takes control back from every guest at once, on Windows and Linux.
- Linux on Wayland: push-to-talk and the overlay key can work while a game is in front. Your desktop asks once. Accented letters can be typed on Sway and Hyprland when `wtype` is installed. Not tried on real desktops yet.
- Connections: home, Tailscale, ZeroTier, WireGuard and internet addresses are tried at the same time, and more routers can open a port by themselves. One badge says which path is used.
- AV1 video is used first when both PCs handle it in hardware (Windows). Without it, nothing changes.
- Your friends' voices no longer come back to them through the shared computer sound when that output was picked by name, and on Linux with PipeWire.
- New speed test under Settings, General, Troubleshoot: streams your screen to itself and shows how long each step takes. In a terminal: `--benchmark`. `--self-test` now works on Windows too.
- "Copy diagnostics" gives one report with addresses, names, codes and folders removed.
- Your own relay is now called `desklasso-relay` and can have a speed limit. Your old settings keep working.
- This page now has `SHA256SUMS.txt`, and the files for WinGet, Arch and Flatpak in `Desklasso-Packages.tar.gz`.
- Versions up to 7.13.0 can't update to this one by themselves: download it once from this page.

## Desklasso 7.17.0

**Invite links you can tap in any chat, and a round of fixes for buttons and pop-ups.** Checked on test pages and in automatic tests, not yet between two real PCs.
- "Copy invite link" now copies a normal web link, so it can be tapped in WhatsApp, Discord and other chats. The page opens Desklasso, or offers the download. The secret part of the link stays in the browser and is never sent to our website. Treat the link like a password, as before.
- Windows and Linux: a notification tells you when someone wants to connect while Desklasso is in the tray or behind other windows.
- New "Check this network" button under Host options: shows whether others can reach you directly or will need a relay.
- Error messages now show on every page, also while you host or watch, and can be closed. Before, they were hidden at the bottom of one page.
- Requests from several people no longer cover each other's buttons.
- If the window has to reload while you host, the hosting page and its Stop button come back. An error on a page now shows a message with a Reload button instead of an empty window.
- When a stream connects but no picture arrives, you can ask for it again or disconnect.
- Desklasso remembers the monitor you share, "Match the viewer's screen" and full screen after a restart.
- "Reset all settings" asks for a second press. The copied room code shows again after two seconds.
- Phones: friend requests no longer squeeze the name, and small switches are easier to hit. In small windows the stream bar shows all of its numbers.
- Versions up to 7.13.0 can't update to this one by themselves: download it once from this page.

## Desklasso 7.16.1

**Better mouse control, and three new controls in the stream menu.** Checked on test pages and in automatic tests, not yet between two real PCs.
- Aiming on bad Wi-Fi: when packets with mouse movement get lost, the host now catches up on all of it. Before, losing more than about two in a row lost part of your turn. **Both devices need this version for it.** Mixing it with an older version still works.
- A click now always comes after the mouse movement before it, so it lands where you aimed.
- The desktop pointer reaches the host sooner: its position is sent up to 250 times a second instead of once per screen refresh.
- New on Windows and Linux, under Controls: "Locked mouse speed" from 25% to 300% for games that lock the mouse, and "Reverse scrolling".
- Windows now shows the app as Desklasso, not VmaX, in Task Manager and permission prompts.
- New "Type text" button: types the text you copied on the host, for places where pasting does not work. Each new line presses Enter.
- Versions up to 7.13.0 can't update to this one by themselves: download it once from this page.

## Desklasso 7.15.1

**Fixes the missing "One on each monitor" button on Windows.** Only the PC you watch on needs this update. The host needs 7.15.0 or newer for the monitor views.
- 10-bit H.265 video, which many NVIDIA hosts send, now plays directly on the graphics card. Before, Desklasso switched to its backup player, and that hid the button.
- After a playback error, Desklasso goes back to the graphics card by itself instead of staying on the backup player until you reconnect.
- When "One on each monitor" can't be used, the button stays visible, and the reason is written under it. The diagnostics report names the reason too.
- Versions up to 7.13.0 can't update to this one by themselves: download it once from this page.

## Desklasso 7.15.0

**The host PC needs this update for the monitor views and the smoother Wi-Fi, and your own PC needs it for the menu and the rotate button.** The Wi-Fi numbers are from our network simulator, not from real connections.
- See all of the host's monitors at once: choose "All screens in one picture" in the stream menu. The host must be a Windows PC, and it sends about twice the picture for two monitors.
- Experimental: "One on each monitor" puts the host's main screen on your main monitor and the next one on your next monitor. Both PCs need Windows and two or more monitors. Tried on one PC so far, not between two.
- New Rotate button in the stream menu. On Android it turns the phone's picture upright. The Linux app can't rotate a hardware-decoded picture yet.
- The stream menu on phones is one panel with named buttons instead of two rows of icons, and it no longer runs off the bottom of the screen. On a PC, screen and picture settings come first.
- Shorter freezes on shaky Wi-Fi: a fast line that has one bad second gets its sharp picture back in about 4 seconds instead of minutes.
- The mouse pointer now shows on host monitors that stand upright.
- Versions up to 7.13.0 can't update to this one by themselves: download it once from this page.

## Desklasso 7.14.1

**Better picture on connections with an uneven ping.** The numbers are from our network simulator, not from real connections. **The host PC needs this update for it to work.**
- The host no longer lowers the quality only because the ping jumps around while everything it sends arrives. A fast line with such a ping kept 20 Mbps instead of 8.
- A signal gap of about 0.2 seconds no longer pauses the stream or cuts a fast line to 1 Mbps. With short gaps every few seconds, a fast line kept about 13 Mbps instead of 4.
- On a line whose speed itself keeps swinging, the picture is sharper than before but can stutter more.
- Versions up to 7.13.0 can't update to this one by themselves: download it once from this page.

## Desklasso 7.14.0

**Much better on connections that lose packets.** The numbers are from our network simulator, not from real connections.
- Stronger repair: on a line that keeps losing packets, the host sends up to twice as much repair data, so fewer pictures have to be sent again. Visible stutters fell by about a quarter to a half on such a line, and by about a fifth on crowded 2.4 GHz Wi-Fi. **Both devices need this version for it, and it works on direct connections only.**
- The bitrate stays up: the host tests whether it causes the loss itself, and no longer lowers the picture when it doesn't. A fast line losing 12% of its packets kept 17 Mbps instead of 5.5. The host PC needs this version for it.
- The first contact between two devices is sent in quick copies, so a bad connection is less likely to cost you the direct link.
- A line that is both slow and loses packets can freeze slightly more than before.
- Versions up to 7.13.0 can't update to this one by themselves: download it once from this page.

## Desklasso 7.13.3

- Better picture on connections that lose packets: the host no longer mistakes lost video for a full line, which could cut a fast connection to 1 Mbps and pause the picture again and again. In our simulations a fast line losing 3 to 12% of its packets went from as many as 19 pauses a minute to 8 or fewer. **The host PC needs this update for it to work.**
- A pause to let the line empty now ends after a fraction of a second. Where the delay stayed high, it could freeze the picture for about 6 seconds.
- Heavy packet loss can still lower the picture quality a lot, and very slow lines can show a few more small stutters.
- The files named VmaX are gone. Versions up to 7.13.0 can't update to this one by themselves: download this version once from this page.

## Desklasso 7.13.2

- Shorter freezes when the connection drops out for a few seconds: the host no longer holds the picture back after the gap because of late replies, and one lost frame no longer freezes the picture until the viewer can be heard again. In our tests the freezing beyond the gaps themselves fell by about 30%. **The host PC needs this update for it to work.**
- The files named VmaX are only here so versions up to 7.13.0 can still update. A later release leaves them out.

## Desklasso 7.13.1

- Smoother on weak 2.4 GHz Wi-Fi and mobile data: about 40% fewer visible stutters in our tests, from the first second on, for up to 15 ms more delay on such links. Good connections stay as fast as before.
- Direct connections no longer fail when Wi-Fi loses one packet at the wrong moment.
- Linux viewers: when the graphics card's decoder fails or shows nothing, the picture goes on in software.
- Linux hosts: a graphics card whose encoder keeps failing is replaced by software encoding.
- Linux with NVIDIA's driver: no blank window at the start.
- Updates now use the files named Desklasso. The VmaX files are only here so older versions can update one last time; a later release leaves them out.

## Desklasso 7.13.0

**Nine new things, for hosts and viewers.** They are new and haven't been tried on many devices yet. Tell us if one doesn't work for you.
- Screenshots and recordings: save the stream you are watching, with sound, on your own device. Recordings are .mkv files.
- Point and draw: draw on the shared screen without taking control. Lines fade after a few seconds.
- Settings per game: each game can have its own bitrate, frame rate and on-screen controller. They are used by themselves when you start the game from the Games list.
- Wake up: start a sleeping PC of yours from the Connect page. Its network card must allow it, and from outside your home another of your devices has to be on there with Desklasso open.
- Hide this screen (Windows hosts): your monitor stays black while someone is connected. The Start menu and notifications can still show.
- Lock when guests leave (Windows hosts).
- Aim by turning the phone, on top of the on-screen controller. Turn it on in the controller's editor.
- On Android, the stream goes on in a small window over other apps, and the shared clipboard works for text.
- Pens keep their pressure, tilt and eraser on the host.

Drawing and pens need this version on both sides.

**Saved devices are gone.** Connect to people through Friends or an invite link instead. Your own signed-in devices still show up as before.

## Desklasso 7.12.0

**Desklasso now has a Chromebook version, for Intel, AMD and ARM models.**
- Watch and control your PC from a Chromebook that runs Android apps. The README explains how to install it.
- Show a Chromebook's screen: open Host, press Start hosting and allow the whole screen. Guests can only watch, without sound, because ChromeOS doesn't let apps do more.
- Sharing a Chromebook's screen is new and hasn't been tried on a real Chromebook yet. Some models may send a black picture.

## Desklasso 7.11.1

**The app's GitHub page is now called Desklasso too.** This version looks for updates there.
- VmaX and Rigloop 7.10.0 and older update to this version by themselves, and follow Desklasso from then on.
- Nothing else changed since 7.11.0.

## Desklasso 7.11.0

**Rigloop (VmaX before that) is now called Desklasso.** Another company already sells PC parts as Rigloop. It is the same app from the same maker, with the same logo.
- Updates arrive as before. Your settings, account, friends and invite links keep working.
- Hosts and guests can mix this version with 7.9 and 7.10.
- Files you receive are now saved in Downloads › Desklasso. Older ones stay in Downloads › Rigloop or VmaX.
- The website is now https://vibexme.github.io/Desklasso/. The old addresses lead there.

## Rigloop 7.10.0

**VmaX is now called Rigloop.** It is the same app from the same maker, with the same logo.
- Updates arrive as before. Your settings, account, friends and invite links keep working.
- Hosts and guests can mix this version with VmaX 7.9.
- Files you receive are now saved in Downloads › Rigloop. Older ones stay in Downloads › VmaX.
- The website and GitHub addresses have not changed.

## VmaX 7.9.1

- Linux hosts try other ways to read the screen when the first one sends no picture.
- Sending a file over a slow connection no longer ends the stream.
- The VmaX icon on Android now looks like the one on the PC.
- New overlay keys: F6 for FPS and ping, F7 for voices, F8 for everything.
- The game overlay sits a little lower, so it no longer covers VmaX's own bar.
- The empty grey box in Stream details is gone.

## VmaX 7.9.0

**Share with the other side** (host and guest need 7.9.0)
- Shared clipboard for text and pictures between computers. It is off until you turn it on.
- Drop files on the stream to send them.
- Show your game list to the people in your stream.

**Joining**
- One-time links: choose what the guest may do before you send one.
- When someone joins with a code, both sides see a number to compare.

**Streaming**
- A virtual screen in the viewer's size on Windows. It needs the free Virtual Display Driver.
- Leave chosen apps out of the stream's sound.
- AV1 works in auto rooms when both graphics cards support it.
- Viewers use the real refresh rate of their screen on Windows and Linux.

**Linux**
- Hosting keeps going when the screen changes or locks.
- Watching in H.265 where the graphics card supports it, with H.264 as the way back.
- Push-to-talk and Ctrl+Shift+O work inside games on X11. On Wayland, VmaX must be in front.

**More**
- Push-to-talk, and more choices for the game overlay.
- On phones: pinch to zoom, and tap with three fingers for right-click.
- Spanish, Portuguese, French, German and Hindi.
- A new name or picture now reaches your other devices.
- Easier to read labels in the light themes.

## VmaX 7.8.3

**Chat** (everyone needs 7.8.3)
- Names and profile pictures show beside messages and in the people list.
- Adding photos and files works when VmaX runs as administrator.

**Game overlay**
- A small see-through panel over your game shows who is talking, new messages, FPS and ping. Turn it on with the screen button in the chat panel. Games in exclusive fullscreen cover it.

**Streaming** (update the host)
- When other traffic causes the delay, the picture no longer stays at low quality.
- A connection too weak for a clean 60 FPS gets a steady 30 until it recovers.

**Mouse**
- The wheel scrolls whole steps in games when Windows display scaling is above 100%. Update the viewer for this.

## VmaX 7.8.2

**Streaming**
- On a connection with a long delay the host no longer pauses the picture again and again. Update the host for this.

**Keyboard**
- Alt+Tab and Win go to the host again by themselves after a connection drop or when the window comes back to the front. Update the viewer for this.

## VmaX 7.8.1

**Joining**
- After the host removed a guest, others often couldn't join. The viewer now waits while the host decides, and a try that was given up no longer blocks the next one.

## VmaX 7.8.0

**Steadier on slow Wi-Fi**
- The frame rate comes before sharpness: VmaX stops filling a slow connection with repair packets and stops climbing back to a bitrate that just failed.
- Short stalls on Wi-Fi and 5G are smoothed out, and a direct stream keeps going when a phone changes from Wi-Fi to mobile data.

**Host screens** (host and guest need 7.8.0)
- Guests can ask to change the screen you share. You allow it or not, for each guest. Your own account switches freely.

**Chat and voice**
- Choose your microphone and speaker, and how loud each person is.
- Messages show the time, and web links can be opened.
- Fixes for the noisy microphone on Android.

**Stream controls**
- The panel has three tabs: Performance, Stream and Controls. Put it on the left or the right.

**Look**
- Manga Ink is redrawn as a printed page, there are more looks, and buttons press down.
- New: button depth and stronger contrast.
- On phones the stats are no longer cut off and the buttons fit on one row.

## VmaX 7.7.0

**Talk and share in the stream** (everyone needs 7.7.0)
- Chat, files up to 1 GB and voice chat with everyone in the stream. Use headphones for voice.

**Control**
- Guests share the keyboard and mouse one at a time. Turn it off with "One at a time".
- Second and later guests can use the keyboard and mouse.
- Removing a guest works, and they need your OK to come back.
- Alt+Tab and the Windows key go to the host by themselves. Esc twice gives them back.
- Clicks land where the pointer is, and Num Lock and Pause work.
- Yes/No admin prompts: turn this on once on the Host page. If you already had the service, press Update service in Settings.

**Connection**
- When the stream itself causes packet loss, VmaX finds a rate the connection can carry.

**Look**
- Four new looks and backdrops, text size, fonts, compact spacing, saved looks and look codes to share.
- Shorter texts, VmaX settings first, and clearer errors for profile pictures.

## VmaX 7.6.0

**Admin Console**
- Admins can block and unblock accounts from friends, with a reason the person sees, and rename accounts.
- Totals show accounts, VIPs, blocked accounts and admins.
- The owner can add and remove other admins.
- These need the new `firebase/firestore.rules`. Setup steps are in `SETUP.md`.

**Fixes**
- The search icon no longer covers the text in search boxes.

## VmaX 7.5.0

**Smoother on weak Wi-Fi**
- Windows and Linux viewers can now buffer up to 80 ms when Wi-Fi is bad, so far fewer late frames show as stutter. A clean connection gets no extra delay.
- Lost video packets are asked for sooner, on every device.

**Linux**
- The Linux viewer now smooths out uneven Wi-Fi like the Windows one. Before, every frame was shown the moment it arrived.
- After a lost frame it waits for a fresh picture instead of showing a broken one.
- The stats bar shows the real CPU use of a Linux host.

**Settings, looks and controller**
- Settings are grouped into Streaming, Connection and VmaX, with fewer tabs.
- Themes and backdrops were redrawn, with easier to read text and a new Umber theme. Custom colours now apply.
- The on-screen controller editor has undo, arrow-key nudging, a size slider and a warning before you lose changes. You can also open it from Settings.

## VmaX 7.4.0

- **More looks, backdrops, and wallpaper controls.** Added Sakura Glass, Forest Mist and Cyber Noir looks; Nebula, Ocean, Ember and Cyber backdrops; a live theme preview card in Appearance Studio; wallpaper Fill/Fit framing, dim scrim and softness blur sliders; and light-theme polish across Paper, Manga Ink and Frost Light.
- **Tidy Settings.** Removed duplicate TURN fields (keep ExpressTURN testing inside Relay), grouped Network & Audio clearly, unified switches and light-theme styling across every tab.
- **Profile pictures, VIP crown and Admin Console.** Upload/crop a profile photo in Account or Friends, display VIP crowns granted by verified admins, and unlock a Firestore-gated Admin Console (`admins/{uid}`) with VIP badge management, avatar moderation and global announcements.
- **Automatic update notification.** Windows and desktop builds now post a system notification when a new update is ready or available, never interrupting active sessions.
- **Opt-in UAC & lock-screen control (Windows service).** `VmaX-Setup.exe` and Settings → General now let you opt in to installing `VmaXService.exe` so remote guests can see and interact with Windows UAC prompts and the lock screen (with an explicit security warning).
- **New looks: Paper, Retro Anime and Manga Ink.** Pick them in Appearance. Paper is warm cream with ink text and no blur, Retro Anime is a 90s sunset with neon pink, and Manga Ink is black and white with halftone dots and sharp corners.
- **Five more built-in backdrops.** Sunset, Sakura, Forest, Paper and Halftone join Aurora, Cobalt and Amber.
- **Windows installer.** Releases now include `VmaX-Setup.exe` next to the portable `VmaX.exe`. It installs for the current user without an administrator prompt, installs the WebView2 Runtime only if it is missing, and adds Start Menu and optional desktop shortcuts plus an uninstaller.
- **Windows code signing.** Release builds sign `VmaX.exe` and `VmaX-Setup.exe` when a code-signing certificate is configured, so Windows can show the publisher instead of "Unknown publisher". See [SIGNING.md](SIGNING.md).

## VmaX 7.3.3

- No more false "Unstable network" or "late frames" warnings every 10 seconds while streaming. A friends check redrew the whole app every 10 seconds, stream included, even when nothing had changed. It now leaves the app alone unless a friend asks to connect or the friends list changes.

## VmaX 7.3.2

- Direct only connections work more often. The viewer no longer gives up at the same moment the host answers.
- With Direct only, if the first try finds no path, both PCs now try again by guessing ports, first one way and then the other. It still never uses a relay.
- VmaX waits longer to check how each router handles ports when Direct only is on.
- Both PCs need 7.3.2 for the port guessing retries.

## VmaX 7.3.1

- When a host ends a connection, the viewer now sees the host's real reason instead of only "Host connection closed".
- Custom wallpapers work again: pictures you add in Appearance now show up.
- VmaX checks this PC's GPU, CPU, screen and upload speed and marks the best quality preset with a dot. On a new install it is applied once.
- Stream Preview has PC and phone views, numbers that move like a live stream, and Good, Fair and Poor signal samples.
- Appearance is one simple page, and Host, Connect and Friends use less text.

## VmaX 7.3.0

Focus: a new glass look you can make your own, and friends you can connect to in one click.

**Friends**
- **Add friends by friend ID.** Everyone gets a short ID like Anuvab#K7M2QX. Share it, and friends send a request you can accept or decline. Your email stays private.
- **See who's online and what they host.** The Friends page shows each friend's computers, whether they are online or hosting, with favourites, search and an "online only" filter.
- **Ask to connect.** One press sends a knock to a friend's PC. They choose Allow or Decline, and VmaX starts hosting for them if it isn't already.
- **Choose what each friend may use.** Controller, keyboard and mouse are set per friend, and controller only is the default. Trusted friends can connect without asking and can wake the PC when "Always available" is on. Unfriending takes their access away at once.
- **Control guests while you host.** The hosting page lists each guest by friend name with live keyboard, mouse and controller switches for each one, a remove button, and how many of the 4 player slots are in use.
- Friends need the new Firestore rules in firebase/firestore.rules deployed to the VmaX Firebase project.

**New look**
- **Glass interface.** A new title bar, side menu and frosted panels on Windows and Linux, with a bottom tab bar on phones.
- **Appearance Studio.** Pick one of five looks or set the theme, accent, blur, opacity, saturation, corner radius and backdrop yourself, including your own wallpaper. The accent can follow your backdrop or the last stream you watched. Advanced users can add custom CSS, which can't load files from the internet.
- **Stream preview.** See how the stats overlay and touch controls look before you connect, and tune their opacity and size.
- **No cost to the stream.** All blur and glass switch off while a stream is on screen or a guest is connected, and phones and PCs with 4 cores or fewer use lighter blur by default.

## VmaX 7.2.5

Focus: a sharper picture at the same bitrate, steadier stream warnings, games that lock the mouse, and clearer Linux errors.

**Windows hosting**
- **Sharper picture at the same bitrate on NVIDIA.** The default NVENC preset is now P4, which keeps more detail per megabit. "Best quality" uses P5. VmaX steps down to a faster preset by itself at high resolutions and frame rates so the encoder never falls behind. Saved settings that used the old default move to the new one once.
- **Fewer refresh waves at high frame rates.** At 120 or 144 FPS the picture refreshes as often in seconds as it does at 60 FPS, so less bitrate goes to refresh waves.
- **Minecraft 1.8.9 and other LWJGL 2 games no longer spin the camera.** These games hide the mouse with an empty cursor that Windows still reports as showing. VmaX now sees that the cursor draws nothing and sends relative mouse moves, so the camera follows the mouse.

**Linux**
- **Errors name the missing package.** When hosting fails, VmaX names the screen sharing portal for your desktop (for example xdg-desktop-portal-hyprland, -wlr, -gnome or -kde), says when PipeWire isn't running, and names a missing VA-API driver: intel-media-driver on Intel, mesa or libva-mesa-driver on AMD. `vmax --self-test` reports all of these. The viewer's notices name gst-plugin-gtk or gstreamer1.0-gtk3.

**Viewer**
- **No more false "late frames" or "Unstable network" warnings every 10 seconds.** Frame counts now follow when frame reports arrive, so a busy app no longer makes one second look short. The friends list checks less often while you stream.

## VmaX 7.2.4

Focus: smoother hosting on PCs without a hardware encoder.

**Windows hosting**
- **No more 6 FPS slideshow on slow PCs.** "Lock resolution" is on by default, and it used to stop VmaX from lowering the resolution even when the CPU took over 100 ms per frame. Now a locked resolution holds through small slowdowns, but gives way when the stream would turn into a slideshow, and goes back to full size once the encoder catches up.
- **The CPU encoder leaves a core free** for the network and runs at its fastest setting, so it keeps up better and replies to the viewer on time.

**Viewer**
- **Fewer false "Unstable network" warnings.** A ping that swings while frames still arrive on time is now shown as "Uneven ping" instead of an unstable network, and a slow host is called "Host is busy".

## VmaX 7.2.3

Focus: hosting on any graphics card, old and low-end PCs included, and a viewer that draws with OpenGL.

**Windows hosting**
- **Old graphics cards can host.** Cards whose last driver is from before Windows 8, like the GeForce 210, Microsoft's basic display driver and broken driver installs block Windows' fast screen capture. VmaX now shares the screen through a slower backup capture instead of stopping with an error. Settings shows "compatibility capture" when it is in use.
- **DirectX 10 cards can host.** VmaX no longer needs a DirectX 11 card to share the screen. With no hardware encoder, the CPU encodes.
- **Slow PCs keep up.** When the encoder falls behind, VmaX lowers the resolution, and goes back to full size when it catches up. Locking the resolution in Settings turns this off. The same applies to Linux hosts.

**Viewer**
- **New "Viewer graphics" option** on Windows: Auto, Direct3D 11, Vulkan or OpenGL. Pick OpenGL if the picture stays black or the app crashes on start. Auto also switches to OpenGL by itself on PCs with no working Direct3D 11.

## VmaX 7.2.2

Focus: more direct links, a relay that stays smooth, and a way to never use the relay.

**Connection**
- **More friends connect directly over IPv4.** When one router gives each destination its own port, VmaX now opens 256 ports on that side and guesses ports from the other side, the way Tailscale does. Both sides need 7.2.2.
- **New "Direct only, never relay" option** on the Sessions page. If either side turns it on and no direct path opens, the stream stops and says why instead of using the relay.
- **The relay no longer builds up seconds of delay.** A standing queue on the relay could become the base ping and keep growing. VmaX now caps how far the base ping can rise.
- **Diagnostics say why a stream uses the relay**, for example when both routers give each destination their own port.

## VmaX 7.2.1

Focus: a steady picture when the screen starts moving.

**Connection**
- **The stream no longer drops to 1 Mbps and blocky video when a still screen starts moving.** On Wi-Fi or a lossy link, one report used to look like a jam of about a second, which paused the video, asked for a full frame and cut the bitrate. VmaX now waits for a second report or the ping to confirm a real jam, so the picture stays sharp and the ping stops jumping. A link that really is slow still slows the stream to fit.

## VmaX 7.2.0

Focus: Linux hosts that work on any screen and any distro, HDR on Windows, a raw game mouse, and steadier streams on lossy connections.

**Linux hosting**
- **Every screen format is read.** VmaX now reads the screen share itself, in all 8-bit and 10-bit RGB formats, from shared memory or graphics memory. Hyprland and niri screens with `bitdepth 10`, which used to fail with "no more input formats", now stream.
- **The AppImage hosts on Arch, Fedora, Ubuntu and Debian**, on X11 and Wayland. Each is tested on every change.
- **11th gen Intel and newer use the low-power video encoder** that their graphics need.
- **Fixed a crash when a screen share ended.**

**Windows hosting**
- **HDR and 10-bit desktops no longer look washed out.** The host captures them at full depth and converts them to normal colour before encoding, on NVIDIA, AMD and Intel.

**Mouse, keyboard and controllers**
- **The game mouse is raw and 1:1.** Windows pointer speed and acceleration no longer change how fast the camera turns, and moves go out as soon as they happen.
- **OTG and Bluetooth mice work on Android** with raw movement. Press Ctrl+Alt and the release key to free the mouse.
- **Phone controllers and rumble work on Android.**
- **Alt+Tab keeps reaching the host** on Windows while the viewer is busy.

**Connection**
- **Direct connections are found more often.** VmaX asks more servers for its public address, waits a little longer, tries UPnP, and predicts the next ports a strict router will use, so fewer sessions fall back to the relay.
- **A calm screen keeps its quality on a lossy link.** A short burst of lost packets on a mostly still screen no longer drops the stream to 1 or 2 Mbps for half a minute.
- **The stream panel names the codec the host really sends**, also when the built-in decoder plays the stream.

**Look and feel**
- The overlay has no black corners on Windows, and the touch controls stay readable over bright games.
- Only the host's own account can switch the host's screen.
- The stream panel, phone toolbar and Settings tabs fit on phones.

## VmaX 7.1.1

Focus: streams that go through a relay stay usable.

- **Relayed streams no longer stall at seconds of ping.** When a direct connection can't be made and the stream goes through a relay, VmaX now measures the connection's normal ping before the first picture is sent. Before, the first picture's long wait counted as normal, so VmaX kept sending 30 Mbps into a relay that carries about 1 Mbps. The result was over 3 seconds of ping and about 2 frames per second.
- **The host stops piling video into a slow relay.** If more video is waiting than the relay can send in about 150 ms, the host skips frames and starts again from a fresh picture, so the picture you see stays current.
- **Why the connection used a relay.** The path shows Relay when the host and viewer can't reach each other directly, which is common behind two routers or a mobile provider's shared address (for example Jio AirFiber with a second router). Turning on IPv6 on the router, or setting one of the two routers to bridge or access point mode, usually brings back Direct.

## VmaX 7.1.0

Focus: pick which of the host's screens you watch, and share your computer with friends.

**Switch the host's screen while you stream**
- **Watch any of the host's screens.** Open the stream menu with Ctrl+Shift+M and pick a screen under Host screen, or press Ctrl+Shift+D to go to the next one. On a phone or tablet, the screen button in the toolbar does the same.
- **Automatic** goes back to the screen the host chose when it started sharing.
- Only the guest using the host's keyboard and mouse can change screens, and only while the host lets guests use them. If a screen can't be shown, for example because it was unplugged, the stream returns to the host's choice after a few seconds.
- This works with Windows hosts and Linux hosts on X11. On Linux with Wayland, the system's own dialog still picks the one screen that is shared.
- The host and the viewer both need VmaX 7.1.0 for the screen menu. Older versions keep working together as before.

**Friends**
- **This computer** at the top of Friends has a Share button that makes an invite link and QR code to send a friend. If you set up hosting for friends, Friends only lets in only the friends you accepted before.
- **Join a friend** right from the Friends page with their invite link or code, by pasting it or scanning the QR code.
- **Search** your friends' computers by name once you have more than three.
- **See who is watching.** While you host, the Guests list shows each guest's computer name and their ping, and which guest has the keyboard and mouse.

**Also in this release**
- Android updates now get through on mobile networks that block GitHub downloads, and a download that breaks off picks up where it stopped. See 7.0.9 below.

## VmaX 7.0.9

Focus: updates that get through on mobile networks.

**Android updates work on networks that block GitHub downloads**
- **Update now no longer stops with "error sending request".** Some mobile networks, several of them in India, give no answer or a wrong answer when VmaX looks up GitHub's download server, while the phone's browser still gets through. When the first try fails, VmaX now looks the server up through Cloudflare's or Google's encrypted DNS and tries again, the way the browser does.
- **A download that breaks off picks up where it stopped** instead of starting over, up to four tries. The file is still checked against its published SHA-256 before it is installed.
- **Errors now say what went wrong**, such as which server could not be reached and whether the lookup failed, the connection was refused or it took too long, so a failed update can be reported.

This applies to the update check and the download on every platform. If an update still fails, Settings shows the reason and a link to the download page.

## VmaX 7.0.8

Focus: a smooth stream to far-away viewers.

**No more stutter loop on long links**
- **Far viewers no longer freeze every half second.** With a round trip of around 180 ms (another country, some mobile networks), the host compared the video it had just sent with what the viewer said had arrived, which was really video sent a round trip earlier. Every time the stream started or sped up, this looked like a traffic jam, so the host paused the video and restarted it from a fresh picture, over and over.
- The host now compares each viewer report with the video that report actually covers, so a real traffic jam is still caught as quickly as before.

In the network simulator, at a 180 ms round trip with no loss, the viewer saw 100% of frames instead of about 66%, freezes fell from 100 per minute to none, and fresh pictures fell from about 100 per minute to under one. Shorter links behave as before.

## VmaX 7.0.7

Focus: smooth frame pacing on every device, with no stutter when the network bunches frames up.

**Steady frames on phones**
- **No more frames lost on Android.** When Wi-Fi or 5G delivered two frames close together, Android showed only one of them, which looked like a stutter and was reported as "This device is slow". Each frame now gets its own screen refresh.
- **Catching up without a jump.** After a network hiccup, late frames play on the next refreshes, and VmaX skips at most one frame in four to get back on time, instead of jumping several frames at once. A delay of over 100 ms is still cut at once.

**Steadier on Windows too**
- The Windows viewer uses the same rule, so a burst after a stall no longer turns into a skip.

In a simulator of bad Wi-Fi and 5G links, stutters per minute on a 60 Hz phone fell from about 290 to 330 to 40 to 65. On 60 Hz screens this can add up to one refresh of delay; 120 Hz screens add none.

## VmaX 7.0.6

Focus: a sharp picture that holds at 5 Mbps or more on 5G and the internet.

**No more blurry stream on mobile data**
- **The bitrate no longer drops to 1 Mbps.** When the 5G delay jumped for a moment, the host cut the bitrate down to what a still screen happened to use, so the picture went soft as soon as anything moved. A delay spike alone no longer cuts it.
- **5 Mbps or more.** The stream only goes below 5 Mbps when the link really can't carry it: a measured traffic jam, or the link falling short twice within 10 s.
- **Ping still comes first.** When the link really fills up, VmaX still drops the bitrate to keep the delay down, then climbs back.

**Clearer stats**
- Diagnostics show the bitrate the host is aiming for next to what arrives, and name Android correctly.
- Frames skipped to catch up after a network burst no longer show as "This device is slow".

## VmaX 7.0.5

Focus: a sharp, steady stream over 5G and the internet, as steady as 6.3.8, and Linux that hosts and views like Windows.

**Steady on 5G and bad networks**
- **No more soft picture on mobile data.** 7.0 mistook ordinary 5G jitter for a slow network, and a short radio stall for a long traffic jam, so it paused and dropped to 1 Mbps. The stream now keeps its bitrate through both.
- **Straight back after a dip.** When the network really slows, the bitrate drops, then returns within a second to what the link was carrying.
- **New Fixed mode: never lower quality.** Pick it under Bitrate mode in Settings. The picture stays at your bitrate, and if the link really can't carry it, the stream pauses for a moment instead of going blurry.
- **Lost packets repaired faster.** Extra repair data goes out as soon as the viewer reports loss, so far fewer frames wait for a resend.
- **20 Mbps by default.** Setups still on the old 12 Mbps default move up to 20 once. A clean link reaches 20 Mbps within seconds.

**Sharper picture**
- **16:10 and 3:2 screens at full size.** A 1920x1200 screen was sent at 1728x1080 and stretched back up on the viewer. It's now sent at 1920x1200.

**Connections**
- **Direct before relay.** The host now gives a phone on mobile data up to 2.5 s to open a direct path instead of 1 s, prefers direct IPv6, and gets through routers that change ports. Update both devices for this.

**Linux hosts and views like Windows**
- Internet hosting through Cloudflare's helper, and controller rumble from host games.
- Type any character from a phone, in any keyboard layout, and the phone keyboard opens when a tap lands in a text field.
- Super, Alt+Tab and other desktop shortcuts reach the host.
- Share one game's sound, or everything but Discord.
- Pick which graphics card encodes.
- The viewer's mouse locks while a game hides the pointer.
- Computer name, kept cloud sign-in, and network and thread priority, as on Windows.
- Packages recommend PipeWire's tools and RealtimeKit, file VmaX under the right menu category, and Arch installs Wayland screen sharing by default.

## VmaX 7.0.1

Focus: a sharp, steady picture on fast home networks, and updates that reach every device.

**Smoother streams**
- **No more blurry picture on a good network.** On 7.0.0 a fast, clean link could be mistaken for a slow one whenever a keyframe arrived, so the host paused video and dropped to 1 Mbps. It now keeps the full bitrate, with no pauses or frame-rate swings.
- **Back to full quality within seconds.** After the bitrate drops, a clean link climbs back to 10 Mbps in a few seconds, even when the screen isn't moving.
- 7.0.0 hosts and viewers still connect to 7.0.1. The fix is on the host side, so update the PC you stream from.

**Updates**
- **Hosts left on Always available now update.** A PC that was hosting and waiting for viewers used to skip updates. It now updates whenever nobody is watching.
- **Update errors stay visible.** If an automatic update check fails, Settings shows why.

**Other**
- The stream overlay shows the VmaX logo instead of a letter V.
- Each release page now lists only that version's notes.

## VmaX 7.0.0

Focus: streams that stay live when the network slows down, and a clearer stream panel.

**Smoother streams**
- **No more seconds-long freezes when the network slows.** The host now drops straight to the bitrate that actually reaches the viewer, instead of stepping down slowly while video piles up on the way. On a very slow link it can now go down to 1 Mbps.
- **Clears a backed-up link.** If video has already piled up, the host pauses for a moment until it clears, then restarts with a fresh frame, instead of sending ever-later video.
- **Accurate ping.** The ping in the stats bar is measured directly, so it no longer stays high long after a hiccup.
- **Steadier reports.** Pings and stream reports no longer wait behind lost packets, so the host reacts on lossy Wi-Fi and mobile links too.
- Hosts and viewers on 6.x still connect to 7.0.0. The new speed handling works fully when both sides have 7.0.0.

**Stream panel**
- **Tidier layout.** The panel under the stats bar is split into status, stream settings, and problems. It fits on short screens, and it no longer repeats the numbers the bar already shows.
- **Bitrate in one tap.** Pick 5, 10, 20 or 40 Mbps, or Max for the host's limit. "Other" takes any value.
- **Lower bitrate when nothing arrives.** The "Lower bitrate" button now also shows when the picture stops, based on what worked earlier in the session.
- **Warning dot.** With the stats bar hidden, the V button shows a yellow or red dot when the stream has trouble.
- **Copy diagnostics** now includes the bitrate cap you set.

**Linux**
- **The AppImage can host now.** It carries the GStreamer plugins it needs, so one AppImage hosts and joins on Arch, Fedora, Ubuntu and other recent x86_64 distros. Run it with `--self-test` to check that capture, encoding and decoding work on your PC.

**Other**
- Plainer wording in settings, hosting and presets.

## VmaX 6.3.8

Focus: smoother video on Linux viewers, and clearer Linux install steps.

**Linux**
- **Linux viewers decode video natively.** The .deb, .rpm and Arch package now decode H.264 with GStreamer (VA-API on Intel and AMD graphics) and draw it with OpenGL, like the Windows viewer does with Direct3D. If that can't start, VmaX falls back to the old WebView decoder by itself.
- **The AppImage still views through the WebView and can't host.** It carries its own copy of GStreamer that doesn't match your system's plugins. To host, or for the native viewer, install the .deb, .rpm or the Arch package.
- **Arch Linux:** download `PKGBUILD` and `vmax.install` from the release into one folder and run `makepkg -si`. It installs every plugin VmaX needs.

**Known issues**
- Intel graphics and touchscreen PCs have not been tested yet.
- The native Linux viewer has passed automated tests only, not a real session yet.

## VmaX 6.3.7

Focus: steadier video on Linux viewers.

**Linux**
- **Linux viewers now always receive H.264.** On Linux, the system's video plugins often say they can play H.265 or AV1 and then fail, which left the picture stuck. VmaX now asks the host for H.264 only. The picture is still drawn with OpenGL (WebGL2).
- You still need the H.264 decoder installed:
  - Arch: `sudo pacman -S gst-libav gst-plugins-good gst-plugins-bad gst-plugin-va` (add `intel-media-driver` for Intel graphics)
  - Ubuntu/Debian: `sudo apt install gstreamer1.0-libav gstreamer1.0-plugins-bad`

**Known issues**
- Intel graphics and touchscreen PCs have not been tested yet.

## VmaX 6.3.6

Focus: a clear message instead of an endless "Awaiting keyframe" on Linux viewers.

**Linux**
- **VmaX now says when your PC can't decode video.** On Linux, the picture is decoded by GStreamer plugins that many distributions, Arch among them, don't install by default. Without them, the viewer used to sit on "Awaiting keyframe". It now names the packages to install:
  - Arch: `sudo pacman -S gst-libav gst-plugins-good gst-plugins-bad gst-plugin-va` (add `intel-media-driver` for Intel graphics)
  - Ubuntu/Debian: `sudo apt install gstreamer1.0-libav gstreamer1.0-plugins-bad`
- **The .deb package now recommends `gstreamer1.0-libav`**, so Ubuntu and Debian install the decoder with VmaX.

**Known issues**
- Intel graphics and touchscreen PCs have not been tested yet.

## VmaX 6.3.5

Focus: two fixes for the packet resending added in 6.3.4.

**Connection**
- **A frame that was lost completely is no longer asked for twice.** While the host was still resending it, the viewer could ask for it again, wasting data and sometimes giving up on it too early.
- **The host no longer resends packets the viewer has stopped waiting for.** On a slow, lossy connection these could add delay.

**Known issues**
- A packet that is asked for again and then also arrives late on its own is counted as lost, which can lower the bitrate slightly more than needed.
- Intel graphics and touchscreen PCs have not been tested yet.

**Update both devices** to get the connection fixes.

**Android:** if the update is refused because of a different key, uninstall VmaX and install this version once.

## VmaX 6.3.4

Focus: fewer frozen pictures on direct connections, graphics card choice for the host, and window and picture shape.

**Connection**
- **Lost packets are asked for again on direct connections.** Before, a short burst of loss froze the picture until the next keyframe. The viewer now asks for the missing packets, and the host sends them again.
- **Repair data grows only when needed.** It adds about 20% for 10 seconds after a resend request and nothing on a clean link.
- Slow hosts and links recover from brief stalls more smoothly.

**Graphics cards**
- **"Encode with" in host settings.** Choose Automatic, a specific graphics card by name, or the CPU. Automatic keeps the old order: NVIDIA first, then AMD or Intel, then the processor.
- Choosing the CPU now really uses the CPU, even with the default protocol.

**Picture and window**
- **Picture shape:** keep the host's shape (default) or stretch to fill the window.
- **Match window to host** shrinks a windowed stream to the host's screen shape.
- Fixed the black box that could appear over the stream video next to the stats panel.

**Known issues in this release**
- Resend bookkeeping can count some lost packets twice, which may make the bitrate drop more than needed on a lossy link.
- Resends for frames the viewer already gave up on are still sent, which can add delay under heavy loss.
- Intel graphics and touchscreen PCs have not been tested yet.

**Update both devices** to get the connection fixes.

**Android:** if the update is refused because of a different key, uninstall VmaX and install this version once.

## VmaX 6.3.3

Focus: host with AMD and Intel graphics, better tablets and touchscreens, and a steadier connection.

**Graphics cards**
- **AMD and Intel graphics can host with hardware encoding,** built-in graphics included. VmaX still tries NVIDIA first, then AMD or Intel, then the processor. Before, a PC without NVIDIA could refuse to host.
- **If a graphics driver accepts the settings but never delivers a picture,** VmaX now notices and moves on to the next encoder.
- **Linux hosts** can also use the low-power encoder in newer Intel chips.

**Tablets and touchscreens**
- **Windows PCs with a touchscreen keep the normal PC controls.** A tap lands where your finger is, and the stream menu has a button for the touch controller.
- **The shortcut key bar is gone on PCs.** Alt+Tab, Win and the rest go to the host as soon as the picture shows, without a click. Press Esc twice quickly to get your keyboard back.
- **The picture fits more screen shapes.** With "Match the viewer's screen" on, the host picks the monitor size closest to your tablet or phone.
- **The touch mouse moves at the same speed in every direction.** It used to be almost twice as fast sideways.

**Connection and performance**
- Small frames carry a second repair packet, so two lost packets no longer freeze the picture.
- Mobile-data and relay connections recover from short network errors instead of dying, and joining is quicker.
- A seat is free again within 3 seconds after a viewer disconnects.
- Slow hosts step down from 120 to 60 to 30 FPS instead of straight to 30.
- Invite links prefer your real network address over virtual adapters.

**Fixes**
- Right Shift works on the host, and no key or mouse button stays held when the app is hidden.
- Host sound comes back after you unplug or switch the audio device.
- "Host-only input" and "Guest controller only" are remembered after a restart, so check them if you turned them on before.
- Android: Back opens the stream menu instead of leaving, the update prompt no longer gets lost, and you can cancel while connecting.

**Update both devices** to get the connection fixes.

**Android:** if the update is refused because of a different key, uninstall VmaX and install this version once.

AMD encoding and decoding were tested on a Radeon laptop. Intel graphics, real tablets and touchscreen PCs have not been tried yet.

## VmaX 6.3.2

Focus: full screen and shortcut keys on phones, and an Esc key that belongs to the game.

- **Full screen on Android.** The notification and navigation bars hide while you stream, and the screen turns to landscape. Swipe from the edge to see the bars for a moment.
- **Shortcut keys on phones.** A new bar has Ctrl, Alt, Shift, Win, Esc, Tab, arrows and F1–F12, plus one-tap Alt+Tab, Alt+F4, Copy, Paste and Task Manager. Ctrl, Alt, Shift and Win stay held until you tap them again, so you can combine them with any key.
- **The phone keyboard opens more reliably** when you tap a text box on a Windows host.
- **Esc goes to the game on Windows.** Press Esc twice quickly to get your mouse and keyboard back. Ctrl+Alt+F12 still works too.
- **FPS Lock also sends Alt+Tab and Win to the host,** like clicking the stream does.

The shortcut bar is hidden while the touch controller is on screen. These changes passed automated tests, but full screen and rotation have not been tried on a real phone yet.

## VmaX 6.3.1

Focus: keys and controllers that let go when you do, and less stutter while you play.

- **No more walking on after you release W.** One lost packet could keep a key, mouse button or stick held on the host: about 0.1 seconds on a direct connection, and a second or more through the relay. VmaX now sends each key press and release again right away, and a late controller report no longer holds back the newer ones.
- **Moving the mouse no longer floods the stream.** With a visible pointer, every remote mouse move was treated as a new picture and pushed real frames aside.
- **Less stutter when a still screen starts moving.** The bitrate used to climb while nothing was happening, then overload the upload as soon as someone gave input. It now climbs only while the stream really uses it.
- **Hosting wakes a sleeping display first,** and a failed screen capture now says which graphics card failed and what to try.
- **Update both devices.** The key and controller fix is in the viewer. The stutter fixes are in the host.

These fixes passed automated tests with simulated packet loss. They have not been measured in a long game session over the internet yet.

## VmaX 6.3.0

Focus: host from Linux, and updates on every device.

- **Host from a Linux PC.** Install the .deb or .rpm and press Start Hosting. Viewers get the screen, sound, keyboard, mouse and controllers. It supports Wayland and X11, and tries your graphics card before encoding in software.
- **Updates on Linux.** The AppImage updates itself like the Windows version. The .deb and .rpm show Update now and ask for your password.
- **Updates on Android.** VmaX can now download, check and install a new version when you press Update now. Android refuses when the new version is signed with a different key, and VmaX then tells you to uninstall and install again. That can still happen with the next version.
- **Get this version yourself once** on Android and Linux. On Android, uninstall the old VmaX first.
- **Android phones still only view.** Hosting needs a Windows or Linux PC.

Linux hosting is new. It passed automated tests on Ubuntu with X11 and software encoding. Wayland and graphics card encoding have not been tested on real PCs yet. The AppImage can only view, controllers don't rumble yet, and text typed on a phone needs a US keyboard layout on the PC.

## VmaX 6.2.8

Focus: smoother streaming, and a plain answer when it isn't smooth.

- **Steadier frames.** The host now sends frames on an even schedule. Before, it repeated some frames and held others back, even on a perfect network.
- **Better on 2.4 GHz Wi-Fi and mobile data.** Packet loss that VmaX already repaired no longer drags the quality down. Short signal drops no longer throw away frames that were only late.
- **See why it stutters.** The stats bar names the cause: packet loss, an unstable network, a busy host or a slow device. Click the bar to see what to do about it, and a list of recent problems. The Hosting page shows a verdict too.
- **One stats bar instead of two.** It shows FPS, ping, delay and loss at a glance. The rest is one click away.
- **Your account has its own place.** Use the button in the title bar or Settings → Account to sign in, see your devices or reset your password.
- **Check for updates yourself.** Settings → General shows your version and has a "Check for updates" button. You can also turn automatic updates off.
- **Fixes.** Sound comes back after you plug in or remove headphones. Mouse movement no longer drops out when the ping rises. Keyboard and mouse work again after a quick rejoin.
- **If player 1 leaves,** player 2 now gets the keyboard and mouse, within the guest permissions you set.
- **Update both devices.** The host and the viewer both need 6.2.8.

No app can hide a connection that stops completely. On a very poor link you may still see hitches, but VmaX now tells you the reason. The streaming fixes passed automated tests and simulations, and have not been measured on every phone or network.

## VmaX 6.2.7

Focus: more sessions connect directly instead of through the relay.

- **Direct connections through more routers.** Some routers use a different outside port for each destination port, so the address VmaX shared was wrong and the session went to the relay even with the right settings. VmaX now uses UDP port 3478 on both sides, which keeps the shared address right on many of these networks. If that port is busy, it picks another one as before.
- **Update both devices.** The host and the viewer both need 6.2.7 for this to help.
- **You can forward one fixed port.** On a difficult network, forward UDP port 3478 on your router to the hosting PC.
- **Some networks still need the relay.** Many mobile carriers change the port as well. Turning on IPv6 at both ends can help there.

The cause was measured on a real home network. The fix has not been tested between two real internet connections yet.

## VmaX 6.2.6

Focus: VmaX keeps itself up to date.

- **Automatic updates on Windows.** VmaX looks for a new version when it starts and every 6 hours. It downloads the update, checks it against the fingerprint GitHub publishes for the file, and uses it the next time you open VmaX. Press Restart now to switch right away.
- **Never during a session.** VmaX doesn't check or download while you host or join, and it stops a download if a session starts.
- **Android and Linux** show a notice with a Download button, because VmaX can't replace itself there.
- **Get this version yourself once.** 6.2.5 and older can't update themselves, so download 6.2.6 by hand. Later versions arrive on their own.

## VmaX 6.2.5

Focus: control administrator apps from anywhere, and a phone mouse that works in games.

- **VmaX now starts as administrator on Windows.** Windows ignores remote clicks on administrator windows such as Task Manager unless VmaX is an administrator too. Windows asks each time VmaX starts; choose No and VmaX opens normally. Turn it off in Settings with "Run as administrator".
- **What that means for sharing.** While VmaX runs as administrator, anyone you let control this PC can control administrator apps too. Only share invites with people you trust. Windows' own Yes/No prompts and the lock screen still have to be answered at the PC.
- **Android trackpad in games.** Swiping now sends real mouse movement when a game hides its pointer, so the camera keeps turning instead of stopping at the screen edge. Taps are held long enough for games to notice.
- **Left and Right mouse buttons on Android.** Hold one while sliding another finger to drag, or to aim and shoot.
- **The crosshair button works on Android.** It switches the trackpad to game-style movement.

The phone changes were tested with simulated touches, not yet on a real phone.

## VmaX 6.2.4

Focus: fewer visible hitches on 2.4 GHz Wi-Fi, for PC and Android viewers.

- **Wi-Fi stalls are now hidden, not just repaired.** 6.2.3 recovered most lost frames on 2.4 GHz, but they still arrived late and showed as a hitch, because the playback buffer ignored short stalls. The Windows and Android viewers now notice stalls that keep coming back and hold just enough video to cover them (50 ms at most). In simulated busy 2.4 GHz conditions, visible hitches fell from 52 to 10 in 30 seconds; on a weak signal, from 81 to 17.
- **What it costs.** On those simulated 2.4 GHz links the buffer adds about 20 ms of delay (busy) to 40 ms (weak signal). A clean connection gets no extra delay, and a 40 ms internet connection about 1 ms.
- **Resends get time to arrive.** A damaged frame now waits long enough for its missing packets even when the Wi-Fi radio stalls, so far fewer problems end in a full-picture refresh.

These figures come from VmaX's network simulator, not from a real 2.4 GHz network.

## VmaX 6.2.3

Focus: smooth play on 2.4 GHz Wi-Fi, for both the hosting PC and the viewer.

- **Lost Wi-Fi packets are resent instead of freezing the picture.** On a home network VmaX now asks the host to resend the few packets Wi-Fi drops, which takes a few milliseconds. Before, one burst of loss (common on 2.4 GHz) meant waiting for a full-picture refresh. In testing with busy 2.4 GHz conditions, shown frames went from 91% to 99% and full-picture refreshes from 11 to 1, for about 1 ms of extra delay. Over long internet paths, where a resend costs more than it saves, VmaX keeps the previous behavior automatically.
- **Smooth playback on Android over Wi-Fi.** The phone now plays frames at the host's steady rhythm with a small buffer sized to the link, like the Windows viewer already did. On a clean link nothing is added; when Wi-Fi bunches frames up, the phone shows them evenly instead of freezing and then skipping.
- **Android keeps Wi-Fi awake while streaming.** Wi-Fi power saving put the phone's radio to sleep between packets, adding delay spikes. While video is on screen VmaX now holds Wi-Fi in low-latency mode.
- **No more Wi-Fi scan hitches on Windows.** Windows scans for other networks about once a minute, freezing Wi-Fi traffic for about 100 ms each time. During a session VmaX switches Wi-Fi to media streaming mode on the hosting PC and the Windows viewer, and Windows restores the normal settings when the session ends.

## VmaX 6.2.2

- **Always available no longer means always hosting.** With it on, your PC just listens quietly: no screen capture, no encoder. When your phone or another PC on your account taps Connect, the PC starts hosting, the device joins, and hosting stops again a minute after it leaves.

## VmaX 6.2.1

- **Google sign-in on Android and in every download.** Tap Sign in with Google, pick your account in the browser, and VmaX opens again signed in. Email sign-in still works too.
- **Android no longer closes when you sign in.** Every secure web request (account sign-in, settings sync, Cloudflare relay) crashed the Android app; they now use the certificate list built into VmaX.

## VmaX 6.2.0 (not published separately; included in 6.2.1)

- **Sign in on first launch (optional):** create an account with email (or Google, where available) or skip. VmaX works fully without an account.
- **My devices:** PCs signed in with the same account show up on the Connect page. Press Connect: no link, QR code or approval needed. Friends on other accounts still join with your invite link or QR code.
- **Settings saved online:** when you're signed in, your VmaX settings follow you to every device. Your free TURN login syncs too, encrypted with your Sync PIN.
- **Always available:** a hosting PC starts hosting when VmaX opens and again after every session, so your devices connect instantly.
- **Stats overlay:** the stats bar no longer sits in a large black box while streaming on Windows.

## VmaX 6.1.1

- **Stays peer-to-peer:** 6.1.0 could move a working direct connection onto the relay after one slow reading on Wi-Fi, and then never switch back. Direct now wins whenever it connects.
- **Force relay fallback:** with Force relay on and no relay account of your own, VmaX uses the regional relay instead of the slow public one.

## VmaX 6.1.0

Focus: steadier long-distance play, free relays you control, and optional sign-in.

- **Better far-away connections:** VmaX tries a direct path first and only falls back to a relay when the direct path fails or is bad. Stronger error correction keeps the picture clean on lossy links.
- **Free relays, no card needed:** add your own ExpressTURN (1,000 GB a month), Turnix or Metered account in Settings → Relay. Cloudflare and a self-hosted relay are also supported. VmaX never ships anyone else's keys.
- **Cloudflare usage guard:** VmaX counts relay data, warns at 800 GB and pauses Cloudflare at 900 GB a month.
- **Optional account sync:** sign in with Google or email to carry your relay keys to every PC. Keys are encrypted with your Sync PIN before they leave your PC. VmaX still works fully without signing in.
- See SETUP.md for each optional step.

## VmaX 6.0.12

Focus: no more "seizure" picture on bad internet, lower ping on mobile networks, safer public relays.

- **Keyframe storm fixed:** one lost frame used to start a loop of full-picture refreshes (about 3 a second on a 5G link), so the picture kept jumping. Now the viewer waits one round trip before asking again, the host doesn't start a second refresh while one is still on its way, frames queued behind a refresh are no longer thrown away, and a refresh is never cut off halfway. The browser viewer, Windows viewer and phone all got this fix.
- **No broken frames on screen:** after a lost frame, the viewer no longer decodes frames that depend on it, so you see a short pause instead of smeared blocks.
- **Bitrate follows your connection:** the host can now drop below 10 Mbps when the link is congested, ignores normal mobile jitter, and climbs back quickly afterwards instead of staying blurry for a minute.
- **Direct connection behind mobile-carrier NAT:** when the viewer is on 5G/4G, the host now learns the viewer's real address from its probes, so more sessions use the fast direct path instead of a slower relay.
- **No more stuck keys:** key and button releases are no longer lost or applied out of order, so keys don't stay held down on the host.
- **Smoother host:** the host encodes as soon as a new frame is captured instead of on its own timer, and no longer drops to 30 FPS after two brief hiccups.
- **Safer public relays:** relays no longer list room codes anyone can join, and a relay keeps running after a single failed connection.
- **Relay sessions survive:** a session that moved from the relay to a direct path no longer ends on a short gap after the relay closed.
- **Fixes:** the QR scanner now accepts invites from Auto mode; presets no longer switch you to the older connection path; a dropped viewer rejoins automatically; the screen keeps working after a graphics reset; the mouse pointer is drawn into the hardware-encoded stream.

## VmaX 6.0.11

Focus: smooth 60 FPS over the internet, safer joining by code.

- **No more freezes from busy moments:** received frames now wait in a short queue instead of a single slot. Before, if the app was busy for a moment, the next frame was thrown away and the picture froze until a new keyframe arrived (measured about 1.6 times a second on an internet session).
- **Controller driver download:** when the host is missing the free ViGEmBus controller driver, the host screen shows a notice with a Download driver button.
- **Blocked input is explained:** the host warns when the game in front runs as administrator, which makes Windows silently drop remote keyboard and mouse.
- **Overlay:** Ctrl+Shift+M opens it even while the game has the keyboard, opening it frees a locked mouse, it no longer flickers over the hardware video, and the top bar shows ping and packet loss.
- **Fixed bitrate protects latency:** Fixed mode steps down while the link is clearly congested and climbs back to your target afterwards, instead of filling the upload.
- **Diagnostics:** the Windows hardware viewer is labeled "D3D11 hardware (native)".
- **Smoother on bad internet (Windows viewer):** frames are now shown at the host's steady rhythm, with a small buffer sized to the link's jitter. A clean link adds nothing; a jittery one adds up to 50 ms, so a late frame no longer bunches up with the next one.
- **Bunched-up frames stay smooth:** the Windows viewer decodes every frame of a burst and shows the newest, instead of discarding one and freezing.
- **Hardware decoder recovers instead of giving up:** a stalled decoder is restarted, up to 3 times in a row, instead of switching the whole session to the slower WebCodecs decoder.
- **No refresh burst every 2 seconds:** the host repainted the full picture in a single frame every 120 frames. Each refresh is now spread over 60 frames, so there's no bitrate spike or blur pulse.
- **Direct connections with a VPN or tunnel running:** VmaX now offers every home-network address, not only the one the tunnel picks.
- **Correct keyframe marking:** only frames a decoder can really start from are marked as keyframes. Before, a frame that only repeated the stream's setup headers could be marked too, and a phone decoder restarting on it got no full picture.
- **Joining by code asks first (Auto connection):** with the full invite link, viewers still join at once. Someone who types only the 8-character code now gets an "Allow?" prompt on the host PC, because the code is easy to see or overhear. Deny removes just that viewer; hosting continues. With a fixed QUIC or Raw UDP connection, the code and link still join at once.
- **NVIDIA power helper:** skipped on PCs without an NVIDIA driver, and its error is written to the log when it can't change the setting.
- **Startup:** an unusual character in a launch argument no longer crashes the app.
- **Cleanup:** removed about 800 lines of unused code.

### Downloads

- `VmaX.exe` for Windows
- `VmaX-Android-arm64.apk` for Android ARM64
- `VmaX-Linux-x86_64.AppImage` for any 64-bit Linux, plus `VmaX-Linux-amd64.deb` and `VmaX-Linux-x86_64.rpm`
- `VmaX-Relay-Linux-x86_64.tar.gz` for a self-hosted Linux signaling relay

Earlier GitHub APKs were each signed with a different key, so Android may refuse to update over them. Uninstall the old app first (this removes saved PCs and settings).

See the [regional relay guide](https://github.com/VibeXme/Desklasso/blob/v6.0.11/deploy/server/README.md) for self-hosting.
