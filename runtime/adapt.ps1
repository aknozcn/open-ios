# Source adaptation: stages a copy of an app's .swift files with the few constructs
# rewritten that cannot compile on Windows at all (no Objective-C runtime).
# The original sources are never touched. Every rewrite is reported on the host
# stream as "adapted: <file>:<line>: <reason>" - nothing is changed silently, and
# line numbers are preserved so compiler diagnostics still point at the original line.
#
# Usage: $files = & adapt.ps1 -Sources <app dir> -Staging <dir> [-Exclude <regex>]
# Returns the staged file paths. Rules (see $rules below):
#   #selector(x)            -> Selector("x")   an inert name (FoundationCompat); never dispatched
#   @objc, @objc(n), @objcMembers  -> dropped
#   NSAttributedString()   -> NSAttributedString(string: "")  (no empty init on Windows Foundation)
#   class X: Bundle         -> class X: OpenIOSBundleShim   (Windows Foundation cannot subclass Bundle)
# Behaviour that relied on Objective-C dispatch (selector-based observers, CADisplayLink
# targets, Bundle re-classing) is therefore inert in the simulator; the stub APIs say so on
# stderr when used. Lines that are comments are left alone.
param(
    [Parameter(Mandatory = $true)][string]$Sources,
    [Parameter(Mandatory = $true)][string]$Staging,
    [string]$Exclude = 'Tests'
)
$ErrorActionPreference = 'Stop'
$Sources = (Resolve-Path $Sources).Path.TrimEnd('\')
if (Test-Path $Staging) { Remove-Item $Staging -Recurse -Force }
New-Item -ItemType Directory -Force $Staging | Out-Null
$Staging = (Resolve-Path $Staging).Path

$nested = '(?:[^()]|\((?:[^()]|\([^()]*\))*\))*'
$rules = @(
    @{ Pattern = "#selector\(($nested)\)"
       Replace = { param($m) 'Selector("' + ($m.Groups[1].Value -replace '"', '\"') + '")' }
       Reason = '#selector needs the Objective-C runtime; replaced by an inert Selector name' },
    @{ Pattern = '@objc(?:Members)?(?:\([^)]*\))?[ \t]*'
       Replace = { param($m) '' }
       Reason = '@objc needs the Objective-C runtime; attribute dropped' },
    @{ Pattern = '\bNS(Mutable)?AttributedString\(\)'
       Replace = { param($m) 'NS' + $m.Groups[1].Value + 'AttributedString(string: "")' }
       Reason = 'Windows Foundation has no empty NSAttributedString initialiser; uses init(string: "")' },
    @{ Pattern = '(\bclass\s+\w+\s*:\s*)Bundle\b'
       Replace = { param($m) $m.Groups[1].Value + 'OpenIOSBundleShim' }
       Reason = 'Windows Foundation cannot subclass Bundle; inherits OpenIOSBundleShim (never installed as Bundle.main)' }
)

$staged = @()
$count = 0
$all = Get-ChildItem $Sources -Filter *.swift -Recurse | Where-Object { $_.FullName.Substring($Sources.Length + 1) -notmatch $Exclude }
foreach ($file in $all) {
    $rel = $file.FullName.Substring($Sources.Length + 1)
    $dest = Join-Path $Staging $rel
    New-Item -ItemType Directory -Force (Split-Path $dest) | Out-Null
    $lines = [IO.File]::ReadAllLines($file.FullName)
    for ($i = 0; $i -lt $lines.Length; $i++) {
        $line = $lines[$i]
        if ($line.TrimStart().StartsWith('//')) { continue }
        foreach ($rule in $rules) {
            if ($line -match $rule.Pattern) {
                $line = [regex]::Replace($line, $rule.Pattern, [Text.RegularExpressions.MatchEvaluator]$rule.Replace)
                Write-Host "adapted: $($rel -replace '\\','/'):$($i + 1): $($rule.Reason)"
                $count++
            }
        }
        $lines[$i] = $line
    }
    [IO.File]::WriteAllLines($dest, $lines, (New-Object Text.UTF8Encoding $false))
    $staged += $dest
}
Write-Host "adapted: $count rewrite(s) in $($staged.Count) staged file(s) under $Staging"
$staged
