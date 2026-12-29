#!/bin/sh
# Installs FilmCraft in one line:
#
#   curl -fsSL https://raw.githubusercontent.com/Johnnycarriere215/FilmCraft-with-AI-Built-in-/main/install.sh | sh
#
# On macOS it downloads the newest FilmCraft disk image, puts FilmCraft.app into /Applications
# (or ~/Applications when that folder is not writable), clears the download mark and opens the
# app. The app is one build for Apple silicon and Intel Macs.
# On Linux it hands over to install-linux.sh: x86_64, ~/.local, no sudo.
#
# It needs nothing installed first. It looks for curl, wget or python3, and adds the standard
# system folders to PATH so hdiutil, ditto, xattr, open and pgrep are found on a stock Mac.
# Run the same line again to update to the newest release.
#
# Options (environment):
#   FILMCRAFT_VERSION   a release such as 1.0.4 (default: the newest one)
#   FILMCRAFT_NO_OPEN   macOS: set to 1 to install without starting the app
#   FILMCRAFT_APP_DIR   macOS: install into this folder instead of Applications
#   FILMCRAFT_PREFIX    Linux: install folder (default: $HOME/.local)
set -eu

repo="Johnnycarriere215/FilmCraft-with-AI-Built-in-"
raw="https://raw.githubusercontent.com/$repo/main"
name="FilmCraft"

# Stock Macs have these folders. Keep them on PATH even if the caller's PATH is odd or empty.
PATH="${PATH:-/usr/bin:/bin:/usr/sbin:/sbin}:/usr/bin:/bin:/usr/sbin:/sbin:/usr/local/bin:/opt/homebrew/bin"
export PATH

work=""
mounted=0
stage=""
backup=""
cleanup() {
    if [ "$mounted" = 1 ]; then
        hdiutil detach "$mount" -quiet >/dev/null 2>&1 || true
    fi
    [ -n "$stage" ] && rm -rf "$stage" 2>/dev/null || true
    [ -n "$backup" ] && rm -rf "$backup" 2>/dev/null || true
    [ -n "$work" ] && rm -rf "$work" 2>/dev/null || true
}
trap cleanup EXIT INT TERM

die() { echo "$*" >&2; exit 1; }
have() { command -v "$1" >/dev/null 2>&1; }

# fetch URL FILE: downloads with curl, wget or python3, whichever the computer has.
fetch() {
    if have curl; then
        curl -fL --retry 4 --retry-delay 2 --connect-timeout 20 --progress-bar "$1" -o "$2"
    elif have wget; then
        wget -q --tries=4 --timeout=20 -O "$2" "$1"
    elif have python3; then
        python3 - "$1" "$2" <<'PY'
import sys, urllib.request
url, out = sys.argv[1], sys.argv[2]
for attempt in range(4):
    try:
        with urllib.request.urlopen(url, timeout=30) as r, open(out, "wb") as f:
            while True:
                block = r.read(1 << 16)
                if not block:
                    break
                f.write(block)
        break
    except Exception as exc:
        if attempt == 3:
            sys.exit("download failed: %s" % exc)
PY
    else
        echo "This installer needs curl, wget or python3 to download FilmCraft." >&2
        return 1
    fi
}

# fetch_text URL: prints a small text page.
fetch_text() {
    if have curl; then
        curl -fsL --retry 2 --retry-delay 2 --connect-timeout 20 "$1"
    elif have wget; then
        wget -qO- --tries=2 --timeout=20 "$1"
    elif have python3; then
        python3 - "$1" <<'PY'
import sys, urllib.request
with urllib.request.urlopen(sys.argv[1], timeout=30) as r:
    sys.stdout.write(r.read().decode("utf-8", "replace"))
PY
    else
        return 1
    fi
}

os="$(uname -s 2>/dev/null || echo unknown)"
case "$os" in
    Darwin) ;;
    Linux)
        work="$(mktemp -d "${TMPDIR:-/tmp}/filmcraft.XXXXXX")" || die "Could not make a temp folder."
        script=""
        case "$0" in
            */*)
                if [ -f "$(dirname "$0")/install-linux.sh" ]; then
                    script="$(dirname "$0")/install-linux.sh"
                fi
                ;;
        esac
        if [ -z "$script" ]; then
            if ! fetch "$raw/install-linux.sh" "$work/install-linux.sh"; then
                die "Could not download the Linux installer. Check your connection and try again."
            fi
            script="$work/install-linux.sh"
        fi
        sh "$script"
        exit $?
        ;;
    *)
        die "FilmCraft installs on macOS and Linux only. This computer reports: $os"
        ;;
esac

# ---------- macOS ----------
for tool in hdiutil ditto xattr open mkdir rm mktemp sleep; do
    have "$tool" || die "This installer needs the macOS $tool tool, but it is missing."
done
[ -n "${HOME:-}" ] || die "HOME is not set."

version="${FILMCRAFT_VERSION:-latest}"
version="$(printf '%s' "$version" | tr -d '[:space:]')"
[ -n "$version" ] || version="latest"
tag="${version#v}"
if [ "$version" != "latest" ]; then
    case "$tag" in
        *[!0-9A-Za-z._-]*) die "FILMCRAFT_VERSION is not a release version: $version" ;;
    esac
fi

work="$(mktemp -d "${TMPDIR:-/tmp}/filmcraft.XXXXXX")" || die "Could not make a temp folder."
mount="$work/volume"
dmg="$work/$name.dmg"

# good_dmg: true when the file is a complete disk image, not an error page or a cut-off download.
good_dmg() {
    [ -s "$dmg" ] && hdiutil imageinfo "$dmg" >/dev/null 2>&1
}

# download URL: fetches the disk image and keeps it only when it is complete.
download() {
    rm -f "$dmg"
    if fetch "$1" "$dmg" && good_dmg; then
        return 0
    fi
    rm -f "$dmg"
    return 1
}

if [ "$version" = "latest" ]; then
    url="https://github.com/$repo/releases/latest/download/$name.dmg"
else
    url="https://github.com/$repo/releases/download/v$tag/$name.dmg"
fi

echo "Downloading $name from $url"
if ! download "$url"; then
    # The newest release may have no Mac file yet. Try the newest releases that carry one,
    # using direct links and the public releases feed; no API key or extra tool is needed.
    if [ "$version" = "latest" ]; then
        echo "That release has no $name disk image. Checking other releases..."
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
            url="https://github.com/$repo/releases/download/$t/$name.dmg"
            echo "Downloading $name from $url"
            if download "$url"; then
                break
            fi
        done
    fi
    if ! good_dmg; then
        echo "Could not download a good $name disk image." >&2
        echo "Check your connection, then open https://github.com/$repo/releases or try again." >&2
        exit 1
    fi
fi

mkdir -p "$mount"
echo "Opening the disk image"
tries=0
while [ "$tries" -lt 3 ]; do
    tries=$((tries + 1))
    if hdiutil attach "$dmg" -nobrowse -noautoopen -readonly -quiet -mountpoint "$mount" >/dev/null 2>&1; then
        mounted=1
        break
    fi
    sleep 2
done
if [ "$mounted" != 1 ]; then
    echo "Could not open $name.dmg. Try again, or download it from https://github.com/$repo/releases" >&2
    exit 1
fi
if [ ! -d "$mount/$name.app" ]; then
    echo "The $name disk image has no $name.app inside it." >&2
    exit 1
fi

target="${FILMCRAFT_APP_DIR:-}"
if [ -z "$target" ]; then
    if [ -d /Applications ] && [ -w /Applications ]; then
        target="/Applications"
    else
        target="$HOME/Applications"
    fi
fi
mkdir -p "$target" || die "Could not create $target. Set FILMCRAFT_APP_DIR to a folder you can write to."

echo "Installing into $target"
stage="$target/.$name.app.new.$$"
backup="$target/.$name.app.old.$$"
rm -rf "$stage" "$backup" 2>/dev/null || true
if ! ditto "$mount/$name.app" "$stage"; then
    echo "Could not copy $name into $target." >&2
    echo "Set FILMCRAFT_APP_DIR to a folder you can write to and try again." >&2
    exit 1
fi

# The image is not signed by an Apple developer, so macOS marks the app as downloaded and blocks
# it. Clearing that mark lets this user start the app without the "unidentified developer" prompt.
xattr -cr "$stage" >/dev/null 2>&1 || true

if [ -e "$target/$name.app" ]; then
    mv "$target/$name.app" "$backup" 2>/dev/null || rm -rf "$target/$name.app" 2>/dev/null || true
fi
if ! mv "$stage" "$target/$name.app"; then
    if [ -n "$backup" ] && [ -e "$backup" ] && [ ! -e "$target/$name.app" ]; then
        mv "$backup" "$target/$name.app" 2>/dev/null || true
    fi
    echo "Could not put $name in $target. Quit FilmCraft if it is open, then run this again." >&2
    exit 1
fi
stage=""
if [ -n "$backup" ] && [ -e "$backup" ]; then
    rm -rf "$backup" 2>/dev/null || true
    backup=""
fi

echo "Installed $target/$name.app"

# Record the installed release so the app's Update button knows which release it runs.
stamp_dir="$HOME/Library/Application Support/FilmCraft"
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

if [ "${FILMCRAFT_NO_OPEN:-0}" = "1" ]; then
    exit 0
fi

is_running() {
    have pgrep && pgrep -x "$name" >/dev/null 2>&1
}

# `open` brings a running copy to the front; that copy still runs the old version.
if is_running; then
    echo "$name is open now. Quit it and open it again to use the new version."
    open "$target/$name.app" >/dev/null 2>&1 || true
    exit 0
fi

if open "$target/$name.app" >/dev/null 2>&1; then
    sleep 2
    if ! have pgrep || is_running; then
        echo "$name is open."
        exit 0
    fi
fi

echo "$name is installed, but macOS did not open it."
echo "Open System Settings > Privacy & Security and click Open Anyway."
echo "Or run: xattr -cr \"$target/$name.app\""
