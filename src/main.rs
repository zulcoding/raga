//! Raga slice 0-3.1: trustworthy verdicts. Fail-closed everywhere:
//! a failed observation is a failed check, never evidence of success.

use serde::Serialize;
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const VERSION: &str = env!("CARGO_PKG_VERSION");
static CAPTURE_SEQ: AtomicU64 = AtomicU64::new(0);

fn now_unix() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

// ---------- bounded subprocess ----------

#[derive(Debug, Clone)]
pub struct CmdOutput {
    pub ok: bool,
    pub stdout: String,
    pub stderr: String,
    pub ms: u128,
    pub timed_out: bool,
}

/// Run a command with a hard elapsed-time bound. On timeout the child is
/// killed and we return immediately without joining reader threads, so
/// descendants holding the pipes cannot stretch the bound.
pub fn run_cmd(program: &str, args: &[&str], timeout: Duration) -> CmdOutput {
    let start = Instant::now();
    let mut cmd = Command::new(program);
    cmd.args(args).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            return CmdOutput {
                ok: false,
                stdout: String::new(),
                stderr: format!("spawn {program} failed: {e}"),
                ms: start.elapsed().as_millis(),
                timed_out: false,
            }
        }
    };
    let mut out_pipe = child.stdout.take();
    let mut err_pipe = child.stderr.take();
    let (out_tx, out_rx) = std::sync::mpsc::channel::<String>();
    let (err_tx, err_rx) = std::sync::mpsc::channel::<String>();
    std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(p) = out_pipe.as_mut() {
            let _ = p.read_to_string(&mut s);
        }
        let _ = out_tx.send(s);
    });
    std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(p) = err_pipe.as_mut() {
            let _ = p.read_to_string(&mut s);
        }
        let _ = err_tx.send(s);
    });
    let deadline = start + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(st)) => {
                // Bounded drain: descendants holding pipes cannot stretch us
                // past the deadline.
                let remaining = deadline.saturating_duration_since(Instant::now());
                let stdout = out_rx.recv_timeout(remaining).unwrap_or_default();
                let remaining = deadline.saturating_duration_since(Instant::now());
                let stderr = err_rx.recv_timeout(remaining).unwrap_or_default();
                let timed_out = Instant::now() > deadline && (stdout.is_empty() && stderr.is_empty());
                return CmdOutput {
                    ok: st.success() && !timed_out,
                    stdout,
                    stderr,
                    ms: start.elapsed().as_millis(),
                    timed_out,
                };
            }
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    // Do not join reader threads: descendants may hold pipes.
                    return CmdOutput {
                        ok: false,
                        stdout: String::new(),
                        stderr: format!("[raga] timed out after {timeout:?}"),
                        ms: start.elapsed().as_millis(),
                        timed_out: true,
                    };
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(e) => {
                return CmdOutput {
                    ok: false,
                    stdout: String::new(),
                    stderr: format!("wait failed: {e}"),
                    ms: start.elapsed().as_millis(),
                    timed_out: false,
                };
            }
        }
    }
}

pub fn adb_path() -> String {
    std::env::var("RAGA_ADB").unwrap_or_else(|_| "adb".to_string())
}
fn adb(args: &[&str], timeout: Duration) -> CmdOutput {
    run_cmd(&adb_path(), args, timeout)
}
fn shell(serial: &str, cmd: &str, timeout: Duration) -> CmdOutput {
    adb(&["-s", serial, "shell", cmd], timeout)
}

// ---------- slice 0: devices ----------

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Device {
    pub serial: String,
    pub state: String,
    pub model: Option<String>,
    pub api_level: Option<u32>,
    pub abi: Option<String>,
    /// supported | unsupported | unknown, probed, never assumed
    pub capabilities: BTreeMap<String, String>,
}

pub fn parse_devices(text: &str) -> Vec<(String, String, Option<String>)> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with("List of devices") || line.starts_with('*') {
            continue;
        }
        let mut parts = line.split_whitespace();
        let (Some(serial), Some(state)) = (parts.next(), parts.next()) else {
            continue;
        };
        let mut model = None;
        for p in parts {
            if let Some(m) = p.strip_prefix("model:") {
                model = Some(m.replace('_', " "));
            }
        }
        out.push((serial.to_string(), state.to_string(), model));
    }
    out
}

const CAPS: [&str; 6] = ["install", "launch", "screenshot", "hierarchy", "logcat", "input"];

pub fn probe_device(serial: &str, state: &str, model_hint: Option<String>) -> Device {
    let online = state == "device";
    let mut caps: BTreeMap<String, String> = BTreeMap::new();
    let (mut model, mut api_level, mut abi) = (model_hint, None, None);
    if !online {
        for cap in CAPS {
            caps.insert(cap.to_string(), "unsupported".to_string());
        }
        return Device { serial: serial.into(), state: state.into(), model, api_level, abi, capabilities: caps };
    }
    let t = Duration::from_secs(10);
    let props = shell(
        serial,
        "getprop ro.build.version.sdk; getprop ro.product.cpu.abi; getprop ro.product.model",
        t,
    );
    if props.ok {
        let mut lines = props.stdout.lines();
        api_level = lines.next().and_then(|s| s.trim().parse::<u32>().ok());
        abi = lines.next().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        if let Some(m) = lines.next().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
            model = Some(m);
        }
    }
    // Probe tool presence; install/launch/logcat are adb-level, marked
    // supported only when the device answers shell at all.
    let tools = shell(
        serial,
        "command -v screencap; command -v uiautomator; command -v input; command -v monkey",
        t,
    );
    let has = |name: &str| tools.ok && tools.stdout.lines().any(|l| l.trim().ends_with(name));
    let state_of = |present: bool| {
        if !tools.ok {
            "unknown"
        } else if present {
            "supported"
        } else {
            "unsupported"
        }
        .to_string()
    };
    caps.insert("install".into(), if props.ok { "supported".into() } else { "unknown".into() });
    caps.insert("launch".into(), state_of(has("monkey")));
    caps.insert("screenshot".into(), state_of(has("screencap")));
    caps.insert("hierarchy".into(), state_of(has("uiautomator")));
    let logcat_probe = adb(&["-s", serial, "logcat", "-d", "-t", "1"], t);
    caps.insert(
        "logcat".into(),
        if logcat_probe.ok { "supported".into() } else { "unsupported".into() },
    );
    caps.insert("input".into(), state_of(has("input")));
    Device { serial: serial.into(), state: state.into(), model, api_level, abi, capabilities: caps }
}

pub fn list_devices() -> Result<Vec<Device>, String> {
    let out = adb(&["devices", "-l"], Duration::from_secs(15));
    if !out.ok {
        return Err(format!("adb devices failed: {}", out.stderr.trim()));
    }
    Ok(parse_devices(&out.stdout)
        .into_iter()
        .map(|(serial, state, model)| probe_device(&serial, &state, model))
        .collect())
}

// ---------- hierarchy parsing (node attributes only) ----------

#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    pub text: String,
    pub content_desc: String,
    pub package: String,
    pub class: String,
    pub bounds: Option<(i32, i32, i32, i32)>,
}

pub fn parse_hierarchy(xml: &str) -> Result<Vec<Node>, String> {
    let doc = roxmltree::Document::parse(xml).map_err(|e| format!("invalid hierarchy XML: {e}"))?;
    let root = doc.root_element();
    if root.tag_name().name() != "hierarchy" {
        return Err("root element is not <hierarchy>".to_string());
    }
    let mut nodes = Vec::new();
    for el in root.descendants().filter(|n| n.has_tag_name("node")) {
        let bounds = el.attribute("bounds").and_then(|b| {
            let nums: Vec<i32> = b
                .split(|c: char| !c.is_ascii_digit() && c != '-')
                .filter(|x| !x.is_empty())
                .filter_map(|x| x.parse().ok())
                .collect();
            if nums.len() == 4 && nums[2] > nums[0] && nums[3] > nums[1] {
                Some((nums[0], nums[1], nums[2], nums[3]))
            } else {
                None
            }
        });
        nodes.push(Node {
            text: el.attribute("text").unwrap_or_default().to_string(),
            content_desc: el.attribute("content-desc").unwrap_or_default().to_string(),
            package: el.attribute("package").unwrap_or_default().to_string(),
            class: el.attribute("class").unwrap_or_default().to_string(),
            bounds,
        });
    }
    if nodes.is_empty() {
        return Err("hierarchy has no nodes".to_string());
    }
    Ok(nodes)
}

/// Visible-text match: node text/content-desc only, optionally restricted
/// to the target package. Attribute names never match.
pub fn find_text<'a>(nodes: &'a [Node], needle: &str, package: Option<&str>) -> Option<&'a Node> {
    if needle.is_empty() {
        return None;
    }
    nodes.iter().find(|n| {
        (n.text.contains(needle) || n.content_desc.contains(needle))
            && package.map(|p| n.package == p).unwrap_or(true)
    })
}

pub fn node_center(n: &Node) -> Option<(i32, i32)> {
    n.bounds.map(|(x1, y1, x2, y2)| ((x1 + x2) / 2, (y1 + y2) / 2))
}

/// Authoritative foreground: every focus line must name the same package;
/// null or conflicting focus is unknown, never a pass.
pub fn foreground_package(focus_text: &str) -> Option<String> {
    let mut found: Option<String> = None;
    let mut saw_line = false;
    for line in focus_text.lines() {
        if !(line.contains("mCurrentFocus") || line.contains("mFocusedApp")) {
            continue;
        }
        saw_line = true;
        if line.contains("=null") || line.trim_end().ends_with("null") {
            return None;
        }
        let mut line_pkg: Option<String> = None;
        for tok in line.split_whitespace() {
            if let Some((pkg, _)) = tok.split_once('/') {
                let pkg = pkg.trim_matches(|c| c == '{' || c == '}');
                if pkg.contains('.') && !pkg.contains('=') {
                    line_pkg = Some(pkg.to_string());
                }
            }
        }
        match (&found, &line_pkg) {
            (_, None) => return None,
            (None, Some(p)) => found = Some(p.clone()),
            (Some(a), Some(b)) if a != b => return None,
            _ => {}
        }
    }
    if saw_line { found } else { None }
}

/// Crash only when a FATAL EXCEPTION block names this exact package.
pub fn crash_for_package(logcat: &str, package: &str) -> bool {
    let lines: Vec<&str> = logcat.lines().collect();
    for (idx, line) in lines.iter().enumerate() {
        if line.contains("FATAL EXCEPTION") {
            for next in lines.iter().skip(idx + 1).take(8) {
                if let Some(pos) = next.find("Process: ") {
                    let rest = &next[pos + 9..];
                    let proc = rest.split([',', ' ']).next().unwrap_or("");
                    if proc == package {
                        return true;
                    }
                }
                // AndroidRuntime stack header naming the package process
                if next.contains("AndroidRuntime") && next.contains(package) && next.contains("FATAL") {
                    return true;
                }
            }
        }
        // Tinydroid/ART style: "Process com.x has crashed" / died due to signal
        if line.contains(package)
            && (line.contains("has crashed") || line.contains("FATAL SIGNAL"))
        {
            return true;
        }
    }
    false
}

pub fn is_png(bytes: &[u8]) -> bool {
    bytes.len() > 100
        && bytes[..8] == [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]
        && bytes[12..16] == *b"IHDR"
        && bytes.windows(4).any(|w| w == b"IEND")
}

// ---------- run engine ----------

#[derive(Debug, Clone, Serialize)]
pub struct Step {
    pub iteration: u32,
    pub name: String,
    pub ok: bool,
    pub detail: String,
    pub ms: u128,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure_kind: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RunResult {
    pub tool: String,
    pub version: String,
    pub started_unix: u64,
    pub finished_unix: u64,
    pub apk: String,
    pub package: Option<String>,
    pub serial: String,
    pub repeat: u32,
    pub passed: u32,
    pub failed: u32,
    pub verdict: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure_kind: Option<String>,
    pub steps: Vec<Step>,
}

pub fn failure_kind(name: &str, out: &CmdOutput) -> String {
    if out.timed_out {
        return "timeout".to_string();
    }
    match name {
        "install" => "install",
        "launch" => "launch",
        "process_alive" | "process_alive_after" => "process_dead",
        "focus" => "focus",
        "no_crash" => "crash",
        "screenshot" => "screenshot",
        "tap" => "tap",
        "type_text" => "type",
        "assert_text" | "assert_persisted" => "assertion",
        "hierarchy" => "hierarchy",
        "force_stop" => "force_stop",
        "clear_data" => "clear_data",
        _ => "unknown",
    }
    .to_string()
}

fn step(steps: &mut Vec<Step>, iteration: u32, name: &str, out: &CmdOutput, ok: bool, detail: String) {
    steps.push(Step {
        iteration,
        name: name.to_string(),
        ok,
        detail,
        ms: out.ms,
        failure_kind: if ok { None } else { Some(failure_kind(name, out)) },
    });
}

fn step_kind(steps: &mut Vec<Step>, iteration: u32, name: &str, ok: bool, kind: &str, detail: String) {
    steps.push(Step {
        iteration,
        name: name.to_string(),
        ok,
        detail,
        ms: 0,
        failure_kind: if ok { None } else { Some(kind.to_string()) },
    });
}

pub struct RunConfig {
    pub apk: PathBuf,
    pub serial: Option<String>,
    pub package: Option<String>,
    pub repeat: u32,
    pub out_dir: PathBuf,
    pub timeout: Duration,
    pub tap_text: Option<String>,
    pub assert_text: Option<String>,
    /// Optional text typed after tapping tap_text target's field is not
    /// supported; type_text taps the first EditText-like node instead.
    pub type_text: Option<String>,
    pub assert_persisted_text: Option<String>,
}

fn package_from_apk(apk: &Path, timeout: Duration) -> Option<String> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(a) = std::env::var("RAGA_AAPT") {
        candidates.push(PathBuf::from(a));
    }
    candidates.push(PathBuf::from("aapt2"));
    candidates.push(PathBuf::from("aapt"));
    for root in [
        std::env::var("ANDROID_HOME").ok(),
        std::env::var("ANDROID_SDK_ROOT").ok(),
        std::env::var("HOME").ok().map(|h| format!("{h}/Android/Sdk")),
    ]
    .into_iter()
    .flatten()
    {
        if let Ok(entries) = std::fs::read_dir(Path::new(&root).join("build-tools")) {
            let mut dirs: Vec<PathBuf> = entries.flatten().map(|e| e.path().join("aapt2")).collect();
            dirs.sort();
            candidates.extend(dirs.into_iter().rev());
        }
    }
    for tool in candidates {
        let out = run_cmd(&tool.to_string_lossy(), &["dump", "badging", &apk.to_string_lossy()], timeout);
        if !out.ok {
            continue;
        }
        for line in out.stdout.lines() {
            if let Some(rest) = line.strip_prefix("package: name='") {
                if let Some(end) = rest.find('\'') {
                    return Some(rest[..end].to_string());
                }
            }
        }
    }
    None
}

fn list_packages(serial: &str, timeout: Duration) -> Vec<String> {
    let out = shell(serial, "pm list packages", timeout);
    if !out.ok {
        return Vec::new();
    }
    out.stdout
        .lines()
        .filter_map(|l| l.trim().strip_prefix("package:").map(|s| s.trim().to_string()))
        .collect()
}

/// Fresh hierarchy capture: unique remote+local paths, dump and pull must
/// both succeed, document must parse. Returns nodes or an error step kind.
fn capture_hierarchy(
    serial: &str,
    iter_dir: &Path,
    timeout: Duration,
) -> Result<(Vec<Node>, CmdOutput), (CmdOutput, String)> {
    let seq = CAPTURE_SEQ.fetch_add(1, Ordering::SeqCst);
    let remote = format!("/sdcard/raga-h-{}-{seq}.xml", std::process::id());
    let dump = shell(serial, &format!("uiautomator dump {remote}"), timeout);
    if !dump.ok || dump.stdout.contains("ERROR") {
        return Err((dump, "uiautomator dump failed".to_string()));
    }
    let local = iter_dir.join(format!("hierarchy-{seq}.xml"));
    let _ = std::fs::remove_file(&local);
    let pull = adb(&["-s", serial, "pull", &remote, &local.to_string_lossy()], timeout);
    if !pull.ok {
        return Err((pull, "hierarchy pull failed".to_string()));
    }
    let xml = std::fs::read_to_string(&local).map_err(|e| (pull.clone(), format!("hierarchy unreadable: {e}")))?;
    // Keep a stable copy for evidence browsing.
    let _ = std::fs::write(iter_dir.join("hierarchy.xml"), &xml);
    parse_hierarchy(&xml).map(|n| (n, pull.clone())).map_err(|e| (pull, e))
}

fn finish(
    cfg: &RunConfig,
    started: u64,
    serial: &str,
    package: Option<String>,
    passed: u32,
    failed: u32,
    kind: Option<String>,
    steps: Vec<Step>,
) -> RunResult {
    RunResult {
        tool: "raga".to_string(),
        version: VERSION.to_string(),
        started_unix: started,
        finished_unix: now_unix(),
        apk: cfg.apk.display().to_string(),
        package,
        serial: serial.to_string(),
        repeat: cfg.repeat,
        passed,
        failed,
        verdict: if failed == 0 && passed == cfg.repeat && cfg.repeat > 0 { "pass" } else { "fail" }.to_string(),
        failure_kind: kind,
        steps,
    }
}

fn write_evidence(cfg: &RunConfig, result: &RunResult) -> Result<(), String> {
    std::fs::create_dir_all(&cfg.out_dir).map_err(|e| e.to_string())?;
    let json = serde_json::to_string_pretty(result).map_err(|e| e.to_string())?;
    std::fs::write(cfg.out_dir.join("result.json"), json).map_err(|e| e.to_string())?;
    let mut jsonl = String::new();
    for s in &result.steps {
        jsonl.push_str(&serde_json::to_string(s).map_err(|e| e.to_string())?);
        jsonl.push('\n');
    }
    std::fs::write(cfg.out_dir.join("steps.jsonl"), jsonl).map_err(|e| e.to_string())?;
    Ok(())
}

/// Infrastructure failure still produces structured evidence.
fn infra_fail(cfg: &RunConfig, started: u64, serial: &str, kind: &str, detail: &str) -> RunResult {
    let mut steps = Vec::new();
    step_kind(&mut steps, 0, "infrastructure", false, kind, detail.to_string());
    let result = finish(cfg, started, serial, cfg.package.clone(), 0, cfg.repeat, Some(kind.to_string()), steps);
    let _ = write_evidence(cfg, &result);
    result
}

pub fn run_apk(cfg: &RunConfig) -> RunResult {
    let started = now_unix();
    if cfg.repeat == 0 {
        return infra_fail(cfg, started, "", "invalid_argument", "repeat must be >= 1");
    }
    if !cfg.apk.exists() {
        return infra_fail(cfg, started, "", "apk_missing", &format!("APK not found: {}", cfg.apk.display()));
    }
    let devices = match list_devices() {
        Ok(d) => d,
        Err(e) => return infra_fail(cfg, started, "", "device_unavailable", &e),
    };
    let online: Vec<&Device> = devices.iter().filter(|d| d.state == "device").collect();
    let serial = match &cfg.serial {
        Some(s) => {
            if online.iter().any(|d| &d.serial == s) {
                s.clone()
            } else {
                return infra_fail(cfg, started, s, "device_unavailable", "requested serial not online");
            }
        }
        None => match online.len() {
            1 => online[0].serial.clone(),
            0 => return infra_fail(cfg, started, "", "device_unavailable", "no online Android device"),
            n => return infra_fail(cfg, started, "", "device_ambiguous", &format!("{n} online devices; pass --serial")),
        },
    };
    let t = cfg.timeout;
    let mut steps: Vec<Step> = Vec::new();
    let before = list_packages(&serial, t);
    let _ = std::fs::create_dir_all(&cfg.out_dir);

    let install = adb(&["-s", &serial, "install", "-r", &cfg.apk.to_string_lossy()], t);
    let install_ok = install.ok && install.stdout.contains("Success");
    step(&mut steps, 0, "install", &install, install_ok, last_line(&install.stdout));
    if !install_ok {
        let r = finish(cfg, started, &serial, cfg.package.clone(), 0, cfg.repeat, Some(failure_kind("install", &install)), steps);
        let _ = write_evidence(cfg, &r);
        return r;
    }

    // Tier-1 identity bind: APK package from aapt2 is authoritative.
    // A --package that disagrees is refused before any destructive op.
    let apk_package = package_from_apk(&cfg.apk, t);
    if let (Some(want), Some(actual)) = (&cfg.package, &apk_package) {
        if want != actual {
            step_kind(&mut steps, 0, "package_identity", false, "package_identity",
                format!("--package {want} does not match APK package {actual}; refusing"));
            let r = finish(cfg, started, &serial, cfg.package.clone(), 0, cfg.repeat,
                Some("package_identity".to_string()), steps);
            let _ = write_evidence(cfg, &r);
            return r;
        }
    }
    let package = apk_package.or_else(|| cfg.package.clone()).or_else(|| {
        let after = list_packages(&serial, t);
        let new: Vec<String> = after.into_iter().filter(|p| !before.contains(p)).collect();
        if new.len() == 1 { new.into_iter().next() } else { None }
    });
    let Some(package) = package else {
        let mut r = infra_fail(cfg, started, &serial, "package_detection", "could not detect package; pass --package");
        r.steps.splice(0..0, steps);
        let _ = write_evidence(cfg, &r);
        return r;
    };

    let mut passed = 0u32;
    for i in 1..=cfg.repeat {
        let iter_dir = cfg.out_dir.join(format!("iter-{i}"));
        let _ = std::fs::create_dir_all(&iter_dir);
        let mut iter_ok = true;

        let stop = shell(&serial, &format!("am force-stop {package}"), t);
        step(&mut steps, i, "force_stop", &stop, stop.ok, last_line(&stop.stdout));
        iter_ok &= stop.ok;
        let clear_data = shell(&serial, &format!("pm clear {package}"), t);
        let clear_ok = clear_data.ok && clear_data.stdout.contains("Success");
        step(&mut steps, i, "clear_data", &clear_data, clear_ok, last_line(&clear_data.stdout));
        iter_ok &= clear_ok;
        let clear = adb(&["-s", &serial, "logcat", "-c"], t);
        if !clear.ok {
            step_kind(&mut steps, i, "logcat_clear", false, "logcat", "logcat -c failed".into());
            iter_ok = false;
        }

        let launch = shell(&serial, &format!("monkey -p {package} -c android.intent.category.LAUNCHER 1"), t);
        let launch_ok = launch.ok && !launch.stdout.contains("No activities found") && !launch.stdout.contains("** Monkey aborted");
        step(&mut steps, i, "launch", &launch, launch_ok, first_line(&launch.stdout));
        iter_ok &= launch_ok;
        std::thread::sleep(Duration::from_millis(1500));

        let pid = shell(&serial, &format!("pidof {package}"), t);
        let pid_ok = pid.ok && parse_pid(&pid.stdout);
        step(&mut steps, i, "process_alive", &pid, pid_ok, format!("pid={}", pid.stdout.trim()));
        iter_ok &= pid_ok;

        // Real Android: focus lines live in `dumpsys window`, not the
        // `windows` subcommand (Tinydroid returns them for both).
        let mut focus = shell(&serial, "dumpsys window windows | grep -E 'mCurrentFocus|mFocusedApp' | head -2", t);
        let mut fg = if focus.ok { foreground_package(&focus.stdout) } else { None };
        if fg.is_none() {
            focus = shell(&serial, "dumpsys window | grep -E 'mCurrentFocus|mFocusedApp' | head -2", t);
            fg = if focus.ok { foreground_package(&focus.stdout) } else { None };
        }
        let focus_ok = fg.as_deref() == Some(package.as_str());
        step(
            &mut steps,
            i,
            "focus",
            &focus,
            focus_ok,
            match &fg {
                Some(p) => format!("foreground={p}"),
                None => "foreground unknown (probe failed or empty)".to_string(),
            },
        );
        iter_ok &= focus_ok;

        // Interactions only after launch/process/foreground validation.
        if cfg.tap_text.is_some() || cfg.type_text.is_some() || cfg.assert_text.is_some() || cfg.assert_persisted_text.is_some() {
            if !iter_ok {
                step_kind(&mut steps, i, "interaction", false, "skipped", "skipped: prior validation failed".into());
            } else {
                if let Some(type_text) = &cfg.type_text {
                    match capture_hierarchy(&serial, &iter_dir, t) {
                        Ok((nodes, _)) => {
                            // first editable-looking node: empty text with bounds in app package
                            let field = nodes.iter().find(|n| {
                                n.package == package && n.bounds.is_some() && n.class.contains("EditText")
                            });
                            match field.and_then(node_center) {
                                Some((x, y)) => {
                                    let tap = shell(&serial, &format!("input tap {x} {y}"), t);
                                    step(&mut steps, i, "tap", &tap, tap.ok, format!("tap field at {x},{y}"));
                                    iter_ok &= tap.ok;
                                    if tap.ok {
                                        std::thread::sleep(Duration::from_millis(500));
                                        let typed = shell(&serial, &format!("input text {}", shell_escape(type_text)), t);
                                        step(&mut steps, i, "type_text", &typed, typed.ok, format!("typed {} chars", type_text.len()));
                                        iter_ok &= typed.ok;
                                        std::thread::sleep(Duration::from_millis(500));
                                    }
                                }
                                None => {
                                    step_kind(&mut steps, i, "tap", false, "tap", "no editable field found".into());
                                    iter_ok = false;
                                }
                            }
                        }
                        Err((out, why)) => {
                            step(&mut steps, i, "hierarchy", &out, false, why);
                            iter_ok = false;
                        }
                    }
                }
                if iter_ok {
                    if let Some(tap_text) = &cfg.tap_text {
                        match capture_hierarchy(&serial, &iter_dir, t) {
                            Ok((nodes, pull)) => match find_text(&nodes, tap_text, Some(&package)).and_then(node_center) {
                                Some((x, y)) => {
                                    let tap = shell(&serial, &format!("input tap {x} {y}"), t);
                                    step(&mut steps, i, "tap", &tap, tap.ok, format!("tap '{tap_text}' at {x},{y}"));
                                    iter_ok &= tap.ok;
                                    std::thread::sleep(Duration::from_millis(800));
                                }
                                None => {
                                    step(&mut steps, i, "tap", &pull, false, format!("visible text not found: {tap_text}"));
                                    iter_ok = false;
                                }
                            },
                            Err((out, why)) => {
                                step(&mut steps, i, "hierarchy", &out, false, why);
                                iter_ok = false;
                            }
                        }
                    }
                }
                if iter_ok {
                    if let Some(assert_text) = &cfg.assert_text {
                        match capture_hierarchy(&serial, &iter_dir, t) {
                            Ok((nodes, pull)) => {
                                let found = find_text(&nodes, assert_text, Some(&package)).is_some();
                                step(
                                    &mut steps,
                                    i,
                                    "assert_text",
                                    &pull,
                                    found,
                                    if found { format!("found: {assert_text}") } else { format!("missing visible text: {assert_text}") },
                                );
                                iter_ok &= found;
                            }
                            Err((out, why)) => {
                                step(&mut steps, i, "hierarchy", &out, false, why);
                                iter_ok = false;
                            }
                        }
                    }
                }
            }
        }

        if iter_ok {
            if let Some(persisted) = &cfg.assert_persisted_text {
                let stop2 = shell(&serial, &format!("am force-stop {package}"), t);
                let relaunch = shell(&serial, &format!("monkey -p {package} -c android.intent.category.LAUNCHER 1"), t);
                std::thread::sleep(Duration::from_millis(1500));
                match capture_hierarchy(&serial, &iter_dir, t) {
                    Ok((nodes, pull)) => {
                        let found = stop2.ok && relaunch.ok
                            && find_text(&nodes, persisted, Some(&package)).is_some();
                        step(&mut steps, i, "assert_persisted", &pull, found,
                            if found { format!("persisted after relaunch: {persisted}") }
                            else { format!("not persisted after relaunch: {persisted}") });
                        iter_ok &= found;
                    }
                    Err((out, why)) => {
                        step(&mut steps, i, "hierarchy", &out, false, why);
                        iter_ok = false;
                    }
                }
            }
        }

        // Re-verify process after interactions.
        let pid2 = shell(&serial, &format!("pidof {package}"), t);
        let pid2_ok = pid2.ok && parse_pid(&pid2.stdout);
        step(&mut steps, i, "process_alive_after", &pid2, pid2_ok, format!("pid={}", pid2.stdout.trim()));
        iter_ok &= pid2_ok;

        let logcat = adb(&["-s", &serial, "logcat", "-d", "-t", "500"], t);
        let _ = std::fs::write(iter_dir.join("logcat.txt"), &logcat.stdout);
        if !logcat.ok {
            step_kind(&mut steps, i, "no_crash", false, "logcat", "logcat retrieval failed".into());
            iter_ok = false;
        } else {
            let crash = crash_for_package(&logcat.stdout, &package);
            step(
                &mut steps,
                i,
                "no_crash",
                &logcat,
                !crash,
                if crash { "FATAL EXCEPTION for package".into() } else { "no fatal exception for package".into() },
            );
            iter_ok &= !crash;
        }

        // Screenshot with PNG validation, per-iteration artifact.
        let seq = CAPTURE_SEQ.fetch_add(1, Ordering::SeqCst);
        let remote = format!("/sdcard/raga-s-{}-{seq}.png", std::process::id());
        let cap = shell(&serial, &format!("screencap -p {remote}"), t);
        let shot_path = iter_dir.join("screenshot.png");
        let _ = std::fs::remove_file(&shot_path);
        let pull = if cap.ok {
            adb(&["-s", &serial, "pull", &remote, &shot_path.to_string_lossy()], t)
        } else {
            cap.clone()
        };
        let png_ok = std::fs::read(&shot_path).map(|b| is_png(&b)).unwrap_or(false);
        let shot_ok = cap.ok && pull.ok && png_ok;
        step(
            &mut steps,
            i,
            "screenshot",
            &pull,
            shot_ok,
            if png_ok { shot_path.display().to_string() } else { "screenshot missing or not a valid PNG".into() },
        );
        iter_ok &= shot_ok;
        if shot_ok {
            let _ = std::fs::copy(&shot_path, cfg.out_dir.join("screenshot.png"));
        }
        let _ = std::fs::copy(iter_dir.join("hierarchy.xml"), cfg.out_dir.join("hierarchy.xml"));
        let _ = std::fs::copy(iter_dir.join("logcat.txt"), cfg.out_dir.join("logcat.txt"));

        if iter_ok {
            passed += 1;
        }
    }

    let failed = cfg.repeat - passed;
    let kind = steps.iter().rev().find(|s| !s.ok).and_then(|s| s.failure_kind.clone());
    let result = finish(cfg, started, &serial, Some(package), passed, failed, if failed > 0 { kind } else { None }, steps);
    let _ = write_evidence(cfg, &result);
    result
}

pub fn parse_pid(text: &str) -> bool {
    let t = text.trim();
    !t.is_empty()
        && t.split_whitespace().all(|p| p.parse::<u32>().map(|v| v > 0).unwrap_or(false))
}

fn shell_escape(s: &str) -> String {
    // input text: escape spaces and shell metachars conservatively
    s.chars()
        .map(|c| match c {
            ' ' => "%s".to_string(),
            c if c.is_ascii_alphanumeric() || "._-/:@".contains(c) => c.to_string(),
            c => format!("\\{c}"),
        })
        .collect()
}

fn first_line(s: &str) -> String {
    s.trim().lines().next().unwrap_or("").trim().to_string()
}
fn last_line(s: &str) -> String {
    s.trim().lines().last().unwrap_or("").trim().to_string()
}

// ---------- CLI (strict: malformed input is an error, never a pass) ----------

fn usage() -> &'static str {
    "raga — Android testing engine for developers and AI agents\n\n\
     USAGE:\n  raga devices [--json]\n  \
     raga run <apk> [--serial S] [--package P] [--repeat N] [--out DIR]\n                 [--timeout SEC] [--type-text T] [--tap-text T] [--assert-text T]\n  \
     raga --version\n\nENV:\n  RAGA_ADB   adb executable override"
}

pub fn parse_run_args(args: &[String]) -> Result<RunConfig, String> {
    let mut cfg = RunConfig {
        apk: PathBuf::new(),
        serial: None,
        package: None,
        repeat: 1,
        out_dir: PathBuf::from("runs/latest"),
        timeout: Duration::from_secs(60),
        tap_text: None,
        assert_text: None,
        type_text: None,
        assert_persisted_text: None,
    };
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        let mut value = |name: &str| -> Result<String, String> {
            i += 1;
            match args.get(i) {
                Some(v) if !v.is_empty() && !v.starts_with("--") => Ok(v.clone()),
                _ => Err(format!("{name} requires a nonempty value")),
            }
        };
        match a.as_str() {
            "--serial" => cfg.serial = Some(value("--serial")?),
            "--package" => cfg.package = Some(value("--package")?),
            "--out" => cfg.out_dir = PathBuf::from(value("--out")?),
            "--tap-text" => cfg.tap_text = Some(value("--tap-text")?),
            "--assert-text" => cfg.assert_text = Some(value("--assert-text")?),
            "--type-text" => cfg.type_text = Some(value("--type-text")?),
            "--assert-persisted-text" => cfg.assert_persisted_text = Some(value("--assert-persisted-text")?),
            "--repeat" => {
                let v = value("--repeat")?;
                cfg.repeat = v.parse::<u32>().map_err(|_| format!("--repeat must be a positive integer, got '{v}'"))?;
                if cfg.repeat == 0 {
                    return Err("--repeat must be >= 1".to_string());
                }
            }
            "--timeout" => {
                let v = value("--timeout")?;
                let secs: u64 = v.parse().map_err(|_| format!("--timeout must be a positive integer, got '{v}'"))?;
                if secs == 0 {
                    return Err("--timeout must be >= 1".to_string());
                }
                cfg.timeout = Duration::from_secs(secs);
            }
            other if !other.starts_with('-') => {
                if !cfg.apk.as_os_str().is_empty() {
                    return Err(format!("unexpected extra argument '{other}'"));
                }
                cfg.apk = PathBuf::from(other);
            }
            other => return Err(format!("unknown argument '{other}'")),
        }
        i += 1;
    }
    if cfg.apk.as_os_str().is_empty() {
        return Err("run requires an APK path".to_string());
    }
    Ok(cfg)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(real_main(&args));
}

fn real_main(args: &[String]) -> i32 {
    match args.first().map(|s| s.as_str()) {
        Some("devices") => {
            if args.len() > 2 || (args.len() == 2 && args[1] != "--json") {
                eprintln!("raga: devices accepts only --json\n\n{}", usage());
                return 2;
            }
            let json = args.iter().any(|a| a == "--json");
            match list_devices() {
                Ok(devices) => {
                    if json {
                        println!("{}", serde_json::to_string_pretty(&devices).unwrap_or_default());
                    } else if devices.is_empty() {
                        println!("no devices");
                    } else {
                        for d in &devices {
                            println!(
                                "{}\t{}\t{}\tapi={}\tabi={}",
                                d.serial,
                                d.state,
                                d.model.as_deref().unwrap_or("-"),
                                d.api_level.map(|a| a.to_string()).unwrap_or_else(|| "-".into()),
                                d.abi.as_deref().unwrap_or("-")
                            );
                        }
                    }
                    0
                }
                Err(e) => {
                    eprintln!("raga: {e}");
                    2
                }
            }
        }
        Some("run") => match parse_run_args(&args[1..]) {
            Ok(cfg) => {
                let r = run_apk(&cfg);
                println!(
                    "{}: {}/{} passed, package={}, serial={}, evidence={}{}",
                    r.verdict.to_uppercase(),
                    r.passed,
                    r.repeat,
                    r.package.as_deref().unwrap_or("-"),
                    if r.serial.is_empty() { "-" } else { &r.serial },
                    cfg.out_dir.display(),
                    r.failure_kind.as_ref().map(|k| format!(", failure_kind={k}")).unwrap_or_default()
                );
                if r.verdict == "pass" {
                    0
                } else if r.failure_kind.as_deref() == Some("device_unavailable")
                    || r.failure_kind.as_deref() == Some("apk_missing")
                {
                    2
                } else {
                    1
                }
            }
            Err(e) => {
                eprintln!("raga: {e}\n\n{}", usage());
                2
            }
        },
        Some("--version") | Some("version") => {
            println!("raga {VERSION}");
            0
        }
        Some("--help") | Some("-h") | Some("help") | None => {
            println!("{}", usage());
            0
        }
        Some(other) => {
            eprintln!("raga: unknown command '{other}'\n\n{}", usage());
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_devices_basic() {
        let text = "List of devices attached\nemulator-5554\tdevice model:Pixel_8\nx:5555\toffline\n";
        let d = parse_devices(text);
        assert_eq!(d.len(), 2);
        assert_eq!(d[0].2.as_deref(), Some("Pixel 8"));
    }

    #[test]
    fn offline_capabilities_unsupported() {
        let d = probe_device("x:5555", "offline", None);
        assert!(d.capabilities.values().all(|v| v == "unsupported"));
    }

    #[test]
    fn hierarchy_text_only_matching() {
        let xml = r#"<hierarchy><node text="Hello" package="com.a" bounds="[0,0][100,50]"/><node text="SIMPAN" package="com.a" bounds="[36,500][684,580]"/></hierarchy>"#;
        let nodes = parse_hierarchy(xml).unwrap();
        assert!(find_text(&nodes, "bounds", None).is_none(), "attribute names must not match");
        assert!(find_text(&nodes, "SIMPAN", Some("com.a")).is_some());
        assert!(find_text(&nodes, "SIMPAN", Some("com.other")).is_none());
        assert_eq!(node_center(find_text(&nodes, "SIMPAN", None).unwrap()), Some((360, 540)));
        assert!(parse_hierarchy("garbage").is_err());
        assert!(find_text(&nodes, "", None).is_none());
    }

    #[test]
    fn foreground_exact_package() {
        let f = "mCurrentFocus=Window{abc u0 com.example.raga.other/com.example.raga.other.Main}";
        assert_eq!(foreground_package(f).as_deref(), Some("com.example.raga.other"));
        assert_ne!(foreground_package(f).as_deref(), Some("com.example.raga"));
        assert_eq!(foreground_package(""), None);
    }

    #[test]
    fn crash_exact_package_only() {
        let log = "FATAL EXCEPTION: main\nProcess: com.other.app, PID: 1\nI com.example.raga started\n";
        assert!(!crash_for_package(log, "com.example.raga"));
        let log2 = "FATAL EXCEPTION: main\nProcess: com.example.raga, PID: 2\n";
        assert!(crash_for_package(log2, "com.example.raga"));
    }

    #[test]
    fn png_validation() {
        let mut png = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 0];
        png.extend_from_slice(b"IHDR");
        png.extend(vec![0u8; 90]);
        png.extend_from_slice(b"IEND");
        assert!(is_png(&png));
        assert!(!is_png(b"not a png at all"));
    }

    #[test]
    fn cli_strict() {
        let ok = parse_run_args(&["a.apk".into(), "--repeat".into(), "3".into()]).unwrap();
        assert_eq!(ok.repeat, 3);
        for bad in [
            vec!["a.apk", "--repeat", "0"],
            vec!["a.apk", "--repeat", "abc"],
            vec!["a.apk", "--repeat"],
            vec!["a.apk", "--assert-text"],
            vec!["a.apk", "--assert-text", ""],
            vec!["a.apk", "--timeout", "0"],
            vec!["a.apk", "--timeout", "x"],
            vec!["a.apk", "--bogus", "1"],
            vec!["a.apk", "b.apk"],
            vec!["--repeat", "2"],
        ] {
            let args: Vec<String> = bad.iter().map(|s| s.to_string()).collect();
            assert!(parse_run_args(&args).is_err(), "should reject {bad:?}");
        }
    }

    #[test]
    fn verdict_zero_repeat_fails() {
        let cfg = RunConfig {
            apk: PathBuf::from("a.apk"),
            serial: None,
            package: None,
            repeat: 0,
            out_dir: PathBuf::from("runs/t"),
            timeout: Duration::from_secs(1),
            tap_text: None,
            assert_text: None,
            type_text: None,
            assert_persisted_text: None,
        };
        assert_eq!(finish(&cfg, 0, "s", None, 0, 0, None, vec![]).verdict, "fail");
    }
}
