# Builds the website into dist\web. Needs the wasm32-unknown-unknown Rust target,
# the wasm-bindgen command, and a clang that can target WebAssembly (for SQLite).
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$dist = Join-Path $root 'dist\web'

if (-not $env:CC_wasm32_unknown_unknown) {
    # The Android NDK includes a suitable clang.
    $sdk = if ($env:ANDROID_HOME) { $env:ANDROID_HOME } else { "$env:LOCALAPPDATA\Android\Sdk" }
    $bin = Get-ChildItem "$sdk\ndk\*\toolchains\llvm\prebuilt\windows-x86_64\bin" -Directory -ErrorAction SilentlyContinue |
        Select-Object -First 1
    if ($bin) {
        $env:CC_wasm32_unknown_unknown = "$($bin.FullName)\clang.exe"
        $env:AR_wasm32_unknown_unknown = "$($bin.FullName)\llvm-ar.exe"
    } elseif (-not (Get-Command clang -ErrorAction SilentlyContinue)) {
        throw 'No clang found. Install LLVM or the Android NDK, or set CC_wasm32_unknown_unknown.'
    }
}

cargo build --manifest-path "$root\Cargo.toml" --profile web --target wasm32-unknown-unknown
if ($LASTEXITCODE) { exit $LASTEXITCODE }

if (Test-Path $dist) { Remove-Item -Recurse -Force $dist }
wasm-bindgen --target web --no-typescript --out-dir $dist "$root\target\wasm32-unknown-unknown\web\hexanotes.wasm"
if ($LASTEXITCODE) { exit $LASTEXITCODE }
Get-ChildItem "$root\web" -Exclude host.js | Copy-Item -Destination $dist
Copy-Item "$root\assets\fonts\Inter-LICENSE.txt" $dist
"Website built in $dist"
