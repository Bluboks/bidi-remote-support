param(
    [Parameter(Mandatory)][string]$InputExe,
    [Parameter(Mandatory)][string]$StageDir
)
$ErrorActionPreference = 'Stop'
$version = '1.5.4'
$mode = $env:BIDI_SIGN_MODE
if ($mode -notin @('none', 'pfx', 'azure-artifact-signing')) {
    throw "Unknown BIDI_SIGN_MODE '$mode'"
}
$unsigned = $mode -eq 'none'
$suffix = if ($unsigned) { '-unsigned' } else { '' }
$name = "bidi-remote-support-$version-windows-x64$suffix.exe"
New-Item -ItemType Directory -Path $StageDir | Out-Null
$path = Join-Path (Resolve-Path $StageDir) $name
Copy-Item -LiteralPath $InputExe -Destination $path

if (!$unsigned) {
    # Stage 2 uses an explicitly provisioned trust identity and signing tools.
    if (!$env:BIDI_SIGNTOOL -or !$env:BIDI_CERT_SUBJECT -or !$env:BIDI_TIMESTAMP_URL) {
        throw 'Stage 2 requires BIDI_SIGNTOOL, BIDI_CERT_SUBJECT and BIDI_TIMESTAMP_URL'
    }
    $common = @('sign', '/fd', 'SHA256', '/tr', $env:BIDI_TIMESTAMP_URL, '/td', 'SHA256')
    if ($mode -eq 'pfx') {
        if (!$env:BIDI_CERT_THUMBPRINT) { throw 'Import the PFX into CurrentUser/My and set BIDI_CERT_THUMBPRINT' }
        & $env:BIDI_SIGNTOOL @common /sha1 $env:BIDI_CERT_THUMBPRINT $path
    } else {
        if (!$env:BIDI_AZURE_DLIB -or !$env:BIDI_AZURE_METADATA) { throw 'Artifact Signing DLL and metadata are required' }
        & $env:BIDI_SIGNTOOL @common /dlib $env:BIDI_AZURE_DLIB /dmdf $env:BIDI_AZURE_METADATA $path
    }
    if ($LASTEXITCODE -ne 0) { throw "SignTool failed ($LASTEXITCODE)" }
}

$signature = Get-AuthenticodeSignature -FilePath $path
if ($unsigned) {
    if ($signature.Status -ne 'NotSigned') { throw "QA EXE signature status is $($signature.Status), expected NotSigned" }
} elseif ($signature.Status -ne 'Valid' -or $signature.SignerCertificate.Subject -cne $env:BIDI_CERT_SUBJECT -or !$signature.TimeStamperCertificate) {
    throw "Signature, publisher or timestamp verification failed: $($signature.StatusMessage)"
}
$hash = (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash.ToLowerInvariant()
"$hash  $name" | Set-Content -LiteralPath (Join-Path $StageDir 'SHA256SUMS.txt') -Encoding ascii
[ordered]@{
    version = $version
    platform = 'windows-x64'
    file = $name
    sha256 = $hash
    bytes = (Get-Item -LiteralPath $path).Length
    signed = !$unsigned
    publisher = if ($unsigned) { $null } else { $signature.SignerCertificate.Subject }
    sourceCommit = $env:GITHUB_SHA
    sourceTag = $env:BIDI_SOURCE_TAG
    rendezvous = $env:RENDEZVOUS_SERVER
    publicKeySha256 = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData(
        [Convert]::FromBase64String($env:RS_PUB_KEY))).ToLowerInvariant()
} | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $StageDir 'release-manifest.json') -Encoding utf8
