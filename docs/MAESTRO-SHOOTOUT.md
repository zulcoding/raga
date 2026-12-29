# Maestro shootout (2026-12-30 04:29-04:35 WIB, laptop)
Maestro 2.14.0 installed official. Flow: launch wac, assert title, tap Base
URL field, input https://example.invalid, tap SIMPAN, assert, stop, relaunch,
assert persisted. No-save negative flow also written.
Tinydroid backend (localhost:15555): Maestro launchApp COMPLETED but
assertVisible FAILED both clearState and plain; `maestro hierarchy` returns
near-empty tree (one empty node) while uiautomator dump (Raga) returns full
hierarchy. Maestro accessibility driver does not work on Tinydroid.
Emulator backend: AVD tenun-acceptance exists but system image
android-30/default/x86_64 missing on disk (8.8G free), emulator FATAL broken
AVD system path. No download attempted (disk + 2h cap).
Real device: none connected.
Conclusion: Maestro parity NOT established on the only available backend;
Raga works on Tinydroid where Maestro cannot see UI. Commercial-backend
parity (emulator/device) remains unproven either way.
