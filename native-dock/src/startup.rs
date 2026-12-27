//! Per-user login startup for the portable native edition, without Python.
use std::{
    fs::OpenOptions,
    io::Write,
    mem::{size_of, zeroed},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::Command,
    ptr::{null, null_mut},
    sync::atomic::{AtomicU64, Ordering},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, GetLastError, LocalFree, ERROR_FILE_NOT_FOUND, HANDLE, HLOCAL},
    Security::{
        DuplicateTokenEx, GetTokenInformation, SecurityImpersonation, TokenElevation,
        TokenPrimary, TokenUser, PSID, TOKEN_ADJUST_DEFAULT, TOKEN_ADJUST_SESSIONID,
        TOKEN_ASSIGN_PRIMARY, TOKEN_DUPLICATE, TOKEN_ELEVATION, TOKEN_QUERY, TOKEN_USER,
    },
    System::{
        Registry::*,
        Threading::{
            GetCurrentProcess, GetExitCodeProcess, OpenProcess, OpenProcessToken,
            WaitForSingleObject, PROCESS_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION,
            PROCESS_SYNCHRONIZE, STARTUPINFOW,
        },
    },
    UI::{
        Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW},
        WindowsAndMessaging::{GetShellWindow, GetWindowThreadProcessId, SW_HIDE},
    },
};

#[link(name = "advapi32")]
extern "system" {
    fn CreateProcessWithTokenW(
        hToken: HANDLE,
        dwLogonFlags: u32,
        lpApplicationName: *const u16,
        lpCommandLine: *mut u16,
        dwCreationFlags: u32,
        lpEnvironment: *const std::ffi::c_void,
        lpCurrentDirectory: *const u16,
        lpStartupInfo: *const STARTUPINFOW,
        lpProcessInformation: *mut PROCESS_INFORMATION,
    ) -> i32;
    fn ConvertSidToStringSidW(Sid: PSID, StringSid: *mut *mut u16) -> i32;
}

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const TASK_NAME: &str = "Lumen";
static TEMP_XML_SEQ: AtomicU64 = AtomicU64::new(0);

pub(crate) fn is_test_isolated() -> bool {
    std::env::var("LUMEN_TEST_INSTANCE_TAG")
        .ok()
        .is_some_and(|v| !v.trim().is_empty())
}

pub(crate) fn strip_extended_prefix(path: &Path) -> String {
    let raw = path.to_string_lossy();
    if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else {
        raw.strip_prefix(r"\\?\").unwrap_or(&raw).to_owned()
    }
}

fn escape_xml(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

fn unescape_xml(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix("&amp;") {
            out.push('&');
            rest = after;
        } else if let Some(after) = rest.strip_prefix("&lt;") {
            out.push('<');
            rest = after;
        } else if let Some(after) = rest.strip_prefix("&gt;") {
            out.push('>');
            rest = after;
        } else if let Some(after) = rest.strip_prefix("&quot;") {
            out.push('"');
            rest = after;
        } else if let Some(after) = rest.strip_prefix("&apos;") {
            out.push('\'');
            rest = after;
        } else if let Some(ch) = rest.chars().next() {
            out.push(ch);
            rest = &rest[ch.len_utf8()..];
        }
    }
    out
}

fn extract_xml_tag_text(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&close)? + start;
    Some(unescape_xml(xml[start..end].trim()))
}

fn normalize_windows_dir(raw: &str) -> String {
    let clean = strip_extended_prefix(Path::new(raw.trim()));
    let mut lower = clean.replace('/', "\\").to_lowercase();
    while lower.ends_with('\\') && !(lower.len() == 3 && lower.as_bytes()[1] == b':') {
        lower.pop();
    }
    lower
}

fn exe_path(root: &Path) -> PathBuf {
    let portable = root.join("Lumen.exe");
    if portable.is_file() {
        portable
    } else {
        std::env::current_exe().unwrap_or(portable)
    }
}

unsafe fn current_user_sid() -> Option<String> {
    let mut token: HANDLE = null_mut();
    if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 || token.is_null() {
        return None;
    }
    let mut len = 0u32;
    GetTokenInformation(token, TokenUser, null_mut(), 0, &mut len);
    if len == 0 {
        CloseHandle(token);
        return None;
    }
    let mut buf = vec![0u8; len as usize];
    let ok = GetTokenInformation(token, TokenUser, buf.as_mut_ptr() as _, len, &mut len);
    CloseHandle(token);
    if ok == 0 || (len as usize) < size_of::<TOKEN_USER>() {
        return None;
    }
    let user = &*(buf.as_ptr() as *const TOKEN_USER);
    let mut sid_ptr: *mut u16 = null_mut();
    if ConvertSidToStringSidW(user.User.Sid, &mut sid_ptr) == 0 || sid_ptr.is_null() {
        return None;
    }
    let mut n = 0usize;
    while *sid_ptr.add(n) != 0 {
        n += 1;
    }
    let sid = String::from_utf16_lossy(std::slice::from_raw_parts(sid_ptr, n));
    LocalFree(sid_ptr as HLOCAL);
    (!sid.is_empty()).then_some(sid)
}

fn build_task_xml(command: &Path, working_dir: &Path, user_sid: Option<&str>) -> String {
    let cmd = escape_xml(&strip_extended_prefix(command));
    let wd = escape_xml(&strip_extended_prefix(working_dir));
    let user_line = user_sid
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|sid| format!("      <UserId>{}</UserId>\r\n", escape_xml(sid)))
        .unwrap_or_default();
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-16\"?>\r\n\
<Task version=\"1.2\" xmlns=\"http://schemas.microsoft.com/windows/2004/02/mit/task\">\r\n\
  <RegistrationInfo>\r\n\
    <Description>Start Lumen automatically at user logon</Description>\r\n\
  </RegistrationInfo>\r\n\
  <Triggers>\r\n\
    <LogonTrigger>\r\n\
      <Enabled>true</Enabled>\r\n\
    </LogonTrigger>\r\n\
  </Triggers>\r\n\
  <Principals>\r\n\
    <Principal id=\"Author\">\r\n\
{user_line}\
      <LogonType>InteractiveToken</LogonType>\r\n\
      <RunLevel>LeastPrivilege</RunLevel>\r\n\
    </Principal>\r\n\
  </Principals>\r\n\
  <Settings>\r\n\
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>\r\n\
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>\r\n\
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>\r\n\
    <AllowHardTerminate>true</AllowHardTerminate>\r\n\
    <StartWhenAvailable>true</StartWhenAvailable>\r\n\
    <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>\r\n\
    <IdleSettings>\r\n\
      <StopOnIdleEnd>false</StopOnIdleEnd>\r\n\
      <RestartOnIdle>false</RestartOnIdle>\r\n\
    </IdleSettings>\r\n\
    <AllowStartOnDemand>true</AllowStartOnDemand>\r\n\
    <Enabled>true</Enabled>\r\n\
    <Hidden>false</Hidden>\r\n\
    <RunOnlyIfIdle>false</RunOnlyIfIdle>\r\n\
    <WakeToRun>false</WakeToRun>\r\n\
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>\r\n\
    <Priority>7</Priority>\r\n\
  </Settings>\r\n\
  <Actions Context=\"Author\">\r\n\
    <Exec>\r\n\
      <Command>{cmd}</Command>\r\n\
      <WorkingDirectory>{wd}</WorkingDirectory>\r\n\
    </Exec>\r\n\
  </Actions>\r\n\
</Task>\r\n"
    )
}

fn encode_utf16_le_with_bom(xml: &str) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(2 + xml.len() * 2);
    bytes.extend_from_slice(&0xFEFFu16.to_le_bytes());
    for unit in xml.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    bytes
}

struct TempXmlFile(PathBuf);

impl TempXmlFile {
    fn create_in(dir: &Path, xml: &str) -> Result<Self, String> {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let pid = std::process::id();
        let bytes = encode_utf16_le_with_bom(xml);
        for _ in 0..16 {
            let seq = TEMP_XML_SEQ.fetch_add(1, Ordering::Relaxed);
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos();
            let path = dir.join(format!("lumen-task-{pid}-{nanos}-{seq}.xml"));
            match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(mut file) => {
                    let guard = Self(path);
                    file.write_all(&bytes)
                        .and_then(|_| file.flush())
                        .map_err(|e| e.to_string())?;
                    return Ok(guard);
                }
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(err) => return Err(err.to_string()),
            }
        }
        Err("Failed to allocate unique temporary task XML file.".into())
    }

    fn path_arg(&self) -> String {
        strip_extended_prefix(&self.0)
    }
}

impl Drop for TempXmlFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn decode_schtasks_xml(bytes: &[u8]) -> String {
    if bytes.starts_with(&[0xFF, 0xFE]) {
        let units: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        let units: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    String::from_utf8_lossy(bytes).into_owned()
}

pub fn set_enabled(root: &Path, enabled: bool) -> Result<(), String> {
    if is_test_isolated() {
        return Ok(());
    }
    let command = format!("\"{}\"", strip_extended_prefix(&exe_path(root)));
    let path = crate::model::wide("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
    let name = crate::model::wide("Lumen");
    let mut key = null_mut();
    unsafe {
        let status = RegCreateKeyExW(
            HKEY_CURRENT_USER,
            path.as_ptr(),
            0,
            null(),
            0,
            KEY_SET_VALUE,
            null(),
            &mut key,
            null_mut(),
        );
        if status != 0 {
            return Err(format!("Cannot open login startup settings: {status}"));
        }
        let status = if enabled {
            let value = crate::model::wide(command);
            RegSetValueExW(
                key,
                name.as_ptr(),
                0,
                REG_SZ,
                value.as_ptr() as _,
                (value.len() * 2) as u32,
            )
        } else {
            RegDeleteValueW(key, name.as_ptr())
        };
        RegCloseKey(key);
        if status != 0 && !(status == ERROR_FILE_NOT_FOUND && !enabled) {
            return Err(format!("Cannot change login startup: {status}"));
        }
    }
    Ok(())
}

/// Runs before window creation to handle elevated Task Scheduler setup or
/// waiting for a restarting parent process. Returns `true` if handled and the
/// process should exit immediately.
pub fn dispatch() -> bool {
    let args: Vec<String> = std::env::args().collect();
    if let Some(pos) = args.iter().position(|a| a == "--wait-pid") {
        if let Some(pid_str) = args.get(pos + 1) {
            if let Ok(pid) = pid_str.parse::<u32>() {
                unsafe {
                    let h = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
                    if !h.is_null() {
                        WaitForSingleObject(h, 15_000);
                        CloseHandle(h);
                    }
                }
            }
        }
        return false;
    }
    if args.iter().any(|a| a == "--apply-fast-startup-enable") {
        let root = crate::model::root();
        let ok = apply_task_scheduler(&root, true).is_ok();
        std::process::exit(if ok { 0 } else { 1 });
    }
    if args.iter().any(|a| a == "--apply-fast-startup-disable") {
        let root = crate::model::root();
        let ok = apply_task_scheduler(&root, false).is_ok();
        std::process::exit(if ok { 0 } else { 1 });
    }
    false
}

pub fn has_fast_startup_task() -> bool {
    if is_test_isolated() {
        return false;
    }
    Command::new("schtasks.exe")
        .args(["/Query", "/TN", TASK_NAME])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .is_ok_and(|out| out.status.success())
}

fn task_xml_needs_migration(xml: &str, root: &Path) -> bool {
    let expected_wd = normalize_windows_dir(&strip_extended_prefix(root));
    let actual_wd =
        extract_xml_tag_text(xml, "WorkingDirectory").map(|s| normalize_windows_dir(&s));
    xml.contains("<RunLevel>HighestAvailable</RunLevel>")
        || !xml.contains("<DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>")
        || !xml.contains("<StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>")
        || !xml.contains("<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>")
        || actual_wd.as_deref() != Some(expected_wd.as_str())
}

fn needs_task_migration(root: &Path) -> bool {
    let Ok(out) = Command::new("schtasks.exe")
        .args(["/Query", "/TN", TASK_NAME, "/XML"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    else {
        return false;
    };
    if !out.status.success() {
        return false;
    }
    let xml = decode_schtasks_xml(&out.stdout);
    task_xml_needs_migration(&xml, root)
}

fn apply_task_scheduler(root: &Path, enabled: bool) -> Result<(), String> {
    if is_test_isolated() {
        return Ok(());
    }
    if enabled {
        let user_sid = unsafe { current_user_sid() };
        let xml = build_task_xml(&exe_path(root), root, user_sid.as_deref());
        let temp_xml = TempXmlFile::create_in(&std::env::temp_dir(), &xml)?;
        let xml_arg = temp_xml.path_arg();
        let out = Command::new("schtasks.exe")
            .args(["/Create", "/TN", TASK_NAME, "/XML", &xml_arg, "/F"])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map_err(|e| e.to_string())?;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
            let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
            return Err(if !stderr.is_empty() { stderr } else { stdout });
        }
        let _ = set_enabled(root, false);
        Ok(())
    } else {
        let out = Command::new("schtasks.exe")
            .args(["/Delete", "/TN", TASK_NAME, "/F"])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map_err(|e| e.to_string())?;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr);
            if has_fast_startup_task() {
                return Err(stderr.trim().to_string());
            }
        }
        Ok(())
    }
}

pub fn set_fast_startup_elevated(enabled: bool) -> Result<(), String> {
    if is_test_isolated() {
        return Ok(());
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let verb = crate::model::wide("runas");
    let file = crate::model::wide(exe);
    let param = crate::model::wide(if enabled {
        "--apply-fast-startup-enable"
    } else {
        "--apply-fast-startup-disable"
    });
    unsafe {
        let mut info: SHELLEXECUTEINFOW = zeroed();
        info.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_NOCLOSEPROCESS;
        info.lpVerb = verb.as_ptr();
        info.lpFile = file.as_ptr();
        info.lpParameters = param.as_ptr();
        info.nShow = SW_HIDE;
        if ShellExecuteExW(&mut info) == 0 {
            return Err("Administrator permission is required for Fast startup.".into());
        }
        if info.hProcess.is_null() {
            return Err("Could not monitor elevated startup helper.".into());
        }
        WaitForSingleObject(info.hProcess, 15_000);
        let mut code = 1u32;
        GetExitCodeProcess(info.hProcess, &mut code);
        CloseHandle(info.hProcess);
        if code == 0 {
            Ok(())
        } else {
            Err("Failed to update Task Scheduler startup task.".into())
        }
    }
}

pub fn restart_app() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    Command::new(exe)
        .arg("--wait-pid")
        .arg(std::process::id().to_string())
        .spawn()
        .map_err(|e| e.to_string())?;
    Ok(())
}

fn quote_win_arg(arg: &std::ffi::OsStr) -> String {
    let s = arg.to_string_lossy();
    if !s.is_empty() && !s.bytes().any(|b| matches!(b, b' ' | b'\t' | b'"')) {
        return s.into_owned();
    }
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    let mut backslashes = 0usize;
    for ch in s.chars() {
        if ch == '\\' {
            backslashes += 1;
        } else if ch == '"' {
            for _ in 0..(backslashes * 2 + 1) {
                out.push('\\');
            }
            out.push('"');
            backslashes = 0;
        } else {
            for _ in 0..backslashes {
                out.push('\\');
            }
            backslashes = 0;
            out.push(ch);
        }
    }
    for _ in 0..(backslashes * 2) {
        out.push('\\');
    }
    out.push('"');
    out
}

unsafe fn is_elevated() -> bool {
    let mut token: HANDLE = null_mut();
    if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 || token.is_null() {
        return false;
    }
    let mut elev: TOKEN_ELEVATION = zeroed();
    let mut len = 0u32;
    let ok = GetTokenInformation(
        token,
        TokenElevation,
        &mut elev as *mut _ as _,
        size_of::<TOKEN_ELEVATION>() as u32,
        &mut len,
    );
    CloseHandle(token);
    ok != 0 && elev.TokenIsElevated != 0
}

pub fn de_elevate_if_needed() -> bool {
    if is_test_isolated()
        || std::env::args().any(|a| matches!(a.as_str(), "--no-de-elevate" | "--quit" | "--smoke-test"))
    {
        return false;
    }
    unsafe {
        if !is_elevated() {
            return false;
        }
        let root = crate::model::root();
        if needs_task_migration(&root) {
            match apply_task_scheduler(&root, true) {
                Ok(()) => crate::logger::info(
                    "app",
                    "migrated Lumen startup task to hardened Task Scheduler 1.2 XML",
                ),
                Err(err) => crate::logger::warn(
                    "app",
                    format!("failed to migrate Lumen startup task: {err}"),
                ),
            }
        }
        let wait_started = std::time::Instant::now();
        let mut waited = false;
        let mut shell_hwnd = GetShellWindow();
        for _ in 0..19 {
            if !shell_hwnd.is_null() {
                break;
            }
            waited = true;
            std::thread::sleep(std::time::Duration::from_millis(250));
            shell_hwnd = GetShellWindow();
        }
        if shell_hwnd.is_null() {
            crate::logger::warn(
                "app",
                format!(
                    "de-elevation skipped: shell window unavailable after {}ms",
                    wait_started.elapsed().as_millis()
                ),
            );
            return false;
        }
        if waited {
            crate::logger::info(
                "app",
                format!(
                    "shell window became ready after {}ms",
                    wait_started.elapsed().as_millis()
                ),
            );
        }
        let mut shell_pid = 0u32;
        GetWindowThreadProcessId(shell_hwnd, &mut shell_pid);
        if shell_pid == 0 {
            crate::logger::warn(
                "app",
                format!(
                    "de-elevation failed (err={}); continuing elevated",
                    GetLastError()
                ),
            );
            return false;
        }
        let shell_proc = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, shell_pid);
        if shell_proc.is_null() {
            crate::logger::warn(
                "app",
                format!(
                    "de-elevation failed (err={}); continuing elevated",
                    GetLastError()
                ),
            );
            return false;
        }
        let mut shell_token: HANDLE = null_mut();
        if OpenProcessToken(shell_proc, TOKEN_DUPLICATE, &mut shell_token) == 0
            || shell_token.is_null()
        {
            let err = GetLastError();
            CloseHandle(shell_proc);
            crate::logger::warn(
                "app",
                format!("de-elevation failed (err={err}); continuing elevated"),
            );
            return false;
        }
        let mut primary_token: HANDLE = null_mut();
        let dup_ok = DuplicateTokenEx(
            shell_token,
            TOKEN_ASSIGN_PRIMARY
                | TOKEN_DUPLICATE
                | TOKEN_QUERY
                | TOKEN_ADJUST_DEFAULT
                | TOKEN_ADJUST_SESSIONID,
            null(),
            SecurityImpersonation,
            TokenPrimary,
            &mut primary_token,
        );
        if dup_ok == 0 || primary_token.is_null() {
            let err = GetLastError();
            CloseHandle(shell_token);
            CloseHandle(shell_proc);
            crate::logger::warn(
                "app",
                format!("de-elevation failed (err={err}); continuing elevated"),
            );
            return false;
        }

        let Ok(exe) = std::env::current_exe() else {
            CloseHandle(primary_token);
            CloseHandle(shell_token);
            CloseHandle(shell_proc);
            return false;
        };
        let mut cmd = quote_win_arg(exe.as_os_str());
        for arg in std::env::args_os().skip(1) {
            cmd.push(' ');
            cmd.push_str(&quote_win_arg(&arg));
        }
        cmd.push_str(" --no-de-elevate");
        let exe_w = crate::model::wide(strip_extended_prefix(&exe));
        let mut cmd_w = crate::model::wide(cmd);
        let cwd_clean = strip_extended_prefix(&root);
        let cwd_w = (!cwd_clean.is_empty()).then(|| crate::model::wide(&cwd_clean));
        let cwd_ptr = cwd_w.as_ref().map_or(null(), |w| w.as_ptr());
        let mut si: STARTUPINFOW = zeroed();
        si.cb = size_of::<STARTUPINFOW>() as u32;
        let mut pi: PROCESS_INFORMATION = zeroed();
        let created = CreateProcessWithTokenW(
            primary_token,
            0,
            exe_w.as_ptr(),
            cmd_w.as_mut_ptr(),
            0,
            null(),
            cwd_ptr,
            &si,
            &mut pi,
        );
        let err = if created == 0 { GetLastError() } else { 0 };
        if !pi.hThread.is_null() {
            CloseHandle(pi.hThread);
        }
        if !pi.hProcess.is_null() {
            CloseHandle(pi.hProcess);
        }
        CloseHandle(primary_token);
        CloseHandle(shell_token);
        CloseHandle(shell_proc);
        if created != 0 {
            crate::logger::info(
                "app",
                format!(
                    "elevated launch de-elevated to shell token (child_pid={})",
                    pi.dwProcessId
                ),
            );
            true
        } else {
            crate::logger::warn(
                "app",
                format!("de-elevation failed (err={err}); continuing elevated"),
            );
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_extended_prefix_handles_drive_and_unc_paths() {
        assert_eq!(
            strip_extended_prefix(Path::new(r"\\?\D:\Apps\Lumen\Lumen.exe")),
            r"D:\Apps\Lumen\Lumen.exe"
        );
        assert_eq!(
            strip_extended_prefix(Path::new(r"\\?\UNC\server\share\Lumen")),
            r"\\server\share\Lumen"
        );
        assert_eq!(
            strip_extended_prefix(Path::new(r"C:\Tools\Lumen")),
            r"C:\Tools\Lumen"
        );
    }

    #[test]
    fn task_xml_escapes_special_chars_and_includes_hardened_settings() {
        let cmd = Path::new(r#"\\?\C:\R&D <Team>\O'Neil's "App"\Lumen.exe"#);
        let wd = Path::new(r#"\\?\C:\R&D <Team>\O'Neil's "App""#);
        let xml = build_task_xml(cmd, wd, Some("S-1-5-21-100-200-300-1001"));

        assert!(!xml.contains(r"\\?\"));
        assert!(xml.contains("<?xml version=\"1.0\" encoding=\"UTF-16\"?>"));
        assert!(xml.contains("<Task version=\"1.2\" xmlns=\"http://schemas.microsoft.com/windows/2004/02/mit/task\">"));
        assert!(xml.contains("<LogonTrigger>"));
        assert!(xml.contains("<UserId>S-1-5-21-100-200-300-1001</UserId>"));
        assert!(xml.contains("<LogonType>InteractiveToken</LogonType>"));
        assert!(xml.contains("<RunLevel>LeastPrivilege</RunLevel>"));
        assert!(xml.contains("<DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>"));
        assert!(xml.contains("<StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>"));
        assert!(xml.contains("<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>"));
        assert!(xml.contains("<MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>"));
        assert!(xml.contains(
            "<Command>C:\\R&amp;D &lt;Team&gt;\\O&apos;Neil&apos;s &quot;App&quot;\\Lumen.exe</Command>"
        ));
        assert!(xml.contains(
            "<WorkingDirectory>C:\\R&amp;D &lt;Team&gt;\\O&apos;Neil&apos;s &quot;App&quot;</WorkingDirectory>"
        ));

        let xml_no_sid = build_task_xml(Path::new(r"C:\Lumen\Lumen.exe"), Path::new(r"C:\Lumen"), None);
        assert!(!xml_no_sid.contains("<UserId>"));
        assert!(xml_no_sid.contains("<LogonType>InteractiveToken</LogonType>"));
    }

    #[test]
    fn temp_xml_file_writes_utf16_bom_and_cleans_up_on_drop() {
        let dir = std::env::temp_dir().join(format!(
            "lumen-startup-xml-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let xml = build_task_xml(
            Path::new(r"\\?\C:\Lumen\Lumen.exe"),
            Path::new(r"\\?\C:\Lumen"),
            None,
        );
        let path = {
            let guard = TempXmlFile::create_in(&dir, &xml).unwrap();
            let p = guard.0.clone();
            assert!(p.is_file());
            assert!(!guard.path_arg().starts_with(r"\\?\"));
            let bytes = std::fs::read(&p).unwrap();
            assert!(bytes.starts_with(&[0xFF, 0xFE]));
            assert_eq!(decode_schtasks_xml(&bytes), xml);
            p
        };
        assert!(!path.exists(), "TempXmlFile Drop must delete temporary XML");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn current_user_sid_and_migration_detection_work() {
        let sid = unsafe { current_user_sid() };
        assert!(
            sid.as_deref().is_some_and(|s| s.starts_with("S-1-")),
            "expected valid current-process TokenUser SID, got {sid:?}"
        );
        let root = Path::new(r"C:\Apps\Lumen");
        let hardened = build_task_xml(&root.join("Lumen.exe"), root, sid.as_deref());
        assert!(!task_xml_needs_migration(&hardened, root));
        let legacy = hardened.replace("<RunLevel>LeastPrivilege</RunLevel>", "<RunLevel>HighestAvailable</RunLevel>");
        assert!(task_xml_needs_migration(&legacy, root));
        let on_battery = hardened.replace(
            "<DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>",
            "<DisallowStartIfOnBatteries>true</DisallowStartIfOnBatteries>",
        );
        assert!(task_xml_needs_migration(&on_battery, root));
    }

    #[test]
    fn working_directory_comparison_handles_prefixes_case_and_quotes() {
        let root = Path::new(r#"C:\R&D\Lumen"#);
        let xml = build_task_xml(&root.join("Lumen.exe"), root, None);
        assert!(!task_xml_needs_migration(&xml, root));

        // Prefix collision: existing task points to C:\R&D\Lumen2 while root is C:\R&D\Lumen.
        let prefix_other = xml.replace(
            "<WorkingDirectory>C:\\R&amp;D\\Lumen</WorkingDirectory>",
            "<WorkingDirectory>C:\\R&amp;D\\Lumen2</WorkingDirectory>",
        );
        assert!(
            task_xml_needs_migration(&prefix_other, root),
            "prefix-similar WorkingDirectory must trigger migration"
        );

        // Case-insensitive match and trailing slash normalization.
        let diff_case = xml.replace(
            "<WorkingDirectory>C:\\R&amp;D\\Lumen</WorkingDirectory>",
            "<WorkingDirectory>c:\\r&amp;d\\lumen\\</WorkingDirectory>",
        );
        assert!(!task_xml_needs_migration(&diff_case, root));

        // Paths with apostrophes and quotes (both escaped and unescaped as exported by schtasks).
        let quoted_root = Path::new(r#"C:\O'Neil's "Portable" & Apps\Lumen"#);
        let quoted_xml = build_task_xml(&quoted_root.join("Lumen.exe"), quoted_root, None);
        assert!(!task_xml_needs_migration(&quoted_xml, quoted_root));

        let unescaped_quotes_xml = quoted_xml
            .replace("&apos;", "'")
            .replace("&quot;", "\"");
        assert!(
            !task_xml_needs_migration(&unescaped_quotes_xml, quoted_root),
            "unescaped quotes/apostrophes in Task Scheduler export must still match"
        );

        let wrong_quoted_xml = quoted_xml.replace(
            "Portable",
            "Other",
        );
        assert!(task_xml_needs_migration(&wrong_quoted_xml, quoted_root));
    }
}
