# Verify the real .cmd dispatch without installing an SDK or building services.
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
$root = Split-Path -Parent $PSScriptRoot
$entry = Join-Path $root 'meowwave.cmd'
$client = Join-Path $root 'apps\client'
$fixture = Join-Path ([System.IO.Path]::GetTempPath()) "meowwave-build-$([guid]::NewGuid())"
$previous = @{}
foreach ($name in @('PATH', 'LOCALAPPDATA', 'ANDROID_HOME', 'NDK_HOME', 'MEOWWAVE_ANDROID_DEBUG_OVERLAY', 'MW_BUILD_TRACE', 'MW_BUILD_FAIL')) {
    $previous[$name] = [Environment]::GetEnvironmentVariable($name, 'Process')
}
try {
    New-Item -ItemType Directory -Path "$fixture\sdk", "$fixture\ndk" -Force | Out-Null
    @'
@echo off
>>"%MW_BUILD_TRACE%" echo npm^|%CD%^|%*
if /i "%~4"=="android" if defined MEOWWAVE_ANDROID_DEBUG_OVERLAY >>"%MW_BUILD_TRACE%" echo tls^|%MEOWWAVE_ANDROID_DEBUG_OVERLAY%
if /i "%~1"=="ci" if "%MW_BUILD_FAIL%"=="ci" exit /b 31
if /i "%~4"=="build" if "%MW_BUILD_FAIL%"=="parallel" (
    call ..\..\meowwave.cmd build-apk
    if not errorlevel 1 exit /b 41
)
if /i "%~1"=="run" if "%MW_BUILD_FAIL%"=="build" exit /b 37
exit /b 0
'@ | Set-Content -Encoding ascii "$fixture\npm.cmd"
    @'
@echo off
>>"%MW_BUILD_TRACE%" echo cargo^|%CD%^|%*
if /i not "%~1"=="metadata" exit /b 99
exit /b 0
'@ | Set-Content -Encoding ascii "$fixture\cargo.cmd"
    $env:PATH = "$fixture;$env:PATH"
    $env:LOCALAPPDATA = "$fixture\local app data"
    New-Item -ItemType Directory -Path $env:LOCALAPPDATA -Force | Out-Null
    $env:MEOWWAVE_ANDROID_DEBUG_OVERLAY = 'must-not-leak-into-build'
    $env:ANDROID_HOME = "$fixture\sdk"
    $env:NDK_HOME = "$fixture\ndk"
    $env:MW_BUILD_TRACE = "$fixture\calls.txt"

    function Assert-Dispatch([string[]]$Arguments, [string[]]$Expected, [int]$ExitCode = 0, [string]$Fail = '') {
        $env:MW_BUILD_FAIL = $Fail
        Set-Content -Path $env:MW_BUILD_TRACE -Value ''
        & $entry @Arguments
        if ($LASTEXITCODE -ne $ExitCode) {
            throw "Unexpected exit code $LASTEXITCODE for $($Arguments -join ' ')"
        }
        $actual = @(Get-Content $env:MW_BUILD_TRACE | Where-Object { $_ -ne '' })
        if (($actual -join "`n") -ne ($Expected -join "`n")) {
            throw "Unexpected command dispatch for $($Arguments -join ' '):`n$($actual -join "`n")"
        }
    }

    $ci = "npm|$client|ci --include=dev"
    # Both targets must reject a competing build before npm ci touches node_modules.
    $held = [IO.File]::Open("$client\.meowwave-build.tmp", 'OpenOrCreate', 'ReadWrite', 'None')
    try {
        Assert-Dispatch @('build-exe') @() 1
        Assert-Dispatch @('build-apk') @() 1
    }
    finally { $held.Dispose() }
    $metadata = "cargo|$client|metadata --locked --format-version 1 --manifest-path src-tauri/Cargo.toml"
    Assert-Dispatch @('build-exe') @($ci, "npm|$client|run tauri -- build --no-bundle -- --locked")
    # Re-enter the actual launcher while the EXE's mocked Tauri build is running.
    Assert-Dispatch @('build-exe') @($ci, "npm|$client|run tauri -- build --no-bundle -- --locked") 0 'parallel'
    Assert-Dispatch @('build-apk') @($ci, $metadata, "npm|$client|run tauri -- android build --ci --debug --apk --target aarch64 --split-per-abi")
    Assert-Dispatch @('build-apk', 'release') @($ci, $metadata, "npm|$client|run tauri -- android build --ci --apk --target aarch64 --split-per-abi")
    Assert-Dispatch @('build-apk', 'invalid') @() 1
    Assert-Dispatch @('build-apk') @($ci) 1 'ci'
    Assert-Dispatch @('build-exe') @($ci, "npm|$client|run tauri -- build --no-bundle -- --locked") 37 'build'
    # A saved deployment overlay must reach only debug builds, with spaces in
    # LOCALAPPDATA preserved, and no local certificate copied into the checkout.
    $overlay = Join-Path $env:LOCALAPPDATA 'MeowWave\deploy\m51-debug'
    New-Item -ItemType Directory -Path "$overlay\res\xml", "$overlay\res\raw" -Force | Out-Null
    Assert-Dispatch @('build-apk') @() 1
    Set-Content -Path "$overlay\AndroidManifest.xml" -Value '<manifest />'
    Set-Content -Path "$overlay\res\xml\network_security_config.xml" -Value '<network-security-config />'
    $env:MEOWWAVE_ANDROID_DEBUG_OVERLAY = 'stale-overlay'
    Assert-Dispatch @('build-apk') @($ci, $metadata, "npm|$client|run tauri -- android build --ci --debug --apk --target aarch64 --split-per-abi", "tls|$overlay")
    Assert-Dispatch @('build-apk', 'release') @($ci, $metadata, "npm|$client|run tauri -- android build --ci --apk --target aarch64 --split-per-abi")
    & git -C $root check-ignore -q -- 'apps/client/src-tauri/gen/android/app/src/debug/res/raw/local-server.crt'
    if ($LASTEXITCODE -ne 0) { throw 'Local Android debug certificate is not ignored' }
    Write-Host 'Client-only build dispatch verified; no Server or Storage build or deployment.'
}
finally {
    foreach ($name in $previous.Keys) {
        [Environment]::SetEnvironmentVariable($name, $previous[$name], 'Process')
    }
    Remove-Item -LiteralPath $fixture -Recurse -Force -ErrorAction SilentlyContinue
}

# Negative-path assertions deliberately leave LASTEXITCODE non-zero. All
# assertions and cleanup succeeded if execution reaches this point.
exit 0
