$ErrorActionPreference = 'Stop'

# Capture the exact test executable from Cargo. The target directory can
# contain binaries from other profiles or toolchains after a cache restore.
$binaries = @()
cargo test --locked --manifest-path src-tauri/Cargo.toml --features custom-protocol --message-format=json-render-diagnostics |
    ForEach-Object {
        if ($_.StartsWith('{"reason":')) {
            $message = $_ | ConvertFrom-Json
            if ($message.reason -eq 'compiler-artifact' -and $message.profile.test -and
                $message.target.name -eq 'meowwave_client' -and $message.executable) {
                $binaries += $message.executable
            }
        } else {
            Write-Output $_
        }
    }
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
if ($binaries.Count -ne 1) { throw 'Expected one native client library test executable' }
"binary=$($binaries[0])" >> $env:GITHUB_OUTPUT
