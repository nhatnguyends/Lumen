use std::{
    fs,
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    fn new(label: &str) -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "lumen-startup-{label}-{}-{id}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&path).expect("create isolated temp workspace");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

struct ChildGuard {
    child: Option<Child>,
}

impl ChildGuard {
    fn new(child: Child) -> Self {
        Self { child: Some(child) }
    }

    fn try_wait(&mut self) -> std::io::Result<Option<ExitStatus>> {
        match self.child.as_mut() {
            Some(c) => {
                let status = c.try_wait()?;
                if status.is_some() {
                    self.child = None;
                }
                Ok(status)
            }
            None => Ok(None),
        }
    }

    fn wait_with_timeout(&mut self, timeout: Duration, label: &str) -> ExitStatus {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(status) = self.try_wait().expect("poll child process") {
                return status;
            }
            if Instant::now() >= deadline {
                if let Some(mut child) = self.child.take() {
                    let _ = child.kill();
                    let _ = child.wait();
                }
                panic!("{label} timed out after {}s", timeout.as_secs());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            if let Ok(None) = child.try_wait() {
                let _ = child.kill();
            }
            let _ = child.wait();
        }
    }
}

fn bin_path() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_lumen"))
}

fn system32_or_temp_cwd() -> PathBuf {
    let sys32 = PathBuf::from(r"C:\Windows\System32");
    if sys32.is_dir() {
        sys32
    } else {
        std::env::temp_dir()
    }
}

fn normalize_path(path: &Path) -> String {
    let s = path.to_string_lossy();
    s.strip_prefix(r"\\?\")
        .unwrap_or(&s)
        .trim_end_matches(['\\', '/'])
        .to_ascii_lowercase()
}

fn write_file(path: &Path, contents: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent dirs");
    }
    fs::write(path, contents).expect("write fixture file");
}

fn write_widget_manifest(root: &Path, id: &str, name: &str, order: i32) {
    let manifest = serde_json::json!({
        "schemaVersion": 1,
        "id": id,
        "name": name,
        "description": format!("{name} test widget"),
        "runtime": "native",
        "order": order,
        "hasSettings": true
    });
    write_file(
        &root.join("widgets").join(id).join("widget.json"),
        &serde_json::to_string_pretty(&manifest).unwrap(),
    );
}

fn setup_all_widget_manifests(root: &Path) {
    write_widget_manifest(root, "launcher", "App Dock", 0);
    write_widget_manifest(root, "music", "YouTube Music", 10);
    write_widget_manifest(root, "notes", "Sticky Notes", 20);
    write_widget_manifest(root, "calendar", "Calendar", 30);
    write_widget_manifest(root, "clock", "Clock", 40);
    write_widget_manifest(root, "controls", "Control Center", 50);
}

fn write_dock_config(root: &Path, item_count: usize, pinned_widgets: &[&str]) {
    let items: Vec<_> = (0..item_count)
        .map(|i| {
            serde_json::json!({
                "id": format!("app-{i}"),
                "name": format!("TestApp{i}"),
                "target": format!(r"C:\Tools\TestApp{i}.exe"),
                "kind": "app"
            })
        })
        .collect();
    let dock = serde_json::json!({
        "version": 1,
        "items": items,
        "syncDesktop": false,
        "pinnedWidgets": pinned_widgets,
    });
    write_file(
        &root.join("config/native-dock.json"),
        &serde_json::to_string_pretty(&dock).unwrap(),
    );
}

fn write_general_config(root: &Path, multi_monitor: bool, start_with_windows: bool) {
    let general = serde_json::json!({
        "version": 1,
        "startWithWindows": start_with_windows,
        "multiMonitor": multi_monitor,
        "blur": 13.0,
    });
    write_file(
        &root.join("config/native-general.json"),
        &serde_json::to_string_pretty(&general).unwrap(),
    );
}

fn setup_isolated_workspace(
    ws: &Path,
    multi_monitor: bool,
    start_with_windows: bool,
    all_widgets_enabled: bool,
) -> PathBuf {
    write_file(
        &ws.join("native-dock/Cargo.toml"),
        "[package]\nname = \"lumen\"\nversion = \"0.2.7\"\n",
    );
    let exe = ws.join("native-dock/target/release/lumen.exe");
    fs::create_dir_all(exe.parent().unwrap()).expect("create release dir");
    fs::copy(bin_path(), &exe).expect("copy lumen binary");

    setup_all_widget_manifests(ws);
    write_dock_config(
        ws,
        2,
        if all_widgets_enabled {
            &["music", "notes", "calendar", "clock", "controls"]
        } else {
            &[]
        },
    );
    write_file(
        &ws.join("config/native-packages.json"),
        &serde_json::to_string_pretty(&serde_json::json!({
            "launcher": true,
            "music": all_widgets_enabled,
            "notes": all_widgets_enabled,
            "calendar": all_widgets_enabled,
            "clock": all_widgets_enabled,
            "controls": all_widgets_enabled,
        }))
        .unwrap(),
    );
    write_general_config(ws, multi_monitor, start_with_windows);
    exe
}

fn spawn_lumen(
    exe: &Path,
    cwd: &Path,
    args: &[&str],
    instance_tag: Option<&str>,
    capture_path: &Path,
) -> ChildGuard {
    let out_file = fs::File::create(capture_path).expect("create stdout/stderr capture file");
    let err_file = out_file.try_clone().expect("clone capture handle");
    let mut cmd = Command::new(exe);
    cmd.args(args)
        .current_dir(cwd)
        .stdout(Stdio::from(out_file))
        .stderr(Stdio::from(err_file));
    if let Some(tag) = instance_tag {
        cmd.env("LUMEN_TEST_INSTANCE_TAG", tag);
    }
    let child = cmd.spawn().expect("spawn lumen process");
    ChildGuard::new(child)
}

fn assert_no_fatal_or_panic(log: &str, context: &str) {
    let lower = log.to_ascii_lowercase();
    assert!(
        !lower.contains("[fatal]") && !lower.contains("[panic]"),
        "{context}: unexpected fatal/panic entry in lumen.log:\n{log}"
    );
}

#[test]
fn simulated_windows_autostart_multi_widget_smoke_from_system32_cwd() {
    let tmp = TempDirGuard::new("smoke-autostart");
    let ws = tmp.path();
    let exe = setup_isolated_workspace(ws, true, false, true);
    let cwd = system32_or_temp_cwd();
    let capture_path = ws.join("smoke-capture.log");

    let mut child = spawn_lumen(&exe, &cwd, &["--smoke-test"], None, &capture_path);
    let status = child.wait_with_timeout(Duration::from_secs(30), "lumen --smoke-test");
    let output = fs::read_to_string(&capture_path).unwrap_or_default();

    assert!(
        status.success(),
        "expected exit 0, got {status}; output:\n{output}"
    );

    for marker in [
        "native-dock-ready",
        "native-music-ready",
        "native-notes-ready",
        "native-calendar-ready",
        "native-clock-created",
        "native-controls-ready",
    ] {
        assert!(
            output.contains(marker),
            "expected marker {marker} in smoke output; output:\n{output}"
        );
    }

    let log = fs::read_to_string(ws.join("logs/lumen.log")).expect("read lumen.log");
    let expected_root = format!("root={})", normalize_path(ws));
    assert!(
        log.to_ascii_lowercase().contains(&expected_root),
        "expected {expected_root} in lumen.log:\n{log}"
    );
    assert!(
        log.contains("dock ready"),
        "expected dock ready in lumen.log:\n{log}"
    );
    assert!(
        log.contains("shutdown complete"),
        "expected shutdown complete in lumen.log:\n{log}"
    );
    assert_no_fatal_or_panic(&log, "smoke autostart");
}

#[test]
fn isolated_non_smoke_startup_concurrent_launch_and_quit_avoid_freeze_and_crash() {
    let tmp = TempDirGuard::new("isolated-non-smoke");
    let ws = tmp.path();
    let exe = setup_isolated_workspace(ws, false, true, true);
    let cwd = system32_or_temp_cwd();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let tag = format!(
        "startup-resilience-{}-{}-{}",
        std::process::id(),
        NEXT_ID.fetch_add(1, Ordering::Relaxed),
        nanos
    );

    let primary_capture = ws.join("primary-capture.log");
    let concurrent_capture = ws.join("concurrent-capture.log");
    let quit_capture = ws.join("quit-capture.log");

    let mut primary = spawn_lumen(&exe, &cwd, &[], Some(&tag), &primary_capture);

    // Trigger a rapid concurrent secondary launch against the same isolated tag
    // while the primary instance is initializing (or shortly after), verifying
    // it never blocks on a modal MessageBoxW.
    std::thread::sleep(Duration::from_millis(50));
    let mut concurrent = spawn_lumen(&exe, &cwd, &[], Some(&tag), &concurrent_capture);
    let concurrent_status =
        concurrent.wait_with_timeout(Duration::from_secs(15), "concurrent secondary launch");
    let concurrent_out = fs::read_to_string(&concurrent_capture).unwrap_or_default();
    assert!(
        concurrent_status.success(),
        "expected concurrent launch to exit 0 cleanly without modal block, got {concurrent_status}; output:\n{concurrent_out}"
    );

    let log_path = ws.join("logs/lumen.log");
    let ready_deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if let Some(early_status) = primary.try_wait().expect("poll primary instance") {
            let log = fs::read_to_string(&log_path).unwrap_or_default();
            let primary_out = fs::read_to_string(&primary_capture).unwrap_or_default();
            panic!(
                "primary lumen exited prematurely with {early_status} before dock ready;\nstdout/stderr:\n{primary_out}\nlumen.log:\n{log}"
            );
        }
        let log = fs::read_to_string(&log_path).unwrap_or_default();
        if log.contains("dock ready") {
            break;
        }
        if Instant::now() >= ready_deadline {
            let primary_out = fs::read_to_string(&primary_capture).unwrap_or_default();
            panic!(
                "primary lumen did not reach 'dock ready' within 15s (startup freeze regression);\nstdout/stderr:\n{primary_out}\nlumen.log:\n{log}"
            );
        }
        std::thread::sleep(Duration::from_millis(50));
    }

    // Let the message loop process initial posted startup widget / tray / paint work.
    std::thread::sleep(Duration::from_millis(250));

    let mut quit_cmd = spawn_lumen(&exe, &cwd, &["--quit"], Some(&tag), &quit_capture);
    let quit_status = quit_cmd.wait_with_timeout(Duration::from_secs(15), "lumen --quit");
    let quit_out = fs::read_to_string(&quit_capture).unwrap_or_default();
    assert!(
        quit_status.success(),
        "expected --quit to exit 0, got {quit_status}; output:\n{quit_out}"
    );

    let primary_status = primary.wait_with_timeout(Duration::from_secs(15), "primary lumen shutdown");
    let primary_out = fs::read_to_string(&primary_capture).unwrap_or_default();
    assert!(
        primary_status.success(),
        "expected primary lumen to exit 0 on --quit, got {primary_status}; output:\n{primary_out}"
    );

    let log = fs::read_to_string(&log_path).expect("read lumen.log");
    let expected_root = format!("root={})", normalize_path(ws));
    assert!(
        log.to_ascii_lowercase().contains(&expected_root),
        "expected {expected_root} in lumen.log:\n{log}"
    );
    assert!(
        log.contains("dock ready"),
        "expected dock ready in lumen.log:\n{log}"
    );
    assert!(
        log.contains("quit requested via --quit (found=true, posted=true, mutex_held=true)"),
        "expected --quit confirmation in lumen.log:\n{log}"
    );
    assert!(
        log.contains("shutdown complete"),
        "expected shutdown complete in lumen.log:\n{log}"
    );
    assert_no_fatal_or_panic(&log, "isolated non-smoke startup");
}
