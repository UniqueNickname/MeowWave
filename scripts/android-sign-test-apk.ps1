# Re-sign an intermediate CI APK with a stable LOCAL debug identity.
# This is not a production release key. Never commit or upload the keystore.
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true, Position = 0)]
    [string] $Apk,
    [string] $AndroidSdk = $env:ANDROID_HOME
)
$ErrorActionPreference = 'Stop'
if (-not $AndroidSdk) { $AndroidSdk = Join-Path $env:LOCALAPPDATA 'Android\Sdk' }
$Signer = Join-Path $AndroidSdk 'build-tools\36.0.0\apksigner.bat'
if (-not (Test-Path -LiteralPath $Signer -PathType Leaf)) {
    throw 'Install Android SDK Build Tools 36.0.0 and set ANDROID_HOME.'
}
$InputApk = (Resolve-Path -LiteralPath $Apk).Path
if ([IO.Path]::GetExtension($InputApk) -ne '.apk') { throw 'Choose an APK.' }
$KeyDirectory = Join-Path $HOME '.android'
$Key = Join-Path $KeyDirectory 'meowwave-test.keystore'
$Alias = 'meowwave-test'
$KeyTool = if ($env:JAVA_HOME) { Join-Path $env:JAVA_HOME 'bin\keytool.exe' } else { 'keytool.exe' }
if (-not (Test-Path -LiteralPath $Key -PathType Leaf)) {
    New-Item -ItemType Directory -Force -Path $KeyDirectory | Out-Null
    # The usual Android debug password protects a non-production local key;
    # the private file stays on this Windows account.
    & $KeyTool -genkeypair -keystore $Key -storetype PKCS12 -storepass android -keypass android -alias $Alias -keyalg RSA -keysize 2048 -validity 10000 -dname 'CN=MeowWave Local Debug'
    if ($LASTEXITCODE -ne 0) { throw 'Could not create the local test signer.' }
}
$OutputApk = Join-Path ([IO.Path]::GetDirectoryName($InputApk)) (([IO.Path]::GetFileNameWithoutExtension($InputApk)) + '.local-signed.apk')
if (Test-Path -LiteralPath $OutputApk) { throw "Output already exists: $OutputApk" }
& $Signer sign --ks $Key --ks-key-alias $Alias --ks-pass pass:android --key-pass pass:android --out $OutputApk $InputApk
if ($LASTEXITCODE -ne 0) { throw 'APK signing failed.' }
& $Signer verify --verbose --print-certs $OutputApk
if ($LASTEXITCODE -ne 0) { throw 'APK signature verification failed.' }
Write-Host "Install this file: $OutputApk"
