#!/usr/bin/env bash
set -euo pipefail

PROJECT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
IMAGE_NAME="numpadpp-fedora44-builder:latest"

if ! podman image exists "$IMAGE_NAME"; then
    echo "==> Собираю локальный контейнер сборки Fedora 44 ($IMAGE_NAME)..."
    podman build -t "$IMAGE_NAME" -f "$PROJECT_DIR/Containerfile.dev" "$PROJECT_DIR"
fi

CARGO_HOME_HOST="${CARGO_HOME:-$HOME/.cargo}"
RUSTUP_HOME_HOST="${RUSTUP_HOME:-$HOME/.rustup}"

mkdir -p "$CARGO_HOME_HOST"

MOUNT_RUSTUP=()
if [ -d "$RUSTUP_HOME_HOST" ]; then
    MOUNT_RUSTUP=(-v "$RUSTUP_HOME_HOST:/rustup" -e "RUSTUP_HOME=/rustup")
fi

CARGO_ARGS=("$@")
if [ ${#CARGO_ARGS[@]} -eq 0 ]; then
    CARGO_ARGS=(build --release --workspace)
fi

echo "==> Запуск в контейнере ($IMAGE_NAME): cargo ${CARGO_ARGS[*]}"
exec podman run --rm \
    --userns=keep-id \
    --security-opt label=disable \
    -v "$PROJECT_DIR:/work" \
    -v "$CARGO_HOME_HOST:/cargo" \
    "${MOUNT_RUSTUP[@]}" \
    -w /work \
    -e "CARGO_HOME=/cargo" \
    -e "CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-2}" \
    -e "PATH=/cargo/bin:/usr/local/bin:/usr/bin:/bin" \
    "$IMAGE_NAME" \
    cargo "${CARGO_ARGS[@]}"
