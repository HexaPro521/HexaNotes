# Builds the downloads for Windows, Android and the web. All Hexa apps do this in the same way:
# with release.ps1 in the folder that holds them, which writes to its Releases folder.
$all = Join-Path $PSScriptRoot '..\..\release.ps1'
if (-not (Test-Path $all)) { throw 'release.ps1 was not found in the folder above HexaNotes.' }
if (-not (Test-Path "$HOME\.hexanotes-signing\keystore.properties")) { throw 'The Android release key is missing.' }
& $all HexaNotes
exit $LASTEXITCODE
