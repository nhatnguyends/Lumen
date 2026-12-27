use std::{
    ffi::OsStr,
    fs,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    ptr::null,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Barrier,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HWND, LPARAM, LRESULT, WPARAM},
    System::{LibraryLoader::GetModuleHandleW, Threading::CreateMutexW},
    UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
        PostQuitMessage, RegisterClassW, TranslateMessage, UnregisterClassW, MSG, WM_CLOSE,
        WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
    },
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
            "lumen-probe-{label}-{}-{id}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&path).expect("create isolated probe workspace");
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
            std::thread::sleep(Duration::from_millis(25));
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

fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain(Some(0)).collect()
}

fn write_file(path: &Path, contents: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent dirs");
    }
    fs::write(path, contents).expect("write fixture file");
}

fn setup_workspace(ws: &Path, item_count: usize, missing_targets: bool, all_widgets: bool) -> PathBuf {
    write_file(
        &ws.join("native-dock/Cargo.toml"),
        "[package]\nname = \"lumen\"\nversion = \"0.2.7\"\n",
    );
    let exe = ws.join("native-dock/target/release/lumen.exe");
    fs::create_dir_all(exe.parent().unwrap()).expect("create release dir");
    fs::copy(bin_path(), &exe).expect("copy lumen binary");

    for (id, name, order) in [
        ("launcher", "App Dock", 0),
        ("music", "YouTube Music", 10),
        ("notes", "Sticky Notes", 20),
        ("calendar", "Calendar", 30),
        ("clock", "Clock", 40),
        ("controls", "Control Center", 50),
    ] {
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
            &ws.join("widgets").join(id).join("widget.json"),
            &serde_json::to_string_pretty(&manifest).unwrap(),
        );
    }

    let items: Vec<_> = (0..item_count)
        .map(|i| {
            let target = if missing_targets {
                format!(r"Z:\nonexistent-lumen-probe-drive-{i}\FakeApp{i}.exe")
            } else {
                format!(r"C:\Tools\TestApp{i}.exe")
            };
            serde_json::json!({
                "id": format!("app-{i}"),
                "name": format!("TestApp{i}"),
                "target": target,
                "kind": "app"
            })
        })
        .collect();
    let pinned: Vec<&str> = if all_widgets {
        vec!["music", "notes", "calendar", "clock", "controls"]
    } else {
        vec![]
    };
    write_file(
        &ws.join("config/native-dock.json"),
        &serde_json::to_string_pretty(&serde_json::json!({
            "version": 1,
            "items": items,
            "syncDesktop": false,
            "pinnedWidgets": pinned,
        }))
        .unwrap(),
    );
    write_file(
        &ws.join("config/native-packages.json"),
        &serde_json::to_string_pretty(&serde_json::json!({
            "launcher": true,
            "music": all_widgets,
            "notes": all_widgets,
            "calendar": all_widgets,
            "clock": all_widgets,
            "controls": all_widgets,
        }))
        .unwrap(),
    );
    write_file(
        &ws.join("config/native-general.json"),
        &serde_json::to_string_pretty(&serde_json::json!({
            "version": 1,
            "startWithWindows": true,
            "multiMonitor": true,
            "blur": 13.0,
        }))
        .unwrap(),
    );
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
    ChildGuard::new(cmd.spawn().expect("spawn lumen process"))
}

fn unique_tag(prefix: &str) -> String {
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    format!("{prefix}-{}-{id}-{nanos}", std::process::id())
}

#[test]
fn probe_mutex_held_without_window_exits_cleanly_without_messagebox() {
    let tmp = TempDirGuard::new("held-mutex");
    let ws = tmp.path();
    let exe = setup_workspace(ws, 4, false, false);
    let tag = unique_tag("held-mutex");
    let mutex_name = format!("Local\\LumenNativeDockPrototype_{tag}");

    let mutex = unsafe { CreateMutexW(null(), 0, wide(&mutex_name).as_ptr()) };
    assert!(!mutex.is_null());
    assert_ne!(unsafe { GetLastError() }, ERROR_ALREADY_EXISTS);

    let capture = ws.join("held-mutex-out.log");
    let started = Instant::now();
    let mut child = spawn_lumen(&exe, &std::env::temp_dir(), &[], Some(&tag), &capture);
    let status = child.wait_with_timeout(Duration::from_secs(10), "secondary with orphan mutex");
    let elapsed = started.elapsed();

    unsafe { CloseHandle(mutex) };

    let log = fs::read_to_string(ws.join("logs/lumen.log")).unwrap_or_default();
    let out = fs::read_to_string(&capture).unwrap_or_default();
    eprintln!("PROBE held-mutex: elapsed={elapsed:?}, status={status}, log:\n{log}");

    assert!(
        status.success(),
        "expected clean exit 0 without MessageBoxW; status={status}; out={out}; log={log}"
    );
    assert!(
        elapsed >= Duration::from_millis(2500) && elapsed < Duration::from_secs(8),
        "expected ~3s polling timeout, got {elapsed:?}"
    );
    assert!(
        log.contains("startup mutex is held by another instance, but its window did not appear within 3s; exiting cleanly"),
        "expected clean timeout warning in lumen.log:\n{log}"
    );
}

#[test]
fn probe_concurrent_3x_isolated_launch_0ms_gap() {
    let tmp = TempDirGuard::new("concurrent-3x");
    let ws = tmp.path();
    let exe = setup_workspace(ws, 4, false, true);
    let tag = unique_tag("concurrent-3x");
    let cwd = PathBuf::from(r"C:\Windows\System32");

    let barrier = Arc::new(Barrier::new(3));
    let mut handles = Vec::new();
    for i in 0..3 {
        let b = barrier.clone();
        let exe = exe.clone();
        let cwd = cwd.clone();
        let tag = tag.clone();
        let cap = ws.join(format!("proc-{i}.log"));
        handles.push(std::thread::spawn(move || {
            b.wait();
            spawn_lumen(&exe, &cwd, &[], Some(&tag), &cap)
        }));
    }

    let mut children: Vec<ChildGuard> = handles.into_iter().map(|h| h.join().unwrap()).collect();

    let deadline = Instant::now() + Duration::from_secs(15);
    let mut exited = Vec::new();
    while Instant::now() < deadline {
        for (idx, child) in children.iter_mut().enumerate() {
            if !exited.iter().any(|(i, _)| *i == idx) {
                if let Some(st) = child.try_wait().unwrap() {
                    exited.push((idx, st));
                }
            }
        }
        let log = fs::read_to_string(ws.join("logs/lumen.log")).unwrap_or_default();
        if exited.len() >= 2 && log.contains("dock ready") {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }

    assert_eq!(
        exited.len(),
        2,
        "expected exactly 2 secondary instances to exit while 1 primary stays alive; exited={exited:?}"
    );
    for (idx, st) in &exited {
        assert!(st.success(), "secondary #{idx} failed with {st}");
    }

    std::thread::sleep(Duration::from_millis(300));
    let quit_cap = ws.join("quit.log");
    let mut quit = spawn_lumen(&exe, &cwd, &["--quit"], Some(&tag), &quit_cap);
    let quit_st = quit.wait_with_timeout(Duration::from_secs(10), "--quit");
    assert!(quit_st.success());

    for (idx, child) in children.iter_mut().enumerate() {
        if !exited.iter().any(|(i, _)| *i == idx) {
            let st = child.wait_with_timeout(Duration::from_secs(10), "primary shutdown");
            assert!(st.success(), "primary #{idx} failed shutdown with {st}");
        }
    }

    let log = fs::read_to_string(ws.join("logs/lumen.log")).unwrap_or_default();
    eprintln!("PROBE concurrent-3x log:\n{log}");
    assert!(!log.to_ascii_lowercase().contains("[fatal]"));
    assert!(!log.to_ascii_lowercase().contains("[panic]"));
    assert!(log.contains("shutdown complete"));
}

#[test]
fn probe_smoke_and_non_smoke_with_24_missing_items_do_not_stall_preloop() {
    let tmp = TempDirGuard::new("smoke-24-missing");
    let ws = tmp.path();
    let exe = setup_workspace(ws, 24, true, true);
    let cap = ws.join("smoke-24.log");

    let started = Instant::now();
    let mut child = spawn_lumen(&exe, &std::env::temp_dir(), &["--smoke-test"], None, &cap);
    let status = child.wait_with_timeout(Duration::from_secs(30), "smoke 24 missing items");
    let elapsed = started.elapsed();

    let out = fs::read_to_string(&cap).unwrap_or_default();
    let log = fs::read_to_string(ws.join("logs/lumen.log")).unwrap_or_default();
    eprintln!("PROBE smoke-24-missing: elapsed={elapsed:?}\nout:\n{out}\nlog:\n{log}");

    assert!(status.success(), "smoke failed: {status}");
    for marker in [
        "native-dock-ready",
        "native-music-ready",
        "native-notes-ready",
        "native-calendar-ready",
        "native-clock-created",
        "native-controls-ready",
    ] {
        assert!(out.contains(marker), "missing {marker}");
    }
    assert!(!log.to_ascii_lowercase().contains("[fatal]"));
    assert!(!log.to_ascii_lowercase().contains("[panic]"));

    // Now test isolated non-smoke startup with 24 missing items + all 6 widgets + multiMonitor.
    let tag = unique_tag("non-smoke-24");
    let ns_cap = ws.join("ns-24.log");
    let mut primary = spawn_lumen(
        &exe,
        &PathBuf::from(r"C:\Windows\System32"),
        &[],
        Some(&tag),
        &ns_cap,
    );
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if let Some(st) = primary.try_wait().unwrap() {
            panic!("primary exited prematurely: {st}");
        }
        let log2 = fs::read_to_string(ws.join("logs/lumen.log")).unwrap_or_default();
        if log2.contains("controls") && log2.contains("dock ready") {
            break;
        }
        if Instant::now() >= deadline {
            panic!("non-smoke 24-missing-item launch timed out:\n{log2}");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    std::thread::sleep(Duration::from_millis(300));
    let mut quit = spawn_lumen(&exe, &std::env::temp_dir(), &["--quit"], Some(&tag), &ws.join("ns-quit.log"));
    assert!(quit.wait_with_timeout(Duration::from_secs(10), "--quit").success());
    assert!(primary.wait_with_timeout(Duration::from_secs(10), "ns primary").success());
    let ns_out = fs::read_to_string(&ns_cap).unwrap_or_default();
    let log2 = fs::read_to_string(ws.join("logs/lumen.log")).unwrap_or_default();
    eprintln!("PROBE non-smoke-24-missing:\nout:\n{ns_out}\nlog:\n{log2}");
    assert!(!log2.to_ascii_lowercase().contains("[fatal]"));
    assert!(!log2.to_ascii_lowercase().contains("[panic]"));
}

#[test]
fn probe_quit_arriving_before_createwindow_polls_and_posts_wm_close() {
    unsafe extern "system" fn dummy_wndproc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if msg == WM_CLOSE {
            DestroyWindow(hwnd);
            PostQuitMessage(0);
            return 0;
        }
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }

    let tmp = TempDirGuard::new("quit-before-hwnd");
    let ws = tmp.path();
    let exe = setup_workspace(ws, 4, false, false);
    let tag = unique_tag("quit-before-hwnd");
    let mutex_name = format!("Local\\LumenNativeDockPrototype_{tag}");
    let class_name = format!("LumenNativeDockWindow_{tag}");

    // 1. When no primary holds the mutex, --quit exits immediately without polling 3s.
    let no_mutex_started = Instant::now();
    let mut quit_idle = spawn_lumen(
        &exe,
        &std::env::temp_dir(),
        &["--quit"],
        Some(&tag),
        &ws.join("quit-idle.log"),
    );
    let idle_st = quit_idle.wait_with_timeout(Duration::from_secs(5), "--quit with no primary");
    assert!(idle_st.success());
    assert!(
        no_mutex_started.elapsed() < Duration::from_millis(2000),
        "idle --quit must not wait 3s when mutex is not held; elapsed={:?}",
        no_mutex_started.elapsed()
    );

    // 2. When mutex IS held (simulating primary before CreateWindowExW) and window appears
    //    300ms later, --quit must poll FindWindowW, find the delayed window, and post WM_CLOSE.
    let mutex = unsafe { CreateMutexW(null(), 0, wide(&mutex_name).as_ptr()) };
    assert!(!mutex.is_null());

    let (ready_tx, ready_rx) = std::sync::mpsc::channel::<bool>();
    let cls_for_thread = class_name.clone();
    let win_thread = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        unsafe {
            let hinst = GetModuleHandleW(null());
            let cls_w = wide(&cls_for_thread);
            let mut wc: WNDCLASSW = std::mem::zeroed();
            wc.lpfnWndProc = Some(dummy_wndproc);
            wc.hInstance = hinst;
            wc.lpszClassName = cls_w.as_ptr();
            assert_ne!(RegisterClassW(&wc), 0);
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                cls_w.as_ptr(),
                wide("Lumen delayed probe").as_ptr(),
                WS_POPUP,
                -20000,
                -20000,
                16,
                16,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                hinst,
                null(),
            );
            assert!(!hwnd.is_null());
            let mut msg: MSG = std::mem::zeroed();
            let mut got_close = false;
            let deadline = Instant::now() + Duration::from_secs(5);
            while Instant::now() < deadline {
                let r = GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0);
                if r <= 0 {
                    got_close = true;
                    break;
                }
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            UnregisterClassW(cls_w.as_ptr(), hinst);
            let _ = ready_tx.send(got_close);
        }
    });

    let mut quit_racing = spawn_lumen(
        &exe,
        &std::env::temp_dir(),
        &["--quit"],
        Some(&tag),
        &ws.join("quit-racing.log"),
    );
    let racing_st = quit_racing.wait_with_timeout(Duration::from_secs(8), "--quit while mutex held");
    let got_close = ready_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("delayed window must receive WM_CLOSE from --quit");
    win_thread.join().unwrap();
    unsafe { CloseHandle(mutex) };

    let log = fs::read_to_string(ws.join("logs/lumen.log")).unwrap_or_default();
    eprintln!("PROBE quit-before-hwnd: status={racing_st}, got_close={got_close}\nlog:\n{log}");
    assert!(racing_st.success());
    assert!(got_close, "delayed window did not receive WM_CLOSE");
    assert!(log.contains("quit requested via --quit (found=false, posted=false, mutex_held=false)"));
    assert!(log.contains("quit requested via --quit (found=true, posted=true, mutex_held=true)"));
}
