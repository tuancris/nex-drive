#!/usr/bin/env bash
# Build dist/NexDrive.dmg for Apple silicon and Intel, with the API key embedded so users only scan a QR code.
#   tools/release-macos.sh             build
#   tools/release-macos.sh --upload    build, then add the files to the GitHub release of this version (needs gh)
# Key source: NEXDRIVE_API_ID / NEXDRIVE_API_HASH, else the key already saved by NexDrive on this Mac. It is never printed
# and never written to the source tree. --without-key builds an app that asks for a key on first launch.
# Also writes dist/update-macos.json, which installed copies read to update themselves, if the private key is in
# ~/.nexdrive/update.key (or NEXDRIVE_UPDATE_KEY).
# Optional: set MACOS_SIGN_IDENTITY to a Developer ID. Otherwise the app is signed ad hoc.
# Needs Xcode's command line tools, Python 3, and both Rust targets:
#   rustup target add aarch64-apple-darwin x86_64-apple-darwin
set -euo pipefail
cd "$(dirname "$0")/.."
die() { echo "$1" >&2; exit 1; }

upload='' keyless=''
for a in "$@"; do
    case "$a" in
        --upload) upload=1 ;;
        --without-key) keyless=1 ;;
        *) die "Usage: $0 [--upload] [--without-key]" ;;
    esac
done

version="$(sed -n 's/^version = "\([0-9.]*\)"$/\1/p' Cargo.toml | head -1)"
id="${NEXDRIVE_API_ID:-}" hash="${NEXDRIVE_API_HASH:-}"
unset NEXDRIVE_API_ID NEXDRIVE_API_HASH
if [[ -n "$keyless" ]]; then
    id='' hash=''
else
    saved="$HOME/Library/Application Support/NexDrive/config.json"
    if [[ ( -z "$id" || -z "$hash" ) && -f "$saved" ]]; then
        id="$(plutil -extract api_id raw -o - "$saved" 2>/dev/null || true)"
        hash="$(plutil -extract api_hash raw -o - "$saved" 2>/dev/null || true)"
    fi
    [[ "$id" =~ ^[1-9][0-9]*$ && "$hash" =~ ^[0-9a-fA-F]{32}$ ]] ||
        die 'Missing API key. Set NEXDRIVE_API_ID and NEXDRIVE_API_HASH first, or use --without-key.'
    export NEXDRIVE_API_ID="$id" NEXDRIVE_API_HASH="$hash"
fi

export MACOSX_DEPLOYMENT_TARGET=11.0
# No personal paths inside the app. Later remaps win.
export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$HOME=~"$'\x1f'"--remap-path-prefix=$PWD=nex-drive"
export CFLAGS="-ffile-prefix-map=$HOME=~"
cargo build --release --locked -p nexdrive --target aarch64-apple-darwin --target x86_64-apple-darwin
unset NEXDRIVE_API_ID NEXDRIVE_API_HASH CARGO_ENCODED_RUSTFLAGS CFLAGS

work="$(mktemp -d -t nexdrive-dmg)"
trap 'rm -rf "$work"' EXIT
app="$work/NexDrive.app"
exe="$app/Contents/MacOS/NexDrive"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" dist
lipo -create target/{aarch64,x86_64}-apple-darwin/release/nexdrive -output "$exe"
for arch in arm64 x86_64; do
    xcrun vtool -arch "$arch" -show-build "$exe" | grep -Eq '(minos|version) 11\.0$' || die "Wrong minimum macOS for $arch"
done
if otool -L "$exe" | grep -Eq '^[[:space:]]+/(opt|usr/local)/'; then die 'The app needs a library that only this Mac has'; fi
if LC_ALL=C grep -aqF "$HOME" "$exe"; then die 'The app contains personal paths'; fi
if [[ -n "$hash" ]] && ! LC_ALL=C grep -aqF -f <(printf '%s' "$hash") "$exe"; then die 'API key is not embedded'; fi

cp packaging/macos/Info.plist "$app/Contents/Info.plist"
plutil -replace CFBundleShortVersionString -string "$version" "$app/Contents/Info.plist"
plutil -replace CFBundleVersion -string "$version" "$app/Contents/Info.plist"
printf 'APPL????' > "$app/Contents/PkgInfo"
cp assets/nexdrive.icns LICENSE "$app/Contents/Resources/"

identity="${MACOS_SIGN_IDENTITY:--}"
if [[ "$identity" == - ]]; then
    codesign --force --sign - "$app"
else
    codesign --force --options runtime --timestamp --sign "$identity" "$app"
fi
codesign --verify --strict "$app"

dmgbuild="$(command -v dmgbuild || true)"
if [[ -z "$dmgbuild" ]]; then
    dmgbuild=target/dmgbuild/bin/dmgbuild
    if [[ ! -x "$dmgbuild" ]]; then
        python3 -m venv target/dmgbuild
        target/dmgbuild/bin/pip install -q --disable-pip-version-check dmgbuild==1.6.5
    fi
fi
mkdir "$work/arrow"
swift packaging/macos/dmg-arrow.swift "$work/arrow/"$'\xc2\xa0' # named with a no-break space
"$dmgbuild" -s packaging/macos/dmg-layout.py -D "app=$app" -D "arrow_dir=$work/arrow" \
    -D icon=assets/nexdrive.icns NexDrive "$work/NexDrive.dmg" >/dev/null
hdiutil verify -quiet "$work/NexDrive.dmg"

dmg=dist/NexDrive.dmg
rm -f "$dmg" "$dmg.sha256" dist/update-macos.json
mv "$work/NexDrive.dmg" "$dmg"
(cd dist && shasum -a 256 NexDrive.dmg > NexDrive.dmg.sha256)
files=("$dmg" "$dmg.sha256")

key="${NEXDRIVE_UPDATE_KEY:-$HOME/.nexdrive/update.key}"
if [[ -f "$key" ]]; then
    SETUP_SHA256="$(cut -d' ' -f1 "$dmg.sha256")" cargo run -q --release --locked -p nexdrive --example sign_update -- sign "$key" \
        "$version" "$dmg" "https://github.com/tuancris/nex-drive/releases/download/v$version/NexDrive.dmg" dist/update-macos.json
    files+=(dist/update-macos.json)
else
    echo "No update signing key at $key: dist/update-macos.json was not made, so installed copies only offer the download page." >&2
fi
# Only changes how the file looks in Finder, not its contents.
swift packaging/macos/finder-icon.swift assets/nexdrive.icns "$dmg"

[[ -n "$keyless" ]] && echo 'Built without an API key: the app will ask for one on first launch.' >&2
if [[ -n "$upload" ]]; then
    gh release upload "v$version" "${files[@]}" --clobber --repo tuancris/nex-drive
fi
ls -lh "${files[@]}"
cat "$dmg.sha256"
