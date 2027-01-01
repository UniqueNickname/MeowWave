param(
    [Parameter(Mandatory)]
    [ValidateSet('unit', 'admin', 'integration')]
    [string]$Suite
)

$ErrorActionPreference = 'Stop'
$options = @('test', '--locked', '--workspace', '--features', 'meowwave-server/offline-fixtures')
if ($Suite -eq 'unit') {
    cargo @options --lib --bins
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    cargo @options --doc
    exit $LASTEXITCODE
}

# Keep whole integration binaries together so their tests share the SQLite
# template. Cargo metadata also includes explicitly declared test targets.
$metadata = cargo metadata --format-version 1 --locked --no-deps | ConvertFrom-Json
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
$targets = @($metadata.packages.targets | Where-Object { $_.kind -contains 'test' } |
    Select-Object -ExpandProperty name -Unique)
if (!$targets.Count) { throw 'No integration tests discovered' }

# The admin and catalog suites plus imports took 273 s of 520 s on Windows.
# Every other target, including new ones, goes to the complementary runner.
$selected = @($targets | Where-Object {
    $heavy = $_ -match '^(admin_|catalog_|imports$)'
    $heavy -eq ($Suite -eq 'admin')
})
if (!$selected.Count -or $selected.Count -eq $targets.Count) {
    throw 'Expected two nonempty integration suites'
}
Write-Host "Running $($selected.Count) of $($targets.Count) integration targets: $($selected -join ', ')"
foreach ($name in $selected) { $options += @('--test', $name) }
cargo @options
exit $LASTEXITCODE
