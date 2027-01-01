# Contributing to Desklasso

Bug reports, fixes and ideas are welcome. For a large change, open an issue first so we can agree on it. Security problems go through [SECURITY.md](SECURITY.md). Everyone taking part follows the [code of conduct](CODE_OF_CONDUCT.md).

Desklasso is licensed under [GPL-3.0](LICENSE). By sending a contribution you confirm that it is yours to give, and you license it under the same terms.

## Set up

### Only the interface or translations

You need just Node.js 22, not Rust:

```sh
git clone https://github.com/VibeXme/Desklasso.git
cd Desklasso
npm ci
npm run dev
```

Open <http://localhost:1420> in a browser. Hosting, connecting and everything else done by the Rust side only work in the full app.

To translate, add texts to `TEXTS` in `src/lib/languages.ts`, written exactly as the app shows them in English. One language is enough: leave `""` for the others, and they stay English.

### The full app

Follow [Build from source](README.md#build-from-source), then:

```sh
npm ci
npm run tauri dev
```

You need no account or key. Accounts and friends stay off until you use [your own Firebase project](SETUP.md#accounts-on-your-own-firebase-project). Please never test against the official one.

## Check your change

| Part | Command |
| --- | --- |
| Types and interface build | `npm run build` |
| Interface tests | `node --experimental-strip-types --test tests/*.test.ts` |
| Presets | `node tools/check-presets.mts` |
| App (Rust) | `cargo test --manifest-path src-tauri/Cargo.toml --lib --locked -- --test-threads=1` |
| Relay server | `cargo test --manifest-path relay-server/Cargo.toml --locked` |
| Database rules (needs Java) | `cd firebase && npx firebase-tools@13 emulators:exec --only firestore --project demo-vmax "node ../tools/firestore-rules.test.mjs"` |

Without IPv6, some network tests skip what needs it and say so. Some need a firewall that lets the test program through. If one fails, check whether it also fails on `main` and say so in the pull request. Tests marked `#[ignore]` need real hardware.

## Send a pull request

1. Branch from `main` and keep the change to one topic.
2. Add a test for new logic, above all where it decides what a guest may do.
3. Say what you changed, why, and on which devices you tried it. Say what you couldn't try.
4. Add a screenshot for anything visible.

A pull request runs the checks for Windows, Android, the interface, the relay server and the database rules. A push to `main` publishes a release, so only maintainers merge.

## Rules that keep people safe

- The host decides what a guest may do. Never trust a name, a flag or a limit that the guest's app sends.
- Never log invites, keys, tokens or passwords.
- Never commit `.env`, `firebase.config.json` or signing keys. `.gitignore` covers them; check `git status` anyway.
- New dependencies need a licence that is compatible with GPL-3.0. MIT, BSD, Apache 2.0 and MPL 2.0 are; GPL-2.0-only and proprietary SDKs are not.

"VmaX" and `vmax` in file names, variables and `vmax://` links are the app's old name. They stay, because installed versions depend on them.
