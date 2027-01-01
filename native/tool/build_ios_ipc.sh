#!/usr/bin/env bash
set -euo pipefail
base=$(cd "$(dirname "$0")/../.." && pwd)
cd "$base"
manifest=app/Cargo.toml
backup=$(mktemp)
cp "$manifest" "$backup"
trap 'cp "$backup" "$manifest"; rm -f "$backup"' EXIT
# Only this isolated build needs a static Rust library. Release server stays rlib.
if ! grep -q '^\[lib\]' "$manifest"; then
  printf '\n[lib]\ncrate-type = ["rlib", "staticlib"]\n' >> "$manifest"
elif ! grep -E '^crate-type.*staticlib' "$manifest" >/dev/null; then
  echo "Existing [lib] must include staticlib for Apple IPC" >&2
  exit 1
fi
target=${1:-aarch64-apple-ios}
rustup target add "$target"
cargo build --manifest-path "$manifest" --locked --release --lib --features mobile-ipc --target "$target"
mkdir -p native/ios/Rust
cp "${CARGO_TARGET_DIR:-app/target}/$target/release/libopenbook_server.a" native/ios/Rust/
