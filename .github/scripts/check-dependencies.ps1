# Audit third-party packages for the shipped Windows target. Atlas's own
# redistribution license is not decided in this PR.
param(
    [string]$DenyExecutable = 'cargo-deny',
    [string]$AdvisoryDbPath
)
$ErrorActionPreference = 'Stop'
$workspace = (Resolve-Path (Join-Path $PSScriptRoot '../..')).Path
$old = Get-Location
$scratch = New-Item -ItemType Directory -Path (Join-Path ([IO.Path]::GetTempPath()) ('atlas-deny-' + [guid]::NewGuid()))
$p = Join-Path $scratch.FullName 'metadata.json'
try {
    Set-Location $workspace
    $metadata = cargo +stable metadata --locked --format-version 1 --filter-platform x86_64-pc-windows-msvc
    if ($LASTEXITCODE -ne 0) { throw 'Cargo metadata failed.' }
    $graph = ($metadata -join [char]10) | ConvertFrom-Json -Depth 100
    $atlas = @($graph.packages | Where-Object {
        $_.name -ceq 'Atlas' -and $_.source -eq $null -and
        $_.id -ceq $graph.resolve.root -and $_.id -cin $graph.workspace_members
    })
    if ($atlas.Count -ne 1 -or $graph.packages.Count -lt 2) { throw 'Unexpected workspace or empty dependency graph.' }
    # Only mark the first-party package as unpublished for this license check.
    # Keep its graph node and all dependencies. Never change either Cargo file.
    if (-not $atlas[0].license -and -not $atlas[0].license_file) {
        $atlas[0].publish = @()
        Write-Host 'Atlas first-party license review is out of scope. Dependency checks remain enabled.'
    } else {
        Write-Host 'Atlas declares a license; checking it with the dependency policy.'
    }
    $graph | ConvertTo-Json -Depth 100 -Compress | Set-Content -LiteralPath $p -Encoding utf8NoBOM
    $config = Join-Path $workspace 'deny.toml'
    if ($AdvisoryDbPath) {
        # Optional isolated cache in local tests using an absolute local path.
        $db = [IO.Path]::GetFullPath($AdvisoryDbPath).Replace('\', '/')
        if ($db.Contains("'")) { throw 'Invalid advisory cache path.' }
        $copy = Join-Path $scratch.FullName 'deny.toml'
        $contents = (Get-Content -LiteralPath $config -Raw).Replace('[advisories]', "[advisories]`ndb-path = '$db'")
        $contents | Set-Content -LiteralPath $copy -Encoding utf8NoBOM
        $config = $copy
    }
    & $DenyExecutable deny --locked --config $config --metadata-path $p check advisories licenses
    if ($LASTEXITCODE -ne 0) { throw 'Cargo dependency audit failed.' }
} finally {
    Set-Location $old
    # Delete only our two named scratch files, never recurse.
    $p,(Join-Path $scratch.FullName 'deny.toml') | Where-Object { Test-Path -LiteralPath $_ } | ForEach-Object { Remove-Item -LiteralPath $_ }
    Remove-Item -LiteralPath $scratch.FullName
}
