#!/usr/bin/env bash
set -euo pipefail

PROJECT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BIN_DIR="$HOME/.local/bin"
SYSTEMD_USER_DIR="$HOME/.config/systemd/user"
APPS_DIR="$HOME/.local/share/applications"
ICONS_DIR="$HOME/.local/share/icons/hicolor/scalable/apps"

if [ ! -x "$PROJECT_DIR/target/release/numpadpp-daemon" ] || [ ! -x "$PROJECT_DIR/target/release/numpadpp-gui" ]; then
    echo "Бинарные файлы не найдены в target/release/. Сначала выполните ./scripts/build-in-container.sh" >&2
    exit 1
fi

mkdir -p "$BIN_DIR" "$SYSTEMD_USER_DIR" "$APPS_DIR" "$ICONS_DIR"

install -m 0755 "$PROJECT_DIR/target/release/numpadpp-daemon" "$BIN_DIR/numpadpp-daemon"
install -m 0755 "$PROJECT_DIR/target/release/numpadpp-gui" "$BIN_DIR/numpadpp-gui"

sed "s|@BIN_DIR@|$BIN_DIR|g" "$PROJECT_DIR/contrib/numpadpp-daemon.service" \
    > "$SYSTEMD_USER_DIR/numpadpp-daemon.service"

sed "s|@BIN_DIR@|$BIN_DIR|g" "$PROJECT_DIR/contrib/io.github.numpadpp.desktop" \
    > "$APPS_DIR/io.github.numpadpp.desktop"

install -m 0644 "$PROJECT_DIR/contrib/io.github.numpadpp.svg" \
    "$ICONS_DIR/io.github.numpadpp.svg"

if command -v systemctl >/dev/null 2>&1; then
    systemctl --user daemon-reload || true
fi

if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "$APPS_DIR" 2>/dev/null || true
fi

echo "Установлено:"
echo "  - $BIN_DIR/numpadpp-daemon"
echo "  - $BIN_DIR/numpadpp-gui"
echo "  - $SYSTEMD_USER_DIR/numpadpp-daemon.service"
echo "  - $APPS_DIR/io.github.numpadpp.desktop"
echo ""
echo "Для автозапуска фонового демона выполните:"
echo "  systemctl --user enable --now numpadpp-daemon.service"
