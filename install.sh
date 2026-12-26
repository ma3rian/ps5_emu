#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$SCRIPT_DIR"

echo "=== Building ps5_emu (Release) ==="
mkdir -p games game_data save_data screenshots
cargo build --release

ICON_DIR="$HOME/.local/share/icons"
APP_DIR="$HOME/.local/share/applications"
DESKTOP_DIR="${XDG_DESKTOP_DIR:-$HOME/Desktop}"
mkdir -p "$ICON_DIR" "$APP_DIR" "$DESKTOP_DIR"

cat << 'EOF' > "$ICON_DIR/ps5_emu.svg"
<svg xmlns="http://w3.org" viewBox="0 0 256 256">
  <defs>
    <linearGradient id="bg" x1="0" y1="0" x2="1" y2="1">
      <stop offset="0%" stop-color="#06122e"/>
      <stop offset="100%" stop-color="#1456d8"/>
    </linearGradient>
  </defs>
  <rect width="256" height="256" rx="48" fill="url(#bg)"/>
  <rect x="14" y="14" width="228" height="228" rx="38" fill="none" stroke="#4cc3ff" stroke-width="5" opacity="0.65"/>
  <text x="128" y="148" font-family="sans-serif" font-weight="bold" font-size="76" fill="#ffffff" text-anchor="middle" letter-spacing="4">PS5</text>
  <rect x="64" y="172" width="128" height="6" rx="3" fill="#4cc3ff"/>
</svg>
EOF

DESKTOP_ENTRY="[Desktop Entry]
Type=Application
Name=PS5_EMU
Comment=PlayStation 5 Emulator & Vulkan 1.4 Runtime
Exec=$SCRIPT_DIR/target/release/ps5_emu
Path=$SCRIPT_DIR
Icon=$ICON_DIR/ps5_emu.svg
Terminal=false
Categories=Game;Emulator;
StartupNotify=true"

printf "%s\n" "$DESKTOP_ENTRY" > "$APP_DIR/ps5_emu.desktop"
printf "%s\n" "$DESKTOP_ENTRY" > "$DESKTOP_DIR/ps5_emu.desktop"
chmod +x "$APP_DIR/ps5_emu.desktop" "$DESKTOP_DIR/ps5_emu.desktop"

if command -v gio >/dev/null 2>&1; then
  gio set "$DESKTOP_DIR/ps5_emu.desktop" metadata::trusted true 2>/dev/null || true
fi

echo "=== Installed! ==="
echo "Desktop shortcut created at: $DESKTOP_DIR/ps5_emu.desktop"
echo "Application menu entry created at: $APP_DIR/ps5_emu.desktop"
