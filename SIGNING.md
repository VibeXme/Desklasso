# Signing Windows builds

Windows shows **"Unknown publisher"** when `Desklasso.exe` or `Desklasso-Setup.exe` is not signed with a code-signing certificate that the PC trusts. That warning cannot be removed with code: it needs a real certificate from a publicly trusted certificate authority (CA), and every release must be signed with it.

A self-signed certificate only helps on PCs where you manually install your certificate as trusted. It does **not** remove "Unknown publisher" for the people who download Desklasso.

## What to get

Buy a **code-signing certificate** from a CA such as DigiCert, Sectigo, SSL.com or Certum. Budget for a yearly renewal.

- **Organization Validation (OV)** shows your verified name as the publisher. It works with Secure Boot and UAC. SmartScreen ("Windows protected your PC") trust builds up over downloads.
- **Extended Validation (EV)** also shows your name and usually gets SmartScreen trust immediately.
- Since June 2023, CA/Browser Forum rules require the private key to live in FIPS 140-2 Level 2 (or Common Criteria) hardware or a cloud HSM. Most CAs now sell a hardware token or a cloud signing service. Pick one that lets you export a `.pfx` (password-protected) **or** exposes a signing tool that `signtool.exe` can call.
- Desklasso is source-available but not open source, so free open-source signing programs do not apply. SignPath Foundation, for example, requires an [OSI-approved licence for every component](https://signpath.org/terms). Changing the licence is a decision for the owner; a paid SignPath account works with the licence as it is.
- Shop around and confirm identity requirements (business registration, phone/video verification) with the CA before paying.

Signing fixes **"Unknown publisher"**. SmartScreen's separate "Windows protected your PC" prompt depends on reputation; an EV certificate or steady download volume clears it faster.

## How the build signs

`tools/sign-windows.ps1` signs any file with `signtool.exe` and then verifies the signature. It is called automatically by:

- `build_vmax_release.ps1` for `Desklasso.exe` and `Desklasso-Setup.exe`
- `.github/workflows/release.yml` for `Desklasso.exe` and `Desklasso-Setup.exe`

It reads one of these configurations from the environment:

| Variable | Meaning |
| --- | --- |
| `VMAX_SIGN_CERT_PFX_BASE64` + `VMAX_SIGN_CERT_PASSWORD` | Base64 of a `.pfx` (the CI path) |
| `VMAX_SIGN_CERT_PFX` + `VMAX_SIGN_CERT_PASSWORD` | Path to a `.pfx` on the build PC |
| `VMAX_SIGN_CERT_THUMBPRINT` | Thumbprint of a certificate already in `Cert:\CurrentUser\My` |
| `VMAX_SIGN_TIMESTAMP_URL` | Optional RFC 3161 timestamp URL (default `http://timestamp.digicert.com`) |

If none is set, the build still succeeds, prints a warning, and leaves the files unsigned.

### GitHub Actions secrets

Add these under **Settings -> Secrets and variables -> Actions**:

- `VMAX_SIGN_CERT_PFX_BASE64` - `[Convert]::ToBase64String([IO.File]::ReadAllBytes('cert.pfx'))`
- `VMAX_SIGN_CERT_PASSWORD` - the `.pfx` password
- `VMAX_SIGN_TIMESTAMP_URL` - optional

For cloud-HSM certificates, run the CA's signing tool to produce a `.pfx` (and timestamp URL) or adapt `tools/sign-windows.ps1` to call the CA's `signtool` integration (for example Azure Trusted Signing or SSL.com eSigner).

Never commit a certificate, password or exported `.pfx` to the repository.

### SignPath

The release workflow can also have the files signed by [SignPath](https://about.signpath.io), which keeps the private key in its own hardware, so no `.pfx` has to exist. The steps run only once `SIGNPATH_ORGANIZATION_ID` is set. Use SignPath or a certificate, not both.

1. In SignPath, create a project for `VibeXme/Desklasso` with GitHub as a trusted build system, and a signing policy for releases.
2. Add two artifact configurations, named exactly `programs` (a zip with `Desklasso.exe` and `DesklassoService.exe`) and `installer` (a zip with `Desklasso-Setup.exe`). Each signs its files with Authenticode.
3. In GitHub, under **Settings -> Secrets and variables -> Actions**, add the secret `SIGNPATH_API_TOKEN` and the variables `SIGNPATH_ORGANIZATION_ID`, `SIGNPATH_PROJECT_SLUG` and `SIGNPATH_SIGNING_POLICY_SLUG`.

The programs are signed before they go into the installer, and the installer after it. A file that comes back without a valid signature stops the release. If the signing policy needs a person's approval, it has to come within ten minutes.

### Azure Artifact Signing

Microsoft's own signing service, called Trusted Signing until 2026. Microsoft keeps the key, so no certificate file exists. It is a monthly subscription, and Microsoft only accepts publishers from some countries: check that before anything else.

The release workflow uses it as soon as these **secrets** exist. Without `AZURE_CLIENT_SECRET` the steps are skipped.

| Secret | Meaning |
| --- | --- |
| `AZURE_TENANT_ID`, `AZURE_CLIENT_ID`, `AZURE_CLIENT_SECRET` | An app registration with the role *Artifact Signing Certificate Profile Signer* |
| `AZURE_SIGNING_ENDPOINT` | The account's address, such as `https://weu.codesigning.azure.net/` |
| `AZURE_SIGNING_ACCOUNT` | Name of the signing account |
| `AZURE_SIGNING_PROFILE` | Name of the certificate profile |

The repository only runs its own and GitHub's actions. Before the first signed release, also allow `Azure/artifact-signing-action@*` under Settings → Actions → General.

A file without a valid signature afterwards stops the release. Use one of the three ways, not several.

### Local build

```powershell
$env:VMAX_SIGN_CERT_PFX = 'C:\secure\vmax-codesign.pfx'
$env:VMAX_SIGN_CERT_PASSWORD = '...'
powershell -NoProfile -ExecutionPolicy Bypass -File .\build_vmax_release.ps1
```

## Verify

```powershell
Get-AuthenticodeSignature .\Desklasso.exe | Format-List Status, StatusMessage, SignerCertificate
Get-AuthenticodeSignature .\Desklasso-Setup.exe | Format-List Status, StatusMessage, SignerCertificate
```

Both should report `Status: Valid`, and the signer subject should be your organization. On a PC that has never seen the certificate, the UAC prompt and Explorer's file properties should now show your publisher name instead of "Unknown publisher".

## After signing is working

Update the user-facing notes in `README.md` that currently say Desklasso is not code-signed.
