param(
    [Parameter(Mandatory = $true)]
    [string[]]$Repositories,
    [int]$MaxCount = 1000,
    [int]$Iterations = 300
)

$ErrorActionPreference = "Stop"
$paths = $Repositories | ForEach-Object {
    (Resolve-Path -LiteralPath $_).Path
}
if ($paths.Count -lt 2) {
    throw "At least two repositories are required"
}
cargo run --release --locked `
    --manifest-path tools/competitor-bench/Cargo.toml -- `
    --cross-repo $MaxCount $Iterations $paths
