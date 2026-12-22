# Build dist\NexDrive-Setup.exe and the portable dist\NexDrive.exe with the API key embedded, so users only scan a QR code.
# Key source: NEXDRIVE_API_ID / NEXDRIVE_API_HASH, else the key already saved by NexDrive on this PC.
# The key is never printed and never written to the source tree.
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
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

$old = $env:NEXDRIVE_API_ID, $env:NEXDRIVE_API_HASH, $env:CARGO_ENCODED_RUSTFLAGS
Push-Location $root
try {
    $env:NEXDRIVE_API_ID = $id
    $env:NEXDRIVE_API_HASH = $hash
    # Static C runtime, and no personal paths inside the exe. Later remaps win.
    $flags = @('-C', 'target-feature=+crt-static', "--remap-path-prefix=$env:USERPROFILE=~", "--remap-path-prefix=$root=nex-drive")
    $env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]0x1f
    cargo build --release --locked -p nexdrive
    if ($LASTEXITCODE) { throw 'cargo build failed' }
} finally {
    $env:NEXDRIVE_API_ID, $env:NEXDRIVE_API_HASH, $env:CARGO_ENCODED_RUSTFLAGS = $old
    Pop-Location
}

$exe = Join-Path $root 'target\release\nexdrive.exe'
$text = [Text.Encoding]::GetEncoding(28591).GetString([IO.File]::ReadAllBytes($exe))
if (-not $text.Contains($hash)) { throw 'API key is not embedded' }
if ($text -match 'VCRUNTIME140') { throw 'exe still needs the Visual C++ runtime' }
if ($text.IndexOf($env:USERPROFILE, [StringComparison]::OrdinalIgnoreCase) -ge 0) { throw 'exe contains personal paths' }

$dist = Join-Path $root 'dist'
New-Item -ItemType Directory -Force $dist | Out-Null
$out = Join-Path $dist 'NexDrive.exe'
if (Test-Path $out) {
    # A running exe cannot be overwritten, but it can be renamed.
    Move-Item $out (Join-Path $dist ('NexDrive-old-{0:yyyyMMddHHmmss}.exe' -f (Get-Date)))
}
Copy-Item $exe $out

# Installer (NSIS 3).
$nsis = (Get-Command makensis -ErrorAction SilentlyContinue).Source
if (-not $nsis) { $nsis = Join-Path ${env:ProgramFiles(x86)} 'NSIS\makensis.exe' }
if (-not (Test-Path $nsis)) { throw 'NSIS 3 is required: winget install NSIS.NSIS' }
$version = [regex]::Match((Get-Content (Join-Path $root 'Cargo.toml') -Raw), '(?m)^version = "([\d.]+)"').Groups[1].Value
$setup = Join-Path $dist 'NexDrive-Setup.exe'
& $nsis /V2 /WX /INPUTCHARSET UTF8 "/DVERSION=$version" "/DEXE=$out" "/DOUT=$setup" (Join-Path $root 'installer\nexdrive.nsi')
if ($LASTEXITCODE) { throw 'makensis failed' }

$sums = foreach ($f in $setup, $out) {
    $sha = (Get-FileHash $f -Algorithm SHA256).Hash.ToLower()
    "$sha  $(Split-Path $f -Leaf)"
    Write-Host ('OK  {0:N1} MB  {1}' -f ((Get-Item $f).Length / 1MB), $f)
}
[IO.File]::WriteAllText((Join-Path $dist 'SHA256SUMS.txt'), ($sums -join "`n") + "`n")
