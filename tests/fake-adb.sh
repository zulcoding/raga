#!/bin/sh
# Stateful fake adb. FAKE_ADB_MODE selects seeded behavior; state dir
# FAKE_ADB_STATE_DIR holds installed/tapped markers.
DIR="${FAKE_ADB_STATE_DIR:-/tmp/raga-fake-state}"
mkdir -p "$DIR"
MODE="${FAKE_ADB_MODE:-pass}"
case "$*" in
  "devices -l")
    echo "List of devices attached"
    if [ "$MODE" != "unavailable" ]; then
      printf 'fake-1\tdevice product:fake model:Fake_Phone device:fake\n'
    fi
    ;;
  *install*)
    if [ "$MODE" = "install-fail" ]; then echo "Failure [INSTALL_FAILED]"; exit 1; fi
    touch "$DIR/installed"
    echo "Success"
    ;;
  *"pm list packages"*)
    echo "package:com.android.settings"
    if [ -f "$DIR/installed" ] && [ "$MODE" != "package-unknown" ]; then
      echo "package:com.example.raga"
    fi
    ;;
  *getprop*)
    echo "33"; echo "arm64-v8a"; echo "Fake Phone"
    ;;
  *"command -v"*)
    printf '/system/bin/screencap\n/system/bin/uiautomator\n/system/bin/input\n/system/bin/monkey\n'
    ;;
  *"pm clear"*)
    if [ "$MODE" = "clear-fail" ]; then echo "Failed"; exit 1; fi
    rm -f "$DIR/tapped" "$DIR/typed" "$DIR/saved" "$DIR/typed-text"
    echo "Success"
    ;;
  *"am force-stop"*)
    if [ "$MODE" = "force-stop-fail" ]; then echo "error" >&2; exit 1; fi
    rm -f "$DIR/tapped" "$DIR/typed"
    ;;
  *monkey*)
    case "$MODE" in
      timeout) sleep 10 ;;
      launch-fail) echo "** Monkey aborted due to error."; exit 1 ;;
      no-activity) echo "No activities found to run, monkey aborted." ;;
    esac
    echo "Events injected: 1"
    ;;
  *pidof*)
    if [ "$MODE" = "pid-dead" ]; then exit 1; fi
    if [ "$MODE" = "dies-after-tap" ] && [ -f "$DIR/tapped" ]; then exit 1; fi
    echo "4242"
    ;;
  *dumpsys*)
    case "$MODE" in
      focus-fail) echo "error" >&2; exit 1 ;;
      focus-empty) ;;
      focus-other) echo "mCurrentFocus=Window{abc u0 com.example.raga.other/com.example.raga.other.Main}" ;;
      *) echo "mCurrentFocus=Window{abc u0 com.example.raga/com.example.raga.MainActivity}" ;;
    esac
    ;;
  *"uiautomator dump"*)
    if [ "$MODE" = "hierarchy-dump-fail" ]; then echo "ERROR: could not dump"; exit 1; fi
    # remember requested remote path for pull
    for last; do :; done
    echo "$last" > "$DIR/hierarchy-remote"
    echo "UI hierchary dumped to: $last"
    ;;
  *"input tap"*)
    if [ "$MODE" = "tap-fail" ]; then echo "error" >&2; exit 1; fi
    touch "$DIR/tapped"
    # SIMPAN button center y=539: only that tap saves
    case "$*" in *" 539"|*" 540") touch "$DIR/saved" ;; esac
    ;;
  *"input text"*)
    if [ "$MODE" = "type-fail" ]; then echo "error" >&2; exit 1; fi
    touch "$DIR/typed"
    # record actual typed text (last word, unescaped roughly)
    for last; do :; done
    printf '%s' "$last" > "$DIR/typed-text"
    ;;
  *"logcat -c"*)
    if [ "$MODE" = "logcat-clear-fail" ]; then exit 1; fi
    ;;
  *logcat*)
    case "$MODE" in
      logcat-fail) echo "error" >&2; exit 1 ;;
      crash) printf 'FATAL EXCEPTION: main\nProcess: com.example.raga, PID: 4242\n' ;;
      unrelated-crash) printf 'FATAL EXCEPTION: main\nProcess: com.other.app, PID: 9\nI com.example.raga started\n' ;;
      *) echo "I Raga: started" ;;
    esac
    ;;
  *screencap*)
    if [ "$MODE" = "screenshot-fail" ]; then echo "error" >&2; exit 1; fi
    ;;
  *pull*)
    for last; do :; done
    case "$*" in
      *raga-h-*)
        if [ "$MODE" = "hierarchy-pull-fail" ]; then echo "error" >&2; exit 1; fi
        if [ "$MODE" = "hierarchy-garbage" ]; then printf 'not xml at all' > "$last"; echo pulled; exit 0; fi
        # stateful: after tap, SAVED text appears; typed text appears in field
        SAVED=""
        if [ -f "$DIR/saved" ]; then SAVED='<node text="SAVED-OK" package="com.example.raga" bounds="[0,600][720,660]"/>'; fi
        FIELD='<node text="" class="android.widget.EditText" package="com.example.raga" bounds="[36,200][684,260]"/>'
        if [ -f "$DIR/typed" ] || [ -f "$DIR/saved" ]; then
          TXT="$(cat "$DIR/typed-text" 2>/dev/null)"
          FIELD="<node text=\"$TXT\" class=\"android.widget.EditText\" package=\"com.example.raga\" bounds=\"[36,200][684,260]\"/>"
        fi
        printf '<hierarchy><node text="WAC Media Helper (debug)" package="com.example.raga" bounds="[0,0][720,100]"/>%s<node text="SIMPAN KONFIGURASI" package="com.example.raga" bounds="[36,500][684,580]"/>%s</hierarchy>' "$FIELD" "$SAVED" > "$last"
        ;;
      *)
        if [ "$MODE" = "screenshot-invalid" ]; then printf 'definitely not png' > "$last";
        else python3 -c "import base64,sys;sys.stdout.buffer.write(base64.b64decode('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8Xw8AAwMCAO+ip1sAAAAASUVORK5CYII=')+b'\0'*60)" > "$last"; fi
        ;;
    esac
    echo "1 file pulled"
    ;;
  *)
    echo "fake-adb: unhandled: $*" >&2
    exit 1
    ;;
esac
exit 0
