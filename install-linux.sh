#!/bin/sh
# Installs FilmCraft for Linux (x86_64). One line:
#
#   curl -fsSL https://raw.githubusercontent.com/Johnnycarriere215/FilmCraft-with-AI-Built-in-/main/install-linux.sh | sh
#
# It needs only what a Linux desktop has: sh, bash, curl or wget, tar and gzip. No sudo: the app
# goes into ~/.local unless FILMCRAFT_PREFIX says otherwise. It adds the app menu entry and icon.
# Run the same line again to update.
#
# Options (environment):
#   FILMCRAFT_PREFIX    install folder (default: $HOME/.local)
#   FILMCRAFT_VERSION   a release such as 1.0.3 (default: the newest one)
set -eu

repo="Johnnycarriere215/FilmCraft-with-AI-Built-in-"
# Used only when the GitHub API cannot be read. Keep it in step with the release's file name.
fallback_asset="filmcraft-0.21.1-linux-x86_64.tar.gz"

if [ "$(uname -s)" != "Linux" ]; then
    echo "This installer is for Linux." >&2
    exit 1
fi
if [ "$(uname -m)" != "x86_64" ]; then
    echo "FilmCraft builds for x86_64 Linux only; this computer is $(uname -m)." >&2
    exit 1
fi

prefix="${FILMCRAFT_PREFIX:-$HOME/.local}"
version="${FILMCRAFT_VERSION:-latest}"

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT INT TERM

have() { command -v "$1" >/dev/null 2>&1; }

# fetch URL FILE: downloads with curl or wget, whichever the computer has.
fetch() {
    if have curl; then
        curl -fL --retry 4 --retry-delay 2 --connect-timeout 20 -o "$2" "$1"
    elif have wget; then
        wget -q --tries=4 --timeout=20 -O "$2" "$1"
    else
        echo "This installer needs curl or wget." >&2
        return 1
    fi
}

# fetch_text URL: prints the page, for the GitHub API.
fetch_text() {
    if have curl; then
        curl -fsL --retry 2 --retry-delay 2 --connect-timeout 20 "$1"
    elif have wget; then
        wget -qO- --tries=2 --timeout=20 "$1"
    else
        return 1
    fi
}

have tar || { echo "This installer needs tar." >&2; exit 1; }
have bash || { echo "This installer needs bash." >&2; exit 1; }

# asset_url: the newest release (or the named one) that has a Linux tar.gz, with its URL.
asset_url() {
    if [ "$version" = "latest" ]; then
        api="https://api.github.com/repos/$repo/releases?per_page=30"
    else
        api="https://api.github.com/repos/$repo/releases/tags/v${version#v}"
    fi
    json="$(fetch_text "$api" 2>/dev/null || true)"
    printf '%s' "$json" \
        | grep -o '"browser_download_url": *"[^"]*filmcraft-[^"]*-linux-x86_64\.tar\.gz"' \
        | sed 's/.*"\(https[^"]*\)"$/\1/' | head -1 || true
}

url="$(asset_url)"
if [ -z "$url" ] && [ "$version" = "latest" ]; then
    # No API answer: try the newest release's file name directly.
    url="https://github.com/$repo/releases/latest/download/$fallback_asset"
fi
if [ -z "$url" ]; then
    echo "Could not find a Linux download for FilmCraft $version." >&2
    echo "Check https://github.com/$repo/releases, or try again." >&2
    exit 1
fi

echo "Downloading FilmCraft from $url"
tarball="$work/filmcraft.tar.gz"
if ! fetch "$url" "$tarball" || ! tar tzf "$tarball" >/dev/null 2>&1; then
    echo "Could not download a good FilmCraft package. Check your connection and try again." >&2
    echo "The files are on https://github.com/$repo/releases" >&2
    exit 1
fi

root="$(tar tzf "$tarball" | head -1 | sed 's#/$##')"
tar xzf "$tarball" -C "$work"
if [ -z "$root" ] || [ ! -x "$work/$root/install.sh" ]; then
    echo "The FilmCraft package is incomplete. Try again." >&2
    exit 1
fi

bash "$work/$root/install.sh" --prefix "$prefix"

case ":$PATH:" in
    *":$prefix/bin:"*) ;;
    *) echo "To start FilmCraft from a terminal, add $prefix/bin to PATH." ;;
esac
echo "Done. Open FilmCraft from your app menu, or run: $prefix/bin/filmcraft"
