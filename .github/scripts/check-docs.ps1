#Requires -Version 7.0
# Parse examples as data. Never evaluate commands taken from Markdown.
[CmdletBinding()]
param([string] $Root = (Join-Path $PSScriptRoot '../..'))

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$Root = (Resolve-Path -LiteralPath $Root).Path
$docs = @(
    Get-ChildItem -LiteralPath $Root -File -Filter '*.md'
    foreach ($folder in '.github', 'docs') {
        $dir = Join-Path $Root $folder
        if (Test-Path -LiteralPath $dir -PathType Container) {
            Get-ChildItem -LiteralPath $dir -File -Recurse -Filter '*.md' -Force
        }
    }
)
$links = 0
$examples = 0
$expected = @(
    'cargo fmt --all -- --check'
    'cargo clippy --locked --release --all-targets -- -D warnings'
    'cargo test --locked --release --all-targets'
    'cargo build --locked --release --bin Atlas'
)
foreach ($filename in 'README.md', 'README.pt-BR.md', 'ROADMAP.md', 'ROADMAP.pt-BR.md') {
    $file = Join-Path $Root $filename
    $text = Get-Content -LiteralPath $file -Raw -Encoding utf8
    if ([string]::IsNullOrWhiteSpace($text)) { throw "Missing text in $filename" }
    if ($filename.StartsWith('ROADMAP')) {
        $lines = $text -split '\r?\n'
        foreach ($command in $expected) {
            if ($command -cnotin $lines) { throw "$filename is missing: $command" }
        }
    }
}
foreach ($doc in $docs) {
    $text = Get-Content -LiteralPath $doc.FullName -Raw -Encoding utf8
    if ([string]::IsNullOrWhiteSpace($text)) { throw "$($doc.Name) is empty" }
    if ($text.Contains([char]0xfffd)) { throw "Bad text encoding in $($doc.Name)" }
    $inFence = $false
    $isShell = $false
    $code = [Collections.Generic.List[string]]::new()
    foreach ($line in $text -split '\r?\n') {
        if ($line -match '^\s*\x60{3}(.*)$') {
            if ($inFence -and $isShell) {
                $tokens = $null
                $errors = $null
                [void][Management.Automation.Language.Parser]::ParseInput(
                    ($code -join [Environment]::NewLine), [ref]$tokens, [ref]$errors)
                if ($errors.Count -or $code.Count -eq 0) { throw "Invalid example in $($doc.Name): $errors" }
                $examples++
            }
            $isShell = $Matches[1].Trim() -in 'powershell', 'pwsh'
            $inFence = -not $inFence
            $code.Clear()
            continue
        }
        if ($inFence) { $code.Add($line); continue }
        if ($line -match '^    cargo\s') {
            $tokens = $null
            $errors = $null
            [void][Management.Automation.Language.Parser]::ParseInput($line, [ref]$tokens, [ref]$errors)
            if ($errors.Count) { throw "Invalid Cargo example in $($doc.Name): $errors" }
            $examples++
            continue
        }

        # Inline links, images and reference-style link definitions.
        foreach ($match in [regex]::Matches($line, '(?:\]\(\s*|^\s*\[[^\]]+\]:\s*)(?:<([^>]+)>|([^\s)]+))')) {
            $url = $match.Groups[1].Value + $match.Groups[2].Value
            if ($url -match '^(?:https?://|mailto:|#)') { continue }
            $path = [Uri]::UnescapeDataString(($url -split '[?#]', 2)[0])
            if (-not $path -or [IO.Path]::IsPathRooted($path) -or $path.Contains(':')) {
                throw "Invalid relative link in $($doc.Name): $url"
            }
            $target = [IO.Path]::GetFullPath($path, $doc.DirectoryName)
            $relative = [IO.Path]::GetRelativePath($Root, $target)
            if ($relative -match '^\.\.([\\/]|$)' -or -not (Test-Path -LiteralPath $target)) {
                throw "Broken relative link in $($doc.Name): $url"
            }
            $links++
        }
    }
    if ($inFence) { throw "Unclosed example in $($doc.Name)" }
}
if (-not $links -or -not $examples) { throw 'Expected both local links and examples.' }
"Checked $($docs.Count) documents, $links local links and $examples examples."
