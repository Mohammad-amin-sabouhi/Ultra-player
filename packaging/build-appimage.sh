#!/usr/bin/env bash
# Build an AppImage from the release binary.
#
# The AppImage uses the system GTK4 and GStreamer libraries: they are not
# bundled, so the image stays small. appimagetool is needed to pack it:
#   https://github.com/AppImage/appimagetool/releases
set -euo pipefail

ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$ROOT"

VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n1)
APPDIR="$ROOT/target/AppDir"
OUT="$ROOT/release"

if ! command -v appimagetool >/dev/null 2>&1; then
    echo "appimagetool is not installed." >&2
    echo "Download it from https://github.com/AppImage/appimagetool/releases" >&2
    echo "and put it in PATH, then run this script again." >&2
    exit 1
fi

echo "==> Building the release binary"
cargo build --release --locked

echo "==> Laying out the AppDir"
rm -rf "$APPDIR"
mkdir -p "$APPDIR/usr/bin" "$APPDIR/usr/share/applications" "$APPDIR/usr/share/icons/hicolor/scalable/apps"
install -m 755 target/release/ultra-player "$APPDIR/usr/bin/ultra-player"
install -m 644 data/io.github.ultraplayer.UltraPlayer.desktop "$APPDIR/usr/share/applications/"
install -m 644 data/icons/hicolor/scalable/apps/io.github.ultraplayer.UltraPlayer.svg \
    "$APPDIR/usr/share/icons/hicolor/scalable/apps/"
cp "$APPDIR/usr/share/applications/io.github.ultraplayer.UltraPlayer.desktop" "$APPDIR/"
cp "$APPDIR/usr/share/icons/hicolor/scalable/apps/io.github.ultraplayer.UltraPlayer.svg" "$APPDIR/"

cat > "$APPDIR/AppRun" <<'EOF'
#!/bin/sh
HERE=$(dirname "$(readlink -f "$0")")
export PATH="$HERE/usr/bin:$PATH"
exec "$HERE/usr/bin/ultra-player" "$@"
EOF
chmod 755 "$APPDIR/AppRun"

mkdir -p "$OUT"
echo "==> Packing the AppImage"
ARCH=x86_64 appimagetool "$APPDIR" "$OUT/ultra-player-${VERSION}-x86_64.AppImage"
echo "==> $OUT/ultra-player-${VERSION}-x86_64.AppImage"
