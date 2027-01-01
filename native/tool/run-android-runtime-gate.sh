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
