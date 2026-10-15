#!/usr/bin/env bash
# macOS release: universal (arm64 + x86_64) .app -> sign -> notarize -> staple -> DMG ->
# sign / notarize / staple the DMG -> quarantine check -> SHA256. Output in dist/.
#
#   AWEZ_SIGN_IDENTITY="Developer ID Application: Chih-Wei Su (BNH8YS88T9)" \
#   AWEZ_NOTARY_PROFILE=AwayTerminalNotary \
#   scripts/package-macos.sh
#
# Without AWEZ_SIGN_IDENTITY the .app is only ad-hoc signed and the DMG unsigned (it runs
# here, Gatekeeper blocks it elsewhere). Without AWEZ_NOTARY_PROFILE it is signed but not
# notarized. Over SSH the login keychain is locked: set AWEZ_KEYCHAIN_PASSWORD to unlock it
# first (only ever read from the environment).
set -euo pipefail
cd "$(dirname "$0")/.."
ROOT=$(pwd)

VERSION=$(sed -n '/^\[package\]/,/^\[/ s/^version *= *"\(.*\)"/\1/p' Cargo.toml | tr -d '\r')
SHORT=${VERSION%%[-+]*}
IDENTITY=${AWEZ_SIGN_IDENTITY:-}
PROFILE=${AWEZ_NOTARY_PROFILE:-}
KEYCHAIN=${AWEZ_KEYCHAIN:-$HOME/Library/Keychains/login.keychain-db}
STEP_TIMEOUT=${AWEZ_STEP_TIMEOUT:-600}
DIST="$ROOT/dist"
APP="$DIST/AwayEZNotepad.app"
DMG="$DIST/AwayEZNotepad-v$VERSION-macOS-universal.dmg"
export MACOSX_DEPLOYMENT_TARGET=${MACOSX_DEPLOYMENT_TARGET:-11.0}
echo "==> AwayEZNotepad $VERSION (bundle $SHORT)"

bounded() {
    "$@" &
    local pid=$!
    ( sleep "$STEP_TIMEOUT"; kill "$pid" 2>/dev/null && echo "!! killed after ${STEP_TIMEOUT}s: $*" >&2 ) &
    local watcher=$!
    local rc=0
    wait "$pid" || rc=$?
    kill "$watcher" 2>/dev/null || true
    wait "$watcher" 2>/dev/null || true
    return "$rc"
}

sign() { # sign <path> [extra codesign args]
    local path=$1; shift
    if [ -n "$IDENTITY" ]; then
        bounded codesign --force --options runtime --timestamp --keychain "$KEYCHAIN" --sign "$IDENTITY" "$@" "$path"
    else
        codesign --force --sign - "$@" "$path"
    fi
}

notarize() {
    [ -n "$IDENTITY" ] && [ -n "$PROFILE" ] || return 0
    bounded xcrun notarytool submit "$1" --keychain-profile "$PROFILE" --wait
}

if [ -n "$IDENTITY" ] && [ -n "${AWEZ_KEYCHAIN_PASSWORD:-}" ]; then
    echo "    unlocking $KEYCHAIN"
    security unlock-keychain -p "$AWEZ_KEYCHAIN_PASSWORD" "$KEYCHAIN"
fi

echo "==> 1/7  build arm64 + x86_64"
for t in aarch64-apple-darwin x86_64-apple-darwin; do
    if command -v rustup > /dev/null; then
        rustup target list --installed | grep -qx "$t" || rustup target add "$t"
    fi
    cargo build --release --target "$t"
    # Xcode's strip (rustup's rust-objcopy is not always usable on this Mac).
    strip -x "target/$t/release/AwayEZNotepad"
done
mkdir -p "$DIST"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
lipo -create -output "$APP/Contents/MacOS/AwayEZNotepad" \
    target/aarch64-apple-darwin/release/AwayEZNotepad target/x86_64-apple-darwin/release/AwayEZNotepad

echo "==> 2/7  .app"
ICONSET=$(mktemp -d)/AppIcon.iconset
mkdir -p "$ICONSET"
for s in 16 32 128 256 512; do
    sips -z $s $s assets/macos/icon_1024.png --out "$ICONSET/icon_${s}x${s}.png" > /dev/null
    sips -z $((s*2)) $((s*2)) assets/macos/icon_1024.png --out "$ICONSET/icon_${s}x${s}@2x.png" > /dev/null
done
iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/AppIcon.icns"
cp README.md CHANGELOG.md assets/fonts/OFL-NotoEmoji.txt "$APP/Contents/Resources/"
cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key><string>AwayEZNotepad</string>
    <key>CFBundleDisplayName</key><string>AwayEZNotepad</string>
    <key>CFBundleIdentifier</key><string>com.awaysu.awayeznotepad</string>
    <key>CFBundleExecutable</key><string>AwayEZNotepad</string>
    <key>CFBundleIconFile</key><string>AppIcon</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>$SHORT</string>
    <key>CFBundleVersion</key><string>$VERSION</string>
    <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
    <key>CFBundleDevelopmentRegion</key><string>zh_TW</string>
    <key>LSMinimumSystemVersion</key><string>$MACOSX_DEPLOYMENT_TARGET</string>
    <key>LSApplicationCategoryType</key><string>public.app-category.productivity</string>
    <key>NSHighResolutionCapable</key><true/>
    <key>NSHumanReadableCopyright</key><string>Copyright (c) 2026 Chih-Wei Su (Awaysu)</string>
</dict>
</plist>
PLIST
plutil -lint "$APP/Contents/Info.plist" > /dev/null

echo "==> 3/7  sign ${IDENTITY:-(ad-hoc)}"
sign "$APP/Contents/MacOS/AwayEZNotepad"
sign "$APP"
codesign --verify --deep --strict --verbose=2 "$APP"

if [ -n "$IDENTITY" ] && [ -n "$PROFILE" ]; then
    echo "==> 4/7  notarize .app ($PROFILE)"
    ZIP="$DIST/AwayEZNotepad-notarize.zip"
    rm -f "$ZIP"
    ditto -c -k --keepParent "$APP" "$ZIP"
    notarize "$ZIP"
    rm -f "$ZIP"
    xcrun stapler staple "$APP"
    xcrun stapler validate "$APP"
else
    echo "==> 4/7  notarize .app: skipped"
fi

echo "==> 5/7  DMG"
rm -f "$DMG"
STAGE=$(mktemp -d)
ditto "$APP" "$STAGE/AwayEZNotepad.app"
ln -s /Applications "$STAGE/Applications"
hdiutil create -volname AwayEZNotepad -srcfolder "$STAGE" -ov -format UDZO "$DMG" > /dev/null
rm -rf "$STAGE"

if [ -n "$IDENTITY" ]; then
    echo "==> 6/7  sign DMG"
    bounded codesign --force --timestamp --keychain "$KEYCHAIN" --sign "$IDENTITY" "$DMG"
    if [ -n "$PROFILE" ]; then
        notarize "$DMG"
        xcrun stapler staple "$DMG"
    fi
else
    echo "==> 6/7  DMG left unsigned"
fi

echo "==> 7/7  quarantine check + SHA256"
lipo -archs "$APP/Contents/MacOS/AwayEZNotepad"
Q="$DIST/quarantine-check.dmg"
cp "$DMG" "$Q"
xattr -w com.apple.quarantine "0083;$(printf '%08x' "$(date +%s)");Safari;$(uuidgen)" "$Q"
spctl -a -vvv -t install "$Q" 2>&1 || true
spctl --assess --type execute --verbose=4 "$APP" 2>&1 || true
rm -f "$Q"
( cd "$DIST" && shasum -a 256 "$(basename "$DMG")" > SHA256SUMS-macos.txt && cat SHA256SUMS-macos.txt )
echo "==> Done: $DMG"
