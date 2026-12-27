# Security policy

Desklasso lets people control each other's computers, so we take security reports seriously.

## Report a problem privately

**Don't open a public issue.** Use one of these:

1. [Report a vulnerability](https://github.com/VibeXme/Desklasso/security/advisories/new) on GitHub.
2. Email **vibework12@gmail.com** with "Security" in the subject.

Tell us the version, the operating systems on both sides, the steps, and what an attacker gains. A small proof of concept helps. Test only with your own devices and accounts. Leave out other people's data, live invite links and passwords.

We'll tell you when we've read it, keep you posted while we fix it, and name you in the release notes if you like. Please give us time to publish a fix before you write about it.

## What we most want to hear about

- Joining, watching or controlling a host without permission
- Getting past a guest's limits, a one-time link or the host's approval
- Reading or changing another account's profile, friends or shared computers
- Taking over a sign-in, or reading stored tokens and keys
- Breaking the encryption, or a relay that can read a stream
- The updater or installer running something that isn't ours
- Getting administrator rights through `vmax-service`

## Supported versions

Only the [latest release](https://github.com/VibeXme/Desklasso/releases/latest) gets fixes.

## Known limits

[Security and protocol](SECURITY_AND_PROTOCOL.md) explains the design and lists them. The main ones:

- Whoever has the full invite link joins right away while you host.
- Windows files aren't code-signed, and updates rely on the GitHub account being safe.
- The optional Legacy Raw UDP mode isn't encrypted.
- Friends join with their own limits only over the Auto connection. The older connections send the full link.
