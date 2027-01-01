#requires -Version 7.0
param([string]$PackageDirectory, [string]$TestBinary)

$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '../..')).Path
if (!$PackageDirectory) { $PackageDirectory = Join-Path $repo 'target/analysis-package' }
$PackageDirectory = (Resolve-Path -LiteralPath $PackageDirectory).Path
$fixtures = Join-Path $PackageDirectory 'smoke-audio'
New-Item -ItemType Directory -Force -Path $fixtures | Out-Null

$tone = 'sine=frequency=440:sample_rate=44100:duration=6'
ffmpeg -hide_banner -loglevel error -y -f lavfi -i $tone -ac 2 -c:a libmp3lame (Join-Path $fixtures 'tone.mp3')
if ($LASTEXITCODE -ne 0) { throw 'Could not generate the MP3 fixture' }
ffmpeg -hide_banner -loglevel error -y -f lavfi -i $tone -ac 2 -c:a aac (Join-Path $fixtures 'tone.m4a')
if ($LASTEXITCODE -ne 0) { throw 'Could not generate the M4A fixture' }
ffmpeg -hide_banner -loglevel error -y -f lavfi -i 'anoisesrc=color=pink:sample_rate=48000:duration=32:seed=17' -c:a flac (Join-Path $fixtures 'noise.flac')
if ($LASTEXITCODE -ne 0) { throw 'Could not generate the FLAC fixture' }

$env:MEOWWAVE_CLAP_TEST_BUNDLE = Join-Path $PackageDirectory 'bundle'
$env:MEOWWAVE_CLAP_TEST_AUDIO = $fixtures
$manifest = Join-Path $repo 'apps/client/src-tauri/Cargo.toml'
$filter = 'library::local_audio::analysis'
if ($PSBoundParameters.ContainsKey('TestBinary')) {
    $TestBinary = (Resolve-Path -LiteralPath $TestBinary).Path
    $previousPath = $env:PATH
    Push-Location (Split-Path $manifest)
    try {
        # Cargo normally adds the directory containing WebView2Loader.dll.
        $env:PATH = "$(Join-Path $PWD 'target/debug');$previousPath"
        $ignored = & $TestBinary $filter --ignored --list
        if ($LASTEXITCODE -ne 0 -or
            !($ignored -match '::real_clap_package_runs_inside_the_worker_job_object: test$') -or
            !($ignored -match '::windows_worker_publishes_a_real_embedding_for_verified_local_audio: test$')) {
            throw 'Missing Windows CLAP integration tests'
        }
        & $TestBinary $filter --include-ignored --nocapture --test-threads=1
    } finally {
        $env:PATH = $previousPath
        Pop-Location
    }
} else {
    cargo test --locked --manifest-path $manifest --features custom-protocol $filter -- --include-ignored --nocapture --test-threads=1
}
if ($LASTEXITCODE -ne 0) { throw 'Windows analysis checks failed' }
