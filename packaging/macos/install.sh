#!/bin/sh
# Installs FilmCraft on macOS from a GitHub release, in one line:
#
#   curl -fsSL https://github.com/OWNER/REPO/releases/latest/download/install-macos.sh | sh
#
# Or from a checkout, with the repository named:
#
#   sh packaging/macos/install.sh OWNER/REPO
#
# It uses only the tools every Mac ships with (curl, hdiutil, ditto, xattr, pgrep). Nothing else
# is needed: no Homebrew, no Python, no Xcode.
#
# Options (environment):
#   FILMCRAFT_REPO      OWNER/REPO of the release (the first argument wins)
#   FILMCRAFT_VERSION   a release such as 1.0.3 (default: the newest one)
#   FILMCRAFT_APP_DIR   where FilmCraft.app goes (default: /Applications, else ~/Applications)
#   FILMCRAFT_NO_OPEN   set to 1 to install without starting the app
set -eu

REPO="${1:-${FILMCRAFT_REPO:-@REPO@}}"
case "$REPO" in
  *@REPO@* | "")
    echo "error: name the repository, e.g. sh install.sh yourname/filmcraft" >&2
    exit 2
    ;;
esac

if [ "$(uname -s)" != "Darwin" ]; then
  echo "error: this installer is for macOS" >&2
  exit 2
fi

VERSION="${FILMCRAFT_VERSION:-latest}"

WORK="$(mktemp -d)"
MOUNT="$WORK/volume"
DMG="$WORK/FilmCraft.dmg"
MOUNTED=0
cleanup() {
  if [ "$MOUNTED" = 1 ]; then
    hdiutil detach "$MOUNT" -quiet >/dev/null 2>&1 || true
  fi
  rm -rf "$WORK"
}
trap cleanup EXIT INT TERM

# Downloads `$1` as the disk image. Fails on a network error, an error page or a cut-off file.
download() {
  rm -f "$DMG"
  curl -fL --retry 4 --retry-delay 2 --connect-timeout 20 --progress-bar "$1" -o "$DMG" || return 1
  hdiutil imageinfo "$DMG" >/dev/null 2>&1
}

if [ "$VERSION" = "latest" ]; then
  URL="https://github.com/$REPO/releases/latest/download/FilmCraft.dmg"
else
  URL="https://github.com/$REPO/releases/download/v${VERSION#v}/FilmCraft.dmg"
fi

echo "==> downloading FilmCraft ($VERSION) from $REPO"
if ! download "$URL"; then
  # The newest release may have no Mac file yet. Use the newest release that has one.
  if [ "$VERSION" = "latest" ]; then
    echo "    the newest release has no FilmCraft.dmg; checking older releases"
    URLS="$(curl -fsL --retry 2 --retry-delay 2 --connect-timeout 20 \
      "https://api.github.com/repos/$REPO/releases?per_page=30" \
      | grep -o "https://[^\"]*/FilmCraft.dmg" | head -30 || true)"
    for URL in $URLS; do
      echo "    downloading from $URL"
      if download "$URL"; then
        break
      fi
    done
  fi
  if [ ! -s "$DMG" ] || ! hdiutil imageinfo "$DMG" >/dev/null 2>&1; then
    echo "error: could not download a good FilmCraft.dmg from $REPO" >&2
    exit 1
  fi
fi

mkdir -p "$MOUNT"
if ! hdiutil attach "$DMG" -nobrowse -quiet -mountpoint "$MOUNT"; then
  echo "error: could not open FilmCraft.dmg" >&2
  exit 1
fi
MOUNTED=1

APP_DIR="${FILMCRAFT_APP_DIR:-}"
if [ -z "$APP_DIR" ]; then
  if [ -w /Applications ]; then APP_DIR=/Applications; else APP_DIR="$HOME/Applications"; fi
fi
mkdir -p "$APP_DIR"
echo "==> installing $APP_DIR/FilmCraft.app"
rm -rf "$APP_DIR/FilmCraft.app"
ditto "$MOUNT/FilmCraft.app" "$APP_DIR/FilmCraft.app"

# The build in a release is ad-hoc signed (not notarized), so macOS marks the app as downloaded
# and blocks it. Clearing that mark lets this user start the app without the prompt.
xattr -cr "$APP_DIR/FilmCraft.app" >/dev/null 2>&1 || true

echo
echo "Done. Open FilmCraft from Launchpad, or run: open \"$APP_DIR/FilmCraft.app\""

if [ "${FILMCRAFT_NO_OPEN:-0}" = "1" ]; then
  exit 0
fi

# `open` brings a running copy to the front; that copy still runs the old version.
if pgrep -x FilmCraft >/dev/null 2>&1; then
  echo "FilmCraft is open now. Quit it and open it again to use the new version."
  open "$APP_DIR/FilmCraft.app" >/dev/null 2>&1 || true
  exit 0
fi

if open "$APP_DIR/FilmCraft.app" && sleep 2 && pgrep -x FilmCraft >/dev/null 2>&1; then
  echo "FilmCraft is open."
else
  echo "FilmCraft is installed, but macOS did not open it."
  echo "Open System Settings > Privacy & Security, and click Open Anyway."
fi
