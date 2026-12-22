# Installs the pinned official package into the current user's tools directory.
# No administrator rights or global PATH changes.
$ErrorActionPreference = 'Stop'
$uri = 'https://github.com/xinntao/Real-ESRGAN/releases/download/v0.2.5.0/realesrgan-ncnn-vulkan-20220424-windows.zip'
$sha = 'ABC02804E17982A3BE33675E4D471E91EA374E65B70167ABC09E31ACB412802D'
$root = Join-Path $env:LOCALAPPDATA 'MeowWave\tools'
$destination = Join-Path $root 'realesrgan-20220424'
$executable = Join-Path $destination 'realesrgan-ncnn-vulkan.exe'
if (Test-Path -LiteralPath $destination) {
    if (!(Test-Path -LiteralPath $executable -PathType Leaf)) {
        throw "Existing installation is incomplete: $destination. Repair it manually."
    }
    Write-Host "Already installed: $executable"
    exit 0
}
New-Item -ItemType Directory -Path $root -Force | Out-Null
$stage = Join-Path $root ([Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $stage | Out-Null
try {
    $archive = Join-Path $stage 'package.zip'
    $unpacked = Join-Path $stage 'unpacked'
    Invoke-WebRequest -UseBasicParsing -Uri $uri -OutFile $archive
    if ((Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash -ne $sha) {
        throw 'Real-ESRGAN package SHA-256 does not match the pinned release.'
    }
    Expand-Archive -LiteralPath $archive -DestinationPath $unpacked
    foreach ($file in @('realesrgan-ncnn-vulkan.exe', 'models\realesrgan-x4plus.bin',
        'models\realesrgan-x4plus.param', 'models\realesrgan-x4plus-anime.bin', 'models\realesrgan-x4plus-anime.param')) {
        if (!(Test-Path -LiteralPath (Join-Path $unpacked $file) -PathType Leaf)) { throw "Package is missing $file" }
    }
    Move-Item -LiteralPath $unpacked -Destination $destination
    Write-Host "Installed: $executable. Restart MeowWave."
} finally {
    if (Test-Path -LiteralPath $stage) { Remove-Item -LiteralPath $stage -Recurse -Force }
}
