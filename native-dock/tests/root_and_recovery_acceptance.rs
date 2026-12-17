use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, ExitStatus, Stdio},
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
            "lumen-accept-{label}-{}-{id}-{nanos}",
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

fn bin_path() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_lumen"))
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

fn write_general_config(root: &Path, blur: f32) {
    let general = serde_json::json!({
        "version": 1,
        "startWithWindows": false,
        "multiMonitor": false,
        "blur": blur,
    });
    write_file(
        &root.join("config/native-general.json"),
        &serde_json::to_string_pretty(&general).unwrap(),
    );
}

fn run_lumen_smoke(
    exe: &Path,
    cwd: &Path,
    extra_args: &[&str],
    capture_dir: &Path,
) -> (ExitStatus, String) {
    let out_path = capture_dir.join(format!(
        "smoke-out-{}.log",
        NEXT_ID.fetch_add(1, Ordering::Relaxed)
    ));
    let out_file = fs::File::create(&out_path).expect("create stdout capture file");
    let err_file = out_file.try_clone().expect("clone stdout capture handle");

    let mut child = Command::new(exe)
        .arg("--smoke-test")
        .args(extra_args)
        .current_dir(cwd)
        .stdout(Stdio::from(out_file))
        .stderr(Stdio::from(err_file))
        .spawn()
        .expect("spawn lumen smoke process");

    let deadline = Instant::now() + Duration::from_secs(30);
    let status = loop {
        match child.try_wait().expect("poll lumen smoke process") {
            Some(status) => break status,
            None if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                let partial = fs::read_to_string(&out_path).unwrap_or_default();
                panic!("lumen --smoke-test timed out after 30s; output:\n{partial}");
            }
            None => std::thread::sleep(Duration::from_millis(50)),
        }
    };

    let output = fs::read_to_string(&out_path).unwrap_or_default();
    let _ = fs::remove_file(&out_path);
    (status, output)
}

#[test]
fn simulated_workspace_resolves_root_loads_pinned_apps_discovers_widgets_and_persists() {
    let tmp = TempDirGuard::new("ws");
    let ws = tmp.path();

    write_file(
        &ws.join("native-dock/Cargo.toml"),
        "[package]\nname = \"lumen\"\nversion = \"0.2.5\"\n",
    );
    let exe = ws.join("native-dock/target/release/lumen.exe");
    fs::create_dir_all(exe.parent().unwrap()).expect("create release dir");
    fs::copy(bin_path(), &exe).expect("copy lumen binary");

    write_widget_manifest(ws, "launcher", "App Dock", 0);
    write_widget_manifest(ws, "clock", "Clock", 40);
    write_widget_manifest(ws, "notes", "Sticky Notes", 30);

    write_dock_config(ws, 2, &["clock", "notes"]);
    write_file(
        &ws.join("config/native-packages.json"),
        r#"{"launcher": true, "clock": true, "notes": false}"#,
    );
    write_general_config(ws, 22.0);

    for run_idx in 1..=2 {
        let (status, output) =
            run_lumen_smoke(&exe, &std::env::temp_dir(), &["--manage-widgets"], ws);
        assert!(
            status.success(),
            "run {run_idx}: expected exit 0, got {status}; output:\n{output}"
        );
        assert!(
            output.contains("native-dock-ready") && output.contains("items=2"),
            "run {run_idx}: expected native-dock-ready with items=2; output:\n{output}"
        );
        assert!(
            output.contains("native-clock-created"),
            "run {run_idx}: expected enabled clock widget to start; output:\n{output}"
        );
    }

    let log = fs::read_to_string(ws.join("logs/lumen.log")).expect("read lumen.log");
    let log_lower = log.to_ascii_lowercase();
    let expected_root = format!("root={})", normalize_path(ws));
    assert!(
        log_lower.contains(&expected_root),
        "expected {expected_root} in lumen.log:\n{log}"
    );
    assert!(
        log.contains(r#"startup_widgets=["clock"]"#),
        "expected startup_widgets=[\"clock\"] in lumen.log:\n{log}"
    );
    assert!(
        log.contains("shutdown complete"),
        "expected clean shutdown in lumen.log:\n{log}"
    );

    let saved_dock: serde_json::Value =
        serde_json::from_slice(&fs::read(ws.join("config/native-dock.json")).unwrap()).unwrap();
    assert_eq!(saved_dock["items"].as_array().map(Vec::len), Some(2));
    assert_eq!(
        saved_dock["pinnedWidgets"],
        serde_json::json!(["clock", "notes"])
    );

    let saved_pkgs: serde_json::Value =
        serde_json::from_slice(&fs::read(ws.join("config/native-packages.json")).unwrap()).unwrap();
    assert_eq!(saved_pkgs["clock"], serde_json::json!(true));
    assert_eq!(saved_pkgs["notes"], serde_json::json!(false));

    let saved_general: serde_json::Value =
        serde_json::from_slice(&fs::read(ws.join("config/native-general.json")).unwrap()).unwrap();
    assert_eq!(saved_general["blur"], serde_json::json!(22.0));
}

#[test]
fn nested_portable_extract_precedes_parent_workspace_root() {
    let tmp = TempDirGuard::new("portable");
    let parent_ws = tmp.path().join("ws");
    write_file(
        &parent_ws.join("native-dock/Cargo.toml"),
        "[package]\nname = \"lumen\"\nversion = \"0.2.5\"\n",
    );
    write_widget_manifest(&parent_ws, "launcher", "App Dock", 0);
    write_dock_config(&parent_ws, 3, &[]);

    let portable = parent_ws.join(".scratch").join("Lumen portable");
    fs::create_dir_all(&portable).expect("create nested portable dir");
    let exe = portable.join("Lumen.exe");
    fs::copy(bin_path(), &exe).expect("copy portable Lumen.exe");
    write_file(
        &portable.join("lumen-portable.json"),
        r#"{"version":"0.2.5","files":{}}"#,
    );
    write_widget_manifest(&portable, "launcher", "App Dock", 0);
    write_dock_config(&portable, 1, &[]);
    write_general_config(&portable, 13.0);

    let (status, output) = run_lumen_smoke(&exe, &std::env::temp_dir(), &[], tmp.path());
    assert!(
        status.success(),
        "expected exit 0, got {status}; output:\n{output}"
    );
    assert!(
        output.contains("native-dock-ready") && output.contains("items=1"),
        "expected nested portable root with items=1 (not parent items=3); output:\n{output}"
    );

    let log = fs::read_to_string(portable.join("logs/lumen.log")).expect("read portable lumen.log");
    let expected_root = format!("root={})", normalize_path(&portable));
    assert!(
        log.to_ascii_lowercase().contains(&expected_root),
        "expected {expected_root} in portable lumen.log:\n{log}"
    );
    assert!(
        !parent_ws.join("logs/lumen.log").exists(),
        "parent workspace must not receive logs when portable root takes precedence"
    );
}

#[test]
fn missing_widgets_dir_logs_diagnostic_error_and_opens_settings_cleanly() {
    let tmp = TempDirGuard::new("missing-widgets");
    let root = tmp.path();

    let exe = root.join("Lumen.exe");
    fs::copy(bin_path(), &exe).expect("copy Lumen.exe");
    write_file(
        &root.join("lumen-portable.json"),
        r#"{"version":"0.2.5","files":{}}"#,
    );
    write_dock_config(root, 0, &[]);
    write_general_config(root, 13.0);

    let (status, output) = run_lumen_smoke(&exe, &std::env::temp_dir(), &["--manage-widgets"], root);
    assert!(
        status.success(),
        "expected exit 0 even with missing widgets/; got {status}; output:\n{output}"
    );
    assert!(
        output.contains("native-dock-ready"),
        "expected native-dock-ready; output:\n{output}"
    );

    let log = fs::read_to_string(root.join("logs/lumen.log")).expect("read lumen.log");
    assert!(
        log.contains("[ERROR] [widgets]") && log.contains("Cannot read widgets directory"),
        "expected logged widget discovery error in lumen.log:\n{log}"
    );
}
