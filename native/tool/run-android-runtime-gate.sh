#!/usr/bin/env bash
# Disposable Android emulator only; two real process-start instrumentation invocations.
set -euo pipefail
APK="${1:?path to isolated debug app APK}"
TEST_APK="${2:?path to corresponding androidTest APK}"
PKG=dev.openbook.openbook_mobile.nativepreview
TEST_PKG=$PKG.test
CLASS=dev.openbook.openbook_mobile.IpcWebRuntimeTest
ADB=(adb)
if [[ -n "${ANDROID_SERIAL:-}" ]]; then ADB+=(-s "$ANDROID_SERIAL"); fi
[[ "$("${ADB[@]}" shell getprop ro.kernel.qemu | tr -d '\r')" == 1 ]] || { echo "Disposable emulator required" >&2; exit 1; }
"${ADB[@]}" install -r "$APK"
"${ADB[@]}" install -r "$TEST_APK"
# Never clear an installed app or test personal data, even on an emulator.
"${ADB[@]}" shell pm path "$PKG" | grep '^package:'
"${ADB[@]}" shell pm list instrumentation | grep "$TEST_PKG"
nonce="$(date +%s)-$$-$RANDOM"
out="$(mktemp)"
trap 'rc=$?; if [ "$rc" -ne 0 ]; then "${ADB[@]}" logcat -d -s OpenBookNative AndroidRuntime linker chromium || true; fi; rm -f "$out"; exit "$rc"' EXIT
phase() {
    "${ADB[@]}" shell am instrument -w -e gateNonce "$nonce" -e class "$CLASS#$1" "$TEST_PKG/androidx.test.runner.AndroidJUnitRunner" | tee "$out"
    # am instrument can exit 0 on a failed test, check actual report.
    grep -Eq 'OK \(1 test\)' "$out"
    if grep -Eq 'FAILURES!!!|INSTRUMENTATION_FAILED|Process crashed|INSTRUMENTATION_STATUS_CODE: -2' "$out"; then exit 1; fi
}
"${ADB[@]}" shell am force-stop "$PKG"
"${ADB[@]}" shell am instrument -w -e class dev.openbook.openbook_mobile.IpcWebGateTest "$TEST_PKG/androidx.test.runner.AndroidJUnitRunner" | tee "$out"
gate=0
grep -Eq "OK \([0-9]+ tests?\)" "$out" || gate=1
phase firstLaunchWritesStorage
"${ADB[@]}" shell am force-stop "$PKG"
# CI emulator is disposable. Disable device network before restarting; do not alter a real device.
"${ADB[@]}" shell cmd connectivity airplane-mode enable
"${ADB[@]}" shell svc wifi disable
"${ADB[@]}" shell svc data disable
[[ "$("${ADB[@]}" shell settings get global airplane_mode_on | tr -d '\r')" == 1 ]]
phase offlineColdStartReadsStorage
"${ADB[@]}" exec-out run-as "$PKG" cat files/public-offline.png > public-offline.png
test -s public-offline.png
test "$gate" = 0
echo "PASS Android WebView subscription, acquisition, local book, force-stop, offline storage and public-domain chapter"

# Extra standalone system-picker gate. The old public/offline gate above
# must still pass unchanged; run the file gate while the emulator is offline.
files="$(mktemp -d)"
trap 'rc=$?; if [ "$rc" -ne 0 ]; then "${ADB[@]}" logcat -d -s OpenBookNative AndroidRuntime linker chromium || true; fi; rm -f "$out"; rm -rf "$files"; exit "$rc"' EXIT
python3 - "$files/fixture.zip" <<'PY'
import json, sys, zipfile
root="system-fixture/数据/"
with zipfile.ZipFile(sys.argv[1], "w", zipfile.ZIP_DEFLATED) as z:
    def put(path,obj):
        z.writestr(root+path,json.dumps(obj,ensure_ascii=False))
    put("项目.json",{"schema":2,"title":"Runtime document fixture","author":"Test","edition":"V1","source_language":"en","target_language":"zh","start":"C001","tags":["文学"]})
    put("原文/C001.json",[{"id":"C001-B0001","kind":"heading","level":1,"text":"Runtime document fixture"},{"id":"C001-B0002","kind":"paragraph","text":"System package original"}])
    put("译文/zh/V1/C001.json",{"C001-B0001":"Runtime document fixture","C001-B0002":"原始系统包译文"})
PY
"${ADB[@]}" shell mkdir -p /sdcard/Download
"${ADB[@]}" push "$files/fixture.zip" "/sdcard/Download/OpenBook-runtime-$nonce.zip"
"${ADB[@]}" shell am force-stop "$PKG"
phase systemImportEditAndExport
"${ADB[@]}" pull "/sdcard/Download/OpenBook-runtime-$nonce.json" "$files/saved.json"
"${ADB[@]}" pull "/sdcard/Download/OpenBook-runtime-$nonce.docx" "$files/saved.docx"
python3 - "$files/saved.json" "$files/saved.docx" <<'PY'
import json, sys, zipfile
with open(sys.argv[1],encoding="utf-8") as f:
    draft=json.load(f)
assert "Runtime document draft" in json.dumps(draft,ensure_ascii=False)
with zipfile.ZipFile(sys.argv[2]) as z:
    assert z.testzip() is None
    assert "Runtime document draft" in z.read("word/document.xml").decode("utf-8")
PY
"${ADB[@]}" shell am force-stop "$PKG"
phase systemImportColdStartKeepsDraft
echo "PASS Android real system document picker, ZIP import, reference, draft cold-start, JSON and DOCX export"

printf '离线TXT正文验证\n\n第二段\n' > "$files/fixture.txt"
"${ADB[@]}" push "$files/fixture.txt" "/sdcard/Download/OpenBook-plain-$nonce.txt"
"${ADB[@]}" shell am force-stop "$PKG"
phase systemTxtImport
echo "PASS Android actual local TXT picker, explicit import and offline private chapter"
