# Builds the Android app from the website into dist\HexaNotes.apk.
# Run tools\build_web.ps1 first. Needs the Android SDK and Java 17 or later.
param([switch]$Debuggable)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
if (-not (Test-Path "$root\dist\web\index.html")) { throw 'Run tools\build_web.ps1 first.' }
if (-not $env:ANDROID_HOME) { $env:ANDROID_HOME = "$env:LOCALAPPDATA\Android\Sdk" }

$site = "$root\dist\android"
if (Test-Path $site) { Remove-Item -Recurse -Force $site }
Copy-Item -Recurse "$root\dist\web" $site
Remove-Item "$site\sw.js", "$site\manifest.webmanifest", "$site\icon-512.png", "$site\icon-maskable.png"

$kind = if ($Debuggable) { 'debug' } else { 'release' }
& "$root\android\gradlew.bat" -p "$root\android" --no-daemon --console=plain -q "assemble$kind"
if ($LASTEXITCODE) { exit $LASTEXITCODE }
$name = if ($Debuggable) { 'HexaNotes-debug.apk' } else { 'HexaNotes.apk' }
Copy-Item "$root\android\app\build\outputs\apk\$kind\app-$kind.apk" "$root\dist\$name"
"App built: $root\dist\$name"
