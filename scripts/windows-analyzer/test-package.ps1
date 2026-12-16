#requires -Version 7.0
param([string]$PackageDirectory)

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
cargo test --locked --manifest-path $manifest --features custom-protocol library::local_audio::analysis -- --include-ignored --nocapture --test-threads=1
if ($LASTEXITCODE -ne 0) { throw 'Windows analysis checks failed' }
