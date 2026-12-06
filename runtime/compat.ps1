# Type-checks a project's app sources against the runtime modules and prints
# the error count and the most common messages. Build the runtime first:
#   build.ps1 -App <any app> -Out <dir>
# Usage: compat.ps1 -Sources <dir with the app's .swift files> -Out <runtime out dir> [-Exclude <regex>]
param(
    [Parameter(Mandatory = $true)][string]$Sources,
    [Parameter(Mandatory = $true)][string]$Out,
    [string]$Exclude = 'Tests',
    [string]$Plugin = ""
)
$swiftc = (Get-Command swiftc -ErrorAction SilentlyContinue).Source
if (-not $swiftc) { Write-Error 'swiftc not found'; exit 2 }
$root = Split-Path (Split-Path (Split-Path $swiftc))
$base = Split-Path (Split-Path $root)
$ver = (Split-Path $root -Leaf) -replace '\+.*$', ''
$sdk = Join-Path $base "Platforms\$ver\Windows.platform\Developer\SDKs\Windows.sdk"
$inc = Join-Path $PSScriptRoot 'Sources\COpenIOSHost\include'
$Out = (Resolve-Path $Out).Path
if (-not $Plugin) { $Plugin = Join-Path (Split-Path $PSScriptRoot) 'target\debug\openios-macros.exe' }
$pluginFlags = @()
if (Test-Path $Plugin) { $pluginFlags = @('-load-plugin-executable', "$((Resolve-Path $Plugin).Path)#SwiftDataMacros") }
$files = Get-ChildItem $Sources -Filter *.swift -Recurse | Where-Object { $_.FullName -notmatch $Exclude } | ForEach-Object FullName
# Apple's SwiftUI re-exports Foundation, CoreGraphics and UIKit: import them implicitly.
$implicit = @()
foreach ($m in 'Foundation', 'CoreGraphics', 'UIKit') {
    if ($m -eq 'Foundation' -or (Test-Path (Join-Path $Out "$m.swiftmodule"))) { $implicit += @('-Xfrontend', '-import-module', '-Xfrontend', $m) }
}
$log = & $swiftc -target x86_64-unknown-windows-msvc -sdk $sdk -typecheck -parse-as-library -continue-building-after-errors @implicit @pluginFlags -I $Out -I $inc -Xcc "-I$inc" $files 2>&1
# Only the "file:line:col: error:" lines, not the echoed source-frame lines.
$errors = $log | Select-String '^\S+:\d+:\d+: error:' | ForEach-Object { ($_.Line -replace '^.*error: ', '') }
Write-Output "files=$($files.Count) errors=$($errors.Count)"
$errors | Group-Object | Sort-Object Count -Descending | Select-Object -First 25 | ForEach-Object { "{0,5}  {1}" -f $_.Count, $_.Name }
