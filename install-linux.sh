#!/bin/sh
# Installs FilmCraft for Linux (x86_64). One line:
#
#   curl -fsSL https://raw.githubusercontent.com/Johnnycarriere215/FilmCraft-with-AI-Built-in-/main/install-linux.sh | sh
#
# (The macOS command, install.sh, runs this script on Linux too, so one line works on both.)
# It needs only what a Linux desktop has: sh, bash, curl or wget, tar and gzip. No sudo: the app
# goes into ~/.local unless FILMCRAFT_PREFIX says otherwise. It adds the app menu entry and icon.
# Run the same line again to update.
#
# Options (environment):
#   FILMCRAFT_PREFIX    install folder (default: $HOME/.local)
#   FILMCRAFT_VERSION   a release such as 1.0.4 (default: the newest one)
set -eu

repo="Johnnycarriere215/FilmCraft-with-AI-Built-in-"
raw="https://raw.githubusercontent.com/$repo/main"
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
version="$(printf '%s' "$version" | tr -d '[:space:]')"
[ -n "$version" ] || version="latest"
tag="${version#v}"
if [ "$version" != "latest" ]; then
    case "$tag" in
        *[!0-9A-Za-z._-]*)
            echo "FILMCRAFT_VERSION is not a release version: $version" >&2
            exit 1
            ;;
    esac
fi

work="$(mktemp -d "${TMPDIR:-/tmp}/filmcraft.XXXXXX")"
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
        api="https://api.github.com/repos/$repo/releases/tags/v$tag"
    fi
    json="$(fetch_text "$api" 2>/dev/null || true)"
    printf '%s' "$json" \
        | grep -o '"browser_download_url": *"[^"]*filmcraft-[^"]*-linux-x86_64\.tar\.gz"' \
        | sed 's/.*"\(https[^"]*\)"$/\1/' | head -1 || true
}

tarball="$work/filmcraft.tar.gz"

# good_tarball: true when the file is a complete gzip tar with files inside.
good_tarball() {
    [ -s "$tarball" ] && tar tzf "$tarball" >/dev/null 2>&1
}

# download URL: fetches the tarball and keeps it only when it is complete.
download() {
    rm -f "$tarball"
    if fetch "$1" "$tarball" && good_tarball; then
        return 0
    fi
    rm -f "$tarball"
    return 1
}

url="$(asset_url)"
if [ -z "$url" ]; then
    # No API answer (rate limit or offline API): try the direct release link.
    if [ "$version" = "latest" ]; then
        url="https://github.com/$repo/releases/latest/download/$fallback_asset"
    else
        url="https://github.com/$repo/releases/download/v$tag/$fallback_asset"
    fi
fi
if [ -z "$url" ]; then
    echo "Could not find a Linux download for FilmCraft $version." >&2
    echo "Check https://github.com/$repo/releases, or try again." >&2
    exit 1
fi

echo "Downloading FilmCraft from $url"
if ! download "$url"; then
    # The newest release may have no Linux file yet. Try the newest releases that carry one.
    if [ "$version" = "latest" ]; then
        echo "That release has no Linux package. Checking other releases..."
        tried=" "
        tags="v1.0.4 v1.0.3 v1.0.2 v1.0.1 v1.0.0"
        feed="$(fetch_text "https://github.com/$repo/releases.atom" 2>/dev/null || true)"
        if [ -n "$feed" ]; then
            feed_tags="$(printf '%s\n' "$feed" \
                | grep -o 'Repository/[0-9]*/v[0-9][0-9.]*' \
                | sed 's#.*/##' || true)"
            tags="$feed_tags $tags"
        fi
        for t in $tags; do
            case "$tried" in *" $t "*) continue ;; esac
            tried="$tried$t "
            [ "$t" = "v$tag" ] && continue
            url="https://github.com/$repo/releases/download/$t/$fallback_asset"
            echo "Downloading FilmCraft from $url"
            if download "$url"; then
                break
            fi
        done
    fi
    if ! good_tarball; then
        echo "Could not download a good FilmCraft package. Check your connection and try again." >&2
        echo "The files are on https://github.com/$repo/releases" >&2
        exit 1
    fi
fi

root="$(tar tzf "$tarball" | head -1 | sed 's#^\./##; s#/.*##')"
tar xzf "$tarball" -C "$work"
if [ -z "$root" ] || [ ! -x "$work/$root/install.sh" ]; then
    echo "The FilmCraft package is incomplete. Try again." >&2
    exit 1
fi

bash "$work/$root/install.sh" --prefix "$prefix"

# Record the installed release so the app's Update button knows which release it runs.
stamp_dir="${XDG_DATA_HOME:-$HOME/.local/share}/filmcraft"
stamp_tag=""
if [ "$version" != "latest" ]; then
    stamp_tag="v$tag"
else
    case "$url" in
        */releases/download/*)
            stamp_tag="${url#*/releases/download/}"
            stamp_tag="${stamp_tag%%/*}"
            ;;
    esac
    if [ -z "$stamp_tag" ] || [ "$stamp_tag" = "latest" ]; then
        stamp_tag="$(fetch_text "https://api.github.com/repos/$repo/releases/latest" 2>/dev/null \
            | grep -o '"tag_name": *"v[0-9][^"]*"' | head -1 | sed 's/.*"\(v[0-9][^"]*\)"$/\1/' || true)"
    fi
    if [ -z "$stamp_tag" ] && have curl; then
        stamp_tag="$(curl -fsSI "https://github.com/$repo/releases/latest" 2>/dev/null \
            | tr -d '\r' | sed -n 's#^[Ll]ocation: .*/tag/\(v[^ ]*\)$#\1#p' | head -1 || true)"
    fi
fi
if [ -n "$stamp_tag" ]; then
    mkdir -p "$stamp_dir" && printf '%s\n' "$stamp_tag" > "$stamp_dir/installed-release" || true
fi

case ":${PATH:-}:" in
    *":$prefix/bin:"*) ;;
    *) echo "To start FilmCraft from a terminal, add $prefix/bin to PATH." ;;
esac
echo "Done. Open FilmCraft from your app menu, or run: $prefix/bin/filmcraft"
