# Builds PhoneBridge.msix from the release daemon. For a local test it also signs it with a
# self-made certificate (-Test); for the Store, upload the unsigned .msix: Microsoft signs it.
# Run from laptop/: powershell -File package\build.ps1 [-Test]
param([switch]$Test)
$ErrorActionPreference = 'Stop'
$kit = 'C:\Program Files (x86)\Windows Kits\10\bin\10.0.26100.0\x64'
$here = $PSScriptRoot
$out = Join-Path $here 'out'
$stage = Join-Path $out 'stage'
Remove-Item $stage -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force $stage | Out-Null
Copy-Item (Join-Path $here 'AppxManifest.xml'), (Join-Path $here 'Assets') $stage -Recurse
Copy-Item (Join-Path $here '..\target\release\phone-bridge-daemon.exe') $stage
$msix = Join-Path $out 'PhoneBridge.msix'
& "$kit\makeappx.exe" pack /o /d $stage /p $msix | Out-Null
if ($LASTEXITCODE) { throw 'makeappx failed' }
if ($Test) {
    # Test certificate: subject must equal the manifest's Publisher. Kept in the user's store, trusted
    # only on this PC (Trusted People), never shipped.
    $subject = ([xml](Get-Content (Join-Path $here 'AppxManifest.xml'))).Package.Identity.Publisher
    $cert = Get-ChildItem Cert:\CurrentUser\My | Where-Object Subject -eq $subject | Select-Object -First 1
    if (-not $cert) {
        $cert = New-SelfSignedCertificate -Type Custom -Subject $subject -KeyUsage DigitalSignature -FriendlyName 'Phone Bridge Link test package' `
            -CertStoreLocation Cert:\CurrentUser\My -TextExtension @('2.5.29.37={text}1.3.6.1.5.5.7.3.3', '2.5.29.19={text}')
    }
    & "$kit\signtool.exe" sign /fd SHA256 /sha1 $cert.Thumbprint /s My $msix | Out-Null
    if ($LASTEXITCODE) { throw 'signtool failed' }
    $cer = Join-Path $out 'test.cer'
    Export-Certificate -Cert $cert -FilePath $cer | Out-Null
}
Write-Output $msix
