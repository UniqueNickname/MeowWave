# Verify the real .cmd dispatch without installing an SDK or building services.
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
$root = Split-Path -Parent $PSScriptRoot
$entry = Join-Path $root 'meowwave.cmd'
$client = Join-Path $root 'apps\client'
$fixture = Join-Path ([System.IO.Path]::GetTempPath()) "meowwave-build-$([guid]::NewGuid())"
$previous = @{}
foreach ($name in @('PATH', 'ANDROID_HOME', 'NDK_HOME', 'MW_BUILD_TRACE', 'MW_BUILD_FAIL')) {
    $previous[$name] = [Environment]::GetEnvironmentVariable($name, 'Process')
}
try {
    New-Item -ItemType Directory -Path "$fixture\sdk", "$fixture\ndk" -Force | Out-Null
    @'
@echo off
>>"%MW_BUILD_TRACE%" echo npm^|%CD%^|%*
if /i "%~1"=="ci" if "%MW_BUILD_FAIL%"=="ci" exit /b 31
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

    $ci = "npm|$client|ci"
    $metadata = "cargo|$client|metadata --locked --format-version 1 --manifest-path src-tauri/Cargo.toml"
    Assert-Dispatch @('build-exe') @($ci, "npm|$client|run tauri -- build --no-bundle -- --locked")
    Assert-Dispatch @('build-apk') @($ci, $metadata, "npm|$client|run tauri -- android build --ci --debug --apk --target aarch64 --split-per-abi")
    Assert-Dispatch @('build-apk', 'release') @($ci, $metadata, "npm|$client|run tauri -- android build --ci --apk --target aarch64 --split-per-abi")
    Assert-Dispatch @('build-apk', 'invalid') @() 1
    Assert-Dispatch @('build-apk') @($ci) 1 'ci'
    Assert-Dispatch @('build-exe') @($ci, "npm|$client|run tauri -- build --no-bundle -- --locked") 37 'build'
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
