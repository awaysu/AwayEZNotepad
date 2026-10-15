#!/usr/bin/env bash
# Linux release: release build -> .deb (cargo-deb), .rpm (cargo-generate-rpm) and a portable
# .tar.gz -> SHA256. Output in dist/.
#
#   scripts/package-linux.sh
set -euo pipefail
cd "$(dirname "$0")/.."
ROOT=$(pwd)
VERSION=$(sed -n '/^\[package\]/,/^\[/ s/^version *= *"\(.*\)"/\1/p' Cargo.toml | tr -d '\r')
DIST="$ROOT/dist"
PKG_VERSION=${VERSION/-/\~}
echo "==> AwayEZNotepad $VERSION"
cargo deb --version > /dev/null 2>&1 || cargo install --locked cargo-deb
cargo generate-rpm --version > /dev/null 2>&1 || cargo install --locked cargo-generate-rpm

echo "==> 1/4  cargo build --release"
cargo build --release
strip target/release/AwayEZNotepad
mkdir -p "$DIST"

echo "==> 2/4  .deb + .rpm"
cargo deb --no-build --no-strip --deb-version "$PKG_VERSION-1" --output "$DIST"
cargo generate-rpm --set-metadata "version = \"$PKG_VERSION\"" --output "$DIST"

echo "==> 3/4  .tar.gz"
NAME="AwayEZNotepad-v$VERSION-linux-x86_64"
STAGE=$(mktemp -d)
mkdir -p "$STAGE/$NAME"
cp target/release/AwayEZNotepad README.md CHANGELOG.md assets/fonts/OFL-NotoEmoji.txt \
   assets/linux/awayeznotepad.desktop assets/linux/awayeznotepad.png "$STAGE/$NAME/"
tar -C "$STAGE" -czf "$DIST/$NAME.tar.gz" "$NAME"
rm -rf "$STAGE"

echo "==> 4/4  contents + SHA256"
DEB=$(ls -t "$DIST"/awayeznotepad_*.deb | head -1)
RPM=$(ls -t "$DIST"/awayeznotepad-*.rpm | head -1)
dpkg-deb --info "$DEB" | sed -n '/Package:/,$p'
dpkg -c "$DEB"
ls -l "$DEB" "$RPM" "$DIST/$NAME.tar.gz"
( cd "$DIST" && sha256sum "$(basename "$DEB")" "$(basename "$RPM")" "$NAME.tar.gz" > SHA256SUMS-linux.txt && cat SHA256SUMS-linux.txt )
echo "==> Done"
