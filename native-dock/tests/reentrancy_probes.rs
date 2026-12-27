use std::{
    ffi::OsStr,
    fs,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    ptr::{null, null_mut},
    sync::{
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
        Arc,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows_sys::Win32::{
    Foundation::{BOOL, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
    Graphics::Gdi::InvalidateRect,
    UI::{
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::*,
    },
};

const WM_DWMCOMPOSITIONCHANGED_MSG: u32 = 0x031E;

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
            "lumen-reentrancy-{label}-{}-{id}-{nanos}",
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

    fn pid(&self) -> Option<u32> {
        self.child.as_ref().map(|c| c.id())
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

fn unique_tag(prefix: &str) -> String {
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    format!("{prefix}-{}-{id}-{nanos}", std::process::id())
}

fn setup_multi_widget_workspace(ws: &Path) -> PathBuf {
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
            "description": format!("{name} probe widget"),
            "runtime": "native",
            "order": order,
            "hasSettings": true
        });
        write_file(
            &ws.join("widgets").join(id).join("widget.json"),
            &serde_json::to_string_pretty(&manifest).unwrap(),
        );
    }

    write_file(
        &ws.join("config/native-dock.json"),
        &serde_json::to_string_pretty(&serde_json::json!({
            "version": 1,
            "items": [],
            "syncDesktop": false,
            "pinnedWidgets": ["music", "notes", "calendar", "clock", "controls"],
        }))
        .unwrap(),
    );
    write_file(
        &ws.join("config/native-packages.json"),
        &serde_json::to_string_pretty(&serde_json::json!({
            "launcher": true,
            "music": true,
            "notes": true,
            "calendar": true,
            "clock": true,
            "controls": true,
        }))
        .unwrap(),
    );
    write_file(
        &ws.join("config/native-general.json"),
        &serde_json::to_string_pretty(&serde_json::json!({
            "version": 1,
            "startWithWindows": false,
            "multiMonitor": true,
            "blur": 13.0,
        }))
        .unwrap(),
    );
    write_file(
        &ws.join("config/native-notes.json"),
        &serde_json::to_string_pretty(&serde_json::json!({
            "version": 1,
            "open": true,
            "floating": false,
            "position": [80, 80],
            "size": [340, 420],
            "notes": [{
                "id": "probe-popout-note",
                "body": "Reentrant stress popout note",
                "color": "amber",
                "pinned": false,
                "popout": {
                    "x": 460,
                    "y": 100,
                    "width": 328,
                    "height": 268,
                    "open": true
                },
                "createdAt": 1700000000000u64,
                "updatedAt": 1700000000000u64
            }]
        }))
        .unwrap(),
    );
    for file in [
        "config/native-calendar.json",
        "config/native-clock.json",
        "config/native-controls.json",
        "config/native-music.json",
    ] {
        write_file(
            &ws.join(file),
            &serde_json::to_string_pretty(&serde_json::json!({
                "open": true,
                "floating": false,
            }))
            .unwrap(),
        );
    }
    exe
}

fn spawn_lumen(
    exe: &Path,
    cwd: &Path,
    args: &[&str],
    instance_tag: &str,
    capture_path: &Path,
) -> ChildGuard {
    let out_file = fs::File::create(capture_path).expect("create stdout/stderr capture file");
    let err_file = out_file.try_clone().expect("clone capture handle");
    let mut cmd = Command::new(exe);
    cmd.args(args)
        .current_dir(cwd)
        .env("LUMEN_TEST_INSTANCE_TAG", instance_tag)
        .stdout(Stdio::from(out_file))
        .stderr(Stdio::from(err_file));
    ChildGuard::new(cmd.spawn().expect("spawn lumen process"))
}

struct EnumCtx {
    target_pid: u32,
    hwnds: Vec<usize>,
}

unsafe extern "system" fn collect_pid_windows(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let ctx = &mut *(lparam as *mut EnumCtx);
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, &mut pid);
    if pid == ctx.target_pid {
        ctx.hwnds.push(hwnd as usize);
    }
    1
}

unsafe fn find_pid_windows(pid: u32) -> Vec<usize> {
    let mut ctx = EnumCtx {
        target_pid: pid,
        hwnds: Vec::new(),
    };
    EnumWindows(Some(collect_pid_windows), &mut ctx as *mut _ as LPARAM);
    ctx.hwnds
}

#[test]
fn probe_live_multi_widget_and_popout_synchronous_message_storm() {
    let tmp = TempDirGuard::new("msg-storm");
    let ws = tmp.path();
    let exe = setup_multi_widget_workspace(ws);
    let tag = unique_tag("msg-storm");
    let cap = ws.join("primary.log");

    let mut primary = spawn_lumen(&exe, &std::env::temp_dir(), &[], &tag, &cap);
    let pid = primary.pid().expect("child pid");

    let stop = Arc::new(AtomicBool::new(false));
    let delivered = Arc::new(AtomicUsize::new(0));
    let timeouts = Arc::new(AtomicUsize::new(0));
    let max_hwnds_seen = Arc::new(AtomicUsize::new(0));

    // Wait briefly until at least 1 window belonging to child pid exists (mid-startup).
    let discover_deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < discover_deadline {
        if !unsafe { find_pid_windows(pid) }.is_empty() {
            break;
        }
        if let Some(st) = primary.try_wait().unwrap() {
            let log = fs::read_to_string(ws.join("logs/lumen.log")).unwrap_or_default();
            panic!("primary exited prematurely during startup with {st}; log:\n{log}");
        }
        std::thread::sleep(Duration::from_millis(10));
    }

    let mut workers = Vec::new();
    for worker_id in 0..2 {
        let stop_w = stop.clone();
        let delivered_w = delivered.clone();
        let timeouts_w = timeouts.clone();
        let max_w = max_hwnds_seen.clone();
        workers.push(std::thread::spawn(move || unsafe {
            let mut round = 0usize;
            while !stop_w.load(Ordering::Relaxed) {
                let hwnds = find_pid_windows(pid);
                max_w.fetch_max(hwnds.len(), Ordering::Relaxed);
                for &raw in &hwnds {
                    let hwnd = raw as HWND;
                    if IsWindow(hwnd) == 0 {
                        continue;
                    }
                    let mut result: usize = 0;
                    let msg = match (round + worker_id) % 5 {
                        0 => WM_DISPLAYCHANGE,
                        1 => WM_DWMCOMPOSITIONCHANGED_MSG,
                        2 => WM_SETTINGCHANGE,
                        3 => WM_PAINT,
                        _ => WM_NCHITTEST,
                    };
                    if msg == WM_PAINT {
                        InvalidateRect(hwnd, null(), 0);
                    }
                    let lp = if msg == WM_NCHITTEST {
                        let mut r: RECT = std::mem::zeroed();
                        if GetWindowRect(hwnd, &mut r) != 0 {
                            let cx = (r.left + r.right) / 2;
                            let cy = (r.top + 16).min((r.top + r.bottom) / 2);
                            ((cy as isize) << 16) | ((cx as isize) & 0xffff)
                        } else {
                            0
                        }
                    } else {
                        0
                    };
                    let ok = SendMessageTimeoutW(
                        hwnd,
                        msg,
                        0,
                        lp,
                        SMTO_ABORTIFHUNG | SMTO_BLOCK,
                        1000,
                        &mut result,
                    );
                    if ok == 0 {
                        let err = windows_sys::Win32::Foundation::GetLastError();
                        if err == 1460 {
                            // ERROR_TIMEOUT
                            timeouts_w.fetch_add(1, Ordering::Relaxed);
                        }
                    } else {
                        delivered_w.fetch_add(1, Ordering::Relaxed);
                    }
                    if round % 4 == 0 {
                        // Force synchronous WM_WINDOWPOSCHANGING / WM_WINDOWPOSCHANGED inside target.
                        SetWindowPos(
                            hwnd,
                            null_mut(),
                            0,
                            0,
                            0,
                            0,
                            SWP_NOMOVE
                                | SWP_NOSIZE
                                | SWP_NOZORDER
                                | SWP_NOACTIVATE
                                | SWP_FRAMECHANGED,
                        );
                    }
                }
                round += 1;
                std::thread::sleep(Duration::from_millis(5));
            }
        }));
    }

    // Bombard for 1.5s while widgets + popout start up and animate.
    let storm_until = Instant::now() + Duration::from_millis(1500);
    while Instant::now() < storm_until {
        if let Some(st) = primary.try_wait().unwrap() {
            stop.store(true, Ordering::Relaxed);
            for w in workers {
                let _ = w.join();
            }
            let log = fs::read_to_string(ws.join("logs/lumen.log")).unwrap_or_default();
            panic!("primary crashed/exited mid-storm with {st}; log:\n{log}");
        }
        std::thread::sleep(Duration::from_millis(25));
    }

    stop.store(true, Ordering::Relaxed);
    for w in workers {
        w.join().expect("storm worker thread join");
    }

    let quit_cap = ws.join("quit.log");
    let mut quit = spawn_lumen(&exe, &std::env::temp_dir(), &["--quit"], &tag, &quit_cap);
    let quit_st = quit.wait_with_timeout(Duration::from_secs(10), "--quit after storm");
    assert!(quit_st.success(), "--quit failed: {quit_st}");

    let primary_st = primary.wait_with_timeout(Duration::from_secs(10), "primary shutdown");
    assert!(primary_st.success(), "primary shutdown failed: {primary_st}");

    let log = fs::read_to_string(ws.join("logs/lumen.log")).unwrap_or_default();
    let seen = max_hwnds_seen.load(Ordering::Relaxed);
    let sent = delivered.load(Ordering::Relaxed);
    let timed_out = timeouts.load(Ordering::Relaxed);
    eprintln!(
        "PROBE msg-storm: max_hwnds={seen}, delivered={sent}, timeouts={timed_out}, log:\n{log}"
    );

    assert!(seen >= 6, "expected dock + multi-widgets + popout HWNDs (>=6), saw {seen}");
    assert!(sent > 50, "expected >50 synchronous messages delivered, got {sent}");
    assert_eq!(timed_out, 0, "UI thread hung under message storm ({timed_out} timeouts)");
    assert!(!log.to_ascii_lowercase().contains("[fatal]"), "fatal in log:\n{log}");
    assert!(!log.to_ascii_lowercase().contains("[panic]"), "panic in log:\n{log}");
    assert!(!log.to_ascii_lowercase().contains("[error]"), "error in log:\n{log}");
    assert!(log.contains("[notes] widget initialized"), "notes widget did not initialize:\n{log}");
    assert!(log.contains("dock ready"), "missing dock ready:\n{log}");
    assert!(log.contains("shutdown complete"), "missing shutdown complete:\n{log}");
}

#[test]
fn probe_win32_iswindow_during_ncdestroy_and_windowfrompoint_nchittest_reentrancy() {
    struct Probe {
        is_window_in_ncdestroy_after_remove: bool,
        nchittest_entered_inside_windowfrompoint: bool,
    }
    unsafe extern "system" fn subclass_proc(
        hwnd: HWND,
        msg: u32,
        wp: WPARAM,
        lp: LPARAM,
        _: usize,
        data: usize,
    ) -> LRESULT {
        let probe = &mut *(data as *mut Probe);
        if msg == WM_NCDESTROY {
            RemoveWindowSubclass(hwnd, Some(subclass_proc), 0x4c484452);
            let res = DefSubclassProc(hwnd, msg, wp, lp);
            probe.is_window_in_ncdestroy_after_remove = IsWindow(hwnd) != 0;
            return res;
        }
        if msg == WM_NCHITTEST {
            probe.nchittest_entered_inside_windowfrompoint = true;
            return HTCLIENT as LRESULT;
        }
        DefSubclassProc(hwnd, msg, wp, lp)
    }

    unsafe {
        let mut probe = Box::new(Probe {
            is_window_in_ncdestroy_after_remove: false,
            nchittest_entered_inside_windowfrompoint: false,
        });
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            wide("STATIC").as_ptr(),
            wide("Lumen Win32 Reentrancy Probe").as_ptr(),
            WS_POPUP | WS_VISIBLE,
            20,
            20,
            120,
            120,
            null_mut(),
            null_mut(),
            null_mut(),
            null(),
        );
        assert!(!hwnd.is_null());
        assert_ne!(
            SetWindowSubclass(
                hwnd,
                Some(subclass_proc),
                0x4c484452,
                &mut *probe as *mut Probe as usize
            ),
            0
        );

        let _ = WindowFromPoint(POINT { x: 60, y: 60 });
        assert!(
            probe.nchittest_entered_inside_windowfrompoint,
            "WindowFromPoint must synchronously dispatch WM_NCHITTEST"
        );

        DestroyWindow(hwnd);
        assert!(
            probe.is_window_in_ncdestroy_after_remove,
            "IsWindow(hwnd) remains TRUE inside WM_NCDESTROY even after RemoveWindowSubclass + DefSubclassProc"
        );
        assert_eq!(IsWindow(hwnd), 0);
    }
}
