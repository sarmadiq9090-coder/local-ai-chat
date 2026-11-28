# Checks the Store package on a real Windows machine (store.yml): signs a COPY
# of the bundle (or of one CPU's .msix) with a throwaway self-signed
# certificate (the Store signs the real one), installs it, starts Lemon like
# the Start menu does and checks what the packaged program wrote:
#   - store.log in the package's private data folder: "packaged as <full name>"
#     and "store build true" (package identity found, Store feature on);
#   - the package folder holds the engine (llama-server.exe) and the starter
#     model(s) under models\starter\ (read-only, in WindowsApps);
#   - the program keeps running and wrote no crash.txt;
#   - no self-update leftovers (local-ai-chat.old.exe).
# Removes the package and the certificate afterwards.
#
# NEEDS an elevated PowerShell on a machine that allows sideloading (the
# certificate goes into LocalMachine\TrustedPeople): run it on a CI runner or
# a test PC, never on a machine whose security settings you care about.
# It starts no chat, so llama-server and the GPU are not used.
# Run with Windows PowerShell 5.1 (the Appx module is unreliable in pwsh 7).
#   powershell -File packaging\msix\test-install.ps1 -Bundle store-package\Lemon_3.0.0.msixbundle -Name FastKiwi.Lemon.Test -Publisher "CN=Lemon Test Signing"
param(
    [Parameter(Mandatory)][string]$Bundle,
    [Parameter(Mandatory)][string]$Name,
    [Parameter(Mandatory)][string]$Publisher
)
$ErrorActionPreference = 'Stop'
$failed = $false
function Fail($msg) { Write-Host "::error::$msg"; $script:failed = $true }

$root = Join-Path ${env:ProgramFiles(x86)} 'Windows Kits\10\bin'
# The native signtool on Windows on ARM, else the x64 one (emulated there).
$hostArch = if ([Runtime.InteropServices.RuntimeInformation]::OSArchitecture -eq 'Arm64') { 'arm64' } else { 'x64' }
$signtool = Get-ChildItem $root -Directory -Filter '10.*' |
    Sort-Object { [version]$_.Name } -Descending |
    ForEach-Object { Join-Path $_.FullName "$hostArch\signtool.exe"; Join-Path $_.FullName 'x64\signtool.exe' } |
    Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $signtool) { throw "signtool.exe not found under $root" }

$tmp = if ($env:RUNNER_TEMP) { $env:RUNNER_TEMP } else { [IO.Path]::GetTempPath() }
$signed = Join-Path $tmp ('lemon-test-signed' + [IO.Path]::GetExtension($Bundle))
Copy-Item $Bundle $signed -Force

# The certificate subject must equal the manifest's Publisher.
$cert = New-SelfSignedCertificate -Type Custom -Subject $Publisher -KeyUsage DigitalSignature `
    -FriendlyName 'Lemon store.yml test' -CertStoreLocation 'Cert:\CurrentUser\My' `
    -TextExtension @('2.5.29.37={text}1.3.6.1.5.5.7.3.3', '2.5.29.19={text}')
$cer = Join-Path $tmp 'lemon-test.cer'
Export-Certificate -Cert $cert -FilePath $cer | Out-Null
Import-Certificate -FilePath $cer -CertStoreLocation 'Cert:\LocalMachine\TrustedPeople' | Out-Null
& $signtool sign /fd SHA256 /sha1 $cert.Thumbprint /s My $signed
if ($LASTEXITCODE -ne 0) { throw "signtool failed ($LASTEXITCODE)" }

try {
    Add-AppxPackage -Path $signed
    $pkg = Get-AppxPackage -Name $Name
    if (-not $pkg) { throw "$Name is not installed after Add-AppxPackage" }
    Write-Host "installed $($pkg.PackageFullName)"
    $pfn = $pkg.PackageFamilyName

    # What the package folder holds.
    $loc = $pkg.InstallLocation
    if (-not (Test-Path (Join-Path $loc 'engine\llama-server.exe'))) { Fail "engine\llama-server.exe is missing from the package" }
    $models = @(Get-ChildItem (Join-Path $loc 'models\starter') -Filter *.gguf -ErrorAction SilentlyContinue)
    if ($models.Count -lt 1) { Fail "models\starter has no .gguf file" }
    $models | ForEach-Object { Write-Host "starter model: $($_.Name) ($([math]::Round($_.Length / 1MB, 1)) MB)" }
    if (-not (Test-Path (Join-Path $loc 'THIRD-PARTY-NOTICES.txt'))) { Fail "THIRD-PARTY-NOTICES.txt is missing" }

    # Start it as the Start menu does; wait for the Store start-up line.
    $data = Join-Path $env:LOCALAPPDATA "Packages\$pfn\LocalCache\Roaming\LocalAiChat"
    $log = Join-Path $data 'store.log'
    Write-Host "starting shell:AppsFolder\$pfn!Lemon"
    Start-Process "shell:AppsFolder\$pfn!Lemon"
    $line = $null
    for ($i = 0; $i -lt 90 -and -not $line; $i++) {
        Start-Sleep -Seconds 1
        if (Test-Path $log) { $line = Get-Content $log | Select-Object -First 1 }
    }
    if (-not $line) {
        Fail "the packaged program did not write store.log under $data within 90 s"
        Get-ChildItem "$env:LOCALAPPDATA\Packages\$pfn" -Recurse -File -ErrorAction SilentlyContinue | ForEach-Object { "  $($_.FullName) ($($_.Length))" } | Write-Host
    } else {
        Write-Host "store.log: $line"
        if ($line -notmatch [regex]::Escape($pkg.PackageFullName)) { Fail "store.log does not name the package $($pkg.PackageFullName)" }
        if ($line -notmatch 'store build true') { Fail "this exe was not built with --features store" }
    }
    Start-Sleep -Seconds 5
    if (-not (Get-Process local-ai-chat -ErrorAction SilentlyContinue)) { Fail "the program exited right after starting" }
    if (Test-Path (Join-Path $data 'crash.txt')) { Get-Content (Join-Path $data 'crash.txt') | Write-Host; Fail "crash report in $data" }
    if (Test-Path (Join-Path $loc 'local-ai-chat.old.exe')) { Fail "update leftovers found: the Store build must not self-update" }
} finally {
    Get-Process local-ai-chat, llama-server -ErrorAction SilentlyContinue | Stop-Process -Force
    Start-Sleep -Seconds 2
    Get-AppxPackage -Name $Name | Remove-AppxPackage -ErrorAction SilentlyContinue
    Get-ChildItem 'Cert:\LocalMachine\TrustedPeople' | Where-Object Thumbprint -eq $cert.Thumbprint | Remove-Item
    Remove-Item "Cert:\CurrentUser\My\$($cert.Thumbprint)"
}
if ($failed) { exit 1 }
Write-Host 'Store package: installed, started in Store mode, removed.'
