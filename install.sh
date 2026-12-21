#!/bin/sh
# Installs FilmCraft for macOS. One line:
#
#   curl -fsSL https://raw.githubusercontent.com/Johnnycarriere215/FilmCraft-with-AI-Built-in-/main/install.sh | sh
#
# It uses only the tools every Mac ships with (curl, hdiutil, ditto, xattr). Nothing else is
# needed: no Homebrew, no Python, no Xcode. The app runs on Apple silicon and on Intel Macs.
#
# The app goes into /Applications when this user may write there, else into ~/Applications.
# Set FILMCRAFT_VERSION=1.0.2 to install a named release instead of the newest one.
set -eu

repo="Johnnycarriere215/FilmCraft-with-AI-Built-in-"
name="FilmCraft"

if [ "$(uname -s)" != "Darwin" ]; then
    echo "This installer is for macOS." >&2
    exit 1
fi

version="${FILMCRAFT_VERSION:-latest}"

download() {
    curl -fL --retry 3 --progress-bar "$1" -o "$work/$name.dmg"
}

work="$(mktemp -d)"
mount="$work/volume"
cleanup() {
    hdiutil detach "$mount" -quiet >/dev/null 2>&1 || true
    rm -rf "$work"
}
trap cleanup EXIT INT TERM

if [ "$version" = "latest" ]; then
    url="https://github.com/$repo/releases/latest/download/$name.dmg"
else
    url="https://github.com/$repo/releases/download/v${version#v}/$name.dmg"
fi

echo "Downloading $name from $url"
if ! download "$url"; then
    # The newest release may have no Mac file yet. Use the newest release that has one.
    if [ "$version" = "latest" ]; then
        echo "The newest release has no $name.dmg. Checking older releases..."
        for url in $(curl -fsL "https://api.github.com/repos/$repo/releases?per_page=30" | grep -o "https://[^\"]*/$name.dmg" | head -30); do
            echo "Downloading $name from $url"
            if download "$url"; then
                break
            fi
        done
    fi
    if [ ! -s "$work/$name.dmg" ]; then
        echo "Could not download $name. Check the release at https://github.com/$repo/releases" >&2
        exit 1
    fi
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

# The image is not signed by an Apple developer, so macOS marks the app as downloaded and blocks
# it. Clearing that mark lets this user start the app without the "unidentified developer" prompt.
xattr -cr "$target/$name.app" >/dev/null 2>&1 || true

echo "Installed $target/$name.app"
if ! open "$target/$name.app"; then
    echo "FilmCraft is installed, but macOS did not open it."
    echo "Open System Settings > Privacy & Security, and click Open Anyway."
fi
