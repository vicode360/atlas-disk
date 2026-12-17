#Requires -Version 7.0
param([Parameter(Mandatory)] $Graph)
$ErrorActionPreference = 'Stop'
$packages = @($Graph.packages | Where-Object { $_.source } | Sort-Object name,version)
$licenses = [Collections.Generic.Dictionary[string,int]]::new([StringComparer]::Ordinal)
$sections = [Collections.Generic.List[string]]::new()
$index = [Text.StringBuilder]::new()
[void]$index.AppendLine('Atlas | Windows x64 | Third-party notices')
[void]$index.AppendLine('Components in the locked Windows build graph, including build tools.')
[void]$index.AppendLine('See build.json for repository URLs. Repeated texts are included once.')
[void]$index.AppendLine('Atlas draws its own icons. Windows system fonts are loaded from the operating system.')
[void]$index.AppendLine()
function Add-AtlasNotice([string]$Label, [string]$File) {
    $text = [IO.File]::ReadAllText($File).Replace("`r`n", "`n").Trim()
    if (!$text) { throw "Empty notice for $Label" }
    if (!$licenses.ContainsKey($text)) {
        $key = $sections.Count + 1
        $licenses.Add($text, $key)
        $sections.Add("[$key]`n$text`n")
    }
    [void]$index.AppendLine("    $Label [$($licenses[$text])]")
}
$apache = $packages | Where-Object { $_.name -eq 'rayon' } | Select-Object -First 1
$boost = $packages | Where-Object { $_.name -eq 'error-code' } | Select-Object -First 1
[void]$index.AppendLine('RustyFiles fastdelete and seek_penalty | MIT | adapted for Atlas')
[void]$index.AppendLine('https://github.com/gelenmedya/rustyfiles/tree/a70eab8e9cc8d05074a96c5dd9a97a6287bd7222')
Add-AtlasNotice 'RustyFiles' (Join-Path $PSScriptRoot '../docs/RustyFiles-LICENSE.txt')
foreach ($pkg in $packages) {
    $dir = Split-Path -Parent $pkg.manifest_path
    [void]$index.AppendLine("$($pkg.name) $($pkg.version) | $($pkg.license)")
    $files = @(Get-ChildItem -LiteralPath $dir -File |
        Where-Object Name -Match '^(licen[sc]e|unlicense|copying|notice)' | Sort-Object Name)
    foreach ($file in $files) { Add-AtlasNotice $file.Name $file.FullName }
    if (!$files.Count) {
        # These packages declare a license in Cargo.toml but omit its text
        # from the crate. Use the corresponding terms in the same lockfile.
        if ($pkg.license -in 'MIT OR Apache-2.0','Apache-2.0','(MIT OR Apache-2.0) AND OFL-1.1 AND Ubuntu-font-1.0') {
            Add-AtlasNotice 'Apache-2.0' (Join-Path (Split-Path $apache.manifest_path) 'LICENSE-APACHE')
        } elseif ($pkg.license -eq 'BSL-1.0') {
            Add-AtlasNotice 'Boost Software License 1.0' (Join-Path (Split-Path $boost.manifest_path) 'LICENSE')
        } else {
            throw "Review missing license for $($pkg.name)"
        }
    }
    if ($pkg.name -eq 'epaint_default_fonts') {
        foreach ($font in 'emoji-icon-font-mit-license.txt','Hack-Regular.txt','OFL.txt','UFL.txt') {
            Add-AtlasNotice "fonts/$font" (Join-Path $dir "fonts/$font")
        }
    }
}
if (!$sections.Count) { throw 'Missing dependency graph.' }
$index.ToString() + "`n" + ($sections -join "`n")
