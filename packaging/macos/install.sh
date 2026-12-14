#!/bin/sh
# Installs FilmCraft on macOS from a GitHub release, in one line:
#
#   curl -fsSL https://github.com/OWNER/REPO/releases/latest/download/install-macos.sh | sh
#
# Or from a checkout, with the repository named:
#
#   sh packaging/macos/install.sh OWNER/REPO
#
# Options (environment):
#   FILMCRAFT_REPO      OWNER/REPO of the release (the first argument wins)
#   FILMCRAFT_VERSION   a release tag such as v0.21.1 (default: the latest release)
#   FILMCRAFT_APP_DIR   where FilmCraft.app goes (default: /Applications, else ~/Applications)
#   FILMCRAFT_BIN_DIR   where the filmcraft-cli link goes (default: /usr/local/bin, else ~/.local/bin)
#   FILMCRAFT_NO_CLI    set to 1 to install only the app
#
# The build in a release is ad-hoc signed (not notarized), so this script clears the download
# quarantine flag of the app. Without that a Mac refuses to open it.
set -eu

REPO="${1:-${FILMCRAFT_REPO:-@REPO@}}"
case "$REPO" in
  *@REPO@* | "")
    echo "error: name the repository, e.g. sh install.sh yourname/filmcraft" >&2
    exit 2
    ;;
esac

VERSION="${FILMCRAFT_VERSION:-latest}"
if [ "$VERSION" = "latest" ]; then
  BASE="https://github.com/$REPO/releases/latest/download"
else
  BASE="https://github.com/$REPO/releases/download/$VERSION"
fi

if [ "$(uname -s)" != "Darwin" ]; then
  echo "error: this installer is for macOS; on Linux use .tools/install.sh" >&2
  exit 2
fi

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT INT TERM

echo "==> downloading FilmCraft ($VERSION) from $REPO"
curl -fsSL "$BASE/FilmCraft-macOS-universal.zip" -o "$WORK/FilmCraft.zip"
unzip -q "$WORK/FilmCraft.zip" -d "$WORK/app"

APP_DIR="${FILMCRAFT_APP_DIR:-}"
if [ -z "$APP_DIR" ]; then
  if [ -w /Applications ]; then APP_DIR=/Applications; else APP_DIR="$HOME/Applications"; fi
fi
mkdir -p "$APP_DIR"
echo "==> installing $APP_DIR/FilmCraft.app"
rm -rf "$APP_DIR/FilmCraft.app"
mv "$WORK/app/FilmCraft.app" "$APP_DIR/FilmCraft.app"
# The release is not notarized: without this macOS says the app is damaged.
xattr -dr com.apple.quarantine "$APP_DIR/FilmCraft.app" 2>/dev/null || true

if [ "${FILMCRAFT_NO_CLI:-0}" != "1" ]; then
  echo "==> installing the filmcraft-cli link"
  curl -fsSL "$BASE/filmcraft-cli-macOS-universal" -o "$WORK/filmcraft-cli"
  chmod +x "$WORK/filmcraft-cli"
  BIN_DIR="${FILMCRAFT_BIN_DIR:-}"
  if [ -z "$BIN_DIR" ]; then
    if [ -w /usr/local/bin ]; then BIN_DIR=/usr/local/bin; else BIN_DIR="$HOME/.local/bin"; fi
  fi
  mkdir -p "$BIN_DIR"
  mv "$WORK/filmcraft-cli" "$BIN_DIR/filmcraft-cli"
  xattr -dr com.apple.quarantine "$BIN_DIR/filmcraft-cli" 2>/dev/null || true
  echo "    $BIN_DIR/filmcraft-cli"
  case ":$PATH:" in
    *":$BIN_DIR:"*) ;;
    *) echo "    add it to PATH:  echo 'export PATH=\"$BIN_DIR:\$PATH\"' >> ~/.zshrc" ;;
  esac
fi

echo
echo "Done. Open FilmCraft from Launchpad, or run: open \"$APP_DIR/FilmCraft.app\""
