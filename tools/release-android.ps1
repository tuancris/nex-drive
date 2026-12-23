# Build dist\NexDrive.apk (arm64) with the API key embedded, and dist\update-android.json, which installed copies read.
# Needs JAVA_HOME, ANDROID_HOME, ANDROID_NDK_HOME, Gradle 8.11 (`gradle` on PATH or GRADLE), cargo-ndk and the
# aarch64-linux-android Rust target. Run it after tools\release.ps1: it adds its files to dist\SHA256SUMS.txt.
# API key source: same as tools\release.ps1. The key is never printed and never written to the source tree.
# The APK is signed with %USERPROFILE%\.nexdrive\android.jks, whose password is in android.password next to it. Android
# only installs an update that is signed with the same key, so losing it means users have to reinstall.
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$keys = Join-Path $env:USERPROFILE '.nexdrive'
$store = Join-Path $keys 'android.jks'
$updateKey = if ($env:NEXDRIVE_UPDATE_KEY) { $env:NEXDRIVE_UPDATE_KEY } else { Join-Path $keys 'update.key' }
foreach ($f in $store, $updateKey) { if (-not (Test-Path $f)) { throw "Signing key not found: $f" } }

$id = $env:NEXDRIVE_API_ID
$hash = $env:NEXDRIVE_API_HASH
if (-not $id -or -not $hash) {
    $cfg = Join-Path $env:LOCALAPPDATA 'NexDrive\config.json'
    if (Test-Path $cfg) {
        $c = Get-Content $cfg -Raw | ConvertFrom-Json
        $id = [string]$c.api_id
        $hash = [string]$c.api_hash
    }
}
if ($id -notmatch '^[1-9]\d*$' -or $hash -notmatch '^[0-9a-fA-F]{32}$') {
    throw 'Missing API key. Set NEXDRIVE_API_ID and NEXDRIVE_API_HASH first.'
}
$gradle = if ($env:GRADLE) { $env:GRADLE } else { 'gradle' }
$version = [regex]::Match((Get-Content (Join-Path $root 'Cargo.toml') -Raw), '(?m)^version = "([\d.]+)"').Groups[1].Value
$libs = Join-Path $root 'android\app\src\main\jniLibs'
$so = Join-Path $root 'target\aarch64-linux-android\release\libnexdrive.so'

$names = 'NEXDRIVE_API_ID', 'NEXDRIVE_API_HASH', 'CARGO_ENCODED_RUSTFLAGS', 'NEXDRIVE_KEYSTORE', 'NEXDRIVE_KEYSTORE_PASSWORD', 'ABIS', 'SETUP_SHA256'
$old = @{}
foreach ($n in $names) { $old[$n] = [Environment]::GetEnvironmentVariable($n) }
Push-Location $root
try {
    $env:NEXDRIVE_API_ID = $id
    $env:NEXDRIVE_API_HASH = $hash
    # 16 KB pages for newer phones, and no personal paths inside the library. Later remaps win.
    $flags = @('-C', 'link-arg=-Wl,-z,max-page-size=16384', "--remap-path-prefix=$env:USERPROFILE=~", "--remap-path-prefix=$root=nex-drive")
    $env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]0x1f
    cargo ndk -t arm64-v8a -P 28 build --release --locked -p nex-android
    if ($LASTEXITCODE) { throw 'cargo ndk failed' }
    $env:CARGO_ENCODED_RUSTFLAGS = $old['CARGO_ENCODED_RUSTFLAGS']

    $text = [Text.Encoding]::GetEncoding(28591).GetString([IO.File]::ReadAllBytes($so))
    if (-not $text.Contains($hash)) { throw 'API key is not embedded' }
    if ($text.IndexOf($env:USERPROFILE, [StringComparison]::OrdinalIgnoreCase) -ge 0) { throw 'library contains personal paths' }

    New-Item -ItemType Directory -Force (Join-Path $libs 'arm64-v8a') | Out-Null
    Copy-Item $so (Join-Path $libs 'arm64-v8a\libnexdrive.so')
    $env:ABIS = 'arm64-v8a'
    $env:NEXDRIVE_KEYSTORE = $store
    $env:NEXDRIVE_KEYSTORE_PASSWORD = (Get-Content (Join-Path $keys 'android.password') -Raw).Trim()
    & $gradle -p android :app:assembleRelease --console=plain -q
    if ($LASTEXITCODE) { throw 'gradle failed' }

    $dist = Join-Path $root 'dist'
    New-Item -ItemType Directory -Force $dist | Out-Null
    $apk = Join-Path $dist 'NexDrive.apk'
    Copy-Item 'android\app\build\outputs\apk\release\app-release.apk' $apk -Force
    $json = Join-Path $dist 'update-android.json'
    $env:SETUP_SHA256 = (Get-FileHash $apk -Algorithm SHA256).Hash.ToLower()
    $url = "https://github.com/tuancris/nex-drive/releases/download/v$version/NexDrive.apk"
    cargo run --locked -q -p nexdrive --example sign_update -- sign $updateKey $version $apk $url $json
    if ($LASTEXITCODE) { throw 'could not sign the update manifest' }
} finally {
    foreach ($n in $names) { [Environment]::SetEnvironmentVariable($n, $old[$n]) }
    Pop-Location
}

$sumFile = Join-Path $dist 'SHA256SUMS.txt'
$sums = @(if (Test-Path $sumFile) { Get-Content $sumFile | Where-Object { $_ -and $_ -notmatch 'NexDrive\.apk|update-android\.json' } })
foreach ($f in $apk, $json) {
    $sums += '{0}  {1}' -f (Get-FileHash $f -Algorithm SHA256).Hash.ToLower(), (Split-Path $f -Leaf)
    Write-Host ('OK  {0:N1} MB  {1}' -f ((Get-Item $f).Length / 1MB), $f)
}
[IO.File]::WriteAllText($sumFile, ($sums -join "`n") + "`n")
