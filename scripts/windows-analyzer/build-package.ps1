#requires -Version 7.0
param(
    [string]$AssetDirectory,
    [string]$OutputDirectory
)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$repo = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '../..')).Path
if (!$AssetDirectory) { $AssetDirectory = Join-Path $repo 'target/analysis-assets' }
if (!$OutputDirectory) { $OutputDirectory = Join-Path $repo 'target/analysis-package' }
New-Item -ItemType Directory -Force -Path $AssetDirectory, $OutputDirectory | Out-Null
$AssetDirectory = (Resolve-Path -LiteralPath $AssetDirectory).Path
$OutputDirectory = (Resolve-Path -LiteralPath $OutputDirectory).Path

$revision = '02f1323bfd1363e2c74de5f4da73d84e324afd00'
$modelUrl = "https://huggingface.co/codebucketsolutions/larger-clap-music-and-speech-onnx/resolve/$revision"
$digest = 'baa68c1c2509ac24a519d5bdee8b49ec84baad8c1a908c3314af52d7cc27ebaa'
$licenseDigest = 'cfc7749b96f63bd31c3c42b5c471bf756814053e847c10f3eb003417bc523d30'
$runtimeVersion = '1.24.4'
$runtimeName = "onnxruntime-win-x64-$runtimeVersion"
$runtimeUrl = "https://github.com/microsoft/onnxruntime/releases/download/v$runtimeVersion/$runtimeName.zip"
$runtimeDigest = 'd2319fddfb6ea4db99ccc4b60c85c517bcd855721f5daa6a06d40d7cb2ee2357'

function Get-CheckedFile([string]$Uri, [string]$Destination, [string]$Digest) {
    if (!(Test-Path -LiteralPath $Destination -PathType Leaf)) {
        $download = "$Destination.download"
        Invoke-WebRequest -Uri $Uri -OutFile $download -TimeoutSec 120
        if ((Get-FileHash -LiteralPath $download -Algorithm SHA256).Hash -ne $Digest) {
            throw "SHA-256 mismatch for $Uri"
        }
        Move-Item -LiteralPath $download -Destination $Destination -Force
    }
    if ((Get-FileHash -LiteralPath $Destination -Algorithm SHA256).Hash -ne $Digest) {
        throw "SHA-256 mismatch for $Destination"
    }
}

$model = Join-Path $AssetDirectory 'audio.onnx'
$runtimeArchive = Join-Path $AssetDirectory 'ort.zip'
$license = Join-Path $AssetDirectory 'MODEL-LICENSE.txt'
Get-CheckedFile "$modelUrl/audio.int8.onnx" $model $digest
Get-CheckedFile $runtimeUrl $runtimeArchive $runtimeDigest
Get-CheckedFile "$modelUrl/LICENSE" $license $licenseDigest
Expand-Archive -LiteralPath $runtimeArchive -DestinationPath $AssetDirectory -Force
$runtime = Join-Path $AssetDirectory $runtimeName
$build = Join-Path $OutputDirectory 'build'
cmake -S $PSScriptRoot -B $build -A x64 "-DONNXRUNTIME_DIR=$runtime"
if ($LASTEXITCODE -ne 0) { throw 'CMake configuration failed' }
cmake --build $build --config Release
if ($LASTEXITCODE -ne 0) { throw 'Analyzer build failed' }

$bundle = Join-Path $OutputDirectory 'bundle'
$package = Join-Path $bundle "analysis/$digest"
New-Item -ItemType Directory -Force -Path $package | Out-Null
$runner = Join-Path $build 'Release/meowwave-analyzer.exe'
$dll = Join-Path $runtime 'lib/onnxruntime.dll'
Copy-Item -LiteralPath $runner, $dll, $model, $license -Destination $package -Force
Copy-Item -LiteralPath (Join-Path $runtime 'LICENSE') -Destination (Join-Path $package 'ONNXRUNTIME-LICENSE.txt') -Force
Copy-Item -LiteralPath (Join-Path $runtime 'ThirdPartyNotices.txt') -Destination $package -Force

$definition = [ordered]@{
    id = 'd5c586c1-1269-5936-94c5-9c1f6c59884f'
    name = 'LAION CLAP Music and Speech (int8)'
    version = 'clap-htsat-base-int8-mf-v1'
    dim = 512
    artifact_digest = $digest
    license = 'Apache-2.0'
    manifest = [ordered]@{
        runtime = 'onnxruntime'
        sample_rate = 48000
        channels = 1
        window_ms = 10000
        aggregation = 'window_mean_l2'
        preprocessing = 'media_foundation_mono_48khz_repeatpad_v1'
        model_revision = $revision
        onnxruntime_version = $runtimeVersion
        windows = [ordered]@{
            runner_sha256 = (Get-FileHash -LiteralPath $runner -Algorithm SHA256).Hash.ToLowerInvariant()
            onnxruntime_sha256 = (Get-FileHash -LiteralPath $dll -Algorithm SHA256).Hash.ToLowerInvariant()
            directml = $false
        }
    }
}
$definition | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath (Join-Path $bundle 'model.json') -Encoding utf8
$archive = Join-Path $OutputDirectory 'meowwave-clap-windows-x64.zip'
Compress-Archive -Path (Join-Path $bundle '*') -DestinationPath $archive -Force
Write-Output $archive
