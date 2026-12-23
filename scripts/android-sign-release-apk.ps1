# Sign a release candidate with the owner's explicit, permanent local identity.
# Use android-sign-test-apk.ps1 instead when updating a locally test-signed app.
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true, Position = 0)] [string] $Apk,
    [Parameter(Mandatory = $true)] [string] $Keystore,
    [Parameter(Mandatory = $true)] [string] $Alias,
    [string] $AndroidSdk = $env:ANDROID_HOME
)
$ErrorActionPreference = 'Stop'
if (-not $AndroidSdk) { $AndroidSdk = Join-Path $env:LOCALAPPDATA 'Android\Sdk' }
$Tools = Join-Path $AndroidSdk 'build-tools\36.0.0'
$Signer = Join-Path $Tools 'apksigner.bat'
$Aapt = Join-Path $Tools 'aapt.exe'
if (-not (Test-Path -LiteralPath $Signer -PathType Leaf) -or -not (Test-Path -LiteralPath $Aapt -PathType Leaf)) {
    throw 'Install Android SDK Build Tools 36.0.0 and set ANDROID_HOME.'
}
$InputApk = (Resolve-Path -LiteralPath $Apk).Path
$Key = (Resolve-Path -LiteralPath $Keystore).Path
if ([IO.Path]::GetExtension($InputApk) -ne '.apk') { throw 'Choose an APK.' }
$Info = & $Aapt dump badging $InputApk
if ($LASTEXITCODE -ne 0) { throw 'Could not inspect APK manifest.' }
$Manifest = $Info -join "`n"
if ($Manifest -notmatch "(?m)^package: name='app\.meowwave\.client'" -or $Manifest -match '(?m)^application-debuggable') {
    throw 'Choose the non-debug MeowWave release candidate.'
}
if ($Info -notcontains "native-code: 'arm64-v8a'") { throw 'Choose the ARM64 phone APK.' }
$Output = Join-Path ([IO.Path]::GetDirectoryName($InputApk)) (([IO.Path]::GetFileNameWithoutExtension($InputApk)) + '.release-signed.apk')
if (Test-Path -LiteralPath $Output) { throw "Output already exists: $Output" }
# apksigner prompts for passwords, rather than putting secrets in arguments,
# a file, an environment variable or a CI log.
& $Signer sign --ks $Key --ks-key-alias $Alias --out $Output $InputApk
if ($LASTEXITCODE -ne 0) { throw 'Release APK signing failed.' }
& $Signer verify --verbose --print-certs $Output
if ($LASTEXITCODE -ne 0) { throw 'Release APK signature verification failed.' }
Write-Host "Install this file: $Output"
