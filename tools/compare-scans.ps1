#Requires -Version 7.0
param([Parameter(Mandatory)][ValidateSet(100000,1000000)][int]$Entries)
$ErrorActionPreference='Stop'
if ($env:RUNNER_ENVIRONMENT -ne 'github-hosted') {throw 'Large fixtures require a disposable hosted runner.'}
$lab = Join-Path $env:RUNNER_TEMP ('atlas-perf-' + [guid]::NewGuid())
$bin = Join-Path $env:RUNNER_TEMP 'compare-binaries'
$env:CARGO_TARGET_DIR = $bin
$old = '643500b22792b61e684851acff0bf2cc04a17e95'
$head = git rev-parse HEAD
$tools = @{}
foreach ($kind in 'alpha','beta') {
    $manifest = if ($kind -eq 'alpha') { 'baseline/Cargo.toml' } else { 'Cargo.toml' }
    cargo build --manifest-path $manifest --release --locked --bin bench
    if ($LASTEXITCODE) {throw 'Build failed.'}
    $tools[$kind] = (New-Item -ItemType Directory -Path (Join-Path $env:RUNNER_TEMP $kind)).FullName
    Copy-Item -LiteralPath "$bin/release/bench.exe" -Destination $tools[$kind]
}
$bench = Join-Path $PSScriptRoot 'Atlas-0.7-benchmark.ps1'
& $bench -Mode Generate -Entries $Entries -Fixture $lab -AllowLargeFixture
$csv=Join-Path $env:RUNNER_TEMP 'measurements.csv'
foreach ($kind in 'alpha','beta') {
    if ($kind -eq 'beta') {$env:ATLAS_TIMING='1'}
    & "$($tools[$kind])/bench.exe" "$lab/data" 10
    if ($LASTEXITCODE) {throw 'Warmup failed.'}
}
$env:ATLAS_TIMING=$null
for ($i=1; $i -le 5; $i++) {
    $order = if ($i % 2) { 'alpha','beta' } else { 'beta','alpha' }
    foreach ($kind in $order) {
        $rev=if ($kind -eq 'alpha') {$old} else {$head}
        & $bench -Mode Measure -AllowLargeFixture -Fixture $lab -Threads @(10) -Run $i -Condition OS-warm -DiskModel 'GitHub hosted virtual NTFS' -Bench "$($tools[$kind])/bench.exe" -OutputCsv $csv -Commit $rev | Out-Null
    }
}
$results=Import-Csv -LiteralPath $csv
if ($results.Count -ne 10) {throw 'Incomplete result set.'}
$results | ForEach-Object { Write-Output ("sample " + ($_ | ConvertTo-Json -Compress)) }
foreach ($group in ($results | Group-Object Commit)) {
    $time=($group.Group.ScanSeconds | ForEach-Object {[double]$_} | Sort-Object)[2]
    $bytes=($group.Group.PostStartPeakWorkingSetBytes | ForEach-Object {[long]$_} | Sort-Object)[2]
    Write-Output "median entries=$Entries commit=$($group.Name) seconds=$time peak_bytes=$bytes"
}
