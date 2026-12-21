#!/bin/sh
# Installs FilmCraft for macOS. One line:
#
#   curl -fsSL https://raw.githubusercontent.com/Johnnycarriere215/FilmCraft-with-AI-Built-in-/main/install.sh | sh
#
# It uses only the tools every Mac ships with (curl, hdiutil, ditto, xattr, pgrep). Nothing else
# is needed: no Homebrew, no Python, no Xcode. The app runs on Apple silicon and on Intel Macs.
# Run the same line again to update to the newest release.
#
# The app goes into /Applications when this user may write there, else into ~/Applications.
# Options (environment):
#   FILMCRAFT_VERSION   a release such as 1.0.3 (default: the newest one)
#   FILMCRAFT_NO_OPEN   set to 1 to install without starting the app
set -eu

repo="Johnnycarriere215/FilmCraft-with-AI-Built-in-"
name="FilmCraft"

if [ "$(uname -s)" != "Darwin" ]; then
    echo "This installer is for macOS." >&2
    exit 1
fi

version="${FILMCRAFT_VERSION:-latest}"

work="$(mktemp -d)"
mount="$work/volume"
dmg="$work/$name.dmg"
mounted=0
cleanup() {
    if [ "$mounted" = 1 ]; then
        hdiutil detach "$mount" -quiet >/dev/null 2>&1 || true
    fi
    rm -rf "$work"
}
trap cleanup EXIT INT TERM

# Downloads `$1` as the disk image. Fails on a network error, an error page or a cut-off file.
download() {
    rm -f "$dmg"
    curl -fL --retry 4 --retry-delay 2 --connect-timeout 20 --progress-bar "$1" -o "$dmg" || return 1
    hdiutil imageinfo "$dmg" >/dev/null 2>&1
}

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
        urls="$(curl -fsL --retry 2 --retry-delay 2 --connect-timeout 20 \
            "https://api.github.com/repos/$repo/releases?per_page=30" \
            | grep -o "https://[^\"]*/$name.dmg" | head -30 || true)"
        for url in $urls; do
            echo "Downloading $name from $url"
            if download "$url"; then
                break
            fi
        done
    fi
    if [ ! -s "$dmg" ] || ! hdiutil imageinfo "$dmg" >/dev/null 2>&1; then
        echo "Could not download a good $name disk image." >&2
        echo "Check https://github.com/$repo/releases, or try again." >&2
        exit 1
    fi
fi

mkdir -p "$mount"
echo "Opening the disk image"
if ! hdiutil attach "$dmg" -nobrowse -quiet -mountpoint "$mount"; then
    echo "Could not open $name.dmg. Try again, or download it from https://github.com/$repo/releases" >&2
    exit 1
fi
mounted=1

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

if [ "${FILMCRAFT_NO_OPEN:-0}" = "1" ]; then
    exit 0
fi

# `open` brings a running copy to the front; that copy still runs the old version.
if pgrep -x "$name" >/dev/null 2>&1; then
    echo "FilmCraft is open now. Quit it and open it again to use the new version."
    open "$target/$name.app" >/dev/null 2>&1 || true
    exit 0
fi

if open "$target/$name.app" && sleep 2 && pgrep -x "$name" >/dev/null 2>&1; then
    echo "FilmCraft is open."
else
    echo "FilmCraft is installed, but macOS did not open it."
    echo "Open System Settings > Privacy & Security, and click Open Anyway."
fi
