$ErrorActionPreference = 'Stop'
if (!(Get-Command ffmpeg -ErrorAction SilentlyContinue) -or
    !(Get-Command ffprobe -ErrorAction SilentlyContinue)) {
    choco install ffmpeg --yes --no-progress
    if ($LASTEXITCODE -ne 0) { throw 'FFmpeg installation failed' }
    $env:PATH += ";$env:ChocolateyInstall\bin"
    "$env:ChocolateyInstall\bin" >> $env:GITHUB_PATH
}
ffmpeg -version
if ($LASTEXITCODE -ne 0) { throw 'FFmpeg unavailable' }
ffprobe -version
if ($LASTEXITCODE -ne 0) { throw 'FFprobe unavailable' }
