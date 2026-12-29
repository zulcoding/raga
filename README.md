# Raga

Android testing engine for developers and AI agents. Run an Android test
from a terminal, get structured evidence of what happened, reproduce
failures without manually operating an emulator.

Apache-2.0. Local-first. Current implementation is an ADB-based
prototype validated on Tinydroid (noncommercial backend) — backend
abstraction and second-backend validation are roadmap, not done.
Verdicts are fail-closed: a failed observation is a failed check,
never evidence of success.

## Spike status (Astra verdict 2026-12-29, review 38/100, slice 3.1)

- Slice 0: device discovery + probed capabilities — `raga devices`
- Slice 1: install + launch verified, repeated — `raga run` (20/20 Tinydroid)
- Slice 2: type/tap/assert by visible text via UI hierarchy
- Slice 3: structured `failure_kind` per failed step
- Slice 3.1: trustworthy verdicts — strict CLI, fresh hierarchy captures,
  exact foreground/crash identity, no interaction after failed validation,
  hard elapsed timeouts, per-iteration evidence, stateful seeded suite
  (`tests/seeded.sh`, 34 cases) with zero false passes, app data cleared
  per iteration for isolation

Every run writes evidence:

```
run/
├── result.json      # verdict, per-iteration steps, failure_kind
├── steps.jsonl
├── screenshot.png   # last iteration (PNG-validated)
├── hierarchy.xml
├── logcat.txt
└── iter-N/          # per-iteration screenshot/hierarchy/logcat
```

## Usage

```bash
raga devices [--json]
raga run app-debug.apk [--serial SERIAL] [--package com.example.app] \
     [--repeat 20] [--out runs/latest] [--timeout 60] \
     [--type-text "https://example.invalid"] \
     [--tap-text "SIMPAN KONFIGURASI"] [--assert-text "example.invalid"]
```

`RAGA_ADB` overrides the adb executable (used by tests with a fake adb).
Malformed arguments are errors (exit 2), never silently dropped tests.

Tier-1 (2026-12-30, Neon STOP + Maestro shootout): Maestro hierarchy is
empty on Tinydroid while Raga/uiautomator works; Raga continues limited,
no gate-95 loop. Tier-1 fixes: APK identity bind before destructive ops,
proper XML parser, authoritative focus, strict PID/PNG, save-dependent
persisted assertion (--assert-persisted-text, relaunch proof), seeded
37/37, Tinydroid persisted 20/20, wrong-package and no-save controls FAIL.
