#Requires -Version 7.0
# Prereleases only. Does not create a tag, upload files or publish a release.
[CmdletBinding()]
param([Parameter(Mandatory)][string]$OutputDirectory)

$ErrorActionPreference = 'Stop'
if (-not $IsWindows) { throw 'Use a Windows x64 MSVC host.' }
$destination = [IO.Path]::GetFullPath($OutputDirectory, (Get-Location).Path)
$priorFlags = $env:CARGO_ENCODED_RUSTFLAGS
Push-Location (Join-Path $PSScriptRoot '..')
try {
    $commit = git rev-parse --verify HEAD
    if ($LASTEXITCODE -or $commit -notmatch '^[a-f0-9]{40}$') { throw 'Expected a Git checkout.' }
    $changes = git status --porcelain
    if ($LASTEXITCODE -or $changes) { throw 'Build a clean commit.' }
    $target = 'x86_64-pc-windows-msvc'
    $raw = cargo metadata --locked --format-version 1 --filter-platform $target
    if ($LASTEXITCODE) { throw 'Unable to read the dependency graph.' }
    $graph = ($raw -join [Environment]::NewLine) | ConvertFrom-Json -Depth 100
    $app = $graph.packages | Where-Object { $_.id -ceq $graph.resolve.root }
    if ($app.name -cne 'Atlas' -or $app.version -notmatch '^\d+\.\d+\.\d+-(alpha|beta|rc)\.\d+$') {
        throw 'Expected an Atlas preview version.'
    }
    $version = $app.version
    $zipName = "Atlas-$version-windows-x64.zip"
    [void][IO.Directory]::CreateDirectory($destination)
    $archive = Join-Path $destination $zipName
    $sums = Join-Path $destination 'SHA256SUMS'
    if ((Test-Path -LiteralPath $archive) -or (Test-Path -LiteralPath $sums)) {
        throw 'Choose an empty output directory.'
    }
    # Rust panic locations and the PE debug directory can disclose the builder's profile.
    $env:CARGO_ENCODED_RUSTFLAGS = @(
        "--remap-path-prefix=$env:USERPROFILE=/build/profile"
        "--remap-path-prefix=$((Get-Location).Path)=/atlas"
        '-Clink-arg=/PDBALTPATH:%_PDB%'
    ) -join [char]31
    cargo build --locked --release --target $target --bin Atlas
    if ($LASTEXITCODE) { throw 'Build failed.' }
    $exe = Join-Path $graph.target_directory "$target/release/Atlas.exe"
    $bytes = [IO.File]::ReadAllBytes($exe)
    $text = [Text.Encoding]::UTF8.GetString($bytes)
    foreach ($path in $env:USERPROFILE, (Get-Location).Path) {
        if ($text.Contains($path,[StringComparison]::OrdinalIgnoreCase) -or
            $text.Contains($path.Replace('\','/'),[StringComparison]::OrdinalIgnoreCase)) {
            throw 'A local machine path remains in the binary.'
        }
    }
    $dependencies = @($graph.packages | Where-Object { $_.source } |
        Select-Object name, version, license, repository | Sort-Object name,version)
    $meta = [ordered]@{
        version = $version
        commit = $commit
        target = $target
        rust = (rustc -V)
        binarySha256 = (Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash.ToLowerInvariant()
        lockedTargetPackages = $dependencies
    }
    $notices = & (Join-Path $PSScriptRoot 'third-party.ps1') -Graph $graph
    $zip = [IO.Compression.ZipFile]::Open($archive, [IO.Compression.ZipArchiveMode]::Create)
    try {
        [void][IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, $exe, 'Atlas.exe')
        foreach ($doc in 'LICENSE','docs/RustyFiles-LICENSE.txt','docs/beta-validation.md','docs/atlas-map.png','README.md','README.pt-BR.md','CHANGELOG.md','ROADMAP.md','ROADMAP.pt-BR.md','SECURITY.md','SUPPORT.md','docs/Atlas-0.7-protocolo-de-benchmark.md') {
            [void][IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip,(Resolve-Path -LiteralPath $doc).Path,$doc)
        }
        $thirdParty = [IO.StreamWriter]::new($zip.CreateEntry('THIRD-PARTY-NOTICES.txt').Open())
        try { $thirdParty.Write($notices) } finally { $thirdParty.Dispose() }
        $manifest = [IO.StreamWriter]::new($zip.CreateEntry('build.json').Open())
        try { $manifest.WriteLine(($meta | ConvertTo-Json -Depth 8)) } finally { $manifest.Dispose() }
    } finally { $zip.Dispose() }
    $verified = [IO.Compression.ZipFile]::OpenRead($archive)
    try {
        $stream = $verified.GetEntry('Atlas.exe').Open()
        try { $actual = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($stream)) }
        finally { $stream.Dispose() }
        if ($actual -ne $meta.binarySha256) { throw 'Archive binary hash mismatch.' }
    } finally { $verified.Dispose() }
    $hash = (Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash.ToLowerInvariant()
    "$hash  $zipName" | Set-Content -LiteralPath $sums -Encoding ascii
    Write-Output "$hash  $zipName"
} finally {
    $env:CARGO_ENCODED_RUSTFLAGS = $priorFlags
    Pop-Location
}
