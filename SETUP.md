# Desklasso setup: everything you do by hand

Desklasso works with **no setup at all**: install, press Host, send the invite, and your friend presses Join. Everything below is optional and makes far-away or difficult connections better.

| What | Who | Needed? | Cost |
|---|---|---|---|
| 1. Free relay account | Host only | Recommended for long distances | Free, no card |
| 2. Account sync (sign in) | Anyone | Optional | Free |
| 3. Accounts for your own build | Developers | Optional | Free |
| 4. Self-hosted relay | Host only | Optional | Free VPS |
| 5. Cloudflare TURN | Host only | Optional | Needs a card on file |

Guests never need any of this.

---

## 1. Free relay (host, about 3 minutes)

The relay is only used when a direct connection fails or is bad.

**ExpressTURN (best: 1,000 GB a month free)**
1. Go to https://expressturn.com and sign up for the **Free** plan.
2. In its dashboard, copy the **server address**, **username** and **password**.
3. In Desklasso, open Settings → **Relay** → Free relays → 1. ExpressTURN, and paste the three values. They save as you type.

**Turnix (backup: 10 GB a month free)**
1. Go to https://turnix.io, sign up, and create an **API token**.
2. In Desklasso, open Settings → Relay → 2. Turnix, paste the token, and press **Save**.

**Metered (small backup)**
1. Sign up at https://dashboard.metered.ca/signup and create a TURN app.
2. In Desklasso, open Settings → Relay → 3. Metered. Paste the **app name** (the part before `.metered.live`) and the **API key**, then press **Save**.

Desklasso tries these in order and uses the first one that answers. One hour of 1080p60 relayed at 12 Mbps uses about 5.4 GB.

---

## 2. Account sync (keeps relay keys on all your PCs)

The official app has accounts built in.

1. Open Settings → Account and **Create account**, **Sign in** or **Sign in with Google**.
2. Type a **Sync PIN** of 6 or more characters. Pick one you'll remember: it can't be recovered.
3. On the first PC, add your relay keys (part 1), then press **Upload**.
4. On every other PC, sign in and type the same PIN. Your relay keys come over automatically.

Firebase only ever stores your keys encrypted with your PIN.

---

## 3. Accounts for your own build

### Accounts on your own Firebase project

A build from source has no accounts until you connect a Firebase project of your own. The free plan is enough.

1. In the [Firebase console](https://console.firebase.google.com), create a project. Under **Authentication → Sign-in method**, turn on **Email/Password**.
2. Create a **Firestore** database. Publish the rules before anyone signs in: `cd firebase && npx firebase-tools@13 deploy --only firestore:rules --project YOUR_PROJECT_ID`.
3. In **Project settings → General**, copy the **Web API key** and the **Project ID**.
4. Give them to the app in one of two ways:
   - **For your own PC:** copy `firebase.config.example.json` to `%LOCALAPPDATA%\com.vmax.app\firebase.config.json` (Linux: `~/.local/share/com.vmax.app/`), fill it in and restart Desklasso.
   - **For a build you share:** copy `.env.example` to `.env` and fill in the `VMAX_FIREBASE_*` lines. `build_vmax_release.ps1` reads it. For other commands, load it first:

```powershell
Get-Content .env | Where-Object { $_ -match '^(VMAX_\w+)=(.+)$' } | ForEach-Object { Set-Item "env:$($Matches[1])" $Matches[2] }
```

### Google sign-in

The simplest way is a desktop client:

1. Google Cloud → Google Auth Platform → Clients → Create client → **Desktop app**.
2. Put its ID and secret in `VMAX_GOOGLE_CLIENT_ID` and `VMAX_GOOGLE_CLIENT_SECRET`, or in `firebase.config.json`.
3. In Firebase → Authentication → Sign-in method → **Google**, add the client ID to the safelist.

Android can't use a desktop client. It needs Firebase's web client (`VMAX_GOOGLE_WEB_CLIENT_ID`) and a page of yours that passes Google's answer on to the app (`VMAX_GOOGLE_RETURN_PAGE`). Copy `auth/` from the `gh-pages` branch, host it on `https`, and add its exact address to the web client's **Authorized redirect URIs**.

---

## 4. Self-hosted relay (optional)

Run `desklasso-relay udp --secret <TOKEN>` on a free VPS. See `deploy/udp-relay/README.md`. Then in Desklasso, open Settings → Relay → Self-hosted relay, enter `your-server:3479` and the secret, and press Save.

## 5. Cloudflare TURN (optional, needs a card)

Free up to 1,000 GB a month, but Cloudflare asks for a payment card before turning it on. In Desklasso, open Settings → Relay → Cloudflare and follow the 3 steps. Desklasso warns you at 800 GB and pauses Cloudflare at 900 GB.

---

## Quick test with a friend

1. Both PCs run the same Desklasso version.
2. The host presses **Host** and sends the invite. The friend pastes it and presses **Join Stream**.
3. Open the overlay. **Direct LAN**, **Direct P2P** or **Direct Mesh** is best. **Relay** means the backup is working.
4. If the host is on 2.4 GHz Wi-Fi: use Ethernet or 5 GHz. A relay can't fix bad Wi-Fi.

## Admin Console

1. Publish `firebase/firestore.rules` in Firebase Console → Firestore → Rules (or `firebase deploy --only firestore:rules`).
2. Sign in to Desklasso once, then copy your **User UID** from Firebase Console → Authentication → Users.
3. In Firestore, add a document to the collection `admins` with that UID as its ID and the field `role` = `owner`.
4. Restart Desklasso. **Admin** appears in the menu.

The owner can make other accounts admins from the console. Admins can block and rename accounts, remove pictures, give VIP and post announcements. A blocked account loses friends, friend requests and shared computers. It can still stream with an invite link, because those connections go straight between two PCs.
