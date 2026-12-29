#!/usr/bin/env bash
# Commercial-backend shootout: Raga vs Maestro, same APK/flow, Google emulator.
# Neon gate (docs/NEON-REVIEW2.md): 20/20 persisted + no-save negative,
# Maestro >=19/20 + clean no-save = freeze Raga; Raga <19/20 = freeze.
set -u
PKG=id.rizeva.wacmedia
APK="${APK:-wac-media-helper-debug-v3.apk}"
OUT="${OUT:-shootout-out}"
mkdir -p "$OUT"
export PATH="$HOME/.maestro/bin:$PATH"
export MAESTRO_CLI_NO_ANALYTICS=1
{
  echo "date_utc=$(date -u +%FT%TZ)"
  echo "apk_sha256=$(sha256sum "$APK" | cut -d' ' -f1)"
  echo "maestro_version=$(maestro --version 2>/dev/null | head -1)"
  echo "raga_loc=$(wc -l < src/main.rs) maestro_flow_loc=$(cat maestro/save-flow.yaml maestro/no-save-flow.yaml | wc -l)"
  adb devices
  echo "emulator_api=$(adb shell getprop ro.build.version.sdk | tr -d '\r')"
  echo "emulator_abi=$(adb shell getprop ro.product.cpu.abi | tr -d '\r')"
} | tee "$OUT/meta.txt"

adb install -r "$APK" >"$OUT/adb-install.txt" 2>&1
echo "adb_install_exit=$?"

# --- Maestro: 20x persisted save flow, pm clear before each ---
m_pass=0; m_start=$(date +%s)
for i in $(seq 1 20); do
  adb shell pm clear "$PKG" >/dev/null 2>&1
  if timeout 180 maestro test maestro/save-flow.yaml >"$OUT/maestro-save-$i.log" 2>&1; then
    m_pass=$((m_pass+1)); echo "maestro_save_$i=PASS"
  else
    echo "maestro_save_$i=FAIL"
  fi
done
m_secs=$(( $(date +%s) - m_start ))

# --- Maestro: no-save negative (must pass = text NOT persisted) ---
adb shell pm clear "$PKG" >/dev/null 2>&1
if timeout 180 maestro test maestro/no-save-flow.yaml >"$OUT/maestro-no-save.log" 2>&1; then
  m_nosave=PASS; else m_nosave=FAIL; fi
echo "maestro_no_save=$m_nosave"

# --- Raga: 20x persisted, same inputs ---
r_start=$(date +%s)
./target/release/raga run "$APK" --serial emulator-5554 --repeat 20 \
  --type-text "https://example.invalid" \
  --tap-text "SIMPAN KONFIGURASI" \
  --assert-persisted-text "example.invalid" \
  --out "$OUT/raga-run" >"$OUT/raga.log" 2>&1
r_exit=$?
r_secs=$(( $(date +%s) - r_start ))
r_pass=$(grep -o '"passed"[[:space:]]*:[[:space:]]*[0-9]*' "$OUT/raga-run/result.json" 2>/dev/null | head -1 | grep -o '[0-9]*$')
[ -z "${r_pass:-}" ] && r_pass="unknown(exit=$r_exit)"

# --- Raga no-save control: type without tap, persisted assert must FAIL ---
./target/release/raga run "$APK" --serial emulator-5554 --repeat 1 \
  --type-text "https://example.invalid" \
  --assert-persisted-text "example.invalid" \
  --out "$OUT/raga-no-save" >"$OUT/raga-no-save.log" 2>&1
if [ $? -ne 0 ]; then r_nosave=PASS_control_failed_as_expected; else r_nosave=FAIL_false_pass; fi

{
  echo "maestro_save_pass=$m_pass/20 maestro_save_secs=$m_secs maestro_no_save=$m_nosave"
  echo "raga_persisted_pass=$r_pass/20 raga_secs=$r_secs raga_exit=$r_exit raga_no_save_control=$r_nosave"
} | tee "$OUT/summary.txt"
cat "$OUT/summary.txt" >> "${GITHUB_STEP_SUMMARY:-/dev/null}" 2>/dev/null || true

# Job verdict mirrors Neon freeze gate inputs, evidence uploaded either way.
if [ "$m_pass" -ge 19 ] && [ "$m_nosave" = PASS ]; then echo "NEON_GATE: Maestro parity established -> freeze Raga"; fi
if [ "$r_exit" -ne 0 ]; then echo "NEON_GATE: Raga below 20/20 (exit $r_exit) -> freeze candidate"; exit 1; fi
exit 0
