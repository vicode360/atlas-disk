#Requires -Version 7.0
$ErrorActionPreference = 'Stop'
if ($env:RUNNER_ENVIRONMENT -ne 'github-hosted') { throw 'Requires a disposable hosted runner.' }
$root = (New-Item -ItemType Directory -Path (Join-Path $env:RUNNER_TEMP ('atlas-ntfs-' + [guid]::NewGuid()))).FullName
$env:ATLAS_TEST_NTFS = $root
$denied = (New-Item -ItemType Directory -Path (Join-Path $root 'denied')).FullName
[IO.File]::WriteAllText((Join-Path $denied 'hidden.txt'), 'fixture')
$sparse = Join-Path $root 'sparse.bin'
$compressed = Join-Path $root 'compressed.bin'
[IO.File]::WriteAllBytes($compressed, [byte[]]::new(2MB))
compact.exe /C /F $compressed
if ($LASTEXITCODE) { throw 'Compression failed.' }
[IO.File]::WriteAllBytes($sparse, [byte[]]::new(0))
fsutil.exe sparse setflag $sparse
if ($LASTEXITCODE) { throw 'Sparse setup failed.' }
$stream = [IO.File]::OpenWrite($sparse)
try { $stream.SetLength(2MB) } finally { $stream.Dispose() }
$sid = '*' + [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
try {
    icacls.exe $denied /deny "$($sid):(RD)" | Out-Null
    if ($LASTEXITCODE) { throw 'ACL setup failed.' }
    $log = cargo test --locked --release --bin Atlas validation::hosted_special_allocations -- --ignored --exact
    $log
    if ($LASTEXITCODE -or -not ($log -match 'test result: ok. 1 passed')) { throw 'NTFS check failed.' }
} finally {
    icacls.exe $denied /remove:d $sid | Out-Null
    if ($LASTEXITCODE) { throw 'ACL restore failed.' }
}
