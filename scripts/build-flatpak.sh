#!/usr/bin/env bash
set -euo pipefail

PROJECT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
APP_ID="io.github.numpadpp"
RUNTIME_VER="51"
BUILD_DIR="$PROJECT_DIR/target/flatpak-build"
REPO_DIR="$PROJECT_DIR/target/flatpak-repo"
DIST_DIR="$PROJECT_DIR/dist"
BUNDLE_PATH="$DIST_DIR/${APP_ID}.flatpak"

# Ограничиваем параллелизм сборки, чтобы не перегрузить систему
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}"
"$PROJECT_DIR/scripts/build-in-container.sh" build --release --workspace

rm -rf "$BUILD_DIR" "$REPO_DIR"
mkdir -p "$DIST_DIR"

flatpak build-init "$BUILD_DIR" "$APP_ID" "org.gnome.Sdk" "org.gnome.Platform" "$RUNTIME_VER"

install -Dm755 "$PROJECT_DIR/target/release/numpadpp-gui" "$BUILD_DIR/files/bin/numpadpp-gui"
install -Dm755 "$PROJECT_DIR/target/release/numpadpp-daemon" "$BUILD_DIR/files/bin/numpadpp-daemon"
install -Dm644 "$PROJECT_DIR/contrib/io.github.numpadpp.svg" \
    "$BUILD_DIR/files/share/icons/hicolor/scalable/apps/${APP_ID}.svg"

mkdir -p "$BUILD_DIR/files/share/applications"
sed "s|@BIN_DIR@/numpadpp-gui|numpadpp-gui|g" "$PROJECT_DIR/contrib/io.github.numpadpp.desktop" \
    > "$BUILD_DIR/files/share/applications/${APP_ID}.desktop"

flatpak build-finish "$BUILD_DIR" \
    --command=numpadpp-gui \
    --socket=wayland \
    --socket=fallback-x11 \
    --device=dri \
    --filesystem=xdg-run/numpadpp:create \
    --filesystem=xdg-config/numpadpp:create \
    --filesystem=/usr/share/applications:ro \
    --filesystem=xdg-data/applications:ro \
    --filesystem=xdg-data/icons:ro \
    --talk-name=org.kde.StatusNotifierWatcher \
    --talk-name=org.freedesktop.Flatpak

flatpak build-export "$REPO_DIR" "$BUILD_DIR"
flatpak build-bundle "$REPO_DIR" "$BUNDLE_PATH" "$APP_ID"

echo "Flatpak собран: $BUNDLE_PATH"
flatpak install --user -y --reinstall "$BUNDLE_PATH"
