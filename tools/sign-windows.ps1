<#
.SYNOPSIS
    Signs Desklasso's Windows files so Windows shows the publisher instead of "Unknown publisher".

.DESCRIPTION
    Uses a real code-signing certificate (from a trusted certificate authority).
    Configure one of:
      VMAX_SIGN_CERT_PFX_BASE64 + VMAX_SIGN_CERT_PASSWORD  (release CI / secrets)
      VMAX_SIGN_CERT_PFX + VMAX_SIGN_CERT_PASSWORD         (local .pfx file)
      VMAX_SIGN_CERT_THUMBPRINT                            (already installed certificate)
    Optional: VMAX_SIGN_TIMESTAMP_URL (default http://timestamp.digicert.com)

    Without a certificate the files are left unsigned and a warning explains why.
    A self-signed certificate does not remove "Unknown publisher" on other PCs.
#>
param(
    [Parameter(Mandatory = $true, Position = 0)]
    [string[]]$Path,
    [switch]$RequireSignature
)

$ErrorActionPreference = 'Stop'

function Find-SignTool {
    $command = Get-Command signtool.exe -ErrorAction SilentlyContinue
    if ($command) { return $command.Source }
    $roots = @(
        (Join-Path ${env:ProgramFiles(x86)} 'Windows Kits\10\bin'),
        (Join-Path $env:ProgramFiles 'Windows Kits\10\bin')
    )
    foreach ($root in $roots) {
        if (-not $root -or -not (Test-Path $root)) { continue }
        $found = Get-ChildItem $root -Directory -ErrorAction SilentlyContinue |
            ForEach-Object { Join-Path $_.FullName 'x64\signtool.exe' } |
            Where-Object { Test-Path $_ } |
            Sort-Object -Descending | Select-Object -First 1
        if ($found) { return $found }
    }
    return $null
}

function Get-CertificateThumbprint {
    param([System.Collections.Generic.List[string]]$Cleanup)
    if ($env:VMAX_SIGN_CERT_THUMBPRINT) {
        return $env:VMAX_SIGN_CERT_THUMBPRINT.Replace(' ', '').ToUpperInvariant()
    }
    $pfxPath = $env:VMAX_SIGN_CERT_PFX
    if ($env:VMAX_SIGN_CERT_PFX_BASE64) {
        $bytes = [Convert]::FromBase64String($env:VMAX_SIGN_CERT_PFX_BASE64)
        $pfxPath = Join-Path $env:TEMP ('vmax-sign-' + [guid]::NewGuid().ToString('N') + '.pfx')
        [System.IO.File]::WriteAllBytes($pfxPath, $bytes)
        $Cleanup.Add($pfxPath)
    }
    if (-not $pfxPath) { return $null }
    if (-not (Test-Path -LiteralPath $pfxPath)) { throw "Code-signing certificate not found at $pfxPath." }
    if (-not $env:VMAX_SIGN_CERT_PASSWORD) { throw 'Set VMAX_SIGN_CERT_PASSWORD for the code-signing certificate.' }
    $secure = ConvertTo-SecureString $env:VMAX_SIGN_CERT_PASSWORD -AsPlainText -Force
    $imported = Import-PfxCertificate -FilePath $pfxPath -CertStoreLocation 'Cert:\CurrentUser\My' -Password $secure
    if (-not $imported) { throw 'Could not import the code-signing certificate.' }
    $Cleanup.Add("Cert:\CurrentUser\My\$($imported.Thumbprint)")
    return $imported.Thumbprint
}

$cleanup = [System.Collections.Generic.List[string]]::new()
try {
    $thumbprint = Get-CertificateThumbprint -Cleanup $cleanup
    if (-not $thumbprint) {
        $message = 'No code-signing certificate configured (set VMAX_SIGN_CERT_PFX_BASE64 and VMAX_SIGN_CERT_PASSWORD, or VMAX_SIGN_CERT_THUMBPRINT). Windows will show "Unknown publisher".'
        if ($RequireSignature) { throw $message }
        Write-Warning $message
        exit 0
    }
    $signtool = Find-SignTool
    if (-not $signtool) { throw 'signtool.exe was not found. Install the Windows SDK.' }
    $timestamp = if ($env:VMAX_SIGN_TIMESTAMP_URL) { $env:VMAX_SIGN_TIMESTAMP_URL } else { 'http://timestamp.digicert.com' }
    foreach ($file in $Path) {
        if (-not (Test-Path -LiteralPath $file)) { throw "File to sign not found: $file" }
        $resolved = (Resolve-Path -LiteralPath $file).Path
        & $signtool sign /fd sha256 /tr $timestamp /td sha256 /sha1 $thumbprint /d 'Desklasso' $resolved
        if ($LASTEXITCODE) { throw "signtool failed for $resolved (exit code $LASTEXITCODE)." }
        $signature = Get-AuthenticodeSignature -LiteralPath $resolved
        if ($signature.Status -ne 'Valid' -or $signature.SignerCertificate.Thumbprint -ne $thumbprint) {
            throw "Signature check failed for ${resolved}: $($signature.Status) $($signature.StatusMessage) (signer: $($signature.SignerCertificate.Subject))"
        }
        Write-Host "Signed $resolved as $($signature.SignerCertificate.Subject)"
    }
} finally {
    foreach ($item in $cleanup) {
        try {
            if ($item -like 'Cert:*') {
                if (Test-Path $item) { Remove-Item $item -Force -ErrorAction SilentlyContinue }
            } elseif (Test-Path -LiteralPath $item) {
                Remove-Item -LiteralPath $item -Force -ErrorAction SilentlyContinue
            }
        } catch { }
    }
}
