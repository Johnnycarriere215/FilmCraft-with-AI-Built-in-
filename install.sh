#!/bin/sh
# Installs FilmCraft for macOS. One line:
#
#   curl -fsSL https://raw.githubusercontent.com/Johnnycarriere215/FilmCraft-with-AI-Built-in-/main/install.sh | sh
#
# The app goes into /Applications when this user may write there, else into ~/Applications.
# Set FILMCRAFT_VERSION=0.22.0 to install a named release instead of the newest one.
set -eu

repo="Johnnycarriere215/FilmCraft-with-AI-Built-in-"
name="FilmCraft"

if [ "$(uname -s)" != "Darwin" ]; then
    echo "This installer is for macOS." >&2
    exit 1
fi

version="${FILMCRAFT_VERSION:-latest}"
if [ "$version" = "latest" ]; then
    url="https://github.com/$repo/releases/latest/download/$name.dmg"
else
    url="https://github.com/$repo/releases/download/v${version#v}/$name.dmg"
fi

work="$(mktemp -d)"
mount="$work/volume"
cleanup() {
    hdiutil detach "$mount" -quiet >/dev/null 2>&1 || true
    rm -rf "$work"
}
trap cleanup EXIT INT TERM

echo "Downloading $name from $url"
if ! curl -fL --retry 3 --progress-bar "$url" -o "$work/$name.dmg"; then
    echo "Could not download $name. Check the release at https://github.com/$repo/releases" >&2
    exit 1
fi

mkdir -p "$mount"
echo "Opening the disk image"
hdiutil attach "$work/$name.dmg" -nobrowse -quiet -mountpoint "$mount"

target="/Applications"
if [ ! -w "$target" ]; then
    target="$HOME/Applications"
    mkdir -p "$target"
fi

echo "Installing into $target"
rm -rf "$target/$name.app"
ditto "$mount/$name.app" "$target/$name.app"
# The image is not signed by an Apple developer, so macOS marks the app as downloaded. Clearing the
# mark lets it start without the "unidentified developer" prompt.
xattr -dr com.apple.quarantine "$target/$name.app" >/dev/null 2>&1 || true

echo "Installed $target/$name.app"
open "$target/$name.app" || true
