#!/bin/sh
set -eu
cd "$(dirname "$0")"
case "${1:-both}" in
  both|cli|desktop) mode=${1:-both} ;;
  *) echo 'Usage: ./install.sh [both|cli|desktop]' >&2; exit 2 ;;
esac
test "$(uname -s)" = Darwin && test "$(id -u)" != 0 || { echo 'Run on macOS without sudo.' >&2; exit 1; }
export CARGO_TARGET_DIR="$PWD/target"
cli="$HOME/.cargo/bin/xlimpia"
app="$HOME/Applications/Xlimpia.app"
if [ "$mode" != desktop ]; then
  cargo build --locked --release --bin xlimpia
  mkdir -p "$(dirname "$cli")"
  if [ -e "$cli" ] || [ -L "$cli" ]; then
    cmp -s target/release/xlimpia "$cli" || { echo "Existing CLI differs. Move $cli aside before upgrading." >&2; exit 1; }
  else
    install -m 755 target/release/xlimpia "$cli"
  fi
  echo "Installed $cli"
fi
if [ "$mode" != cli ]; then
  cargo build --locked --profile desktop --features desktop --bin xlimpia-desktop
  mkdir -p "$HOME/Applications"
  if [ -e "$app" ] || [ -L "$app" ]; then
    echo "Move $app aside before reinstalling." >&2
    exit 1
  fi
  stage=$(mktemp -d "$CARGO_TARGET_DIR/bundle.XXXXXX")
  bundle="$stage/Xlimpia.app"
  mkdir -p "$bundle/Contents/MacOS" "$bundle/Contents/Resources"
  install -m 755 target/desktop/xlimpia-desktop "$bundle/Contents/MacOS/"
  cp packaging/Info.plist "$bundle/Contents/"
  cp packaging/Xlimpia.icns "$bundle/Contents/Resources/"
  plutil -lint "$bundle/Contents/Info.plist"
  codesign --force --sign - "$bundle"
  codesign --verify --strict "$bundle"
  mv "$bundle" "$app"
  rmdir "$stage"
  echo "Installed $app"
fi
