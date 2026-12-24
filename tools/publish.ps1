# After both builds, push main and its version tag, then run with -NotesFile <path>.
# Publishing requires an authenticated GitHub CLI. -CheckOnly works offline.
param([string]$NotesFile, [switch]$CheckOnly)
$ErrorActionPreference = 'Stop'
Push-Location "$PSScriptRoot/.."
try {
    $version = (Select-String '^version = "([0-9.]+)"' Cargo.toml).Matches[0].Groups[1].Value
    $tag = "v$version"
    $files = @('NexDrive-Setup.exe','NexDrive.exe','NexDrive.apk','update.json','update-android.json')
    $hashes = @{}
    foreach ($name in $files) {
        $hashes[$name] = (Get-FileHash "dist/$name" -Algorithm SHA256).Hash
    }
    $lines = @(Get-Content dist/SHA256SUMS.txt)
    if ($lines.Count -ne $files.Count) { throw 'Unexpected checksum count' }
    foreach ($name in $files) {
        if ($lines -notcontains "$($hashes[$name])  $name") { throw "Invalid checksum for $name" }
    }
    foreach ($name in @('update.json','update-android.json')) {
        $asset = if ($name -eq 'update.json') { 'NexDrive-Setup.exe' } else { 'NexDrive.apk' }
        $payload = (Get-Content "dist/$name" -Raw | ConvertFrom-Json).payload | ConvertFrom-Json
        if ($payload.version -ne $version -or $payload.sha256 -ne $hashes[$asset]) {
            throw "Stale manifest $name"
        }
    }
    Write-Host "Verified $tag release files"
    if (!$CheckOnly) {
        if (!$NotesFile -or !(Test-Path -LiteralPath $NotesFile -PathType Leaf)) { throw 'Supply -NotesFile relative to repository root or absolute' }
        $head = git rev-parse HEAD
        $commit = git rev-parse --verify "$tag^{commit}"
        if ($LASTEXITCODE -or $commit -ne $head) { throw "Expected HEAD at $tag" }
        $paths = @($files + 'SHA256SUMS.txt' | ForEach-Object { "dist/$_" })
        gh release create $tag @paths --repo tuancris/nex-drive --verify-tag --title "NexDrive $tag" --notes-file $NotesFile
        if ($LASTEXITCODE) { throw 'GitHub release failed' }
    }
} finally {
    Pop-Location
}
