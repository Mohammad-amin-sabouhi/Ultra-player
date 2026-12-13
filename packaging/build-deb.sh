#!/usr/bin/env bash
# Build the release binary and one .deb package.
set -euo pipefail
umask 022

ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$ROOT"

VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n1)
ARCH=$(dpkg --print-architecture)
NAME="ultra-player_${VERSION}_${ARCH}"
STAGE="$ROOT/target/deb/$NAME"
OUT="$ROOT/release"

echo "==> Building the release binary"
cargo build --release --locked

echo "==> Laying out the package"
rm -rf "$STAGE"
mkdir -p "$STAGE/DEBIAN"
mkdir -p "$STAGE/usr/bin"
mkdir -p "$STAGE/usr/share/applications"
mkdir -p "$STAGE/usr/share/metainfo"
mkdir -p "$STAGE/usr/share/icons/hicolor/scalable/apps"
mkdir -p "$STAGE/usr/share/doc/ultra-player"

install -m 755 target/release/ultra-player "$STAGE/usr/bin/ultra-player"
install -m 644 data/io.github.ultraplayer.UltraPlayer.desktop \
    "$STAGE/usr/share/applications/"
install -m 644 data/io.github.ultraplayer.UltraPlayer.metainfo.xml \
    "$STAGE/usr/share/metainfo/"
install -m 644 data/icons/hicolor/scalable/apps/io.github.ultraplayer.UltraPlayer.svg \
    "$STAGE/usr/share/icons/hicolor/scalable/apps/"
install -m 644 README.md LICENSE "$STAGE/usr/share/doc/ultra-player/"
gzip -9 -n -c README.md > "$STAGE/usr/share/doc/ultra-player/changelog.gz"

SIZE=$(du -sk "$STAGE/usr" | cut -f1)
cat > "$STAGE/DEBIAN/control" <<EOF
Package: ultra-player
Version: ${VERSION}
Section: sound
Priority: optional
Architecture: ${ARCH}
Maintainer: Ultra Player contributors <ultra-player@example.org>
Installed-Size: ${SIZE}
Depends: libc6, libdbus-1-3, libglib2.0-0t64 | libglib2.0-0, libgtk-4-1, libgstreamer1.0-0, libgstreamer-plugins-base1.0-0
Recommends: gstreamer1.0-plugins-base, gstreamer1.0-plugins-good, gstreamer1.0-plugins-bad, gstreamer1.0-plugins-ugly, gstreamer1.0-libav, gstreamer1.0-pulseaudio | gstreamer1.0-alsa
Description: Small, fast music player
 Ultra Player is a native GTK4 music player. It keeps the interface small,
 starts quickly and plays MP3, FLAC, WAV, OGG, OPUS and AAC files through
 GStreamer. The library is stored in SQLite.
EOF

cat > "$STAGE/DEBIAN/postinst" <<'EOF'
#!/bin/sh
set -e
if [ -x /usr/bin/gtk-update-icon-cache ]; then
    gtk-update-icon-cache -q -t -f /usr/share/icons/hicolor || true
fi
if [ -x /usr/bin/update-desktop-database ]; then
    update-desktop-database -q /usr/share/applications || true
fi
exit 0
EOF
chmod 755 "$STAGE/DEBIAN/postinst"

cat > "$STAGE/DEBIAN/postrm" <<'EOF'
#!/bin/sh
set -e
if [ -x /usr/bin/gtk-update-icon-cache ]; then
    gtk-update-icon-cache -q -t -f /usr/share/icons/hicolor || true
fi
exit 0
EOF
chmod 755 "$STAGE/DEBIAN/postrm"

mkdir -p "$OUT"
echo "==> Building the package"
dpkg-deb --root-owner-group -Zxz -b "$STAGE" "$OUT/$NAME.deb"
echo "==> $OUT/$NAME.deb"
