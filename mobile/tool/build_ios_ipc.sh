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
rustup target add aarch64-apple-ios
cargo build --manifest-path "$manifest" --locked --release --lib --features mobile-ipc --target aarch64-apple-ios
lib="$base/app/target/aarch64-apple-ios/release/libopenbook_server.a"
test -s "$lib"
mkdir -p mobile/ios/Rust
cp "$lib" mobile/ios/Rust/libopenbook_server.a
# Force-load the staticlib for dlsym exports. Retain the five explicit C symbols.
cat >> mobile/ios/Flutter/Release.xcconfig <<'XCCONFIG'

OTHER_LDFLAGS = $(inherited) -force_load "$(SRCROOT)/Rust/libopenbook_server.a" -framework Security -framework SystemConfiguration -framework CoreFoundation -lresolv -liconv -lc++ -Wl,-u,_ob_ipc_start,-u,_ob_ipc_start_catalog,-u,_ob_ipc_mutation,-u,_ob_ipc_request,-u,_ob_ipc_health,-u,_ob_ipc_stop,-u,_ob_ipc_string_free
XCCONFIG
# Use a different application identity so the experiment cannot replace production.
python3 - <<'PY'
from pathlib import Path
p=Path('mobile/ios/Runner.xcodeproj/project.pbxproj')
s=p.read_text().replace('dev.openbook.openbookMobile','dev.openbook.openbookMobile.ipclab')
p.write_text(s)
p=Path('mobile/ios/Runner/Info.plist')
import plistlib
with p.open('rb') as f: data=plistlib.load(f)
data['CFBundleDisplayName']='OpenBook IPC Lab'
with p.open('wb') as f: plistlib.dump(data,f,sort_keys=False)
PY
