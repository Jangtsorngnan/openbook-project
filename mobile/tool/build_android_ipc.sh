#!/usr/bin/env bash
set -euo pipefail
base=$(cd "$(dirname "$0")/../.." && pwd)
out="$base/mobile/android/app/build/openbook-ipc"
mkdir -p "$out"
# CI chooses the same installed NDK used by Flutter (ANDROID_NDK_HOME).
: "${ANDROID_NDK_HOME:?set the Android NDK directory used by Flutter}"
manifest="$base/app/Cargo.toml"
if ! grep -q '^\[lib\]' "$manifest"; then
  backup=$(mktemp)
  cp "$manifest" "$backup"
  trap 'cp "$backup" "$manifest"; rm -f "$backup"' EXIT
  printf '\n[lib]\ncrate-type = ["rlib", "cdylib"]\n' >> "$manifest"
elif ! grep -E '^crate-type.*cdylib' "$manifest" >/dev/null; then
  echo "Existing [lib] must include cdylib for JNI" >&2
  exit 1
fi
# cargo-ndk resolves workspace metadata from its working directory.
cd "$base/app"
CARGO_NDK_PLATFORM=23 cargo ndk -t arm64-v8a -t x86_64 -o "$out" \
  build --manifest-path "$manifest" --locked --release --lib --features mobile-ipc
for abi in arm64-v8a x86_64; do
  test -s "$out/$abi/libopenbook_server.so"
done
