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

# Every size shipped in branding/icons/ (kept in sync with packaging/nfpm.yaml).
ICON_SIZES=(16 32 48 64 128 256 512)

# Absolute path: theme lookup by bare "oru-studio" is unreliable across
# KDE/GNOME icon-theme cache generations, a direct path always resolves.
PRIMARY_ICON="$ICONS_DIR/256x256/apps/oru-studio.png"

refresh_caches() {
  command -v update-desktop-database >/dev/null 2>&1 \
    && update-desktop-database "$APPS_DIR" >/dev/null 2>&1 || true
  command -v gtk-update-icon-cache >/dev/null 2>&1 \
    && gtk-update-icon-cache -f -t "$ICONS_DIR" >/dev/null 2>&1 || true
  command -v kbuildsycoca6 >/dev/null 2>&1 \
    && kbuildsycoca6 --noincremental >/dev/null 2>&1 || true
  command -v kbuildsycoca5 >/dev/null 2>&1 \
    && kbuildsycoca5 --noincremental >/dev/null 2>&1 || true
}

remove_icons() {
  local size
  for size in "${ICON_SIZES[@]}"; do
    rm -f "$ICONS_DIR/${size}x${size}/apps/oru-studio.png"
  done
  rm -f "$ICONS_DIR/scalable/apps/oru-studio.svg"
}

install_icons() {
  local size src
  for size in "${ICON_SIZES[@]}"; do
    src="$ROOT_DIR/branding/icons/oru-studio-${size}.png"
    [ -f "$src" ] || continue
    mkdir -p "$ICONS_DIR/${size}x${size}/apps"
    install -m 0644 "$src" "$ICONS_DIR/${size}x${size}/apps/oru-studio.png"
  done

  # Fallback when the size set has not been generated yet.
  if [ ! -f "$PRIMARY_ICON" ] && [ -f "$ROOT_DIR/branding/oru-studio.png" ]; then
    mkdir -p "$ICONS_DIR/256x256/apps"
    install -m 0644 "$ROOT_DIR/branding/oru-studio.png" "$PRIMARY_ICON"
  fi

  if [ -f "$ROOT_DIR/branding/oru-studio.svg" ]; then
    mkdir -p "$ICONS_DIR/scalable/apps"
    install -m 0644 "$ROOT_DIR/branding/oru-studio.svg" "$ICONS_DIR/scalable/apps/oru-studio.svg"
  fi
}

# Copy through a sibling temp file and rename over the target. Writing the
# destination in place fails with "Text file busy" while oru-studio is running;
# rename(2) on the same filesystem is atomic and never does.
install_binary() {
  local src="$1" dst="$2" tmp
  mkdir -p "$(dirname "$dst")"
  tmp="$(mktemp "${dst}.tmp.XXXXXX")"
  if ! install -m 0755 "$src" "$tmp"; then
    rm -f "$tmp"
    return 1
  fi
  mv -f "$tmp" "$dst"
}

if [ "${1:-}" = "--uninstall" ]; then
  rm -f "$DESKTOP_FILE"
  remove_icons
  refresh_caches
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

mkdir -p "$APP_DIR" "$APPS_DIR"
install_binary "$SRC_BIN" "$APP_DIR/oru-studio"
install_icons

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
Icon=$PRIMARY_ICON
Terminal=false
Categories=Office;Education;Utility;
Keywords=oru;astro;wiki;notebook;diary;ebook;voice;markdown;
StartupWMClass=oru-studio
# Hands off to xdg-open when no WebView runtime is present and does not answer
# the startup-notification protocol, which would leave a stuck busy cursor.
StartupNotify=false
EOF

chmod 0644 "$DESKTOP_FILE"
refresh_caches

echo "Installed Oru Studio:"
echo "  Binary:   $APP_DIR/oru-studio"
echo "  Launcher: $DESKTOP_FILE"
echo "  Icon:     $PRIMARY_ICON"
