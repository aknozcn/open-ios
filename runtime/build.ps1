# Builds the simulator runtime module `SwiftUI` and an app against it.
# -App may also be a directory of .swift files: it is staged through adapt.ps1 first (see there).
# Usage: build.ps1 -App <App.swift | app dir> -Out <dir> [-HostDir <dir with openios_sim_host.dll(.lib)>]
# Prints "TIMING runtime_ms=.. app_ms=.. exe_bytes=..".
param(
    [Parameter(Mandatory = $true)][string]$App,
    [Parameter(Mandatory = $true)][string]$Out,
    [string]$HostDir = "",
    [string]$Plugin = "",
    [string]$AppExclude = 'Tests',
    [switch]$SkipRuntime
)
$ErrorActionPreference = 'Stop'
if (-not $HostDir) { $HostDir = Join-Path (Split-Path $PSScriptRoot) 'target\debug' }
$swiftc = (Get-Command swiftc -ErrorAction SilentlyContinue).Source
if (-not $swiftc) { Write-Error 'swiftc not found'; exit 2 }
$root = Split-Path (Split-Path (Split-Path $swiftc))
$base = Split-Path (Split-Path $root)               # ...\Swift
$ver = (Split-Path $root -Leaf) -replace '\+.*$', ''
$sdk = Join-Path $base "Platforms\$ver\Windows.platform\Developer\SDKs\Windows.sdk"
$target = 'x86_64-unknown-windows-msvc'
$HostDir = (Resolve-Path $HostDir).Path
# The SwiftData macro plugin (cargo build -p openios-macros). Loaded only when it
# exists; it is only asked to expand when a module or the app uses @Model & co.
if (-not $Plugin) { $Plugin = Join-Path $HostDir 'openios-macros.exe' }
$pluginFlags = @()
if (Test-Path $Plugin) { $pluginFlags = @('-load-plugin-executable', "$((Resolve-Path $Plugin).Path)#SwiftDataMacros") }
New-Item -ItemType Directory -Force $Out | Out-Null
$Out = (Resolve-Path $Out).Path
$inc = Join-Path $PSScriptRoot 'Sources\COpenIOSHost\include'
$hostLib = Join-Path $HostDir 'openios_sim_host.dll.lib'

$sw = [Diagnostics.Stopwatch]::StartNew()
# Every folder under Sources\ (except the C host header) is one module, built
# in the order listed in modules.txt so that later modules can import earlier ones.
$modules = Get-Content (Join-Path $PSScriptRoot 'modules.txt') | Where-Object { $_ -and -not $_.StartsWith('#') }
$libs = @()
foreach ($m in $modules) {
    $libs += "$Out\$m.lib"
    if ($SkipRuntime) { continue }
    $srcs = Get-ChildItem (Join-Path $PSScriptRoot "Sources\$m") -Filter *.swift -Recurse | ForEach-Object FullName
    # An object plus llvm-lib: swiftc's own static-library step needs MSVC link.exe on PATH.
    & $swiftc -target $target -sdk $sdk -parse-as-library -wmo -static -module-name $m -emit-module `
        -emit-module-path "$Out\$m.swiftmodule" -c -o "$Out\$m.obj" `
        -I $Out -I $inc -Xcc "-I$inc" @pluginFlags $srcs
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    & (Join-Path (Split-Path $swiftc) 'llvm-lib.exe') "/OUT:$Out\$m.lib" "$Out\$m.obj"
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}
$runtimeMs = $sw.ElapsedMilliseconds
$sw.Restart()
# Apple's SwiftUI re-exports Foundation, CoreGraphics and UIKit, so an app that only
# imports SwiftUI may use their types. Mirror that for the app (not for the runtime).
$implicit = @()
foreach ($m in 'Foundation', 'CoreGraphics', 'UIKit') {
    if ($m -eq 'Foundation' -or $modules -contains $m) { $implicit += @('-Xfrontend', '-import-module', '-Xfrontend', $m) }
}
if (Test-Path $App -PathType Container) {
    $appFiles = @(& (Join-Path $PSScriptRoot 'adapt.ps1') -Sources $App -Staging "$Out\staged-app" -Exclude $AppExclude)
} else {
    $appFiles = @($App)
}
& $swiftc -target $target -sdk $sdk -D DEBUG -parse-as-library -module-name App -I $Out -I $inc -Xcc "-I$inc" @implicit @pluginFlags `
    -static -L $Out @($libs | ForEach-Object { "-Xlinker"; $_ }) -Xlinker $hostLib @appFiles -o "$Out\app.exe"
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
$appMs = $sw.ElapsedMilliseconds
Copy-Item (Join-Path $HostDir 'openios_sim_host.dll') $Out -Force
$size = (Get-Item "$Out\app.exe").Length
Write-Output "TIMING runtime_ms=$runtimeMs app_ms=$appMs exe_bytes=$size"
