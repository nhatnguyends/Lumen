#![allow(dead_code)]

use crate::model::{wide, Item};
use std::{
    mem::size_of,
    path::PathBuf,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{GetLastError, GlobalFree, HANDLE, HWND, LPARAM, POINT, S_FALSE, S_OK, WPARAM},
    System::{
        Com::{CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_APARTMENTTHREADED},
        DataExchange::{
            CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW,
            SetClipboardData,
        },
        Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE, GMEM_ZEROINIT},
    },
    UI::{
        Shell::{
            Common::ITEMIDLIST, FOLDERID_RecycleBinFolder, SHChangeNotification_Lock,
            SHChangeNotification_Unlock, SHChangeNotifyDeregister, SHChangeNotifyEntry,
            SHChangeNotifyRegister, SHFileOperationW, SHGetKnownFolderIDList, SHParseDisplayName,
            SHQueryRecycleBinW, ShellExecuteExW, ShellExecuteW, DROPFILES, FOF_ALLOWUNDO,
            FOF_WANTNUKEWARNING, FO_DELETE, SEE_MASK_FLAG_NO_UI, SEE_MASK_IDLIST,
            SEE_MASK_INVOKEIDLIST, SHCNE_ALLEVENTS, SHCNE_FREESPACE, SHCNRF_InterruptLevel,
            SHCNRF_NewDelivery, SHCNRF_ShellLevel, SHELLEXECUTEINFOW, SHFILEOPSTRUCTW,
            SHQUERYRBINFO,
        },
        WindowsAndMessaging::{IsWindow, SW_SHOWNORMAL},
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ClipboardMode {
    Copy,
    Cut,
}

pub(super) fn normalize_local_path(target: &str) -> Option<String> {
    if target.is_empty() || std::fs::symlink_metadata(target).is_err() {
        return None;
    }
    let abs = std::path::absolute(target).unwrap_or_else(|_| PathBuf::from(target));
    let clean = abs.to_string_lossy();
    let normalized = if let Some(unc) = clean.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else {
        clean.strip_prefix(r"\\?\").unwrap_or(&clean).to_owned()
    };
    Some(normalized)
}

pub(super) fn is_local_file_item(item: &Item) -> bool {
    item.kind != "shell" && item.kind != "aumid" && normalize_local_path(&item.target).is_some()
}

pub(super) fn build_shfileop_from_list(paths: &[String]) -> Vec<u16> {
    let mut wide_list = Vec::new();
    for path in paths {
        wide_list.extend(wide(path));
    }
    wide_list.push(0);
    wide_list
}

pub(super) fn build_hdrop_bytes_many(paths: &[String]) -> Vec<u8> {
    let mut wide_list = build_shfileop_from_list(paths);
    if wide_list.len() < 2 && paths.is_empty() {
        wide_list.push(0);
    }
    let header_bytes = size_of::<DROPFILES>();
    let mut bytes = vec![0u8; header_bytes + wide_list.len() * 2];
    unsafe {
        let df = DROPFILES {
            pFiles: header_bytes as u32,
            pt: POINT { x: 0, y: 0 },
            fNC: 0,
            fWide: 1,
        };
        std::ptr::write_unaligned(bytes.as_mut_ptr() as *mut DROPFILES, df);
        std::ptr::copy_nonoverlapping(
            wide_list.as_ptr() as *const u8,
            bytes.as_mut_ptr().add(header_bytes),
            wide_list.len() * 2,
        );
    }
    bytes
}

pub(super) fn build_drop_effect_bytes(mode: ClipboardMode) -> [u8; 4] {
    const DROPEFFECT_COPY: u32 = 1;
    const DROPEFFECT_MOVE: u32 = 2;
    match mode {
        ClipboardMode::Copy => DROPEFFECT_COPY.to_le_bytes(),
        ClipboardMode::Cut => DROPEFFECT_MOVE.to_le_bytes(),
    }
}

unsafe fn set_clipboard_bytes(format: u32, bytes: &[u8]) -> bool {
    let hmem = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, bytes.len());
    if hmem.is_null() {
        return false;
    }
    let ptr = GlobalLock(hmem) as *mut u8;
    if ptr.is_null() {
        GlobalFree(hmem);
        return false;
    }
    std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len());
    GlobalUnlock(hmem);
    if SetClipboardData(format, hmem).is_null() {
        GlobalFree(hmem);
        return false;
    }
    true
}

pub(super) unsafe fn copy_paths_to_clipboard(
    hwnd: HWND,
    paths: &[String],
    mode: ClipboardMode,
) -> bool {
    const CF_UNICODETEXT: u32 = 13;
    const CF_HDROP: u32 = 15;
    if paths.is_empty() || OpenClipboard(hwnd) == 0 {
        return false;
    }
    EmptyClipboard();
    let hdrop_ok = set_clipboard_bytes(CF_HDROP, &build_hdrop_bytes_many(paths));
    let drop_effect_fmt = RegisterClipboardFormatW(wide("Preferred DropEffect").as_ptr());
    if drop_effect_fmt != 0 {
        let effect = build_drop_effect_bytes(mode);
        let _ = set_clipboard_bytes(drop_effect_fmt, &effect);
    }
    let joined = paths.join("\r\n");
    let wide_text = wide(&joined);
    let text_bytes =
        std::slice::from_raw_parts(wide_text.as_ptr() as *const u8, wide_text.len() * 2);
    let text_ok = set_clipboard_bytes(CF_UNICODETEXT, text_bytes);
    CloseClipboard();
    hdrop_ok || text_ok
}

pub(super) unsafe fn delete_paths_via_shell(
    hwnd: HWND,
    paths: &[String],
    permanent: bool,
) -> Result<bool, i32> {
    if paths.is_empty() {
        return Ok(false);
    }
    let p_from = build_shfileop_from_list(paths);
    let mut op: SHFILEOPSTRUCTW = std::mem::zeroed();
    op.hwnd = hwnd;
    op.wFunc = FO_DELETE;
    op.pFrom = p_from.as_ptr();
    op.pTo = null();
    op.fFlags = if permanent {
        0
    } else {
        (FOF_ALLOWUNDO | FOF_WANTNUKEWARNING) as u16
    };
    let res = SHFileOperationW(&mut op);
    if res == 0 {
        Ok(op.fAnyOperationsAborted != 0)
    } else {
        Err(res)
    }
}

pub(super) unsafe fn reveal_item_location(hwnd: HWND, target: &str) -> Result<(), isize> {
    let Some(clean_path) = normalize_local_path(target) else {
        return Err(0);
    };
    let args = format!("/select,\"{clean_path}\"");
    let res = ShellExecuteW(
        hwnd,
        wide("open").as_ptr(),
        wide("explorer.exe").as_ptr(),
        wide(&args).as_ptr(),
        null(),
        SW_SHOWNORMAL,
    ) as isize;
    if res > 32 {
        Ok(())
    } else {
        Err(res)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum PropertiesTarget {
    Path(String),
    Shell(String),
}

pub(super) fn resolve_properties_target(item: &Item) -> Option<PropertiesTarget> {
    if is_local_file_item(item) {
        normalize_local_path(&item.target).map(PropertiesTarget::Path)
    } else if item.kind == "shell" && item.target.starts_with("shell:") {
        Some(PropertiesTarget::Shell(item.target.clone()))
    } else {
        None
    }
}

pub(super) fn supports_properties(item: &Item) -> bool {
    resolve_properties_target(item).is_some()
}

struct ComInitGuard(bool);

impl ComInitGuard {
    unsafe fn init_apartment() -> Self {
        let hr = CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32);
        Self(hr == S_OK || hr == S_FALSE)
    }
}

impl Drop for ComInitGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe {
                CoUninitialize();
            }
        }
    }
}

struct PidlGuard(*mut ITEMIDLIST);

impl Drop for PidlGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                CoTaskMemFree(self.0 as _);
            }
            self.0 = null_mut();
        }
    }
}

pub(super) unsafe fn open_item_properties(hwnd: HWND, item: &Item) -> Result<(), u32> {
    let _ = hwnd;
    let Some(target) = resolve_properties_target(item) else {
        return Err(0);
    };
    let _com = ComInitGuard::init_apartment();
    let verb = wide("properties");
    let mut info: SHELLEXECUTEINFOW = std::mem::zeroed();
    info.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
    // Open the Windows Properties sheet as an independent foreground window so it is not
    // trapped behind the desktop-layer / Progman owner z-order.
    info.hwnd = null_mut();
    info.lpVerb = verb.as_ptr();
    info.nShow = SW_SHOWNORMAL;

    let _wide_path: Vec<u16>;
    let mut _pidl_guard = PidlGuard(null_mut());

    match target {
        PropertiesTarget::Path(path) => {
            _wide_path = wide(&path);
            info.fMask = SEE_MASK_INVOKEIDLIST | SEE_MASK_FLAG_NO_UI;
            info.lpFile = _wide_path.as_ptr();
        }
        PropertiesTarget::Shell(shell_uri) => {
            let wide_shell = wide(&shell_uri);
            let mut pidl: *mut ITEMIDLIST = null_mut();
            let hr = SHParseDisplayName(wide_shell.as_ptr(), null_mut(), &mut pidl, 0, null_mut());
            _pidl_guard = PidlGuard(pidl);
            if hr < 0 || pidl.is_null() {
                return Err(0);
            }
            info.fMask = SEE_MASK_INVOKEIDLIST | SEE_MASK_IDLIST | SEE_MASK_FLAG_NO_UI;
            info.lpIDList = pidl as _;
        }
    }

    if ShellExecuteExW(&mut info) != 0 {
        Ok(())
    } else {
        Err(GetLastError())
    }
}

pub(super) fn parse_recycle_bin_query(hr: i32, num_items: i64, size_bytes: i64) -> Option<bool> {
    if hr < 0 {
        None
    } else {
        Some(num_items > 0 || size_bytes > 0)
    }
}

pub(super) unsafe fn query_recycle_bin_full() -> Option<bool> {
    let _com = ComInitGuard::init_apartment();
    let mut info: SHQUERYRBINFO = std::mem::zeroed();
    info.cbSize = size_of::<SHQUERYRBINFO>() as u32;
    let hr = SHQueryRecycleBinW(null(), &mut info);
    parse_recycle_bin_query(hr, info.i64NumItems, info.i64Size)
}

pub(super) struct RecycleBinWatch {
    reg_id: u32,
}

impl RecycleBinWatch {
    pub(super) unsafe fn register(hwnd: HWND, msg: u32) -> Option<Self> {
        if hwnd.is_null() || IsWindow(hwnd) == 0 {
            return None;
        }
        let _com = ComInitGuard::init_apartment();
        let mut pidl: *mut ITEMIDLIST = null_mut();
        let hr = SHGetKnownFolderIDList(&FOLDERID_RecycleBinFolder, 0, null_mut(), &mut pidl);
        let _pidl_guard = PidlGuard(pidl);
        if hr < 0 || pidl.is_null() {
            return None;
        }
        let entry = SHChangeNotifyEntry {
            pidl,
            fRecursive: 1,
        };
        let reg_id = SHChangeNotifyRegister(
            hwnd,
            SHCNRF_ShellLevel | SHCNRF_InterruptLevel | SHCNRF_NewDelivery,
            (SHCNE_ALLEVENTS & !SHCNE_FREESPACE) as i32,
            msg,
            1,
            &entry,
        );
        if reg_id == 0 {
            None
        } else {
            Some(Self { reg_id })
        }
    }

    pub(super) unsafe fn acknowledge(wparam: WPARAM, lparam: LPARAM) {
        if wparam == 0 {
            return;
        }
        let mut pidls: *mut *mut ITEMIDLIST = null_mut();
        let mut event: i32 = 0;
        let lock =
            SHChangeNotification_Lock(wparam as HANDLE, lparam as u32, &mut pidls, &mut event);
        if !lock.is_null() {
            SHChangeNotification_Unlock(lock);
        }
    }
}

impl Drop for RecycleBinWatch {
    fn drop(&mut self) {
        if self.reg_id != 0 {
            unsafe {
                SHChangeNotifyDeregister(self.reg_id);
            }
            self.reg_id = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_item(target: &str, kind: &str) -> Item {
        Item {
            id: "id".into(),
            name: "Item".into(),
            target: target.into(),
            kind: kind.into(),
            args: None,
            cwd: None,
            icon_source: None,
            icon: None,
            icon_empty: None,
            icon_full: None,
            group: None,
            catalog: false,
        }
    }

    #[test]
    fn normalize_local_path_handles_existing_relative_and_virtual_targets() {
        let manifest = std::env::var("CARGO_MANIFEST_DIR").unwrap();
        let normalized =
            normalize_local_path(&manifest).expect("existing directory should normalize");
        assert!(!normalized.starts_with(r"\\?\"));
        assert!(std::path::Path::new(&normalized).exists());
        assert_eq!(normalize_local_path("shell:RecycleBinFolder"), None);
        assert_eq!(normalize_local_path(""), None);
        assert_eq!(
            normalize_local_path(r"Z:\definitely-nonexistent-lumen-test-path\missing.exe"),
            None
        );

        let relative = normalize_local_path(".").expect("relative path should resolve");
        assert!(std::path::Path::new(&relative).is_absolute());
        assert!(!relative.starts_with(r"\\?\"));

        let dir = std::env::temp_dir().join(format!(
            "lumen-shell-ops-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("real.txt");
        let link = dir.join("link.txt");
        std::fs::write(&target, b"hello").unwrap();
        if std::os::windows::fs::symlink_file(&target, &link).is_ok() {
            let norm_link = normalize_local_path(&link.to_string_lossy()).unwrap();
            assert_eq!(
                std::path::Path::new(&norm_link).file_name().unwrap(),
                "link.txt",
                "normalize_local_path must not dereference symlinks"
            );
        }

        // Unprivileged Windows directory junction: normalize_local_path must preserve junction path.
        let target_dir = dir.join("real_dir");
        let junction_dir = dir.join("junction_dir");
        std::fs::create_dir_all(&target_dir).unwrap();
        let status = std::process::Command::new("cmd")
            .args([
                "/c",
                "mklink",
                "/J",
                &junction_dir.to_string_lossy(),
                &target_dir.to_string_lossy(),
            ])
            .status();
        if status.is_ok_and(|s| s.success()) {
            let norm_junc = normalize_local_path(&junction_dir.to_string_lossy())
                .expect("directory junction should normalize");
            assert_eq!(
                std::path::Path::new(&norm_junc).file_name().unwrap(),
                "junction_dir",
                "normalize_local_path must not dereference directory junctions"
            );
            assert!(is_local_file_item(&test_item(&norm_junc, "folder")));
        }
        let _ = std::fs::remove_dir(&junction_dir);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn is_local_file_item_excludes_virtual_and_store_items() {
        assert!(!is_local_file_item(&test_item(
            "shell:RecycleBinFolder",
            "shell"
        )));
        assert!(!is_local_file_item(&test_item(
            "shell:MyComputerFolder",
            "shell"
        )));
        assert!(!is_local_file_item(&test_item(
            "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App",
            "aumid"
        )));
        let manifest = std::env::var("CARGO_MANIFEST_DIR").unwrap();
        assert!(is_local_file_item(&test_item(&manifest, "folder")));
    }

    #[test]
    fn build_hdrop_bytes_many_sets_wide_header_and_double_null_paths() {
        for paths in [
            vec![r"C:\Tools\App.exe".to_string()],
            vec![
                r"C:\Tools\App.exe".to_string(),
                r"C:\Docs\Notes.txt".to_string(),
            ],
        ] {
            let bytes = build_hdrop_bytes_many(&paths);
            let header_size = size_of::<DROPFILES>();
            assert!(bytes.len() > header_size);
            unsafe {
                let df = std::ptr::read_unaligned(bytes.as_ptr() as *const DROPFILES);
                let p_files = df.pFiles;
                let f_wide = df.fWide;
                assert_eq!(p_files, header_size as u32);
                assert_eq!(f_wide, 1);
            }
            let wide_tail: Vec<u16> = bytes[header_size..]
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect();
            let mut expected = Vec::new();
            for p in &paths {
                expected.extend(wide(p));
            }
            expected.push(0);
            assert_eq!(wide_tail, expected);
            assert!(wide_tail.ends_with(&[0, 0]));
        }
    }

    #[test]
    fn build_drop_effect_bytes_matches_win32_dropeffect_constants() {
        assert_eq!(build_drop_effect_bytes(ClipboardMode::Copy), 1u32.to_le_bytes());
        assert_eq!(build_drop_effect_bytes(ClipboardMode::Cut), 2u32.to_le_bytes());
    }

    #[test]
    fn build_shfileop_from_list_double_null_terminates_multiple_paths() {
        let list = build_shfileop_from_list(&[
            r"C:\One.txt".into(),
            r"C:\Two.txt".into(),
        ]);
        let mut expected = wide(r"C:\One.txt");
        expected.extend(wide(r"C:\Two.txt"));
        expected.push(0);
        assert_eq!(list, expected);
        assert!(list.ends_with(&[0, 0]));
    }

    #[test]
    fn resolve_properties_target_and_supports_properties_cover_local_and_virtual_items() {
        let dir = std::env::temp_dir().join(format!(
            "lumen-shell-props-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let folder = dir.join("SampleFolder");
        std::fs::create_dir_all(&folder).unwrap();

        let exe_path = dir.join("SampleApp.exe");
        let lnk_path = dir.join("SampleShortcut.lnk");
        let url_path = dir.join("SampleBookmark.url");
        std::fs::write(&exe_path, b"").unwrap();
        std::fs::write(&lnk_path, b"").unwrap();
        std::fs::write(&url_path, b"[InternetShortcut]\r\nURL=https://example.com\r\n").unwrap();

        for (path, kind) in [
            (&exe_path, "app"),
            (&exe_path, "file"),
            (&lnk_path, "file"),
            (&url_path, "url"),
            (&url_path, "file"),
            (&folder, "folder"),
        ] {
            let raw = path.to_string_lossy().to_string();
            let item = test_item(&raw, kind);
            let expected = normalize_local_path(&raw).unwrap();
            assert_eq!(
                resolve_properties_target(&item),
                Some(PropertiesTarget::Path(expected)),
                "expected local path target for kind={kind} path={raw}"
            );
            assert!(supports_properties(&item));
        }

        for shell_uri in ["shell:RecycleBinFolder", "shell:MyComputerFolder"] {
            let item = test_item(shell_uri, "shell");
            assert_eq!(
                resolve_properties_target(&item),
                Some(PropertiesTarget::Shell(shell_uri.to_string()))
            );
            assert!(supports_properties(&item));
        }

        for (target, kind) in [
            ("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App", "aumid"),
            ("https://example.com", "url"),
            ("http://localhost:8080/app", "url"),
            (r"Z:\definitely-nonexistent-lumen-test-path\missing.exe", "app"),
            (r"Z:\definitely-nonexistent-lumen-test-path\missing.lnk", "file"),
            (r"Z:\definitely-nonexistent-lumen-test-path\missing_dir", "folder"),
            ("", "file"),
            ("RecycleBinFolder", "shell"),
            ("shell:RecycleBinFolder", "file"),
        ] {
            let item = test_item(target, kind);
            assert_eq!(
                resolve_properties_target(&item),
                None,
                "expected None for kind={kind} target={target}"
            );
            assert!(!supports_properties(&item));
            assert_eq!(
                unsafe { open_item_properties(null_mut(), &item) },
                Err(0),
                "unsupported target must return Err(0) without invoking ShellExecuteExW"
            );
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parse_recycle_bin_query_handles_items_zero_byte_files_empty_and_errors() {
        assert_eq!(parse_recycle_bin_query(S_OK, 3, 1024), Some(true));
        assert_eq!(parse_recycle_bin_query(S_OK, 1, 0), Some(true));
        assert_eq!(parse_recycle_bin_query(S_OK, 0, 512), Some(true));
        assert_eq!(parse_recycle_bin_query(S_OK, 0, 0), Some(false));
        assert_eq!(parse_recycle_bin_query(-2147467259, 5, 100), None);
        assert_eq!(parse_recycle_bin_query(-1, 0, 0), None);
    }
}
