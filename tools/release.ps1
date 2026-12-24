# Builds the downloads for Windows, Android and the web into dist\release.
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$out = "$root\dist\release"
$version = [regex]::Match((Get-Content -Raw "$root\Cargo.toml"), '(?m)^version = "([^"]+)"').Groups[1].Value
if (-not (Test-Path "$HOME\.hexanotes-signing\keystore.properties")) { throw 'The Android release key is missing.' }

# Keeps this computer's folder names out of the programs.
$env:CARGO_ENCODED_RUSTFLAGS = "--remap-path-prefix=$HOME=~"

cargo build --release --locked --manifest-path "$root\Cargo.toml"
if ($LASTEXITCODE) { exit $LASTEXITCODE }
& "$PSScriptRoot\build_web.ps1"
if ($LASTEXITCODE) { exit $LASTEXITCODE }
& "$PSScriptRoot\build_android.ps1"
if ($LASTEXITCODE) { exit $LASTEXITCODE }

if (Test-Path $out) { Remove-Item -Recurse -Force $out }
New-Item -ItemType Directory $out | Out-Null
$tar = "$env:SystemRoot\System32\tar.exe"
& $tar -a -cf "$out\HexaNotes-$version-windows-x64.zip" -C "$root\target\release" hexanotes.exe
if ($LASTEXITCODE) { exit $LASTEXITCODE }
& $tar -a -cf "$out\HexaNotes-$version-web.zip" -C "$root\dist\web" .
if ($LASTEXITCODE) { exit $LASTEXITCODE }
Copy-Item "$root\dist\HexaNotes.apk" "$out\HexaNotes-$version-android.apk"
$sums = Get-ChildItem $out | ForEach-Object { "$((Get-FileHash $_.FullName).Hash.ToLower())  $($_.Name)" }
[IO.File]::WriteAllText("$out\SHA256SUMS.txt", ($sums -join "`n") + "`n")
"Release $version is in $out"
