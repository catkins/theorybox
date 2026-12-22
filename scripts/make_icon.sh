#!/usr/bin/env bash
# Regenerates assets/icon.png, assets/AppIcon.icns, and the iconset from
# scripts/make_icon.swift. Run from anywhere.
set -euo pipefail
cd "$(dirname "$0")/.."

swift scripts/make_icon.swift

ICONSET="assets/AppIcon.iconset"
rm -rf "$ICONSET"
mkdir -p "$ICONSET"

resize() {
    sips -z "$1" "$1" assets/icon.png --out "$ICONSET/$2.png" >/dev/null
}

resize 16 icon_16x16
resize 32 icon_16x16@2x
resize 32 icon_32x32
resize 64 icon_32x32@2x
resize 128 icon_128x128
resize 256 icon_128x128@2x
resize 256 icon_256x256
resize 512 icon_256x256@2x
resize 512 icon_512x512
cp assets/icon.png "$ICONSET/icon_512x512@2x.png"

iconutil -c icns "$ICONSET" -o assets/AppIcon.icns
rm -rf "$ICONSET"
echo "Generated assets/icon.png and assets/AppIcon.icns"
