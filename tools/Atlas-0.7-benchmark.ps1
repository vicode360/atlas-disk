# Atlas disk synthetic benchmark: Windows PowerShell 7, never deletes files.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateSet('Generate','Measure')][string]$Mode,
    [Parameter(Mandatory)][string]$Fixture,
    [ValidateSet(128,100000,1000000)][int]$Entries = 128,
    [switch]$AllowLargeFixture,
    [string]$Bench,
    [string]$Commit,
    [string]$OutputCsv,
    [string]$DiskModel,
    [ValidateSet('Smoke','OS-warm','guest-first-read','after-reboot-first-read')][string]$Condition = 'Smoke',
    [ValidateSet(1,4,10)][int[]]$Threads = @(1,4,10),
    [ValidateRange(1,5)][int]$Run = 1
)
$ErrorActionPreference = 'Stop'
if (-not $IsWindows) { throw 'Use PowerShell 7 on Windows.' }

function Assert-LocalNtfs([string]$Directory) {
    $parent = Get-Item -Force -LiteralPath $Directory
    if (-not $parent.PSIsContainer -or $parent.FullName -notmatch '^[A-Za-z]:\\') {
        throw 'Expected a local Windows directory.'
    }
    $volume = [IO.DriveInfo]::new($parent.Root.Name)
    if ($volume.DriveType -ne 'Fixed' -or $volume.DriveFormat -cne 'NTFS') {
        throw 'Expected a local, fixed NTFS volume.'
    }
    for ($d = $parent; $null -ne $d; $d = $d.Parent) {
        if ($d.Attributes -band [IO.FileAttributes]::ReparsePoint) {
            throw 'The corpus must not be under a junction, mount point or symbolic link.'
        }
    }
    return $volume
}

if ($Mode -eq 'Generate') {
    $p = [IO.Path]::GetFullPath($Fixture, (Get-Location).ProviderPath)
    $volume = Assert-LocalNtfs (Split-Path -Parent $p)
    if ([IO.Path]::GetFileName($p) -notmatch '^atlas-perf-[A-Za-z0-9_-]+$') {
        throw 'Choose a new folder named atlas-perf-...'
    }
    if (Test-Path -LiteralPath $p) { throw 'The fixture path already exists.' }
    if ($Entries -gt 128 -and -not $AllowLargeFixture) {
        throw 'Large corpus generation needs explicit -AllowLargeFixture in a designated lab.'
    }
    $required = switch ($Entries) { 100000 { 4GB }; 1000000 { 12GB }; default { 20MB } }
    if ($volume.AvailableFreeSpace -lt $required) {
        throw 'Not enough free disk space for the chosen synthetic corpus.'
    }

    Add-Type -TypeDefinition @'
using System;
using System.IO;
using System.ComponentModel;
using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;
public static class AtlasSyntheticCorpus {
    [StructLayout(LayoutKind.Sequential)]
    struct FileStandardInfo {
        public long AllocationSize;
        public long EndOfFile;
        public uint NumberOfLinks;
        public byte DeletePending;
        public byte Directory;
    }
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool GetFileInformationByHandleEx(
        SafeFileHandle file, int infoClass, out FileStandardInfo info, uint size);
    public static long Generate(string root, int folders, int filesPerFolder) {
        byte[] payload = new byte[4096];
        for (int i = 0; i < payload.Length; ++i) payload[i] = (byte)((i * 73 + 17) % 251);
        long allocation = 0;
        for (int f = 0; f < folders; ++f) {
            string directory = Path.Combine(root, $"d{f:0000}");
            System.IO.Directory.CreateDirectory(directory);
            for (int i = 0; i < filesPerFolder; ++i) {
                string file = Path.Combine(directory, $"f{i:0000}.bin");
                using (var output = new FileStream(file, FileMode.CreateNew, FileAccess.Write, FileShare.None)) {
                    if (i % 16 == 0) output.Write(payload, 0, payload.Length);
                }
                using var verification = new FileStream(file, FileMode.Open, FileAccess.Read, FileShare.Read);
                if (!GetFileInformationByHandleEx(verification.SafeFileHandle, 1, out FileStandardInfo info,
                        (uint)Marshal.SizeOf<FileStandardInfo>()))
                    throw new Win32Exception(Marshal.GetLastWin32Error());
                allocation = checked(allocation + info.AllocationSize);
            }
        }
        return allocation;
    }
}
'@
    $n = switch ($Entries) { 128 { 2 }; 100000 { 100 }; 1000000 { 1000 } }
    $filesPerFolder = [int]($Entries / $n - 1)
    $fixtureDir = New-Item -ItemType Directory -Path $p
    $data = New-Item -ItemType Directory -Path (Join-Path $fixtureDir.FullName 'data')
    $bytes = [AtlasSyntheticCorpus]::Generate($data.FullName, $n, $filesPerFolder)
    $manifest = [ordered]@{
        schema = 'atlas-perf-0.7/1'
        entries = $Entries
        files = $n * $filesPerFolder
        dirs_including_root = $n + 1
        bytes_allocated = $bytes
        created_utc = (Get-Date).ToUniversalTime().ToString('o')
        layout = 'one directory level; one 4096-byte file in 16; remaining files empty; no links'
    }
    $manifest | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $p 'manifest.json') -Encoding utf8NoBOM
    $manifest | ConvertTo-Json
    return
}

foreach ($needed in @($Bench,$Commit,$OutputCsv,$DiskModel)) {
    if ([string]::IsNullOrWhiteSpace($needed)) {
        throw 'Measure requires -Bench, -Commit, -OutputCsv and -DiskModel.'
    }
}
if ($Commit -cnotmatch '^[a-f0-9]{40}$') { throw 'Use the full lowercase commit for the built binary.' }
$exe = Get-Item -LiteralPath $Bench
if ($exe.Name -cne 'bench.exe' -or $exe.PSIsContainer -or
    $exe.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Expected the exact built bench.exe.' }
if ($Threads.Count -lt 1 -or ($Threads | Select-Object -Unique).Count -ne $Threads.Count) {
    throw 'Choose one thread lane or each batch lane once.'
}
if ($Condition -in @('guest-first-read','after-reboot-first-read') -and $Threads.Count -ne 1) {
    throw 'Use one lane only after each independently restored cold state.'
}

$p = (Get-Item -LiteralPath $Fixture).FullName
$null = Assert-LocalNtfs $p
$data = (Get-Item -LiteralPath (Join-Path $p 'data')).FullName
$null = Assert-LocalNtfs $data
$m = Get-Content -Raw -LiteralPath (Join-Path $p 'manifest.json') | ConvertFrom-Json
if ($m.schema -cne 'atlas-perf-0.7/1' -or $m.entries -notin @(128,100000,1000000) -or
    ($m.files + $m.dirs_including_root - 1) -ne $m.entries) {
    throw 'Expected an intact generated synthetic fixture manifest.'
}
if ($m.entries -gt 128 -and -not $AllowLargeFixture) {
    throw 'Large corpus measurement needs explicit -AllowLargeFixture in a designated lab.'
}
$os = Get-CimInstance Win32_OperatingSystem
$hostInfo = Get-CimInstance Win32_ComputerSystem
$cpu = Get-CimInstance Win32_Processor | Select-Object -First 1
$rust = rustc -V
if ($LASTEXITCODE -ne 0) { throw 'Record the public Rust toolchain string used to build the binary.' }
$exeHash = (Get-FileHash -LiteralPath $exe.FullName -Algorithm SHA256).Hash.ToLowerInvariant()

$info = [System.Diagnostics.ProcessStartInfo]::new($exe.FullName)
$info.UseShellExecute = $false
$info.CreateNoWindow = $true
$info.RedirectStandardOutput = $true
$info.RedirectStandardError = $true
$info.ArgumentList.Add($data)
foreach ($lane in $Threads) { $info.ArgumentList.Add([string]$lane) }
$watch = [System.Diagnostics.Stopwatch]::StartNew()
$proc = [System.Diagnostics.Process]::Start($info)
$out = $proc.StandardOutput.ReadToEndAsync()
$err = $proc.StandardError.ReadToEndAsync()
[long]$peak = 0
$peakKind = 'unavailable'
try {
    while (-not $proc.WaitForExit(10)) {
        try {
            $proc.Refresh()
            $peak = [Math]::Max($peak, $proc.PeakWorkingSet64)
            if ($peak -gt 0) { $peakKind = 'sampled-OS-peak-lower-bound' }
        } catch [System.InvalidOperationException] {}
    }
    $watch.Stop()
    try {
        $proc.Refresh()
        $last = $proc.PeakWorkingSet64
        if ($last -gt 0 -and $last -ge $peak) {
            $peak = $last
            $peakKind = 'final-OS-peak'
        }
    } catch [System.InvalidOperationException] {}
    if ($proc.ExitCode -ne 0) { throw ('bench failed: ' + $err.Result) }
    $lines = @(($out.Result -split '\r?\n') | Where-Object { $_ })
} finally {
    $proc.Dispose()
}

if ($lines.Count -ne $Threads.Count) { throw 'Unexpected number of benchmark lanes.' }
$pattern = '^threads=(1|4|10) time=([0-9.]+)s files=(\d+) dirs=(\d+) errors=(\d+) skipped=(\d+) bytes=(\d+)$'
$batch = [guid]::NewGuid().ToString('N')
$utc = (Get-Date).ToUniversalTime().ToString('o')
$rows = for ($i = 0; $i -lt $lines.Count; $i++) {
    $line = $lines[$i]
    if ($line -cnotmatch $pattern) { throw "Invalid benchmark output: $line" }
    if ([int]$Matches[1] -ne $Threads[$i] -or [long]$Matches[3] -ne $m.files -or
        [long]$Matches[4] -ne $m.dirs_including_root -or [long]$Matches[5] -ne 0 -or
        [long]$Matches[6] -ne 0 -or [long]$Matches[7] -ne $m.bytes_allocated) {
        throw "Incorrect scan results on lane $($Threads[$i]); do not report a performance pass."
    }
    [pscustomobject]@{
        UTC=$utc; Batch=$batch; Run=$Run; Commit=$Commit; ExeSha256=$exeHash; CorpusEntries=$m.entries
        Condition=$Condition; LanePosition=($i+1); Threads=$Threads[$i]; ScanSeconds=$Matches[2]
        WorkspaceFiles=$Matches[3]; WorkspaceDirs=$Matches[4]; AllocatedBytes=$Matches[7]
        ProcessWallMilliseconds=$watch.ElapsedMilliseconds; PostStartPeakWorkingSetBytes=$peak
        PeakKind=$peakKind; MemoryScope=$(if($Threads.Count -eq 1){'single-lane'}else{'whole-batch'})
        Cpu=$cpu.Name.Trim(); RamBytes=$hostInfo.TotalPhysicalMemory; DiskModel=$DiskModel
        Windows=$os.Caption; WindowsBuild=$os.BuildNumber; Rust=$rust
    }
}
$rows | Export-Csv -LiteralPath $OutputCsv -NoTypeInformation -Encoding utf8NoBOM -Append
$rows | Select-Object CorpusEntries,Condition,Threads,ScanSeconds,AllocatedBytes,PeakKind
