# Question for Gemini Neon High: is Raga worth continuing?

Rizky (solo dev, Indonesia, Halotec work is top priority, many parallel
projects, AI-agent-heavy workflow) asks: given everything below, is this
worth continuing, pivot, or stop? Be direct. Score worth-it /100, give
continue/pivot/stop, what the next 2 weeks should look like if continue,
and kill criteria. Consider opportunity cost vs his other projects and
that Maestro/Appium exist.

## Origin
Checked Tinydroid (zhinea/tinydroid): Android 11 compat layer, one process,
no VM, ~5-25MB RAM, ARM64 JIT, adb for debuggable apps, PolyForm
Noncommercial license, one device/app, no Play Services/camera/push.
Astra verdict: do NOT clone it; build Raga, an Android testing engine for
developers/AI agents, Rust Apache-2.0, existing runtimes as backends
(device/emulator/Waydroid/redroid/Tinydroid-noncommercial), differentiation
reproducible execution + structured evidence + backend portability.
2-week spike, kill if Maestro+ADB same result, no repeatable workflow,
needs Tinydroid commercial rights, app-specific workarounds, adapter
maintenance > savings, or displaces Halotec.

## Built tonight (~1 hour wall, agent lanes)
Slice 0 devices+capability probe; slice 1 install/launch verified 20/20 on
Tinydroid laptop (10MB RSS) with his real wac-media-helper debug APK;
slice 2 type/tap/assert via UI hierarchy 5/5; slice 3 failure_kind taxonomy.
Astra review: 38/100 FAIL, reproduced 7 false passes (stale hierarchy,
fail-open checks, CLI silent omission). Slice 3.1 fix: strict CLI, fresh
hierarchy, exact foreground/crash identity, hard timeouts, per-iteration
evidence, stateful seeded suite 34/34, Tinydroid state-changing 20/20
(type synthetic URL, tap save, assert, pm clear isolation, toast proof).
Astra re-review: 26/100 FAIL, new false passes: --package trusted without
APK identity bind before pm clear (wrong-package clear PASS, data-loss
risk), XML selector tricks, null/conflicting focus taps, malformed PID,
CLI duplicate omission, timeout bypass 4s, evidence/PNG weakness, seeded
oracle weakness, assert checks typed text not save-dependent.
Slice 3.2 fix in progress: APK identity bind, proper XML parser (roxmltree),
authoritative focus, strict PID, CLI duplicates, bounded pipe drain,
strict PNG, logcat capability probe, save-dependent persisted assertion.

## Honest state
Single backend (Tinydroid, noncommercial), no CI/git repo, no Maestro
baseline comparison yet, no Compose app test, no second backend, no
test-spec format/junit, no external users, name unchecked. His own APK
workflow is real but small. Every Astra round finds new false-pass classes;
trustworthy verdicts are harder than launching APKs.
