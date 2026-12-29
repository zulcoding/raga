#!/bin/sh
# Seeded suite slice 3.1: >=20 negative cases, zero false passes,
# failure kinds verified by parsing result.json (python3), elapsed
# timeout bound asserted. Self-contained: dummy APK, fake adb.
set -u
cd "$(dirname "$0")/.."
RAGA="${RAGA_BIN:-./target/release/raga}"
export RAGA_ADB="$PWD/tests/fake-adb.sh"
export RAGA_AAPT="$PWD/tests/fake-aapt.sh"
chmod +x tests/fake-adb.sh
DUMMY="$(mktemp /tmp/raga-dummy-XXXX.apk)"
printf 'dummy' > "$DUMMY"
PASS=0; FAIL=0

# check name mode extra want_exit want_kind
check() {
  name="$1"; mode="$2"; extra="$3"; want_exit="$4"; want_kind="$5"
  state="$(mktemp -d /tmp/raga-seeded-state-XXXX)"
  out="runs/seeded31-$name"
  rm -rf "$out"
  start=$(date +%s)
  FAKE_ADB_MODE="$mode" FAKE_ADB_STATE_DIR="$state" $RAGA run "$DUMMY" \
    --repeat 1 --timeout 2 --out "$out" $extra \
    >/tmp/raga-seeded-out.txt 2>&1
  got=$?
  elapsed=$(( $(date +%s) - start ))
  ok=1
  [ "$got" = "$want_exit" ] || ok=0
  if [ -n "$want_kind" ]; then
    python3 - "$out/result.json" "$want_kind" <<'PY' || ok=0
import json, sys
r = json.load(open(sys.argv[1]))
assert r["verdict"] == "fail", r["verdict"]
kinds = [s.get("failure_kind") for s in r["steps"] if not s["ok"]]
assert sys.argv[2] in kinds or r.get("failure_kind") == sys.argv[2], (kinds, r.get("failure_kind"))
PY
  fi
  if [ "$name" = "timeout" ] && [ "$elapsed" -gt 6 ]; then ok=0; fi
  if [ "$ok" = 1 ]; then PASS=$((PASS+1)); echo "SEEDED $name: ok (exit $got ${elapsed}s)";
  else FAIL=$((FAIL+1)); echo "SEEDED $name: FAIL exit=$got want=$want_exit kind=$want_kind elapsed=${elapsed}s"; cat /tmp/raga-seeded-out.txt; fi
  rm -rf "$state"
}

# positive controls (state-changing: assert only true after tap/type)
check pass-tap-assert   pass "--tap-text SIMPAN --assert-text SAVED-OK" 0 ""
check pass-persisted    pass "--type-text https://example.invalid --tap-text SIMPAN --assert-persisted-text example.invalid" 0 ""
check no-save-persisted pass "--type-text https://example.invalid --assert-persisted-text example.invalid" 1 assertion
check wrong-package     pass "--package com.other.app" 1 package_identity
check pass-type         pass "--type-text https://example.invalid --assert-text example.invalid" 0 ""
check pass-unrelated    unrelated-crash "" 0 ""

# negatives
check crash             crash "" 1 crash
check assertion         pass "--assert-text TEXT-THAT-DOES-NOT-EXIST" 1 assertion
check assert-bounds     pass "--assert-text bounds" 1 assertion
check assert-before-tap pass "--assert-text SAVED-OK" 1 assertion
check tap-missing       pass "--tap-text NOPE-NOT-HERE" 1 tap
check tap-fail          tap-fail "--tap-text SIMPAN" 1 tap
check type-fail         type-fail "--type-text hello" 1 type
check timeout           timeout "" 1 timeout
check unavailable       unavailable "" 2 device_unavailable
check install-fail      install-fail "" 1 install
check launch-fail       launch-fail "" 1 launch
check no-activity       no-activity "" 1 launch
check pid-dead          pid-dead "" 1 process_dead
check dies-after-tap    dies-after-tap "--tap-text SIMPAN" 1 process_dead
check focus-fail        focus-fail "--tap-text SIMPAN" 1 focus
check focus-empty       focus-empty "" 1 focus
check focus-other       focus-other "--tap-text SIMPAN" 1 focus
check force-stop-fail   force-stop-fail "" 1 force_stop
check logcat-fail       logcat-fail "" 1 logcat
check logcat-clear-fail logcat-clear-fail "" 1 logcat
check hierarchy-dump    hierarchy-dump-fail "--tap-text SIMPAN" 1 hierarchy
check hierarchy-pull    hierarchy-pull-fail "--assert-text WAC" 1 hierarchy
check hierarchy-garbage hierarchy-garbage "--assert-text WAC" 1 hierarchy
check screenshot-fail   screenshot-fail "" 1 screenshot
check screenshot-invalid screenshot-invalid "" 1 screenshot
check clear-fail        clear-fail "" 1 clear_data

# CLI strictness (exit 2, no run)
for args in "--repeat 0" "--repeat abc" "--assert-text" "--timeout 0" "--bogus 1"; do
  if $RAGA run "$DUMMY" $args >/dev/null 2>&1; then
    FAIL=$((FAIL+1)); echo "SEEDED cli [$args]: FAIL (accepted)"
  else
    PASS=$((PASS+1)); echo "SEEDED cli [$args]: ok (rejected)"
  fi
done

echo "SEEDED SUITE 3.1: $PASS passed, $FAIL failed"
[ "$FAIL" = 0 ]
