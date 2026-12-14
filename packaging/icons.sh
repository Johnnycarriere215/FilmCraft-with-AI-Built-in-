#!/usr/bin/env bash
# Regenerate every derived app icon from assets/app-icon/filmcraft-logo-1024.png, the master artwork
# (a black rounded tile with a white F and an orange play triangle).
#
# Needs: ImageMagick 7 (`magick`; brew install imagemagick / pacman -S imagemagick) and python3. The
# outputs are committed, so builds and packaging never need these tools.
#
#   packaging/icons.sh
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DIR="$ROOT/assets/app-icon"
MASTER="$DIR/filmcraft-logo-1024.png"
APP_ID="ai.storyteller.filmcraft"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

command -v magick >/dev/null || { echo "error: magick not found (install ImageMagick 7)" >&2; exit 1; }
[ -f "$MASTER" ] || { echo "error: missing $MASTER" >&2; exit 1; }

# macOS icons follow Apple's grid: the tile body is 824 of 1024 px with a transparent margin, so the
# Dock shows it at the same size as other apps. The corner radius is 180 px at that size.
magick -size 1024x1024 xc:none -fill white -draw "roundrectangle 0,0,823,823,180,180" -alpha extract "$TMP/mac-mask.png"
magick "$MASTER" -resize 824x824! -strip "$TMP/mac-body.png"
magick "$TMP/mac-body.png" "$TMP/mac-mask.png" -alpha off -compose CopyOpacity -composite -strip PNG32:"$TMP/mac-body.png"
magick -size 1024x1024 xc:none "$TMP/mac-body.png" -gravity center -composite -strip PNG32:"$TMP/mac-1024.png"

cp "$MASTER" "$DIR/filmcraft-1024.png"
# Runtime window/Dock icon on macOS (apps/filmcraft/src/main.rs embeds the 1024 one, so a Retina
# screen draws the tile at full detail).
magick "$TMP/mac-1024.png" -resize 512x512 -strip PNG32:"$DIR/filmcraft-macos-512.png"
magick "$TMP/mac-1024.png" -strip PNG32:"$DIR/filmcraft-macos-1024.png"

# Linux hicolor theme. Windows and Linux use the full-bleed tile.
for s in 16 24 32 48 64 128 256 512; do
  mkdir -p "$DIR/hicolor/${s}x${s}/apps"
  magick "$MASTER" -resize "${s}x${s}" -strip PNG32:"$DIR/hicolor/${s}x${s}/apps/$APP_ID.png"
done

# Web app favicon and loading image.
magick "$MASTER" -resize 128x128 -strip PNG32:"$ROOT/apps/filmcraft-web/web/favicon.png"

# Windows .ico.
ICO_PNGS=()
for s in 16 20 24 32 40 48 64 128 256; do
  magick "$MASTER" -resize "${s}x${s}" -strip "$TMP/ico-$s.png"
  ICO_PNGS+=("$TMP/ico-$s.png")
done
(cd "$ROOT" && cargo run -q -p xtask -- ico "$DIR/filmcraft.ico" "${ICO_PNGS[@]}")

# macOS .icns, packed by python3 so no macOS-only tool is needed.
for s in 16 32 64 128 256 512 1024; do
  magick "$TMP/mac-1024.png" -resize "${s}x${s}" -strip "png32:$TMP/icns-$s.png"
done
python3 "$ROOT/packaging/icns.py" "$DIR/filmcraft.icns" \
  16="$TMP/icns-16.png" 32="$TMP/icns-32.png" 64="$TMP/icns-64.png" \
  128="$TMP/icns-128.png" 256="$TMP/icns-256.png" 512="$TMP/icns-512.png" \
  1024="$TMP/icns-1024.png"

echo "icons written to $DIR"
