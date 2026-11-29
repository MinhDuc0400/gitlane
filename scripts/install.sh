#!/usr/bin/env bash
# Build Gitlane from source on this Mac and install it into /Applications.
#
# Usage (from the repository root):
#   scripts/install.sh
#
# The script does not change your shell profile. If `cargo` is not found, add the
# Homebrew rustup bin directory to PATH yourself (see README.md, "Install").
set -euo pipefail

cd "$(dirname "$0")/.."

die() {
  echo "error: $*" >&2
  exit 1
}

[ "$(uname -s)" = "Darwin" ] || die "Gitlane is macOS only."
case "$(uname -m)" in
  arm64|x86_64) ;;
  *) die "Gitlane is built for Apple Silicon (arm64) or Intel (x86_64) Macs; this Mac is $(uname -m)." ;;
esac

command -v git >/dev/null || die "git not found. Install Xcode Command Line Tools: xcode-select --install"
command -v cargo >/dev/null || die "cargo not found. Install Rust: brew install rustup && rustup-init -y, then open a new terminal (or add rustup's bin directory to PATH)."
command -v node >/dev/null || die "node not found. Install Node 22: brew install node@22"

if ! command -v pnpm >/dev/null; then
  if command -v corepack >/dev/null; then
    corepack enable
    corepack prepare pnpm@9.15.9 --activate
  else
    die "pnpm not found. Install it: npm install -g pnpm@9.15.9"
  fi
fi

echo "==> Installing JavaScript dependencies (locked)"
pnpm install --frozen-lockfile

echo "==> Building Gitlane.app (release, app bundle only)"
pnpm tauri build --bundles app

APP="target/release/bundle/macos/Gitlane.app"
[ -d "$APP" ] || die "The build finished but $APP was not found."

DEST="/Applications/Gitlane.app"
echo "==> Installing to $DEST"
if ! { rm -rf "$DEST" && cp -R "$APP" "$DEST"; } 2>/dev/null; then
  echo "    /Applications is not writable here; installing to ~/Applications instead."
  mkdir -p "$HOME/Applications"
  DEST="$HOME/Applications/Gitlane.app"
  rm -rf "$DEST"
  cp -R "$APP" "$DEST"
fi

echo
echo "Installed: $DEST"
echo "First launch: right-click Gitlane in Finder and choose Open. The app is built locally and is not notarized, so macOS asks once."
