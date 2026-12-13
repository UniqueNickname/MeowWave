#requires -Version 7.0
param(
    [string]$DeviceId,
    [string]$PackageDirectory,
    [string]$ClientDataRoot,
    [switch]$InstallOnly
)

$ErrorActionPreference = 'Stop'
if (!$IsWindows -or [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture -ne 'X64') {
    throw 'The analyzer package requires Windows x64.'
}
$repo = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '../..')).Path
if (!$ClientDataRoot) { $ClientDataRoot = Join-Path $env:APPDATA 'app.meowwave.client' }
if (!$PackageDirectory) { $PackageDirectory = Join-Path $repo 'target/analysis-package/bundle' }

function Invoke-Server([string[]]$Arguments) {
    & cargo run --locked -p meowwave-server --bin meowwave-server -- @Arguments
    if ($LASTEXITCODE -ne 0) { throw 'Server embedding configuration failed.' }
}

function Assert-Package([string]$Directory, $Definition) {
    $expected = @{
        'audio.onnx' = $Definition.artifact_digest
        'meowwave-analyzer.exe' = $Definition.manifest.windows.runner_sha256
        'onnxruntime.dll' = $Definition.manifest.windows.onnxruntime_sha256
    }
    foreach ($name in $expected.Keys) {
        $hash = $expected[$name]
        $path = Join-Path $Directory $name
        if ($hash -cnotmatch '^[a-f0-9]{64}$' -or
            !(Test-Path -LiteralPath $path -PathType Leaf) -or
            ((Get-Item -LiteralPath $path).Attributes -band [IO.FileAttributes]::ReparsePoint) -or
            (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash -ne $hash) {
            throw "Missing or incompatible analyzer file: $name. Use the original verified bundle."
        }
    }
}

Push-Location -LiteralPath $repo
try {
    if (!$InstallOnly) {
        if (!$env:MEOWWAVE_DB_PATH -or !(Test-Path -LiteralPath $env:MEOWWAVE_DB_PATH -PathType Leaf)) {
            throw 'Existing server database required. Run through meowwave.cmd or set MEOWWAVE_DB_PATH.'
        }
        if (!$DeviceId) {
            Invoke-Server @('embedding-devices')
            $DeviceId = Read-Host 'Enter the device UUID of the Windows PC you explicitly trust'
        }
        $DeviceId = ([guid]::Parse($DeviceId)).ToString()
    }

    $modelPath = Join-Path $PackageDirectory 'model.json'
    if (!(Test-Path -LiteralPath $modelPath -PathType Leaf)) {
        $defaultBundle = Join-Path $repo 'target/analysis-package/bundle'
        if ($PackageDirectory -ne $defaultBundle) { throw 'Specified bundle has no model.json.' }
        if (!(Get-Command cmake -ErrorAction SilentlyContinue)) {
            throw 'CMake is required to build the package. Install it or supply the original unpacked bundle.'
        }
        & (Join-Path $PSScriptRoot 'build-package.ps1') | Write-Host
    }
    $modelPath = (Resolve-Path -LiteralPath $modelPath).Path
    $definition = Get-Content -LiteralPath $modelPath -Raw | ConvertFrom-Json
    $digest = $definition.artifact_digest
    if ($digest -cnotmatch '^[a-f0-9]{64}$' -or
        $definition.manifest.runtime -ne 'onnxruntime' -or $definition.dim -ne 512) {
        throw 'Invalid CLAP model definition.'
    }
    $source = Join-Path $PackageDirectory "analysis/$digest"
    Assert-Package $source $definition

    $root = Join-Path $ClientDataRoot 'analysis'
    New-Item -ItemType Directory -Force -Path $root | Out-Null
    $destination = Join-Path $root $digest
    if (Test-Path -LiteralPath $destination) {
        Assert-Package $destination $definition
    } else {
        $stage = Join-Path $root ('.install-' + [guid]::NewGuid().ToString())
        try {
            New-Item -ItemType Directory -Path $stage | Out-Null
            foreach ($name in @('audio.onnx', 'meowwave-analyzer.exe', 'onnxruntime.dll',
                'MODEL-LICENSE.txt', 'ONNXRUNTIME-LICENSE.txt', 'ThirdPartyNotices.txt')) {
                Copy-Item -LiteralPath (Join-Path $source $name) -Destination $stage
            }
            Assert-Package $stage $definition
            [IO.Directory]::Move($stage, $destination)
        } finally {
            if (Test-Path -LiteralPath $stage) { Remove-Item -LiteralPath $stage -Recurse -Force }
        }
    }
    if (!$InstallOnly) {
        Invoke-Server @('embedding-setup', $modelPath, $DeviceId)
    }
    if (Test-Path -LiteralPath (Join-Path $root 'paused')) {
        Write-Warning 'Analysis is paused. Remove analysis/paused when you want to resume.'
    }
    Write-Host "Verified analyzer installed: $destination"
    Write-Host 'The signed-in Windows client will scan existing permanent downloads automatically.'
} finally {
    Pop-Location
}
