#!/bin/sh
# Installs FilmCraft on macOS from a GitHub release, in one line:
#
#   curl -fsSL https://github.com/OWNER/REPO/releases/latest/download/install-macos.sh | sh
#
# Or from a checkout, with the repository named:
#
#   sh packaging/macos/install.sh OWNER/REPO
#
# It uses only the tools every Mac ships with (curl, hdiutil, ditto, xattr). Nothing else is
# needed: no Homebrew, no Python, no Xcode.
#
# Options (environment):
#   FILMCRAFT_REPO      OWNER/REPO of the release (the first argument wins)
#   FILMCRAFT_VERSION   a release tag such as v1.0.2 (default: the latest release)
#   FILMCRAFT_APP_DIR   where FilmCraft.app goes (default: /Applications, else ~/Applications)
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
cleanup() {
  hdiutil detach "$MOUNT" -quiet >/dev/null 2>&1 || true
  rm -rf "$WORK"
}
trap cleanup EXIT INT TERM

download() {
  curl -fL --retry 3 --progress-bar "$1" -o "$WORK/FilmCraft.dmg"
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
    for URL in $(curl -fsL "https://api.github.com/repos/$REPO/releases?per_page=30" | grep -o "https://[^\"]*/FilmCraft.dmg" | head -30); do
      echo "    downloading from $URL"
      if download "$URL"; then
        break
      fi
    done
  fi
  if [ ! -s "$WORK/FilmCraft.dmg" ]; then
    echo "error: could not download FilmCraft.dmg from $REPO" >&2
    exit 1
  fi
fi

mkdir -p "$MOUNT"
hdiutil attach "$WORK/FilmCraft.dmg" -nobrowse -quiet -mountpoint "$MOUNT"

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
if ! open "$APP_DIR/FilmCraft.app"; then
  echo "FilmCraft is installed, but macOS did not open it."
  echo "Open System Settings > Privacy & Security, and click Open Anyway."
fi
