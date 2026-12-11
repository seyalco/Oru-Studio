#!/usr/bin/env bash
set -euo pipefail

# Installs (or uninstalls) the Oru Studio Linux Application Menu launcher and icons
# for the current user (~/.local/share/applications and ~/.local/share/icons/hicolor).

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"

APP_DIR="${ORU_STUDIO_APP_DIR:-$HOME/Applications/oru-studio}"
APPS_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
ICONS_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor"
DESKTOP_FILE="$APPS_DIR/oru-studio.desktop"

if [ "${1:-}" = "--uninstall" ]; then
  rm -f "$DESKTOP_FILE" \
    "$ICONS_DIR/scalable/apps/oru-studio.svg" \
    "$ICONS_DIR/256x256/apps/oru-studio.png"
  command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database "$APPS_DIR" || true
  echo "Removed Oru Studio desktop launcher."
  exit 0
fi

# Locate binary: explicit arg, portable bundle next to script, or target/release/oru-studio.
SRC_BIN="${1:-}"
if [ -z "$SRC_BIN" ]; then
  for cand in "$ROOT_DIR/oru-studio" "$ROOT_DIR/target/release/oru-studio" "$ROOT_DIR/target/debug/oru-studio"; do
    if [ -x "$cand" ]; then
      SRC_BIN="$cand"
      break
    fi
  done
fi

if [ -z "$SRC_BIN" ] || [ ! -x "$SRC_BIN" ]; then
  echo "error: could not find executable 'oru-studio'. Build with 'cargo build --release --bin oru-studio' or pass its path as argument." >&2
  exit 1
fi

mkdir -p "$APP_DIR" "$APPS_DIR" "$ICONS_DIR/scalable/apps" "$ICONS_DIR/256x256/apps"
install -m 0755 "$SRC_BIN" "$APP_DIR/oru-studio"

if [ -f "$ROOT_DIR/branding/oru-studio.svg" ]; then
  install -m 0644 "$ROOT_DIR/branding/oru-studio.svg" "$ICONS_DIR/scalable/apps/oru-studio.svg"
fi
if [ -f "$ROOT_DIR/branding/oru-studio.png" ]; then
  install -m 0644 "$ROOT_DIR/branding/oru-studio.png" "$ICONS_DIR/256x256/apps/oru-studio.png"
fi

cat > "$DESKTOP_FILE" <<EOF
[Desktop Entry]
Type=Application
Version=1.0
Name=Oru Studio
Name[fa]=اورو استودیو
GenericName=Interactive Book & Personal Wiki Studio
GenericName[fa]=استودیو کتاب تعاملی و ویکی شخصی
Comment=Create offline .oru interactive books, captioned voice notebooks, and subscription feeds
Comment[fa]=ساخت کتابچه‌های تعاملی آفلاین .oru، دفترچه ویس و آرشیو شخصی با لینک سابسکرایب
Exec="$APP_DIR/oru-studio"
TryExec=$APP_DIR/oru-studio
Icon=oru-studio
Terminal=false
Categories=Office;Education;Utility;
Keywords=oru;astro;wiki;notebook;diary;ebook;voice;markdown;
StartupWMClass=oru-studio
StartupNotify=true
EOF

chmod 0644 "$DESKTOP_FILE"
command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database "$APPS_DIR" || true
command -v gtk-update-icon-cache >/dev/null 2>&1 && gtk-update-icon-cache -f -t "$ICONS_DIR" >/dev/null 2>&1 || true

echo "Installed Oru Studio:"
echo "  Binary:   $APP_DIR/oru-studio"
echo "  Launcher: $DESKTOP_FILE"
