# After both builds: push main, create the version tag locally, then run with -NotesFile <path>.
# Only needs git; GitHub Actions creates the release. -CheckOnly works offline.
# Afterwards run tools/release-macos.sh --upload on a Mac: until then the macOS download link of the new version is missing.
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
        # The files travel in a commit of their own that no branch or tag points to. The workflow publishes and removes them.
        $env:GIT_INDEX_FILE = Join-Path ([IO.Path]::GetTempPath()) 'nexdrive-release.index'
        try {
            Remove-Item $env:GIT_INDEX_FILE -ErrorAction Ignore
            foreach ($f in $files + 'SHA256SUMS.txt') {
                $blob = git hash-object -w --no-filters "dist/$f"
                git update-index --add --cacheinfo "100644,$blob,$f"
            }
            $blob = git hash-object -w --no-filters $NotesFile
            git update-index --add --cacheinfo "100644,$blob,notes.md"
            $tree = git write-tree
        } finally {
            Remove-Item $env:GIT_INDEX_FILE -ErrorAction Ignore
            Remove-Item Env:GIT_INDEX_FILE
        }
        $made = git commit-tree $tree -m "Files of $tag"
        if ($LASTEXITCODE -or -not $made) { throw 'Could not prepare the release files' }
        git push -q origin "${made}:refs/release/$tag"
        if ($LASTEXITCODE) { throw 'Could not upload the release files' }
        # The tag starts .github/workflows/release.yml.
        git push -q origin $tag
        if ($LASTEXITCODE) { throw 'GitHub release failed' }
        Write-Host 'Next, on a Mac: tools/release-macos.sh --upload'
    }
} finally {
    Pop-Location
}
