//! Sticky Notes shares the dock's UI thread, wallpaper source and compositor.
mod editor;
mod icons;
mod layout;
mod lenses;
pub mod model;
mod popout;
mod richtext;
mod settings;
mod theme;
mod typography;
use crate::{
    compositor::{Buffer, WindowShadow},
    glass::Glass,
    model::wide,
    render::Canvas,
};
use std::{
    cell::RefCell,
    mem::{size_of, zeroed},
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    rc::Rc,
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{Controls::WM_MOUSELEAVE, HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};
fn image_delete_rect(r: [f32; 4]) -> [f32; 4] {
    [r[2] - 24., r[1] + 4., r[2] - 4., r[1] + 24.]
}
unsafe fn compute_image_rects(
    note: &model::Note,
    card_rect: [f32; 4],
    type_scale: &typography::Metrics,
    typography: &mut typography::Typography,
    image_cache: &std::collections::HashMap<String, (u32, u32, crate::render::Image)>,
    dpi: f32,
) -> Vec<[f32; 4]> {
    if note.images.is_empty() {
        return vec![];
    }
    let content_x = card_rect[0] + type_scale.left;
    let text_w = (card_rect[2] - content_x - 16.).max(type_scale.body);
    let (text_empty, lines) =
        richtext::wrap_note(note, text_w, dpi, type_scale.body, typography);
    let text_lines = if text_empty { 0 } else { lines.len() };
    let mut img_y = card_rect[1]
        + type_scale.top
        + (text_lines as f32) * type_scale.leading
        + if text_empty { 0. } else { 6. };
    let mut rects = Vec::with_capacity(note.images.len());
    for name in &note.images {
        if let Some((iw, ih, _)) = image_cache.get(name) {
            if *iw > 0 {
                let scaled_h = (*ih as f32 / *iw as f32) * text_w;
                rects.push([content_x, img_y, content_x + text_w, img_y + scaled_h]);
                img_y += scaled_h + 6.;
                continue;
            }
        }
        rects.push([0., 0., 0., 0.]);
    }
    rects
}
const CLASS: &str = "LumenNativeNotesBoard";
const EVENTS: u32 = WM_APP + 101;
const KEY: u32 = WM_APP + 102;
const REDRAW: u32 = WM_APP + 103;
const EDITOR_HOVER: u32 = WM_APP + 105;
const EDITOR_FOCUS: u32 = WM_APP + 107;
const SAVE: usize = 101;
const ANIMATE: usize = 102;
#[derive(Clone, Debug, PartialEq)]
enum Action {
    New,
    Search,
    Clear,
    Undo,
    Done,
    Settings,
    Hide,
    Folder,
    Card(String),
    PopOut(String),
    Pin(String),
    Color(String),
    Delete(String),
    PickColor(String, usize),
}
struct ImageDrag {
    note_id: String,
    index: usize,
    start: [f32; 2],
    current: [f32; 2],
    active: bool,
}
struct State {
    hwnd: HWND,
    root: PathBuf,
    board: model::Board,
    glass: Rc<RefCell<Glass>>,
    dpi: f32,
    frame: Option<Buffer>,
    background: Option<Buffer>,
    header_base: Option<Buffer>,
    list_base: Option<Buffer>,
    background_key: String,
    header_base_key: String,
    bg_ink: Option<(u32, u32)>,
    paint_scroll: Option<f32>,
    shadow: Option<WindowShadow>,
    overlay: Option<(String, crate::render::Image)>,
    editor: Option<editor::Editor>,
    edit_order: Option<Vec<String>>,
    palette_note: Option<String>,
    events: editor::Events,
    query: String,
    undo: Option<model::Note>,
    settings: Option<crate::settings_ui::Host>,
    local_glass: Option<Rc<RefCell<Glass>>>,
    pressed: Option<Action>,
    hover: Option<Action>,
    card_hovers: std::collections::HashMap<String, crate::motion::Tween>,
    editor_hovered: bool,
    scroll: crate::motion::SmoothScroll,
    scroll_clock: Option<crate::motion::FrameClock>,
    frame_queued: bool,
    started: std::time::Instant,
    moving: bool,
    resizing: bool,
    scrollbar_drag: Option<f32>,
    scrollbar_visible: bool,
    smoke: bool,
    dirty: bool,
    sync_peers: bool,
    dirty_since: Option<std::time::Instant>,
    status: String,
    ink: Option<u32>,
    typography: typography::Typography,
    button_lenses: lenses::Lenses,
    image_cache: std::collections::HashMap<String, (u32, u32, crate::render::Image)>,
    card_cache: std::collections::HashMap<String, (String, crate::render::Image)>,
    rich_raster: Option<editor::RichEditRasterizer>,
    text_cache: std::collections::HashMap<String, (String, crate::render::Image)>,
    layout_cache: Option<(u64, Vec<(String, [f32; 4])>, f32)>,
    selected_image: Option<(String, usize)>,
    image_drag: Option<ImageDrag>,
    last_opened_folder: Option<PathBuf>,
}
pub struct Host {
    state: Box<RefCell<State>>,
}
pub fn should_open(root: &Path) -> bool {
    model::Board::load(root).is_ok_and(|b| b.open)
}
pub unsafe fn register(name: &str, proc: WNDPROC) {
    let name = wide(name);
    let class = WNDCLASSW {
        style: CS_DBLCLKS,
        lpfnWndProc: proc,
        hInstance: GetModuleHandleW(null()),
        lpszClassName: name.as_ptr(),
        hCursor: LoadCursorW(null_mut(), IDC_ARROW),
        ..zeroed()
    };
    RegisterClassW(&class);
}
pub fn point(l: LPARAM) -> [f32; 2] {
    [(l as u16 as i16) as f32, ((l >> 16) as u16 as i16) as f32]
}
/// Clamp only to the selected monitor's work area; negative desktop coordinates
/// are valid. Do not force every restored widget onto the primary display.
fn restored_bounds(position: [i32; 2], size: [i32; 2], work: RECT) -> RECT {
    let width = size[0]
        .max(1)
        .min(work.right.saturating_sub(work.left).max(1));
    let height = size[1]
        .max(1)
        .min(work.bottom.saturating_sub(work.top).max(1));
    let left = position[0].clamp(work.left, work.right.saturating_sub(width).max(work.left));
    let top = position[1].clamp(work.top, work.bottom.saturating_sub(height).max(work.top));
    RECT {
        left,
        top,
        right: left.saturating_add(width),
        bottom: top.saturating_add(height),
    }
}
pub fn rgb(r: u8, g: u8, b: u8) -> u32 {
    r as u32 | ((g as u32) << 8) | ((b as u32) << 16)
}
pub unsafe fn window_text(hwnd: HWND) -> String {
    let n = GetWindowTextLengthW(hwnd).max(0) as usize;
    let mut text = vec![0u16; n + 1];
    let n = GetWindowTextW(hwnd, text.as_mut_ptr(), text.len() as i32).max(0) as usize;
    String::from_utf16_lossy(&text[..n])
}
/// Only messages already delivered to this process are examined. No input hook.
pub unsafe fn translate(msg: &MSG) -> bool {
    if msg.message != WM_KEYDOWN {
        return false;
    }
    let root = GetAncestor(msg.hwnd, GA_ROOT);
    let mut class = [0u16; 80];
    let n = GetClassNameW(root, class.as_mut_ptr(), 80);
    let class = String::from_utf16_lossy(&class[..n.max(0) as usize]);
    if class == popout::CLASS {
        let ctrl = GetKeyState(VK_CONTROL as i32) < 0;
        if msg.wParam == VK_ESCAPE as usize
            || ctrl && matches!(msg.wParam, 0x4e | 0x57 | 0x42 | 0x49 | 0x55 | 0x53)
        {
            SendMessageW(root, KEY, msg.wParam, 0);
            return true;
        }
        return false;
    }
    if class != CLASS && class != "LumenNativeNotesEditor" {
        return false;
    }
    let ctrl = GetKeyState(VK_CONTROL as i32) < 0;
    if msg.wParam == VK_ESCAPE as usize
        || ctrl && matches!(msg.wParam, 0x4e | 0x46 | 0x57 | 0x42 | 0x49 | 0x55 | 0x53)
    {
        // New/find always belong to the board, including while editing a note.
        let parent = GetParent(msg.hwnd);
        let mut name = [0u16; 80];
        let len = GetClassNameW(parent, name.as_mut_ptr(), 80).max(0) as usize;
        let inline = String::from_utf16_lossy(&name[..len]) == "LumenNativeNotesEditor";
        let dest = if inline && !matches!(msg.wParam, 0x4e | 0x46) {
            parent
        } else {
            root
        };
        SendMessageW(dest, KEY, msg.wParam, 0);
        return true;
    }
    false
}
impl Host {
    pub unsafe fn create(
        root: &Path,
        glass: Rc<RefCell<Glass>>,
        inspect: bool,
        smoke: bool,
    ) -> Result<Self, String> {
        let board = model::Board::load(root)?;
        register(CLASS, Some(proc));
        let dpi = GetDpiForSystem() as f32 / 96.;
        let mut s = Box::new(RefCell::new(State {
            hwnd: null_mut(),
            root: root.into(),
            board,
            glass,
            dpi,
            frame: None,
            background: None,
            header_base: None,
            list_base: None,
            background_key: String::new(),
            header_base_key: String::new(),
            bg_ink: None,
            paint_scroll: None,
            shadow: None,
            overlay: None,
            editor: None,
            edit_order: None,
            palette_note: None,
            events: Rc::new(RefCell::new(vec![])),
            query: String::new(),
            undo: None,
            settings: None,
            local_glass: None,
            pressed: None,
            hover: None,
            card_hovers: Default::default(),
            editor_hovered: false,
            scroll: Default::default(),
            scroll_clock: None,
            frame_queued: false,
            started: std::time::Instant::now(),
            moving: false,
            resizing: false,
            scrollbar_drag: None,
            scrollbar_visible: false,
            smoke,
            dirty: false,
            sync_peers: false,
            dirty_since: None,
            status: String::new(),
            ink: None,
            typography: Default::default(),
            button_lenses: Default::default(),
            image_cache: Default::default(),
            card_cache: Default::default(),
            rich_raster: None,
            text_cache: Default::default(),
            layout_cache: None,
            selected_image: None,
            image_drag: None,
            last_opened_folder: None,
        }));
        let (size, pos) = {
            let state = s.borrow();
            (state.board.size, state.board.position.unwrap_or([160, 120]))
        };
        let [w, h] = size.map(|v| (v as f32 * dpi).round() as i32);
        let requested = RECT {
            left: pos[0],
            top: pos[1],
            right: pos[0].saturating_add(w),
            bottom: pos[1].saturating_add(h),
        };
        let monitor = MonitorFromRect(&requested, MONITOR_DEFAULTTONEAREST);
        let mut info: MONITORINFO = zeroed();
        info.cbSize = size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(monitor, &mut info) == 0
            || info.rcWork.right <= info.rcWork.left
            || info.rcWork.bottom <= info.rcWork.top
        {
            return Err("Cannot resolve an active monitor work area for Sticky Notes".into());
        }
        let r = restored_bounds(pos, [w, h], info.rcWork);
        let w = r.right - r.left;
        let h = r.bottom - r.top;
        let hwnd = CreateWindowExW(
            crate::gpu::window_ex_style()
                | if inspect {
                    WS_EX_APPWINDOW
                } else {
                    WS_EX_TOOLWINDOW
                },
            wide(CLASS).as_ptr(),
            wide("Lumen · Sticky Notes").as_ptr(),
            WS_POPUP | WS_THICKFRAME,
            r.left,
            r.top,
            w,
            h,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null()),
            s.as_mut() as *mut _ as _,
        );
        if hwnd.is_null() {
            return Err(std::io::Error::last_os_error().to_string());
        }
        SetWindowTextW(hwnd, wide("Lumen · Sticky Notes").as_ptr());
        windows_sys::Win32::UI::Shell::DragAcceptFiles(hwnd, 1);
        let (live_dpi, _) = crate::geometry::clamp_window_to_work(
            hwnd,
            [model::MIN_SIZE, model::MIN_SIZE],
            dpi,
        );
        {
            let mut state = s.borrow_mut();
            state.hwnd = hwnd;
            state.dpi = live_dpi;
            // Keep the actual restored geometry for the next normal save.
            state.bounds();
            state.shadow = WindowShadow::new(hwnd);
            state.update_local_blur();
        }
        popout::register_board(hwnd, root.to_path_buf());
        if !smoke && !crate::multi_monitor::is_duplicate(hwnd) {
            if model::config_dir(root).join("native-notes.json").exists() {
                if let Err(e) = s.borrow().board.sync_notes_folder(root) {
                    crate::logger::warn("notes", format!("failed syncing notes folder: {e}"));
                }
            }
            let popouts: Vec<model::Note> = s
                .borrow()
                .board
                .notes
                .iter()
                .filter(|n| n.popout.as_ref().is_some_and(|p| p.open))
                .cloned()
                .collect();
            for note in popouts {
                if let Err(e) = popout::open(root, note, None, inspect, smoke) {
                    crate::logger::warn("notes", format!("failed restoring floating note: {e}"));
                }
            }
        }
        println!(
            "native-notes-ready notes={} pid={}",
            s.borrow().board.notes.len(),
            std::process::id()
        );
        Ok(Self { state: s })
    }
    pub unsafe fn show(&mut self) {
        let mut s = self.state.borrow_mut();
        if s.shadow.is_none() {
            s.shadow = WindowShadow::new(s.hwnd);
        }
        let is_dup = crate::multi_monitor::is_duplicate(s.hwnd);
        if !is_dup {
            s.board.open = true;
        }
        ShowWindow(
            s.hwnd,
            if crate::desktop_layer::contains(s.hwnd) {
                SW_SHOWNOACTIVATE
            } else {
                SW_SHOW
            },
        );
        s.apply_floating();
        if !crate::desktop_layer::contains(s.hwnd) {
            SetForegroundWindow(s.hwnd);
        }
        s.paint();
        if !is_dup {
            s.schedule_bounds_only();
        }
    }
    /// Entry points for the shared widget manager; preserve notes and bounds.
    pub fn hwnd(&self) -> HWND {
        self.state.borrow().hwnd
    }
    pub unsafe fn is_visible(&self) -> bool {
        IsWindowVisible(self.hwnd()) != 0
    }
    pub unsafe fn show_settings(&mut self) {
        self.state.borrow_mut().open_settings();
    }
    pub unsafe fn hide(&mut self) {
        self.state.borrow_mut().hide();
    }
    pub unsafe fn refresh(&mut self) {
        let mut s = self.state.borrow_mut();
        if let Some(glass) = &s.local_glass {
            glass.borrow_mut().sync_from(&s.glass.borrow());
        }
        s.background_key.clear();
        s.header_base_key.clear();
        s.bg_ink = None;
        s.overlay = None;
        if IsWindowVisible(s.hwnd) != 0 {
            InvalidateRect(s.hwnd, null(), 0);
        }
        if s.settings.is_some() {
            let color = s.surface_color();
            let light = crate::accent::light(color);
            if let Some(host) = &mut s.settings {
                host.set_surface(color, light);
            }
        }
    }
    pub unsafe fn apply_common(&mut self, opacity: Option<f32>, floating: Option<bool>) {
        let mut s = self.state.borrow_mut();
        if let Some(opacity) = opacity.filter(|v| v.is_finite()) {
            s.board.opacity = opacity.clamp(0., 100.);
        }
        if let Some(floating) = floating {
            s.board.floating = floating;
            s.apply_floating();
        }
        let rows = settings::rows(&s.board);
        if let Some(settings) = &mut s.settings {
            settings.set_rows(rows);
        }
        s.schedule();
        InvalidateRect(s.hwnd, null(), 0);
    }
}
impl Drop for Host {
    fn drop(&mut self) {
        unsafe {
            let (hwnd, root, smoke) = {
                let mut s = self.state.borrow_mut();
                if let Some(e) = s.editor.take() {
                    e.flush();
                    drop(e);
                }
                s.consume();
                s.flush();
                s.settings.take();
                s.shadow.take();
                s.rich_raster.take();
                s.text_cache.clear();
                (s.hwnd, s.root.clone(), s.smoke)
            };
            popout::unregister_board(hwnd, &root, smoke);
            DestroyWindow(hwnd);
        }
    }
}
impl State {
    fn now(&self) -> f64 {
        self.started.elapsed().as_secs_f64() * 1000.
    }
    unsafe fn dimensions(&self) -> [f32; 2] {
        let mut r: RECT = zeroed();
        GetClientRect(self.hwnd, &mut r);
        [r.right as f32 / self.dpi, r.bottom as f32 / self.dpi]
    }
    unsafe fn apply_floating(&self) {
        crate::window::apply_window_mode(
            self.hwnd,
            false,
            GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE) as u32 & WS_EX_APPWINDOW != 0,
        );
        if let Some(e) = &self.editor {
            e.floating(false);
        }
    }
    unsafe fn schedule_bounds_only(&mut self) {
        if self.smoke {
            return;
        }
        self.dirty = true;
        let since = self.dirty_since.get_or_insert_with(std::time::Instant::now);
        let remaining = 1200u128.saturating_sub(since.elapsed().as_millis());
        SetTimer(self.hwnd, SAVE, (remaining.min(260).max(1)) as u32, None);
    }
    unsafe fn schedule(&mut self) {
        if self.smoke {
            return;
        }
        self.sync_peers = true;
        self.schedule_bounds_only();
    }
    unsafe fn flush(&mut self) -> bool {
        KillTimer(self.hwnd, SAVE);
        if self.smoke || !self.dirty {
            return true;
        }
        let res = if crate::multi_monitor::is_duplicate(self.hwnd) {
            let mut shared = self.board.clone();
            if let Ok(disk) = model::Board::load(&self.root) {
                shared.position = disk.position;
                shared.size = disk.size;
                shared.open = disk.open;
            }
            shared.save(&self.root)
        } else {
            self.board.save(&self.root)
        };
        match res {
            Ok(()) => {
                self.dirty = false;
                self.dirty_since = None;
                self.status.clear();
                if std::mem::take(&mut self.sync_peers) {
                    crate::multi_monitor::notify_peers("notes", self.hwnd);
                }
                true
            }
            Err(e) => {
                self.status = format!("Save failed: {e}");
                SetTimer(self.hwnd, SAVE, 1500, None);
                InvalidateRect(self.hwnd, null(), 0);
                false
            }
        }
    }
    unsafe fn reload_from_shared(&mut self) {
        let Ok(mut loaded) = model::Board::load(&self.root) else {
            return;
        };
        loaded.position = self.board.position;
        loaded.size = self.board.size;
        loaded.open = self.board.open;
        let focus = GetFocus();
        if self.editor.as_ref().is_some_and(|e| focus != e.input_hwnd())
            && self.board.notes != loaded.notes
        {
            self.finish_editor();
        }
        if let Some(pid) = &self.palette_note {
            if !loaded.notes.iter().any(|n| &n.id == pid) {
                self.palette_note = None;
            }
        }
        if let Some((nid, idx)) = &self.selected_image {
            let valid = loaded
                .notes
                .iter()
                .find(|n| &n.id == nid)
                .is_some_and(|n| *idx < n.images.len());
            if !valid {
                self.selected_image = None;
            }
        }
        if let Some(drag) = &self.image_drag {
            let valid = loaded
                .notes
                .iter()
                .find(|n| n.id == drag.note_id)
                .is_some_and(|n| drag.index < n.images.len());
            if !valid {
                self.image_drag = None;
            }
        }
        let blur_changed =
            loaded.blur != self.board.blur || loaded.frosted != self.board.frosted;
        let floating_changed = loaded.floating != self.board.floating;
        let removed_ids: Vec<String> = self
            .board
            .notes
            .iter()
            .filter(|old| !loaded.notes.iter().any(|n| n.id == old.id))
            .map(|old| old.id.clone())
            .collect();
        for id in removed_ids {
            popout::close(&id);
        }
        self.board = loaded;
        self.image_cache.retain(|name, _| {
            self.board
                .notes
                .iter()
                .any(|n| n.images.iter().any(|img| img == name))
        });
        for note in &self.board.notes {
            popout::sync_note(note);
        }
        self.card_cache.clear();
        self.text_cache.clear();
        self.layout_cache = None;
        self.background_key.clear();
        self.header_base_key.clear();
        self.bg_ink = None;
        self.overlay = None;
        self.background = None;
        self.header_base = None;
        self.list_base = None;
        self.rich_raster = None;
        if blur_changed {
            self.update_local_blur();
        }
        if floating_changed {
            self.apply_floating();
        }
        if self.settings.is_some() {
            let color = self.surface_color();
            let light = crate::accent::light(color);
            let rows = settings::rows(&self.board);
            if let Some(host) = &mut self.settings {
                host.set_rows(rows);
                host.set_surface(color, light);
            }
        }
        InvalidateRect(self.hwnd, null(), 0);
    }
    unsafe fn consume(&mut self) {
        let events = std::mem::take(&mut *self.events.borrow_mut());
        for event in events {
            match event {
                editor::Event::Note(note) => {
                    if let Some(old) = self.board.notes.iter_mut().find(|n| n.id == note.id) {
                        let layout_changed = old.images != note.images
                            || old.body != note.body
                            || old.rtf != note.rtf;
                        let id = note.id.clone();
                        let updated_note = note.clone();
                        *old = note;
                        popout::sync_note(&updated_note);
                        self.card_cache.remove(&id);
                        self.text_cache.remove(&id);
                        if layout_changed {
                            self.place_editor();
                        }
                        self.schedule();
                    }
                }
                editor::Event::Search(q) => {
                    self.query = q;
                    self.scroll.snap(0.);
                }
                editor::Event::Closed => {
                    self.editor.take();
                    self.edit_order = None;
                    if IsWindowVisible(self.hwnd) != 0 {
                        SetFocus(self.hwnd);
                    }
                }
            }
        }
        InvalidateRect(self.hwnd, null(), 0);
    }
    unsafe fn process_popout_commands(&mut self) {
        let is_dup = crate::multi_monitor::is_duplicate(self.hwnd);
        let commands = popout::take_commands(self.hwnd);
        if commands.is_empty() {
            return;
        }
        let mut need_save = false;
        let mut need_bounds = false;
        let mut flush_now = false;
        for cmd in commands {
            match cmd {
                popout::Command::UpdateNote(mut updated) => {
                    if self
                        .editor
                        .as_ref()
                        .and_then(|e| e.note_id())
                        .as_deref()
                        == Some(updated.id.as_str())
                    {
                        if let Some(e) = self.editor.take() {
                            drop(e);
                        }
                        self.edit_order = None;
                    }
                    if let Some(existing) = self.board.notes.iter_mut().find(|n| n.id == updated.id)
                    {
                        if updated.popout.is_none() {
                            updated.popout = existing.popout.clone();
                        }
                        *existing = updated.clone();
                        self.card_cache.remove(&updated.id);
                        self.text_cache.remove(&updated.id);
                        self.layout_cache = None;
                        need_save = true;
                    }
                }
                popout::Command::UpdateBounds { id, bounds } => {
                    if let Some(existing) = self.board.notes.iter_mut().find(|n| n.id == id) {
                        if !bounds.open {
                            flush_now = true;
                        }
                        existing.popout = Some(bounds);
                        self.card_cache.remove(&id);
                        need_bounds = true;
                    }
                }
                popout::Command::CreateNew { anchor_rect } => {
                    if !is_dup {
                        self.finish_editor();
                        match self.board.create() {
                            Ok(id) => {
                                self.query.clear();
                                self.scroll.snap(0.);
                                need_save = true;
                                if let Some(note) =
                                    self.board.notes.iter().find(|n| n.id == id).cloned()
                                {
                                    let inspect = (GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE)
                                        as u32
                                        & WS_EX_APPWINDOW)
                                        != 0;
                                    if let Err(e) = popout::open(
                                        &self.root,
                                        note,
                                        Some(popout::Anchor::Cascade([
                                            anchor_rect[0],
                                            anchor_rect[1],
                                        ])),
                                        inspect,
                                        self.smoke,
                                    ) {
                                        self.status = e;
                                    }
                                }
                            }
                            Err(e) => self.status = e,
                        }
                    }
                }
                popout::Command::Closed(id) => {
                    self.card_cache.remove(&id);
                }
            }
        }
        if !is_dup {
            if need_save {
                self.schedule();
            } else if need_bounds {
                self.schedule_bounds_only();
            }
            if flush_now {
                self.flush();
            }
        }
        InvalidateRect(self.hwnd, null(), 0);
    }
    unsafe fn finish_editor(&mut self) {
        if let Some(e) = self.editor.take() {
            e.flush();
            drop(e);
        }
        self.consume();
        self.edit_order = None;
    }
    unsafe fn open_editor(&mut self, id: Option<String>) {
        if self.editor.as_ref().is_some_and(|e| e.note_id() == id) {
            return;
        }
        self.finish_editor();
        self.palette_note = None;
        if id.is_some() {
            self.edit_order = Some(
                self.board
                    .visible(&self.query)
                    .iter()
                    .map(|&i| self.board.notes[i].id.clone())
                    .collect(),
            );
        }
        let note = id.and_then(|id| self.board.notes.iter().find(|n| n.id == id).cloned());
        match editor::Editor::create(
            self.hwnd,
            self.root.clone(),
            self.events.clone(),
            note,
            self.query.clone(),
            self.board.floating,
        ) {
            Ok(e) => {
                self.editor = Some(e);
                if let Some(id) = self.editor.as_ref().and_then(|e| e.note_id()) {
                    if let Some((_, r)) = self.layout().into_iter().find(|(n, _)| *n == id) {
                        let viewport = self.viewport();
                        let delta = if r[3] > viewport[1] {
                            r[3] - viewport[1]
                        } else if r[1] < viewport[0] {
                            r[1] - viewport[0]
                        } else {
                            0.
                        };
                        if delta != 0. {
                            let value = self.scroll.value(self.now()) + delta;
                            self.scroll.snap(value);
                        }
                    }
                }
                self.place_editor();
                if let Some(e) = &self.editor {
                    e.focus();
                }
            }
            Err(e) => {
                self.status = e;
            }
        }
    }
    unsafe fn place_editor(&mut self) {
        let Some(id) = self.editor.as_ref().map(|e| e.note_id()) else {
            return;
        };
        let rect = if let Some(id) = id.as_ref() {
            self.layout()
                .into_iter()
                .find(|(n, _)| n == id)
                .map(|(_, r)| r)
        } else {
            Some(self.search_rect())
        };
        let images_h = if let (Some(id), Some(rect)) = (&id, rect) {
            let type_scale = self.type_scale();
            let text_w = (rect[2] - rect[0] - type_scale.left - 16.).max(type_scale.body);
            if let Some(images) = self
                .board
                .notes
                .iter()
                .find(|n| n.id == *id)
                .map(|n| n.images.clone())
            {
                self.images_height(&images, text_w)
            } else {
                0.
            }
        } else {
            0.
        };
        if let (Some(e), Some(rect)) = (&self.editor, rect) {
            e.place(
                rect,
                if e.note_id().is_some() {
                    self.viewport()
                } else {
                    [self.search_rect()[1], self.search_rect()[3]]
                },
                self.dpi,
                self.type_scale(),
                images_h,
            );
        }
    }
    fn load_image(&mut self, name: &str) -> Option<(u32, u32)> {
        if let Some((w, h, _)) = self.image_cache.get(name) {
            return Some((*w, *h));
        }
        let path = model::resolve_image_path(&self.root, name)?;
        let decoded = image::open(path).ok()?.into_rgba8();
        let (w, h) = decoded.dimensions();
        let mut pixels = decoded.into_raw();
        for p in pixels.chunks_exact_mut(4) {
            let a = p[3] as u32;
            p[0] = ((p[0] as u32 * a + 127) / 255) as u8;
            p[1] = ((p[1] as u32 * a + 127) / 255) as u8;
            p[2] = ((p[2] as u32 * a + 127) / 255) as u8;
        }
        let img = crate::render::Image::from_rgba(w, h, pixels)?;
        self.image_cache.insert(name.into(), (w, h, img));
        Some((w, h))
    }
    fn images_height(&mut self, images: &[String], text_w: f32) -> f32 {
        let mut total = 0f32;
        for name in images {
            if let Some((w, h)) = self.load_image(name) {
                if w > 0 {
                    let scaled_h = (h as f32 / w as f32) * text_w;
                    if total > 0. {
                        total += 6.;
                    }
                    total += scaled_h;
                }
            }
        }
        total
    }
    unsafe fn note_image_rects(&mut self, note_id: &str, card_rect: [f32; 4]) -> Vec<[f32; 4]> {
        let Some(note) = self.board.notes.iter().find(|n| n.id == note_id).cloned() else {
            return vec![];
        };
        for name in &note.images {
            let _ = self.load_image(name);
        }
        let type_scale = self.type_scale();
        compute_image_rects(
            &note,
            card_rect,
            &type_scale,
            &mut self.typography,
            &self.image_cache,
            self.dpi,
        )
    }
    unsafe fn hit_image(&mut self, p: [f32; 2]) -> Option<(String, usize, [f32; 4])> {
        if p[1] < self.viewport()[0] || p[1] > self.viewport()[1] {
            return None;
        }
        for (id, r) in self.layout() {
            if !inside(p, r) {
                continue;
            }
            let rects = self.note_image_rects(&id, r);
            for (idx, ir) in rects.into_iter().enumerate() {
                if ir[2] > ir[0] && ir[3] > ir[1] && inside(p, ir) {
                    return Some((id, idx, ir));
                }
            }
        }
        None
    }
    unsafe fn sync_editor_images(&self, note_id: &str) {
        if let Some(e) = &self.editor {
            if e.note_id().as_deref() == Some(note_id) {
                if let Some(note) = self.board.notes.iter().find(|n| n.id == note_id) {
                    e.sync_images(&note.images);
                }
            }
        }
    }
    unsafe fn delete_selected_image(&mut self) {
        let Some((note_id, idx)) = self.selected_image.take() else {
            return;
        };
        let removed_name = if let Some(note) = self.board.notes.iter_mut().find(|n| n.id == note_id)
        {
            if idx < note.images.len() {
                let name = note.images.remove(idx);
                note.updated_at = model::now();
                Some(name)
            } else {
                None
            }
        } else {
            None
        };
        if let Some(name) = removed_name {
            if let Some(note) = self.board.notes.iter().find(|n| n.id == note_id) {
                popout::sync_note(note);
            }
            self.sync_editor_images(&note_id);
            let still_used = self
                .board
                .notes
                .iter()
                .any(|n| n.images.iter().any(|img| img == &name));
            if !still_used {
                model::delete_unreferenced_note_images(
                    &self.root,
                    std::slice::from_ref(&name),
                    &self.board.notes,
                );
                self.image_cache.remove(&name);
            }
            self.card_cache.remove(&note_id);
            self.text_cache.remove(&note_id);
            self.place_editor();
            self.schedule();
        }
    }
    unsafe fn move_image(&mut self, from_id: &str, from_idx: usize, p: [f32; 2]) {
        let target_card = self
            .layout()
            .into_iter()
            .find(|(_, r)| inside(p, *r))
            .map(|(id, r)| (id, r));
        let Some((target_id, target_rect)) = target_card else {
            return;
        };
        if target_id == from_id {
            let rects = self.note_image_rects(from_id, target_rect);
            if rects.len() <= 1 || from_idx >= rects.len() {
                return;
            }
            let mut target_idx = rects.len() - 1;
            for (i, r) in rects.iter().enumerate() {
                let mid = (r[1] + r[3]) * 0.5;
                if p[1] < mid {
                    target_idx = i;
                    break;
                }
            }
            if target_idx == from_idx {
                return;
            }
            if let Some(note) = self.board.notes.iter_mut().find(|n| n.id == from_id) {
                let img = note.images.remove(from_idx);
                let insert_at = target_idx.min(note.images.len());
                note.images.insert(insert_at, img);
                note.updated_at = model::now();
                popout::sync_note(note);
                self.selected_image = Some((from_id.to_string(), insert_at));
                self.sync_editor_images(from_id);
                self.card_cache.remove(from_id);
                self.text_cache.remove(from_id);
                self.place_editor();
                self.schedule();
            }
            return;
        }
        let img_name = if let Some(src) = self.board.notes.iter_mut().find(|n| n.id == from_id) {
            if from_idx < src.images.len() {
                let name = src.images.remove(from_idx);
                src.updated_at = model::now();
                Some(name)
            } else {
                None
            }
        } else {
            None
        };
        if let Some(name) = img_name {
            if let Some(dst) = self.board.notes.iter_mut().find(|n| n.id == target_id) {
                dst.images.push(name);
                dst.updated_at = model::now();
                let new_idx = dst.images.len() - 1;
                popout::sync_note(dst);
                if let Some(src) = self.board.notes.iter().find(|n| n.id == from_id) {
                    popout::sync_note(src);
                }
                self.selected_image = Some((target_id.clone(), new_idx));
                self.sync_editor_images(from_id);
                self.sync_editor_images(&target_id);
                self.card_cache.remove(from_id);
                self.card_cache.remove(&target_id);
                self.text_cache.remove(from_id);
                self.text_cache.remove(&target_id);
                self.place_editor();
                self.schedule();
            }
        }
    }
    unsafe fn bounds(&mut self) {
        if crate::multi_monitor::record_duplicate_bounds(self.hwnd, self.dpi)
            || crate::multi_monitor::is_primary_displaced("notes")
        {
            return;
        }
        let mut r: RECT = zeroed();
        GetWindowRect(self.hwnd, &mut r);
        self.board.position = Some([r.left, r.top]);
        self.board.size = [
            ((r.right - r.left) as f32 / self.dpi).round() as i32,
            ((r.bottom - r.top) as f32 / self.dpi).round() as i32,
        ];
        self.schedule_bounds_only();
        crate::multi_monitor::record_primary_bounds(self.hwnd, "notes", self.dpi);
    }
    unsafe fn hide(&mut self) {
        let was_visible = IsWindowVisible(self.hwnd) != 0;
        self.finish_editor();
        self.palette_note = None;
        if let Some(settings) = &mut self.settings {
            settings.hide();
        }
        if !crate::multi_monitor::is_duplicate(self.hwnd) {
            self.board.open = false;
            self.schedule_bounds_only();
            self.flush();
        }
        ShowWindow(self.hwnd, SW_HIDE);
        KillTimer(self.hwnd, ANIMATE);
        let offset = self.scroll.value(self.now());
        self.scroll.snap(offset);
        self.shadow.take();
        self.frame.take();
        self.background.take();
        self.header_base.take();
        self.list_base.take();
        self.overlay.take();
        self.typography.clear();
        self.button_lenses.clear();
        self.card_cache.clear();
        self.rich_raster.take();
        self.text_cache.clear();
        self.background_key.clear();
        self.header_base_key.clear();
        self.bg_ink = None;
        if was_visible && !self.smoke {
            crate::multi_monitor::request_hide_widget("notes");
        }
    }
    fn color(note: &model::Note) -> u32 {
        match note.color.as_str() {
            "sky" => rgb(142, 197, 255),
            "violet" => rgb(192, 166, 255),
            "mint" => rgb(127, 224, 189),
            "rose" => rgb(255, 158, 184),
            "peach" => rgb(255, 176, 138),
            "slate" => rgb(185, 194, 216),
            _ => rgb(255, 211, 110),
        }
    }
    unsafe fn chrome(&self) -> layout::Chrome {
        let [w, h] = self.dimensions();
        layout::Chrome {
            w,
            h,
            search_open: self.editor.as_ref().is_some_and(|e| e.note_id().is_none()),
        }
    }
    unsafe fn type_scale(&self) -> typography::Metrics {
        let [w, h] = self.dimensions();
        typography::Metrics::for_board(&self.board.design, w, h)
    }
    unsafe fn search_rect(&self) -> [f32; 4] {
        self.chrome().search()
    }
    unsafe fn add_rect(&self) -> [f32; 4] {
        self.chrome().add()
    }
    unsafe fn footer_folder(&self) -> [f32; 4] {
        self.chrome().folder()
    }
    unsafe fn footer_undo(&self) -> [f32; 4] {
        self.chrome().undo()
    }
    unsafe fn content_top(&self) -> f32 {
        self.chrome().content_top()
    }
    unsafe fn viewport(&self) -> [f32; 2] {
        self.chrome().viewport()
    }
    fn point_in_widget(&self, p: [f32; 2]) -> bool {
        let size = unsafe { self.dimensions() };
        p[0] >= 0.
            && p[1] >= 0.
            && p[0] < size[0]
            && p[1] < size[1]
            && crate::compositor::distance(p[0], p[1], size[0], size[1], 30., 0.) <= 0.
    }
    unsafe fn cursor_in_widget(&self) -> bool {
        let mut pt: POINT = zeroed();
        if GetCursorPos(&mut pt) == 0 || ScreenToClient(self.hwnd, &mut pt) == 0 {
            return false;
        }
        self.point_in_widget([pt.x as f32 / self.dpi, pt.y as f32 / self.dpi])
    }
    unsafe fn handle_mouse_leave(&mut self, inside_widget: bool) {
        self.hover = None;
        let keep_bar = inside_widget || self.scrollbar_drag.is_some();
        if self.scrollbar_visible != keep_bar {
            self.scrollbar_visible = keep_bar;
        }
        self.sync_hover();
        InvalidateRect(self.hwnd, null(), 0);
    }
    unsafe fn handle_editor_hover(&mut self, hovered: bool, inside_widget: bool) {
        let mut redraw = false;
        if self.editor_hovered != hovered {
            self.editor_hovered = hovered;
            self.sync_hover();
            redraw = true;
        }
        let want_bar = hovered || self.scrollbar_drag.is_some() || inside_widget;
        if self.scrollbar_visible != want_bar {
            self.scrollbar_visible = want_bar;
            redraw = true;
        }
        if redraw {
            InvalidateRect(self.hwnd, null(), 0);
        }
    }
    unsafe fn drop_files(&mut self, hdrop: windows_sys::Win32::UI::Shell::HDROP) {
        use windows_sys::Win32::UI::Shell::{DragFinish, DragQueryFileW, DragQueryPoint};
        let count = DragQueryFileW(hdrop, u32::MAX, null_mut(), 0);
        if count == 0 {
            DragFinish(hdrop);
            return;
        }
        let mut pt: POINT = zeroed();
        DragQueryPoint(hdrop, &mut pt);
        let p = [pt.x as f32 / self.dpi, pt.y as f32 / self.dpi];
        let mut paths = Vec::new();
        for idx in 0..count {
            let len = DragQueryFileW(hdrop, idx, null_mut(), 0);
            if len == 0 {
                continue;
            }
            let mut buf = vec![0u16; (len + 1) as usize];
            if DragQueryFileW(hdrop, idx, buf.as_mut_ptr(), len + 1) > 0 {
                let nul = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
                let path = PathBuf::from(String::from_utf16_lossy(&buf[..nul]));
                if editor::is_image_path(&path) {
                    paths.push(path);
                }
            }
        }
        DragFinish(hdrop);
        if paths.is_empty() {
            return;
        }
        let target_id = self
            .layout()
            .into_iter()
            .find(|(_, r)| inside(p, *r))
            .map(|(id, _)| id)
            .or_else(|| self.editor.as_ref().and_then(|e| e.note_id()))
            .or_else(|| self.board.create().ok());
        let Some(id) = target_id else {
            return;
        };
        let existing_len = self
            .board
            .notes
            .iter()
            .find(|n| n.id == id)
            .map_or(0, |n| n.images.len());
        let mut added = Vec::new();
        for (i, path) in paths.iter().enumerate() {
            if let Some(name) = editor::save_image_file(&self.root, path, existing_len + i) {
                added.push(name);
            }
        }
        if added.is_empty() {
            return;
        }
        if let Some(note) = self.board.notes.iter_mut().find(|n| n.id == id) {
            note.images.extend(added);
            note.updated_at = model::now();
            popout::sync_note(note);
        }
        self.sync_editor_images(&id);
        self.card_cache.remove(&id);
        self.text_cache.remove(&id);
        self.place_editor();
        self.schedule();
        InvalidateRect(self.hwnd, null(), 0);
    }
    fn hovered_card_id(&self) -> Option<String> {
        match &self.hover {
            Some(
                Action::Card(id)
                | Action::PopOut(id)
                | Action::Pin(id)
                | Action::Delete(id)
                | Action::Color(id)
                | Action::PickColor(id, _),
            ) => Some(id.clone()),
            _ if self.editor_hovered => self.editor.as_ref().and_then(|e| e.note_id()),
            _ => None,
        }
    }
    fn card_hover(&self, id: &str, now: f64) -> f32 {
        self.card_hovers.get(id).map_or(0., |t| t.sample(now))
    }
    fn animating(&self, now: f64) -> bool {
        self.scroll.moving(now) || self.card_hovers.values().any(|t| t.moving(now))
    }
    unsafe fn sync_hover(&mut self) {
        let now = self.now();
        // Suppress transient hover glow trails while actively scrolling.
        let active_id = if self.scroll.moving(now) {
            None
        } else {
            self.hovered_card_id()
        };
        let ids: Vec<String> = self.board.notes.iter().map(|n| n.id.clone()).collect();
        self.card_hovers
            .retain(|id, t| ids.contains(id) && (t.moving(now) || t.sample(now) > 0.001));
        for id in ids {
            let to = if active_id.as_deref() == Some(id.as_str()) {
                1.
            } else {
                0.
            };
            if let Some(tween) = self.card_hovers.get_mut(&id) {
                tween.target(
                    to,
                    now,
                    if to > 0. { 150. } else { 200. },
                    [0.25, 0.1, 0.25, 1.],
                );
            } else if to > 0. {
                let mut tween = crate::motion::Tween::default();
                tween.target(1., now, 150., [0.25, 0.1, 0.25, 1.]);
                self.card_hovers.insert(id, tween);
            }
        }
        if self.animating(now) {
            if self.scroll_clock.is_none() {
                self.scroll_clock = Some(crate::motion::FrameClock::start());
            }
            SetTimer(self.hwnd, ANIMATE, crate::motion::frame_interval_ms(), None);
            InvalidateRect(self.hwnd, null(), 0);
        }
    }
    unsafe fn layout(&mut self) -> Vec<(String, [f32; 4])> {
        let [w, h] = self.dimensions();
        if self.viewport()[1] <= self.viewport()[0] {
            self.scroll.bounds(0., self.now());
            return Vec::new();
        }
        let mut list = self.board.visible(&self.query);
        if let Some(order) = &self.edit_order {
            list.sort_by_key(|&i| {
                order
                    .iter()
                    .position(|id| *id == self.board.notes[i].id)
                    .unwrap_or(usize::MAX)
            });
        }
        let search_open = self.editor.as_ref().is_some_and(|e| e.note_id().is_none());
        let key = {
            use std::hash::{Hash, Hasher};
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            w.to_bits().hash(&mut hasher);
            h.to_bits().hash(&mut hasher);
            self.dpi.to_bits().hash(&mut hasher);
            search_open.hash(&mut hasher);
            self.board.design.hash(&mut hasher);
            self.query.hash(&mut hasher);
            list.len().hash(&mut hasher);
            for &index in &list {
                let note = &self.board.notes[index];
                note.id.hash(&mut hasher);
                note.body.hash(&mut hasher);
                note.rtf.hash(&mut hasher);
                note.pinned.hash(&mut hasher);
                note.images.hash(&mut hasher);
                for img in &note.images {
                    self.image_cache
                        .get(img)
                        .map(|(iw, ih, _)| (*iw, *ih))
                        .hash(&mut hasher);
                }
            }
            hasher.finish()
        };
        let (mut out, content_bottom) = match &self.layout_cache {
            Some((cached_key, cached_out, cached_bottom)) if *cached_key == key => {
                (cached_out.clone(), *cached_bottom)
            }
            _ => {
                let cols = if self.board.design == "lumen" {
                    ((w - 42.) / 240.).floor().max(1.) as usize
                } else {
                    1
                };
                let chrome = self.chrome();
                let type_scale = self.type_scale();
                let inset = chrome.card_inset(&self.board.design);
                let top = self.content_top();
                let gap = 14.;
                let width = (w - inset * 2. - gap * (cols - 1) as f32) / cols as f32;
                let text_width = (width - type_scale.left - 16.).max(type_scale.body);
                let dpi = self.dpi;
                let notes_meta: Vec<(String, usize, Vec<String>, bool, bool)> = list
                    .iter()
                    .map(|&index| {
                        let note = &self.board.notes[index];
                        let (text_empty, rich_lines) = richtext::wrap_note(
                            note,
                            text_width,
                            dpi,
                            type_scale.body,
                            &mut self.typography,
                        );
                        let empty = text_empty && note.images.is_empty();
                        (
                            note.id.clone(),
                            rich_lines.len(),
                            note.images.clone(),
                            text_empty,
                            empty,
                        )
                    })
                    .collect();
                let mut out = Vec::with_capacity(notes_meta.len());
                let mut row_top = top;
                for chunk in notes_meta.chunks(cols) {
                    let mut row_height = 0f32;
                    for (col, (id, lines, images, text_empty, empty)) in chunk.iter().enumerate() {
                        let img_h = self.images_height(images, text_width);
                        let img_gap = if img_h > 0. && !*text_empty { 6. } else { 0. };
                        let needed = type_scale.top
                            + (*lines as f32) * type_scale.leading
                            + img_gap
                            + img_h
                            + 34.;
                        let raw_h = if *empty {
                            type_scale.card_height(true)
                        } else {
                            needed.max(type_scale.height)
                        };
                        let h = if raw_h <= type_scale.height {
                            chrome.card_height(raw_h)
                        } else {
                            raw_h
                        };
                        row_height = row_height.max(h);
                        let x = inset + col as f32 * (width + gap);
                        out.push((id.clone(), [x, row_top, x + width, row_top + h]));
                    }
                    row_top += row_height + gap;
                }
                let content_bottom = if out.is_empty() { top } else { row_top - gap };
                self.layout_cache = Some((key, out.clone(), content_bottom));
                (out, content_bottom)
            }
        };
        // Keep 14 DIP bottom clearance so the last card's shadow is fully scrollable into view.
        let max = if out.is_empty() {
            0.
        } else {
            (content_bottom + 14. - self.viewport()[1]).max(0.)
        };
        self.scroll.bounds(max, self.now());
        let offset = self
            .paint_scroll
            .unwrap_or_else(|| self.scroll.value(self.now()));
        for (_, r) in &mut out {
            r[1] -= offset;
            r[3] -= offset;
        }
        out
    }
    unsafe fn toolbar(&self) -> Vec<(Action, [f32; 4], &'static str)> {
        let [w, _] = self.dimensions();
        let mut controls = vec![
            (Action::New, self.add_rect(), "+"),
            if self.editor.is_some()
                && (self.chrome().tiny()
                    || self.chrome().card_height(self.type_scale().height) < 112.)
            {
                (Action::Done, self.footer_undo(), "✓")
            } else {
                (Action::Undo, self.footer_undo(), "↶")
            },
        ];
        for (action, rect) in crate::settings_ui::widget_header_hits(w) {
            controls.push((
                match action {
                    crate::settings_ui::HeaderAction::Settings => Action::Settings,
                    crate::settings_ui::HeaderAction::Hide => Action::Hide,
                },
                rect,
                "",
            ));
        }
        controls
    }
    unsafe fn palette_rect(&mut self) -> Option<(String, [f32; 4])> {
        let id = self.palette_note.clone()?;
        let r = self.layout().into_iter().find(|(n, _)| *n == id)?.1;
        let viewport = self.viewport();
        Some((id, layout::palette(r, viewport)))
    }
    unsafe fn hit(&mut self, p: [f32; 2]) -> Option<Action> {
        if let Some((id, r)) = self.palette_rect() {
            if inside(p, r) {
                return layout::palette_hit(r, p).map(|index| Action::PickColor(id, index));
            }
        }
        for (a, r, _) in self.toolbar() {
            if inside(p, r) {
                return Some(a);
            }
        }
        if inside(p, self.footer_folder()) {
            return Some(Action::Folder);
        }
        if inside(p, self.search_rect()) {
            return Some(
                if !self.chrome().search_icon()
                    && p[0] > self.search_rect()[2] - 34.
                    && !self.query.is_empty()
                {
                    Action::Clear
                } else {
                    Action::Search
                },
            );
        }
        if p[1] < self.viewport()[0] || p[1] > self.viewport()[1] {
            return None;
        }
        for (id, r) in self.layout() {
            if inside(p, r) {
                return Some(if p[1] < r[1] + self.type_scale().top.min(34.) {
                    if p[0] < r[0] + 38. {
                        Action::Color(id)
                    } else if p[0] > r[2] - 34. {
                        Action::Delete(id)
                    } else if p[0] > r[2] - 70. {
                        Action::Pin(id)
                    } else if p[0] > r[2] - 102. {
                        Action::PopOut(id)
                    } else {
                        Action::Card(id)
                    }
                } else {
                    Action::Card(id)
                });
            }
        }
        None
    }
    unsafe fn hit_card_header_strip(&mut self, p: [f32; 2]) -> Option<String> {
        if p[1] < self.viewport()[0] || p[1] > self.viewport()[1] {
            return None;
        }
        let strip_h = self.type_scale().top.min(34.);
        for (id, r) in self.layout() {
            if inside(p, r)
                && p[1] < r[1] + strip_h
                && p[0] >= r[0] + 38.
                && p[0] <= r[2] - 102.
            {
                return Some(id);
            }
        }
        None
    }
    unsafe fn action(&mut self, a: Action) {
        if !matches!(&a, Action::Color(_) | Action::PickColor(..)) {
            self.palette_note = None;
        }
        match a.clone() {
            Action::New => {
                self.finish_editor();
                match self.board.create() {
                    Ok(id) => {
                        self.query.clear();
                        self.scroll.snap(0.);
                        self.schedule();
                        self.open_editor(Some(id));
                    }
                    Err(e) => self.status = e,
                }
            }
            Action::Done => self.finish_editor(),
            Action::Search => self.open_editor(None),
            Action::Clear => {
                self.finish_editor();
                self.query.clear();
                self.scroll.snap(0.);
            }
            Action::Undo => {
                if let Some(mut n) = self.undo.take() {
                    if self.board.notes.len() < 400 {
                        if !self.smoke {
                            n.images
                                .retain(|img| model::resolve_image_path(&self.root, img).is_some());
                        }
                        self.board.notes.push(n);
                        self.layout_cache = None;
                        self.card_cache.clear();
                        self.schedule();
                        if !self.smoke {
                            self.flush();
                        }
                    } else {
                        self.undo = Some(n);
                        self.status = "The board already contains 400 notes".into();
                    }
                }
            }
            Action::Settings => {
                if let Some(e) = &self.editor {
                    e.flush();
                }
                self.consume();
                self.open_settings();
            }
            Action::Hide => self.hide(),
            Action::Folder => {
                let folder = model::notes_dir(&self.root);
                let folder = std::path::absolute(&folder).unwrap_or(folder);
                let prep = if self.smoke {
                    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())
                } else {
                    self.board.sync_notes_folder(&self.root)
                };
                if let Err(e) = prep {
                    self.status = e;
                } else {
                    self.last_opened_folder = Some(folder.clone());
                    if !self.smoke {
                        if let Err(e) = open_folder_in_shell(&folder) {
                            crate::logger::warn("notes", &e);
                            self.status = e;
                        }
                    }
                }
            }
            Action::Card(id) => self.open_editor(Some(id)),
            Action::PopOut(id) => {
                self.finish_editor();
                if let Some(note) = self.board.notes.iter().find(|n| n.id == id).cloned() {
                    let mut wr: RECT = zeroed();
                    GetWindowRect(self.hwnd, &mut wr);
                    let inspect =
                        (GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE) as u32 & WS_EX_APPWINDOW) != 0;
                    match popout::open(
                        &self.root,
                        note,
                        Some(popout::Anchor::Beside([wr.left, wr.top, wr.right, wr.bottom])),
                        inspect,
                        self.smoke,
                    ) {
                        Ok(_) => {
                            self.card_cache.remove(&id);
                        }
                        Err(e) => self.status = e,
                    }
                }
            }
            Action::Color(id) => {
                self.finish_editor();
                self.palette_note = if self.palette_note.as_ref() == Some(&id) {
                    None
                } else {
                    Some(id)
                };
            }
            Action::PickColor(id, index) => {
                self.palette_note = None;
                if let Some(note) = self.board.notes.iter_mut().find(|n| n.id == id) {
                    if let Some(color) = model::COLORS.get(index) {
                        note.color = (*color).into();
                        note.updated_at = model::now();
                        popout::sync_note(note);
                        self.schedule();
                    }
                }
            }
            Action::Pin(id) => {
                self.finish_editor();
                if let Some(i) = self.board.notes.iter().position(|n| n.id == id) {
                    self.board.notes[i].pinned = !self.board.notes[i].pinned;
                    self.board.notes[i].updated_at = model::now();
                    popout::sync_note(&self.board.notes[i]);
                    self.schedule();
                }
            }
            Action::Delete(id) => {
                self.finish_editor();
                let popout_images = popout::close_for_delete(self.hwnd, &id);
                if let Some(i) = self.board.notes.iter().position(|n| n.id == id) {
                    let mut removed = self.board.notes.remove(i);
                    if let Some(p) = &mut removed.popout {
                        p.open = false;
                    }
                    if self
                        .selected_image
                        .as_ref()
                        .is_some_and(|(nid, _)| nid == &id)
                    {
                        self.selected_image = None;
                    }
                    if self.image_drag.as_ref().is_some_and(|d| d.note_id == id) {
                        self.image_drag = None;
                    }
                    self.card_cache.remove(&id);
                    self.text_cache.remove(&id);
                    self.card_hovers.remove(&id);
                    self.layout_cache = None;

                    let mut candidate_images = removed.images.clone();
                    for img in popout_images {
                        if !candidate_images.contains(&img) {
                            candidate_images.push(img);
                        }
                    }

                    self.undo = Some(removed);
                    self.schedule();
                    let flushed = self.flush();

                    for name in &candidate_images {
                        let still_used = self
                            .board
                            .notes
                            .iter()
                            .any(|n| n.images.iter().any(|img| img == name));
                        if !still_used {
                            self.image_cache.remove(name);
                        }
                    }

                    if !self.smoke && flushed {
                        model::delete_note_file(&self.root, &id);
                        model::delete_unreferenced_note_images(
                            &self.root,
                            &candidate_images,
                            &self.board.notes,
                        );
                    }
                }
            }
        }
        InvalidateRect(self.hwnd, null(), 0);
    }
    fn cached_note_images_height(
        note: &model::Note,
        text_w: f32,
        image_cache: &std::collections::HashMap<String, (u32, u32, crate::render::Image)>,
    ) -> f32 {
        let mut total = 0f32;
        for name in &note.images {
            if let Some((iw, ih, _)) = image_cache.get(name) {
                if *iw > 0 {
                    let scaled_h = (*ih as f32 / *iw as f32) * text_w;
                    if total > 0. {
                        total += 6.;
                    }
                    total += scaled_h;
                }
            }
        }
        total
    }
    #[allow(clippy::too_many_arguments)]
    unsafe fn cached_rich_text<'a>(
        hwnd: HWND,
        raster: &mut Option<editor::RichEditRasterizer>,
        cache: &'a mut std::collections::HashMap<String, (String, crate::render::Image)>,
        note: &model::Note,
        card_size: [f32; 2],
        images_h: f32,
        dpi: f32,
        type_scale: &typography::Metrics,
        ink: u32,
    ) -> Option<(&'a crate::render::Image, [f32; 4])> {
        use std::hash::{Hash, Hasher};
        let mut tr = type_scale.text_rect(card_size);
        tr[3] = (tr[3] - images_h).max(tr[1] + type_scale.leading);
        let width_px = ((tr[2] - tr[0]) * dpi).round() as i32;
        let height_px = ((tr[3] - tr[1]) * dpi).round() as i32;
        if width_px <= 0 || height_px <= 0 || hwnd.is_null() {
            return None;
        }
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        note.body.hash(&mut hasher);
        note.rtf.hash(&mut hasher);
        let text_key = format!(
            "{}:{}:{}:{}:{}:{}:{}",
            width_px,
            height_px,
            dpi.to_bits(),
            type_scale.body.to_bits(),
            type_scale.leading.to_bits(),
            ink,
            hasher.finish()
        );
        if cache.get(&note.id).is_none_or(|(k, _)| *k != text_key) {
            if raster.as_ref().is_none_or(|r| !r.matches_dpi(dpi)) {
                *raster = editor::RichEditRasterizer::new(hwnd).ok();
            }
            let r = raster.as_mut()?;
            let img = r.render(
                note,
                width_px,
                height_px,
                dpi,
                type_scale.body,
                type_scale.leading,
                ink,
            )?;
            cache.insert(note.id.clone(), (text_key.clone(), img));
        }
        cache
            .get(&note.id)
            .filter(|(k, _)| *k == text_key)
            .map(|(_, img)| (img, tr))
    }
    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_card_contents(
        c: &Canvas,
        note: &model::Note,
        rect: [f32; 4],
        color: u32,
        ink: u32,
        muted: u32,
        paper: bool,
        index: bool,
        honey: bool,
        tiny: bool,
        number: Option<usize>,
        hover_t: f32,
        popped_out: bool,
        popout_hover: bool,
        pin_hover: bool,
        delete_hover: bool,
        type_scale: &typography::Metrics,
        typography: &mut typography::Typography,
        image_cache: &std::collections::HashMap<String, (u32, u32, crate::render::Image)>,
        dpi: f32,
        draw_text: bool,
        rich_text: Option<(&crate::render::Image, [f32; 4])>,
    ) {
        let [x, y, right, bottom] = rect;
        if !paper && !index && !honey {
            // Tint belongs below the reflective finish: painting it last
            // muted the card's upper highlight and directional rim.
            c.round(rect, 18., color, 78, false, false);
            c.glass_surface(rect, 18., 20, false);
            // A second thin coating brings the upper-left sheen close
            // to the legacy card's subtle 9% white highlight. Coating
            // adds no outline, so the existing single rim stays intact.
            c.coating(rect, 18.);
        }
        if paper {
            c.round(rect, 10., rgb(255, 252, 243), 170, false, false);
            c.line(
                &[(x + 16., bottom - 1.), (right - 16., bottom - 1.)],
                rgb(121, 100, 68),
                55,
                0.8,
            );
        }
        if honey {
            c.round(
                [x, y + 2., right, bottom + 2.],
                20.,
                rgb(134, 109, 68),
                30,
                false,
                false,
            );
            c.round(rect, 14., rgb(255, 252, 245), 242, false, false);
            c.line(
                &[(x + 20., bottom - 1.), (right - 20., bottom - 1.)],
                rgb(176, 149, 104),
                65,
                0.8,
            );
        }
        if index {
            c.line(&[(x + 4., y + 1.), (right - 4., y + 1.)], ink, 26, 1.);
        }
        if hover_t > 0.001 {
            if paper || index || honey {
                c.round(
                    rect,
                    10.,
                    ink,
                    (hover_t * 12.).round() as u8,
                    false,
                    false,
                );
            } else {
                c.hover_surface(rect, 18., hover_t * 0.28, false);
            }
        }
        let (card_ink, card_muted) = (ink, muted);
        if let Some(number) = number {
            c.text(
                &format!("{number:02}"),
                [x + 12., y + 42., x + 48., y + 76.],
                16.,
                false,
                card_muted,
                0,
            );
        }
        let icon_y = y + if tiny { 8. } else { 12. };
        icons::bead(c, x + 14., icon_y, color);
        icons::popout(
            c,
            (right - 98.).max(x + 40.),
            icon_y,
            card_ink,
            popped_out,
            hover_t,
            popout_hover,
        );
        icons::pin(
            c,
            right - 66.,
            icon_y,
            card_ink,
            note.pinned,
            hover_t,
            pin_hover,
        );
        icons::trash(
            c,
            right - 34.,
            icon_y,
            card_ink,
            hover_t,
            delete_hover,
        );
        if paper {
            let mut line = y + type_scale.top + type_scale.leading;
            while line < bottom - 28. {
                c.line(
                    &[(x + type_scale.left, line), (right - 18., line)],
                    card_ink,
                    28,
                    0.8,
                );
                line += type_scale.leading;
            }
            if !tiny {
                c.line(
                    &[(x + 38., y + 36.), (x + 38., bottom - 28.)],
                    rgb(184, 91, 89),
                    90,
                    1.,
                );
            }
        }
        let content_x = x + type_scale.left;
        let text_w = (right - content_x - 16.).max(type_scale.body);
        let (text_empty, rich_lines) =
            richtext::wrap_note(note, text_w, dpi, type_scale.body, typography);
        let text_lines = if text_empty { 0 } else { rich_lines.len() };
        if !note.images.is_empty() {
            let mut img_y = y
                + type_scale.top
                + (text_lines as f32) * type_scale.leading
                + if text_empty { 0. } else { 6. };
            for name in &note.images {
                if let Some((iw, ih, image)) = image_cache.get(name) {
                    if *iw > 0 {
                        let scaled_h = (*ih as f32 / *iw as f32) * text_w;
                        c.image(
                            image,
                            [content_x, img_y, content_x + text_w, img_y + scaled_h],
                        );
                        img_y += scaled_h + 6.;
                    }
                }
            }
        }
        if !draw_text {
            return;
        }
        let compact_card = typography::compact_card([right - x, bottom - y]);
        if let (false, Some((img, tr))) = (text_empty, rich_text) {
            let [iw, ih] = img.pixel_size();
            let px = ((x + tr[0]) * dpi).round();
            let py = ((y + tr[1] - 1.) * dpi).round();
            c.image(
                img,
                [
                    px / dpi,
                    py / dpi,
                    (px + iw as f32) / dpi,
                    (py + ih as f32) / dpi,
                ],
            );
        } else {
            richtext::draw_lines(
                c,
                &rich_lines,
                content_x,
                right - 16.,
                y + type_scale.top,
                type_scale.leading,
                type_scale.body,
                if text_empty { card_muted } else { card_ink },
                dpi,
            );
        }
        if !compact_card {
            c.text(
                &icons::note_day(note.updated_at),
                [x + 17., bottom - 26., right - 17., bottom - 8.],
                type_scale.caption,
                false,
                card_muted,
                0,
            );
        }
    }
    unsafe fn paint(&mut self) {
        let frame_started = std::time::Instant::now();
        let mut ps: PAINTSTRUCT = zeroed();
        BeginPaint(self.hwnd, &mut ps);
        let mut r: RECT = zeroed();
        GetClientRect(self.hwnd, &mut r);
        let live_dpi = crate::geometry::window_dpi(self.hwnd);
        if (live_dpi - self.dpi).abs() > 0.005 {
            self.dpi = live_dpi;
            self.finish_editor();
            self.rich_raster = None;
            self.text_cache.clear();
            self.card_cache.clear();
            self.background_key.clear();
            self.header_base_key.clear();
            self.frame = None;
            self.background = None;
            self.header_base = None;
            self.list_base = None;
            self.update_local_blur();
        }
        crate::fusion::prepare(self.hwnd, 30.);
        let Some(mut frame) = self
            .frame
            .take()
            .filter(|f| f.matches_geometry(r.right, r.bottom, self.dpi, 30.))
            .or_else(|| Buffer::new(r.right, r.bottom, self.dpi, 30.))
        else {
            EndPaint(self.hwnd, &ps);
            return;
        };
        // Layout, editor placement and palette hit geometry share one scroll
        // position for this frame, even when rendering takes several ms.
        self.paint_scroll = Some(self.scroll.value(self.now()));
        let [w, h] = self.dimensions();
        let wr = crate::fusion::window_rect(self.hwnd);
        let paper = self.board.design == "notebook";
        let index = self.board.design == "index";
        let honey = self.board.design == "honey";
        let type_scale = self.type_scale();
        let base = self.surface_color();
        let frosted = crate::glass::frosted_glass();
        let source_glass = self.source_glass();
        let key = format!(
            "{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}",
            if frosted { wr.left } else { 0 },
            if frosted { wr.top } else { 0 },
            r.right,
            r.bottom,
            self.dpi,
            self.board.design,
            self.board.palette,
            base,
            self.content_top(),
            frosted,
            self.board.tint,
            self.board.frost_strength,
            source_glass.borrow().revision(),
            crate::fusion::revision(self.hwnd),
            crate::motion::low_power() && crate::fusion::is_moving(self.hwnd)
        );
        let cached = self
            .background
            .as_ref()
            .is_some_and(|b| b.width == r.right && b.height == r.bottom && b.dpi == self.dpi);
        let bg_reused = cached && self.background_key == key;
        let own_alpha = (self.board.opacity * 2.55) as u8;
        let group_op = crate::fusion::group_opacities(self.hwnd, own_alpha);
        let header_action_key = |a: Option<&Action>| match a {
            Some(Action::Settings) => 1u8,
            Some(Action::Hide) => 2,
            Some(Action::New) => 3,
            Some(Action::Undo) => 4,
            Some(Action::Done) => 5,
            Some(Action::Search) => 6,
            Some(Action::Folder) => 7,
            _ => 0,
        };
        let header_key = if bg_reused
            && !self.moving
            && self.editor.as_ref().is_none_or(|e| e.note_id().is_some())
            && !self.background_key.is_empty()
        {
            let hv = crate::widget_header::visual(self.hwnd);
            let mut hk = format!(
                "{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}",
                self.background_key,
                own_alpha,
                self.chrome().tiny(),
                self.chrome().search_icon(),
                self.query,
                self.undo.is_some(),
                header_action_key(self.hover.as_ref()),
                header_action_key(self.pressed.as_ref()),
                hv.alpha.to_bits(),
                hv.hover[0].to_bits(),
                hv.hover[1].to_bits(),
                hv.rotation[0].to_bits(),
                hv.rotation[1].to_bits(),
                self.board.notes.len(),
                self.status,
            );
            if let Some((_, ops)) = &group_op {
                for o in ops {
                    hk.push_str(&format!(":{o}"));
                }
            }
            hk
        } else {
            String::new()
        };
        let reused_header = !header_key.is_empty()
            && header_key == self.header_base_key
            && self.bg_ink.is_some()
            && self
                .header_base
                .as_ref()
                .is_some_and(|b| b.width == r.right && b.height == r.bottom && b.dpi == self.dpi);
        if reused_header {
            frame.copy_from(self.header_base.as_ref().unwrap().dc);
        } else if bg_reused {
            frame.copy_from(self.background.as_ref().unwrap().dc);
        } else {
            self.bg_ink = None;
            let brush = CreateSolidBrush(base);
            FillRect(frame.dc, &r, brush);
            DeleteObject(brush);
            if theme::solid_material(&self.board.design) {
                theme::backdrop(
                    frame.dc,
                    [r.right, r.bottom],
                    self.dpi,
                    &self.board.design,
                    self.content_top(),
                );
                let c = Canvas::new(frame.dc, self.dpi);
                crate::surface::paint(
                    &c,
                    [0., 0., w, h],
                    &self.board.palette,
                    if frosted {
                        self.board.tint / 100.
                    } else {
                        1.
                    },
                );
                drop(c);
                frame.bevel_for(self.hwnd);
            } else {
                if frosted {
                    source_glass.borrow().draw_blended(
                        frame.dc,
                        self.hwnd,
                        r.right,
                        r.bottom,
                        (self.board.frost_strength * 2.55).round() as u8,
                    );
                }
                let tint = if frosted {
                    self.board.tint / 100.
                } else {
                    1.
                };
                let fused = crate::fusion::fused(self.hwnd);
                let pane = [0., 0., w, h];
                let paint_r = if fused { 0. } else { 30. };
                frame.paint_frosted_chrome_for(self.hwnd, frosted, |chrome_dc| {
                    let c = Canvas::new(chrome_dc, self.dpi);
                    if !crate::surface::managed(&self.board.palette) {
                        c.round(
                            pane,
                            paint_r,
                            base,
                            (tint * 255.).round() as u8,
                            false,
                            false,
                        );
                    }
                    crate::surface::paint(&c, pane, &self.board.palette, tint);
                    c.coating(pane, paint_r);
                    c.draw_pane_overlay(
                        [r.right as u32, r.bottom as u32],
                        self.dpi,
                        tint,
                        paper,
                        [0., 0., w, h],
                    );
                    c.widget_corner_reflection_for(self.hwnd, [0., 0., w, h], paint_r, paper);
                });
            }
            if let Some(b) = self
                .background
                .take()
                .filter(|b| b.width == r.right && b.height == r.bottom && b.dpi == self.dpi)
                .or_else(|| Buffer::plain(r.right, r.bottom, self.dpi))
            {
                b.copy_from(frame.dc);
                self.background = Some(b);
                self.background_key = key;
            }
        }
        let layout = self.layout();
        self.place_editor();
        let palette_rect = self.palette_rect();
        let backing = self.background.as_ref().unwrap();
        let (ink, muted) = if let Some(pair) = self.bg_ink.filter(|_| bg_reused) {
            pair
        } else {
            let lum = crate::contrast::sample(frame.dc, self.dpi, [20., 20., w - 20., h - 20.]);
            let pair = crate::contrast::inks(lum, None);
            self.ink = Some(pair.0);
            self.bg_ink = Some(pair);
            pair
        };
        if !reused_header {
        let folder_rect = self.footer_folder();
        let folder_hover = self.hover.as_ref() == Some(&Action::Folder);
        let folder_down = folder_hover && self.pressed.as_ref() == Some(&Action::Folder);
        frame.background_alpha_for(self.hwnd, own_alpha);
        {
            let c = Canvas::new(frame.dc, self.dpi);
            let header_action = |a: Option<&Action>| match a {
                Some(Action::Settings) => Some(crate::settings_ui::HeaderAction::Settings),
                Some(Action::Hide) => Some(crate::settings_ui::HeaderAction::Hide),
                _ => None,
            };
            crate::settings_ui::draw_widget_header(
                frame.dc,
                self.hwnd,
                self.dpi,
                w,
                "",
                ink,
                header_action(self.hover.as_ref()),
                header_action(self.pressed.as_ref()),
            );
            for (a, rect, label) in self.toolbar() {
                if matches!(a, Action::Settings | Action::Hide) {
                    continue;
                }
                let hover = self.hover.as_ref() == Some(&a);
                let down = hover && self.pressed.as_ref() == Some(&a);
                if a == Action::New {
                    c.soft_shadow(
                        rect,
                        (rect[2] - rect[0]) * 0.5,
                        if down {
                            14.
                        } else if hover {
                            28.
                        } else {
                            19.
                        },
                        if self.chrome().tiny() { 4. } else { 6. },
                        if down { 1.5 } else { 2. },
                    );
                    let mut style = lenses::ENABLED | lenses::PRIMARY;
                    if hover {
                        style |= lenses::HOVER;
                    }
                    if down {
                        style |= lenses::PRESSED;
                    }
                    if crate::contrast::luminance(ink) < 0.5 {
                        style |= lenses::LIGHT;
                    }
                    self.button_lenses.draw(&c, self.dpi, rect, base, style);
                    let x = (rect[0] + rect[2]) * 0.5;
                    let y = (rect[1] + rect[3]) * 0.5;
                    let arm = if self.chrome().tiny() { 5. } else { 6. };
                    c.line(&[(x - arm, y), (x + arm, y)], ink, 255, 1.7);
                    c.line(&[(x, y - arm), (x, y + arm)], ink, 255, 1.7);
                    continue;
                }
                draw_secondary_pill(&c, rect, ink, paper, hover, down);
                if a == Action::Undo {
                    let undo_fg = if hover && self.undo.is_some() {
                        ink
                    } else {
                        muted
                    };
                    let alpha = if self.undo.is_none() {
                        95
                    } else if down {
                        255
                    } else if hover {
                        235
                    } else {
                        180
                    };
                    icons::undo(
                        &c,
                        (rect[0] + rect[2]) * 0.5 - 8.,
                        (rect[1] + rect[3]) * 0.5 - 8.,
                        undo_fg,
                        alpha,
                    );
                } else if a == Action::Done {
                    let alpha = if down {
                        255
                    } else if hover {
                        235
                    } else {
                        220
                    };
                    c.text_alpha(label, rect, 16., false, ink, 1, alpha);
                }
            }
            let search = self.search_rect();
            let search_radius = (search[3] - search[1]) * 0.5;
            let search_accent = source_glass.borrow().raw_wallpaper_accent_for(self.hwnd);
            let search_light = paper || crate::contrast::luminance(ink) < 0.5;
            crate::widget_interaction::draw_search_glass(
                frame.dc,
                self.dpi,
                Some(backing),
                search,
                search_radius,
                search_accent,
                search_light,
                self.board.opacity,
                false,
                !self.chrome().search_icon(),
            );
            if self.chrome().search_icon() {
                let mut style = lenses::ENABLED;
                if self.hover.as_ref() == Some(&Action::Search) {
                    style |= lenses::HOVER;
                }
                if self.pressed.as_ref() == Some(&Action::Search) {
                    style |= lenses::PRESSED;
                }
                if !self.query.is_empty() {
                    style |= lenses::ACTIVE;
                }
                if crate::contrast::luminance(ink) < 0.5 {
                    style |= lenses::LIGHT;
                }
                self.button_lenses
                    .draw(&c, self.dpi, search, search_accent, style);
                icons::search(
                    &c,
                    self.dpi,
                    (search[0] + search[2]) * 0.5 - 8.,
                    (search[1] + search[3]) * 0.5 - 8.,
                    ink,
                    235,
                );
            } else {
                icons::search(
                    &c,
                    self.dpi,
                    search[0] + 12.,
                    search[1] + 8.,
                    ink,
                    if self.query.is_empty() { 155 } else { 235 },
                );
                if let Some(e) = self.editor.as_ref().filter(|e| e.note_id().is_none()) {
                    e.draw(frame.dc, ink);
                } else if self.query.is_empty() {
                    if search[2] - search[0] >= 136. {
                        c.text_alpha(
                            "Search notes…",
                            [
                                search[0] + 34.,
                                search[1] + 6.,
                                search[2] - 12.,
                                search[3] - 4.,
                            ],
                            14.,
                            false,
                            muted,
                            0,
                            108,
                        );
                    }
                } else {
                    c.text(
                        &self.query,
                        [
                            search[0] + 34.,
                            search[1] + 6.,
                            search[2] - 38.,
                            search[3] - 4.,
                        ],
                        14.,
                        false,
                        ink,
                        0,
                    );
                }
                if !self.query.is_empty() {
                    c.text(
                        "×",
                        [
                            search[2] - 36.,
                            search[1] + 3.,
                            search[2] - 6.,
                            search[3] - 3.,
                        ],
                        18.,
                        false,
                        ink,
                        1,
                    );
                }
            }
            c.text(
                &if self.status.is_empty() {
                    format!("{} notes", self.board.notes.len())
                } else {
                    self.status.clone()
                },
                if self.chrome().tiny() {
                    [16., h - 32., w - 80., h - 10.]
                } else {
                    [24., h - 41., w - 94., h - 19.]
                },
                11.,
                false,
                muted,
                0,
            );
            draw_secondary_pill(&c, folder_rect, ink, paper, folder_hover, folder_down);
            let folder_fg = if folder_hover { ink } else { muted };
            let folder_icon_alpha = if folder_down {
                255
            } else if folder_hover {
                235
            } else {
                180
            };
            icons::folder_alpha(
                &c,
                (folder_rect[0] + folder_rect[2]) * 0.5 - 8.,
                (folder_rect[1] + folder_rect[3]) * 0.5 - 8.,
                folder_fg,
                folder_icon_alpha,
            );
        }
        for (a, r, _) in self.toolbar() {
            if a == Action::New
                || ((self.hover.as_ref() == Some(&a) || self.pressed.as_ref() == Some(&a))
                    && !matches!(a, Action::Settings | Action::Hide))
            {
                frame.retain_control_backing(
                    backing,
                    r,
                    if a == Action::New {
                        (r[2] - r[0]) / 2.
                    } else {
                        (r[3] - r[1]) * 0.5
                    },
                    1.,
                );
            }
        }
        if folder_hover || self.pressed.as_ref() == Some(&Action::Folder) {
            frame.retain_control_backing(
                backing,
                folder_rect,
                (folder_rect[3] - folder_rect[1]) * 0.5,
                1.,
            );
        }
        crate::settings_ui::retain_header_backing(&mut frame, backing, self.hwnd, w);
        crate::render::flush(frame.dc);
        if !header_key.is_empty() {
            if let Some(hb) = self
                .header_base
                .take()
                .filter(|b| b.width == r.right && b.height == r.bottom && b.dpi == self.dpi)
                .or_else(|| Buffer::plain(r.right, r.bottom, self.dpi))
            {
                hb.copy_from(frame.dc);
                self.header_base = Some(hb);
                self.header_base_key = header_key;
            }
        } else {
            self.header_base_key.clear();
        }
        }
        let fade_base = if self.scroll.max > 0. {
            let had_valid = reused_header
                && self
                    .list_base
                    .as_ref()
                    .is_some_and(|b| b.width == r.right && b.height == r.bottom && b.dpi == self.dpi);
            let base = self
                .list_base
                .take()
                .filter(|b| b.width == r.right && b.height == r.bottom && b.dpi == self.dpi)
                .or_else(|| Buffer::plain(r.right, r.bottom, self.dpi));
            if let Some(b) = &base {
                if !had_valid {
                    b.copy_from(frame.dc);
                }
            }
            base
        } else {
            None
        };
        // Content is clipped before drawing, not a full-board screenshot buffer.
        let saved = SaveDC(frame.dc);
        IntersectClipRect(
            frame.dc,
            0,
            (self.viewport()[0] * self.dpi) as i32,
            r.right,
            (self.viewport()[1] * self.dpi) as i32,
        );
        let now = self.now();
        let scrolling = self.scroll.moving(now);
        let tiny = self.chrome().tiny();
        if self.card_cache.len() > 128 {
            self.card_cache
                .retain(|id, _| self.board.notes.iter().any(|n| n.id == *id));
        }
        if self.text_cache.len() > 128 {
            self.text_cache
                .retain(|id, _| self.board.notes.iter().any(|n| n.id == *id));
        }
        let mut batch = Some(crate::render::Batch::new(frame.dc, self.dpi));
        {
            for (pos, (id, rect)) in layout.iter().enumerate() {
                if rect[3] < self.viewport()[0] || rect[1] > self.viewport()[1] {
                    continue;
                }
                let Some(note_idx) = self.board.notes.iter().position(|n| n.id == *id) else {
                    continue;
                };
                let hover_t = if scrolling { 0. } else { self.card_hover(id, now) };
                let note = &self.board.notes[note_idx];
                let [x, y, right, bottom] = *rect;
                let color = Self::color(note);
                let has_editor = self
                    .editor
                    .as_ref()
                    .is_some_and(|e| e.note_id().as_deref() == Some(id.as_str()));
                let popped_out = popout::is_open(id);
                let popout_hover =
                    !scrolling && self.hover.as_ref() == Some(&Action::PopOut(id.clone()));
                let pin_hover = !scrolling && self.hover.as_ref() == Some(&Action::Pin(id.clone()));
                let delete_hover =
                    !scrolling && self.hover.as_ref() == Some(&Action::Delete(id.clone()));
                let number = (index && !tiny).then_some(pos + 1);
                if !has_editor && hover_t <= 0.001 && !popout_hover && !pin_hover && !delete_hover {
                    use std::hash::{Hash, Hasher};
                    let pad_px = if honey {
                        (3. * self.dpi).ceil() as u32
                    } else {
                        (1. * self.dpi).ceil() as u32
                    };
                    let pad = pad_px as f32 / self.dpi;
                    let cw_px = ((right - x) * self.dpi).round().max(1.) as u32;
                    let ch_px = ((bottom - y) * self.dpi).round().max(1.) as u32;
                    let ax = (x * self.dpi).round() / self.dpi;
                    let mut hasher = std::collections::hash_map::DefaultHasher::new();
                    note.body.hash(&mut hasher);
                    note.rtf.hash(&mut hasher);
                    for name in &note.images {
                        name.hash(&mut hasher);
                        self.image_cache.contains_key(name).hash(&mut hasher);
                    }
                    let day = icons::note_day(note.updated_at);
                    let card_key = format!(
                        "{}:{}:{}:{}:{}:{}:{}:{}:{}:{:?}:{}:{}",
                        cw_px,
                        ch_px,
                        self.dpi.to_bits(),
                        self.board.design,
                        color,
                        note.pinned,
                        popped_out,
                        ink,
                        muted,
                        number,
                        day,
                        hasher.finish()
                    );
                    if !self.moving && self.card_cache.get(id).is_none_or(|(k, _)| *k != card_key) {
                        let local = [
                            pad,
                            pad,
                            pad + cw_px as f32 / self.dpi,
                            pad + ch_px as f32 / self.dpi,
                        ];
                        let dpi = self.dpi;
                        let card_size = [cw_px as f32 / dpi, ch_px as f32 / dpi];
                        let text_w = (card_size[0] - type_scale.left - 16.).max(type_scale.body);
                        let images_h =
                            Self::cached_note_images_height(note, text_w, &self.image_cache);
                        let rich_text = if !note.body.trim().is_empty() {
                            Self::cached_rich_text(
                                self.hwnd,
                                &mut self.rich_raster,
                                &mut self.text_cache,
                                note,
                                card_size,
                                images_h,
                                dpi,
                                &type_scale,
                                ink,
                            )
                        } else {
                            None
                        };
                        let typography = &mut self.typography;
                        let image_cache = &self.image_cache;
                        if let Some(sprite) = Canvas::render_sprite(
                            cw_px + pad_px * 2,
                            ch_px + pad_px * 2,
                            dpi,
                            |c| {
                                Self::draw_card_contents(
                                    c,
                                    note,
                                    local,
                                    color,
                                    ink,
                                    muted,
                                    paper,
                                    index,
                                    honey,
                                    tiny,
                                    number,
                                    0.,
                                    popped_out,
                                    false,
                                    false,
                                    false,
                                    &type_scale,
                                    typography,
                                    image_cache,
                                    dpi,
                                    true,
                                    rich_text,
                                );
                            },
                        ) {
                            self.card_cache.insert(id.clone(), (card_key.clone(), sprite));
                        }
                    }
                    if let (Some(b), Some((_, sprite))) =
                        (&batch, self.card_cache.get(id).filter(|(k, _)| *k == card_key))
                    {
                        if self.board.opacity < 100. {
                            let card_r = if paper {
                                14.
                            } else if index {
                                0.
                            } else {
                                18.
                            };
                            if scrolling {
                                backing.restore_glass_card_fast(frame.dc, *rect, card_r);
                            } else {
                                backing.restore_glass_card(frame.dc, *rect, card_r);
                            }
                        }
                        let [sw, sh] = sprite.pixel_size();
                        let ay = if scrolling {
                            y
                        } else {
                            (y * self.dpi).round() / self.dpi
                        };
                        let sprite_rect = [
                            ax - pad,
                            ay - pad,
                            ax - pad + sw as f32 / self.dpi,
                            ay - pad + sh as f32 / self.dpi,
                        ];
                        if b.blit(sprite, sprite_rect, !scrolling) {
                            continue;
                        }
                    }
                }
                batch.take();
                // At full background opacity the cached frame already contains
                // this exact backing. Avoid a GDI flush and pixel mask per card.
                if self.board.opacity < 100. {
                    let card_r = if paper {
                        14.
                    } else if index {
                        0.
                    } else {
                        18.
                    };
                    if scrolling {
                        backing.restore_glass_card_fast(frame.dc, *rect, card_r);
                    } else {
                        backing.restore_glass_card(frame.dc, *rect, card_r);
                    }
                }
                let cw_px = ((right - x) * self.dpi).round().max(1.) as u32;
                let ch_px = ((bottom - y) * self.dpi).round().max(1.) as u32;
                let card_size = [cw_px as f32 / self.dpi, ch_px as f32 / self.dpi];
                let text_w = (card_size[0] - type_scale.left - 16.).max(type_scale.body);
                let images_h = Self::cached_note_images_height(note, text_w, &self.image_cache);
                let rich_text = if !has_editor && !note.body.trim().is_empty() {
                    Self::cached_rich_text(
                        self.hwnd,
                        &mut self.rich_raster,
                        &mut self.text_cache,
                        note,
                        card_size,
                        images_h,
                        self.dpi,
                        &type_scale,
                        ink,
                    )
                } else {
                    None
                };
                let c = Canvas::new(frame.dc, self.dpi);
                Self::draw_card_contents(
                    &c,
                    note,
                    *rect,
                    color,
                    ink,
                    muted,
                    paper,
                    index,
                    honey,
                    tiny,
                    number,
                    hover_t,
                    popped_out,
                    popout_hover,
                    pin_hover,
                    delete_hover,
                    &type_scale,
                    &mut self.typography,
                    &self.image_cache,
                    self.dpi,
                    !has_editor,
                    rich_text,
                );
                drop(c);
                if let Some(e) = self
                    .editor
                    .as_ref()
                    .filter(|e| e.note_id().as_deref() == Some(id.as_str()))
                {
                    e.draw(frame.dc, ink);
                }
            }
            if let Some((sel_id, sel_idx)) = self.selected_image.clone() {
                if let Some((_, card_rect)) = layout.iter().find(|(id, _)| *id == sel_id) {
                    if let Some(note) = self.board.notes.iter().find(|n| n.id == sel_id) {
                        let rects = compute_image_rects(
                            note,
                            *card_rect,
                            &type_scale,
                            &mut self.typography,
                            &self.image_cache,
                            self.dpi,
                        );
                        if let Some(&ir) = rects.get(sel_idx) {
                            if ir[2] > ir[0] && ir[3] > ir[1] {
                                let c = Canvas::new(frame.dc, self.dpi);
                                c.round(
                                    [ir[0] - 1., ir[1] - 1., ir[2] + 1., ir[3] + 1.],
                                    6.,
                                    rgb(96, 165, 250),
                                    0,
                                    false,
                                    true,
                                );
                                let dr = image_delete_rect(ir);
                                c.round(dr, 10., rgb(24, 24, 28), 210, false, true);
                                c.text("×", dr, 13., true, rgb(255, 255, 255), 1);
                            }
                        }
                    }
                }
            }
            if let Some(drag) = &self.image_drag {
                if drag.active {
                    if let Some((_, target_rect)) =
                        layout.iter().find(|(_, r)| inside(drag.current, *r))
                    {
                        let c = Canvas::new(frame.dc, self.dpi);
                        c.round(*target_rect, 18., rgb(96, 165, 250), 28, false, true);
                    }
                }
            }
            if layout.is_empty() && self.viewport()[1] > self.viewport()[0] {
                batch.take();
                let c = Canvas::new(frame.dc, self.dpi);
                let top = self.content_top() + if self.chrome().tiny() { 8. } else { 20. };
                c.text(
                    if self.query.is_empty() {
                        "Your thoughts here"
                    } else {
                        "No matching notes"
                    },
                    [16., top, w - 16., top + 24.],
                    if self.chrome().tiny() { 13. } else { 19. },
                    true,
                    ink,
                    1,
                );
                if !self.chrome().tiny() {
                    c.text(
                        "Create a note with + or Ctrl + N",
                        [24., top + 32., w - 24., top + 60.],
                        12.,
                        false,
                        muted,
                        1,
                    );
                }
            }
        }
        drop(batch);
        RestoreDC(frame.dc, saved);
        if let Some(base) = &fade_base {
            let viewport = self.viewport();
            let offset = self
                .paint_scroll
                .unwrap_or_else(|| self.scroll.value(self.now()));
            // Reveal each fade gradually as content enters that edge; full
            // notes at the first/last scroll stop retain their original rim.
            let top = viewport[0] - (14. - offset).max(0.);
            let bottom = viewport[1] + (26. - (self.scroll.max - offset)).max(0.);
            frame.fade_list(base, top, bottom);
        }
        self.list_base = fade_base;
        if let Some((id, r)) = &palette_rect {
            let c = Canvas::new(frame.dc, self.dpi);
            backing.restore_glass_card(frame.dc, *r, 12.);
            c.glass_surface(*r, 12., 100, paper);
            if let Some(note) = self.board.notes.iter().find(|n| n.id == *id) {
                for (i, color) in model::COLORS.iter().enumerate() {
                    let mut swatch = note.clone();
                    swatch.color = (*color).into();
                    let cols = layout::palette_columns(*r);
                    let x = r[0] + 8. + (i % cols) as f32 * 24.;
                    let y = r[1] + 10. + (i / cols) as f32 * 24.;
                    icons::bead(&c, x, y, Self::color(&swatch));
                    if note.color == *color {
                        c.round(
                            [x - 3., y - 3., x + 19., y + 19.],
                            11.,
                            ink,
                            220,
                            true,
                            false,
                        );
                    }
                }
            }
        }
        if self.scrollbar_visible {
            if let Some(bar) = crate::geometry::scrollbar(
                w as i32,
                (self.viewport()[1] + 40.) as i32,
                self.viewport()[0] as i32,
                self.scroll.max,
                self.scroll.value(self.now()),
            ) {
                frame.fill_round(bar, 2., ink, 120);
            }
        }
        self.paint_scroll = None;
        frame.present_with_alpha(self.hwnd, true);
        self.frame = Some(frame);
        EndPaint(self.hwnd, &ps);
        if self.resizing {
            if let Some(shadow) = &self.shadow {
                shadow.hide();
            }
        } else if let Some(shadow) = &mut self.shadow {
            shadow.sync_with_radius(self.hwnd, self.dpi, (self.board.opacity * 2.55) as u8, 30.);
        }
        if IsWindowVisible(self.hwnd) != 0 && self.animating(self.now()) {
            crate::motion::pace_vsync(
                self.hwnd,
                frame_started,
                &mut self.frame_queued,
                crate::motion::VSYNC_FRAME,
            );
        }
    }
}
fn draw_secondary_pill(
    c: &Canvas,
    rect: [f32; 4],
    ink: u32,
    paper: bool,
    hover: bool,
    down: bool,
) {
    if !hover {
        return;
    }
    let radius = (rect[3] - rect[1]) * 0.5;
    let light = paper || crate::contrast::luminance(ink) < 0.5;
    c.hover_surface(rect, radius, if down { 0.9 } else { 0.7 }, light);
    if down {
        c.round(rect, radius, ink, if light { 38 } else { 48 }, false, false);
    }
}
unsafe fn open_folder_in_shell(folder: &Path) -> Result<(), String> {
    let res = windows_sys::Win32::UI::Shell::ShellExecuteW(
        null_mut(),
        wide("open").as_ptr(),
        wide(folder).as_ptr(),
        null(),
        null(),
        SW_SHOWNORMAL,
    ) as isize;
    if res <= 32 {
        Err(format!(
            "Failed to open folder {} (ShellExecuteW={res})",
            folder.display()
        ))
    } else {
        Ok(())
    }
}
fn inside(p: [f32; 2], r: [f32; 4]) -> bool {
    p[0] >= r[0] && p[0] < r[2] && p[1] >= r[1] && p[1] < r[3]
}
unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // These responses must also hold during synchronous callbacks from
    // UpdateLayeredWindow/SetWindowPos while paint owns the state borrow.
    // Otherwise default nonclient calculation can shrink a layered HWND to
    // its smaller client dimensions on each successive frame.
    if msg == WM_NCCALCSIZE {
        return 0;
    }
    if msg == WM_ERASEBKGND {
        return 1;
    }
    if msg == WM_NCCREATE {
        let create = &*(l as *const CREATESTRUCTW);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize);
        return 1;
    }
    if msg == WM_NCDESTROY {
        crate::gpu::remove_surface(hwnd);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        return DefWindowProcW(hwnd, msg, w, l);
    }
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<State>;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, w, l);
    }
    let Ok(mut s) = (*ptr).try_borrow_mut() else {
        return DefWindowProcW(hwnd, msg, w, l);
    };
    match msg {
        WM_PAINT => {
            s.paint();
            0
        }
        WM_NCHITTEST => {
            let mut p = POINT {
                x: point(l)[0] as i32,
                y: point(l)[1] as i32,
            };
            ScreenToClient(hwnd, &mut p);
            let size = s.dimensions();
            let p = [p.x as f32 / s.dpi, p.y as f32 / s.dpi];
            let edge = crate::geometry::widget_edge(p[0], p[1], size[0], size[1]);
            let actionable = s.hit(p).is_some();
            // Tiny header/footer buttons sit inside the diagonal corner grip.
            // Their hit targets win there; the outer resize band stays free.
            if edge != HTCLIENT
                && (!actionable
                    || crate::compositor::distance(p[0], p[1], size[0], size[1], 30., 4.) > -4.)
            {
                return edge as isize;
            }
            if p[1] < 58. && !actionable {
                HTCAPTION as isize
            } else {
                HTCLIENT as isize
            }
        }
        WM_GETMINMAXINFO => {
            let m = &mut *(l as *mut MINMAXINFO);
            m.ptMinTrackSize = POINT {
                x: (model::MIN_SIZE as f32 * s.dpi) as i32,
                y: (model::MIN_SIZE as f32 * s.dpi) as i32,
            };
            m.ptMaxTrackSize = POINT {
                x: (1600. * s.dpi) as i32,
                y: (1200. * s.dpi) as i32,
            };
            0
        }
        WM_NCLBUTTONDOWN => {
            if s.editor.is_some() || s.palette_note.is_some() {
                s.finish_editor();
                s.palette_note = None;
                InvalidateRect(hwnd, null(), 0);
            }
            drop(s);
            DefWindowProcW(hwnd, msg, w, l)
        }
        WM_LBUTTONDOWN => {
            let p = point(l).map(|v| v / s.dpi);
            s.scrollbar_drag = None;
            if let Some((sel_id, sel_idx)) = s.selected_image.clone() {
                if let Some((_, card_rect)) = s.layout().into_iter().find(|(id, _)| *id == sel_id)
                {
                    let rects = s.note_image_rects(&sel_id, card_rect);
                    if let Some(&ir) = rects.get(sel_idx) {
                        if inside(p, image_delete_rect(ir)) {
                            s.delete_selected_image();
                            InvalidateRect(hwnd, null(), 0);
                            return 0;
                        }
                    }
                }
            }
            if let Some((id, idx, _)) = s.hit_image(p) {
                if s
                    .editor
                    .as_ref()
                    .and_then(|e| e.note_id())
                    .as_deref()
                    != Some(id.as_str())
                {
                    s.finish_editor();
                }
                s.selected_image = Some((id.clone(), idx));
                s.image_drag = Some(ImageDrag {
                    note_id: id,
                    index: idx,
                    start: p,
                    current: p,
                    active: false,
                });
                SetFocus(hwnd);
                SetCapture(hwnd);
                InvalidateRect(hwnd, null(), 0);
                return 0;
            }
            s.selected_image = None;
            if let Some(bar) = crate::geometry::scrollbar(
                s.dimensions()[0] as i32,
                (s.viewport()[1] + 40.) as i32,
                s.viewport()[0] as i32,
                s.scroll.max,
                s.scroll.value(s.now()),
            ) {
                if inside(p, [bar[0] - 5., bar[1], bar[2] + 5., bar[3]]) {
                    s.scrollbar_drag = Some(p[1] - bar[1]);
                }
            }
            if s.scrollbar_drag.is_some() {
                s.pressed = None;
                SetCapture(hwnd);
                InvalidateRect(hwnd, null(), 0);
                return 0;
            }
            let hit = s.hit(p);
            s.pressed = hit.clone();
            if hit != s.hover {
                s.hover = hit;
                s.sync_hover();
            }
            SetCapture(hwnd);
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_LBUTTONUP => {
            ReleaseCapture();
            let dpi = s.dpi;
            let p = point(l).map(|v| v / dpi);
            if let Some(drag) = s.image_drag.take() {
                if drag.active {
                    s.move_image(&drag.note_id, drag.index, p);
                }
                InvalidateRect(hwnd, null(), 0);
                return 0;
            }
            if s.scrollbar_drag.take().is_some() {
                s.pressed = None;
                if !s.cursor_in_widget() {
                    s.handle_mouse_leave(false);
                } else {
                    InvalidateRect(hwnd, null(), 0);
                }
                return 0;
            }
            let a = s.pressed.take();
            let hit = s.hit(p);
            if a.is_some() && a == hit {
                s.action(a.unwrap());
            } else if a.is_some() {
                if hit != s.hover {
                    s.hover = hit;
                    s.sync_hover();
                }
                InvalidateRect(hwnd, null(), 0);
            } else if hit.is_none() && (s.editor.is_some() || s.palette_note.is_some()) {
                s.finish_editor();
                s.palette_note = None;
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_CAPTURECHANGED | WM_CANCELMODE => {
            s.pressed = None;
            s.scrollbar_drag = None;
            s.image_drag = None;
            if s.moving || s.resizing {
                let st = &mut *s;
                crate::widget_interaction::exit_size_move(hwnd, &mut st.moving, &mut st.resizing);
                st.background_key.clear();
            }
            if msg == WM_CANCELMODE {
                ReleaseCapture();
                InvalidateRect(hwnd, null(), 0);
                drop(s);
                return DefWindowProcW(hwnd, msg, w, l);
            }
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_LBUTTONDBLCLK => {
            let dpi = s.dpi;
            let p = point(l).map(|v| v / dpi);
            if let Some(id) = s.hit_card_header_strip(p) {
                s.action(Action::PopOut(id));
            } else if s.hit(p).is_none() {
                s.action(Action::New);
            }
            0
        }
        WM_MOUSEMOVE => {
            let p = point(l).map(|v| v / s.dpi);
            if let Some(drag) = &mut s.image_drag {
                drag.current = p;
                if (p[0] - drag.start[0]).hypot(p[1] - drag.start[1]) > 4. {
                    drag.active = true;
                }
                InvalidateRect(hwnd, null(), 0);
                return 0;
            }
            if let Some(grab) = s.scrollbar_drag {
                let value = crate::geometry::scroll_drag(
                    (s.viewport()[1] + 40.) as i32,
                    s.viewport()[0] as i32,
                    s.scroll.max,
                    p[1],
                    grab,
                );
                s.scroll.snap(value);
            }
            let hover = s.hit(p);
            if hover != s.hover || !s.scrollbar_visible || s.scrollbar_drag.is_some() {
                s.hover = hover;
                s.scrollbar_visible = true;
                s.sync_hover();
                InvalidateRect(hwnd, null(), 0);
            }
            let mut track = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            TrackMouseEvent(&mut track);
            0
        }
        WM_MOUSELEAVE => {
            let inside_widget = s.cursor_in_widget();
            s.handle_mouse_leave(inside_widget);
            0
        }
        WM_NCMOUSEMOVE => {
            if !s.scrollbar_visible {
                s.scrollbar_visible = true;
                InvalidateRect(hwnd, null(), 0);
            }
            if s.hover.take().is_some() {
                s.sync_hover();
                InvalidateRect(hwnd, null(), 0);
            }
            let mut track = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE | TME_NONCLIENT,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            TrackMouseEvent(&mut track);
            drop(s);
            DefWindowProcW(hwnd, msg, w, l)
        }
        0x02A2 /* WM_NCMOUSELEAVE */ => {
            let inside_widget = s.cursor_in_widget();
            s.handle_mouse_leave(inside_widget);
            0
        }
        WM_DROPFILES => {
            s.drop_files(w as windows_sys::Win32::UI::Shell::HDROP);
            0
        }
        EDITOR_HOVER => {
            let inside_widget = s.cursor_in_widget();
            s.handle_editor_hover(w != 0, inside_widget);
            0
        }
        EDITOR_FOCUS => {
            if s.selected_image.take().is_some() {
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_KEYDOWN => {
            if (w == VK_DELETE as usize || w == VK_BACK as usize)
                && s.selected_image.is_some()
            {
                s.delete_selected_image();
                InvalidateRect(hwnd, null(), 0);
                return 0;
            }
            if w == VK_ESCAPE as usize && s.selected_image.is_some() {
                s.selected_image = None;
                InvalidateRect(hwnd, null(), 0);
                return 0;
            }
            drop(s);
            DefWindowProcW(hwnd, msg, w, l)
        }
        WM_MOUSEWHEEL => {
            let now = s.now();
            s.scroll
                .by(-((w >> 16) as u16 as i16) as f32 / 120. * 96., now);
            s.scrollbar_visible = true;
            if s.scroll_clock.is_none() {
                s.scroll_clock = Some(crate::motion::FrameClock::start());
            }
            SetTimer(hwnd, ANIMATE, crate::motion::frame_interval_ms(), None);
            if !s.frame_queued {
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_TIMER if w == ANIMATE => {
            crate::motion::reclaim_stale_frame(
                hwnd,
                crate::motion::VSYNC_FRAME,
                &mut s.frame_queued,
            );
            if !s.frame_queued {
                InvalidateRect(hwnd, null(), 0);
            }
            if !s.animating(s.now()) {
                KillTimer(hwnd, ANIMATE);
                s.scroll_clock = None;
            }
            0
        }
        m if m == crate::motion::VSYNC_FRAME => {
            s.frame_queued = false;
            if s.animating(s.now()) {
                InvalidateRect(hwnd, null(), 0);
            } else {
                KillTimer(hwnd, ANIMATE);
                s.scroll_clock = None;
            }
            0
        }
        WM_TIMER if w == SAVE => {
            s.consume();
            s.flush();
            0
        }
        EVENTS => {
            s.consume();
            0
        }
        popout::POPOUT_SYNC => {
            s.process_popout_commands();
            0
        }
        settings::MESSAGE => {
            s.settings_changed();
            0
        }
        m if m == crate::multi_monitor::WIDGET_SYNC_MESSAGE => {
            s.reload_from_shared();
            0
        }
        REDRAW => {
            InvalidateRect(hwnd, null(), 0);
            0
        }
        KEY => {
            match w {
                0x4e => s.action(Action::New),
                0x46 => s.action(Action::Search),
                0x57 => s.hide(),
                0x1b => {
                    s.finish_editor();
                    s.query.clear();
                    InvalidateRect(hwnd, null(), 0);
                }
                0x42 | 0x49 | 0x55 | 0x53 => {}
                _ => {}
            }
            0
        }
        WM_ENTERSIZEMOVE => {
            crate::widget_interaction::enter_size_move(&mut s.moving);
            s.finish_editor();
            0
        }
        WM_SIZING => {
            {
                let s = &mut *s;
                crate::widget_interaction::start_resize(hwnd, &mut s.resizing, s.shadow.as_ref());
            }
            drop(s);
            DefWindowProcW(hwnd, msg, w, l)
        }
        WM_EXITSIZEMOVE => {
            let s = &mut *s;
            crate::widget_interaction::exit_size_move(hwnd, &mut s.moving, &mut s.resizing);
            s.background_key.clear();
            s.overlay = None;
            s.bounds();
            InvalidateRect(hwnd, null(), 0);
            0
        }
        windows_sys::Win32::UI::WindowsAndMessaging::WM_MOVE => {
            if crate::widget_interaction::should_paint_move(hwnd, s.resizing) {
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_SIZE => {
            let width = (l as u32 & 0xffff) as i32;
            let height = ((l as u32 >> 16) & 0xffff) as i32;
            if s.moving {
                let s = &mut *s;
                crate::widget_interaction::start_resize(hwnd, &mut s.resizing, s.shadow.as_ref());
            }
            if width > 0
                && height > 0
                && s.frame
                    .as_ref()
                    .is_none_or(|b| !b.matches_geometry(width, height, s.dpi, 30.))
                && crate::widget_interaction::should_paint_resize(
                    hwnd,
                    s.moving,
                    s.frame.is_some(),
                )
            {
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_WINDOWPOSCHANGING => {
            let dpi = s.dpi;
            let resizing = s.resizing;
            crate::widget_interaction::on_window_pos_changed(
                &*(l as *const WINDOWPOS),
                resizing,
                &mut s.shadow,
                dpi,
            );
            drop(s);
            DefWindowProcW(hwnd, msg, w, l)
        }
        WM_SETTINGCHANGE | WM_DISPLAYCHANGE => {
            if let Some(glass) = &s.local_glass {
                glass.borrow_mut().sync_from(&s.glass.borrow());
            }
            s.background_key.clear();
            s.overlay = None;
            let prev_dpi = s.dpi;
            let live_dpi = crate::geometry::window_dpi(hwnd);
            let pre_dpi_changed = (prev_dpi - live_dpi).abs() > 0.005;
            s.dpi = live_dpi;
            drop(s);
            let (dpi, clamped) = crate::geometry::clamp_window_to_work(
                hwnd,
                [model::MIN_SIZE, model::MIN_SIZE],
                prev_dpi,
            );
            if let Ok(mut s) = (*ptr).try_borrow_mut() {
                if pre_dpi_changed || (s.dpi - dpi).abs() > 0.005 || clamped {
                    s.dpi = dpi;
                    s.finish_editor();
                    s.frame = None;
                    s.background = None;
                    s.header_base = None;
                    s.list_base = None;
                    s.background_key.clear();
                    s.rich_raster = None;
                    s.text_cache.clear();
                    s.card_cache.clear();
                    s.update_local_blur();
                }
                if let Some(host) = &mut s.settings {
                    host.refit();
                }
            }
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_DPICHANGED => {
            let new_dpi = ((w as u16) as f32 / 96.).max(1.);
            s.dpi = new_dpi;
            s.finish_editor();
            s.rich_raster = None;
            s.text_cache.clear();
            s.card_cache.clear();
            s.update_local_blur();
            s.background_key.clear();
            let r = crate::geometry::clamp_dpi_rect(
                *(l as *const RECT),
                [model::MIN_SIZE, model::MIN_SIZE],
                new_dpi,
            );
            drop(s);
            SetWindowPos(
                hwnd,
                null_mut(),
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_ACTIVATE if (w as u16) as u32 == WA_INACTIVE => {
            let target = l as HWND;
            let to_settings = s
                .settings
                .as_ref()
                .is_some_and(|h| !target.is_null() && h.hwnd() == target);
            if !to_settings {
                s.finish_editor();
                s.palette_note = None;
                InvalidateRect(hwnd, null(), 0);
            } else if let Some(e) = &s.editor {
                e.flush();
                s.consume();
            }
            s.flush();
            0
        }
        WM_CLOSE => {
            s.hide();
            0
        }
        _ => {
            // DefWindowProc may run the native move/resize modal loop or send
            // WM_SIZE synchronously. Those callbacks need to borrow our state.
            drop(s);
            DefWindowProcW(hwnd, msg, w, l)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "Explicit renderer capture only; hidden HWND, no live app changes"]
    fn capture_refined_themes() {
        let _ui = crate::native_ui_test_lock();
        unsafe {
            let _runtime = crate::render::Runtime::start().unwrap();
            let root = std::env::temp_dir().join(format!(
                "lumen-notes-capture-{}-{}",
                std::process::id(),
                model::now()
            ));
            let mut board = model::Board::default();
            board.size = [420, 650];
            board.position = Some([160, 120]);
            for (i,body)in [
                "Today<br>Make room for what matters.<br>A small step is still progress.",
                "Một chút mỗi ngày<br>Ghi lại ý tưởng, rồi quay lại khi cần.<br>Chữ rõ, khoảng cách nhẹ nhàng.",
                "Studio notes<br>Soft light, quiet colours.<br>Keep the useful details close.",
                "Reading list<br>A book for the weekend.<br>A page worth coming back to.",
                "Small idea<br>Give the next good thought<br>a little space to grow.",
                "Later<br>Pick up coffee beans.<br>Take a walk before sunset.",
            ].iter().enumerate(){board.create().unwrap();let n=board.notes.last_mut().unwrap();n.body=(*body).into();n.color=["sky","mint","peach","violet","rose","slate"][i].into();n.updated_at=model::now()-i as u64*3_600_000;n.pinned=i==0;}
            board.save(&root).unwrap();
            let original = std::fs::read(root.join("config/native-notes.json")).unwrap();
            let glass = Rc::new(RefCell::new(Glass::new(13., 1.)));
            glass.borrow_mut().refresh();
            let host = Host::create(&root, glass, true, true).unwrap();
            let output = crate::model::root().join(".scratch/notes-themes-refined");
            std::fs::create_dir_all(&output).unwrap();
            {
                let mut s = host.state.borrow_mut();
                assert_eq!(IsWindowVisible(s.hwnd), 0);
                let save = |s: &State, name: &str| {
                    let frame = s.frame.as_ref().unwrap();
                    let mut pixels = frame.snapshot();
                    for p in pixels.chunks_exact_mut(4) {
                        p.swap(0, 2);
                        let a = p[3] as u32;
                        if a > 0 && a < 255 {
                            for c in &mut p[..3] {
                                *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8;
                            }
                        }
                    }
                    image::save_buffer(
                        output.join(name),
                        &pixels,
                        frame.width as u32,
                        frame.height as u32,
                        image::ColorType::Rgba8,
                    )
                    .unwrap();
                };
                for (i, design) in model::DESIGNS.iter().enumerate() {
                    s.board.design = (*design).into();
                    s.background_key.clear();
                    s.scroll.snap(0.);
                    s.paint();
                    assert!(
                        s.add_rect()[3] - s.add_rect()[1] > s.search_rect()[3] - s.search_rect()[1]
                    );
                    save(&s, &format!("{}-{}.png", i + 1, design));
                    let max = s.scroll.max;
                    s.scroll.snap(max * 0.48);
                    s.paint();
                    assert!(s.list_base.is_some());
                    let viewport = s.viewport();
                    let frame = s.frame.as_ref().unwrap();
                    let base = s.list_base.as_ref().unwrap();
                    let pixels = frame.snapshot();
                    let background = base.snapshot();
                    let x = (210. * s.dpi) as usize;
                    for dip in [viewport[0] + 0.25, viewport[1] - 0.25] {
                        let y = (dip * s.dpi) as usize;
                        let offset = (y * frame.width as usize + x) * 4;
                        assert!(
                            (0..3).all(|c| (pixels[offset + c] as i32
                                - background[offset + c] as i32)
                                .abs()
                                <= 4),
                            "Both viewport edges must fade back to the chrome"
                        );
                    }
                    save(&s, &format!("{}-{}-scroll.png", i + 1, design));
                    // Regress compact/large edge spacing against the actual
                    // layout and rendered buffer, without showing the host.
                    for [width, height] in [
                        [160, 160],
                        [160, 320],
                        [320, 160],
                        [240, 240],
                        [300, 650],
                        [880, 540],
                    ] {
                        let hwnd = s.hwnd;
                        let dpi = s.dpi;
                        drop(s); // Native resize callbacks can borrow State.
                        SetWindowPos(
                            hwnd,
                            null_mut(),
                            0,
                            0,
                            (width as f32 * dpi) as i32,
                            (height as f32 * dpi) as i32,
                            SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
                        );
                        s = host.state.borrow_mut();
                        s.background_key.clear();
                        s.scroll.snap(0.);
                        s.paint();
                        let [w, h] = s.dimensions();
                        let add = s.add_rect();
                        let search = s.search_rect();
                        let tiny = s.chrome().tiny();
                        assert!(
                            add[0] >= 12.
                                && add[1] >= 12.
                                && add[2] + if tiny { 4. } else { 12. } <= search[0]
                        );
                        assert!(
                            search[2] > search[0]
                                && search[3] + if tiny { 8. } else { 14. } <= s.content_top()
                        );
                        for (_, r) in s.layout() {
                            let inset = if tiny { 12. } else { 16. };
                            assert!(r[0] >= inset && r[2] <= w - inset && r[2] > r[0]);
                        }
                        assert!(s.footer_folder()[2] <= w - 12. && s.footer_folder()[3] <= h - 8.);
                        save(
                            &s,
                            &format!("{}-{}-{}x{}.png", i + 1, design, width, height),
                        );
                    }
                    let hwnd = s.hwnd;
                    let dpi = s.dpi;
                    drop(s);
                    SetWindowPos(
                        hwnd,
                        null_mut(),
                        0,
                        0,
                        (420. * dpi) as i32,
                        (650. * dpi) as i32,
                        SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                    s = host.state.borrow_mut();
                    s.background_key.clear();
                    assert_eq!(
                        IsWindowVisible(s.hwnd),
                        0,
                        "Captures must never show a desktop window"
                    );
                }
                let [w, h] = s.dimensions();
                assert!(matches!(s.hit([w - 36., h - 30.]), Some(Action::Folder)));
                s.board.notes.clear();
                s.paint();
                assert!(
                    s.list_base.is_none(),
                    "No overflow buffer is retained for an empty board"
                );
            }
            drop(host);
            assert!(std::fs::read(root.join("config/native-notes.json")).unwrap() == original);
            let shots: Vec<_> = model::DESIGNS
                .iter()
                .enumerate()
                .map(|(i, name)| {
                    image::open(output.join(format!("{}-{}.png", i + 1, name)))
                        .unwrap()
                        .into_rgba8()
                })
                .collect();
            let width = shots[0].width();
            let height = shots[0].height();
            let mut gallery = image::RgbaImage::from_pixel(
                width * 2 + 48,
                height * 2 + 48,
                image::Rgba([23, 24, 36, 255]),
            );
            for (i, shot) in shots.iter().enumerate() {
                image::imageops::overlay(
                    &mut gallery,
                    shot,
                    (16 + (i as u32 % 2) * (width + 16)) as i64,
                    (16 + (i as u32 / 2) * (height + 16)) as i64,
                );
            }
            gallery.save(output.join("notes-themes.png")).unwrap();
            std::fs::remove_dir_all(root).unwrap();
        }
    }
    #[test]
    fn tiny_layout_keeps_native_input_and_corner_button_hits_usable() {
        let _ui = crate::native_ui_test_lock();
        unsafe {
            let _runtime = crate::render::Runtime::start().unwrap();
            let root = std::env::temp_dir().join(format!(
                "lumen-tiny-notes-{}-{}",
                std::process::id(),
                model::now()
            ));
            let mut board = model::Board::default();
            board.size = [160, 160];
            board.create().unwrap();
            board.save(&root).unwrap();
            let original = std::fs::read(root.join("config/native-notes.json")).unwrap();
            let glass = Rc::new(RefCell::new(Glass::new(13., 1.)));
            glass.borrow_mut().refresh();
            let host = Host::create(&root, glass, true, true).unwrap();
            let hit_dpi = host.state.borrow().dpi;
            crate::geometry::assert_widget_corner_hits(host.hwnd(), hit_dpi);
            let hwnd = host.hwnd();
            let mut min: MINMAXINFO = zeroed();
            SendMessageW(hwnd, WM_GETMINMAXINFO, 0, &mut min as *mut _ as isize);
            assert_eq!(
                min.ptMinTrackSize.x,
                (160. * host.state.borrow().dpi) as i32
            );
            for design in model::DESIGNS {
                let mut s = host.state.borrow_mut();
                s.board.design = design.into();
                s.background_key.clear();
                s.scroll.snap(0.);
                s.paint();
                let first = s.layout()[0].clone();
                let rect = first.1;
                assert!(rect[0] >= 12. && rect[2] <= 148. && rect[3] <= s.viewport()[1]);
                assert_eq!(s.hit([26., 26.]), Some(Action::New));
                assert_eq!(s.hit([58., 26.]), Some(Action::Search));
                s.action(Action::Card(first.0));
                s.paint();
                let input = s.editor.as_ref().unwrap().input_hwnd();
                let mut input_rect: RECT = zeroed();
                GetClientRect(input, &mut input_rect);
                assert!(input_rect.right >= 80 && input_rect.bottom >= 20);
                assert_eq!(GetAncestor(input, GA_ROOT), hwnd);
                assert!(s.toolbar().iter().any(|(a, _, _)| *a == Action::Done));
                s.action(Action::Done);
                s.action(Action::Search);
                s.paint();
                assert!(
                    s.layout().is_empty(),
                    "Short search view must not overlap content"
                );
                assert!(s.search_rect()[2] - s.search_rect()[0] >= 120.);
                assert!(s.toolbar().iter().any(|(a, _, _)| *a == Action::Done));
                s.action(Action::Done);
                assert_eq!(s.layout().len(), 1);
                assert_eq!(IsWindowVisible(hwnd), 0);
            }
            let mut point = POINT { x: 20, y: 20 };
            let dpi = host.state.borrow().dpi;
            point.x = (20. * dpi) as i32;
            point.y = (20. * dpi) as i32;
            ClientToScreen(hwnd, &mut point);
            let packed = ((point.x as u16 as u32) | ((point.y as u16 as u32) << 16)) as isize;
            assert_eq!(
                SendMessageW(hwnd, WM_NCHITTEST, 0, packed),
                HTCLIENT as isize,
                "Add must win over diagonal resize grip"
            );
            drop(host);
            assert_eq!(
                std::fs::read(root.join("config/native-notes.json")).unwrap(),
                original
            );
            std::fs::remove_dir_all(root).unwrap();
        }
    }
    #[test]
    fn inline_edit_compact_layout_and_detached_settings_preserve_notes_and_bounds() {
        let _ui = crate::native_ui_test_lock();
        unsafe {
            let _runtime = crate::render::Runtime::start().unwrap();
            let root = std::env::temp_dir().join(format!(
                "lumen-inline-notes-{}-{}",
                std::process::id(),
                model::now()
            ));
            let glass = Rc::new(RefCell::new(Glass::new(13., 1.)));
            glass.borrow_mut().refresh();
            let mut host = Host::create(&root, glass.clone(), true, true).unwrap();
            {
                let mut s = host.state.borrow_mut();
                for _ in 0..3 {
                    s.board.create().unwrap();
                }
                s.board.notes[0].body = "<b>Original</b>".into();
            }
            host.show();
            let hwnd = host.hwnd();
            SetWindowPos(
                hwnd,
                null_mut(),
                0,
                0,
                240,
                240,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
            let mut s = host.state.borrow_mut();
            let id = s.board.notes[0].id.clone();
            s.action(Action::Card(id.clone()));
            s.paint();
            let editor = s.editor.as_ref().unwrap();
            let input = editor.input_hwnd();
            assert_eq!(
                GetAncestor(input, GA_ROOT),
                hwnd,
                "Inline editor must belong to the board, not a separate top-level window"
            );
            let mut outer: RECT = zeroed();
            GetWindowRect(hwnd, &mut outer);
            let layout = s.layout();
            let active = layout.iter().find(|(n, _)| *n == id).unwrap().1;
            assert!(
                active[0] >= 0.
                    && active[2] <= 240.
                    && active[1] >= s.viewport()[0]
                    && active[3] <= s.viewport()[1]
            );
            let before_order: Vec<_> = layout.iter().map(|n| n.0.clone()).collect();
            SetWindowTextW(input, wide("Gõ ngay trên thẻ – Tiếng Việt 😀").as_ptr());
            s.consume();
            s.paint();
            assert!(s.board.notes.iter().any(|n| n.id == id
                && n.body == "Gõ ngay trên thẻ – Tiếng Việt 😀"
                && n.rtf.is_some()));
            assert_eq!(
                s.layout().iter().map(|n| n.0.clone()).collect::<Vec<_>>(),
                before_order,
                "Typing must not reorder the active card"
            );
            let frame = s.frame.as_ref().unwrap();
            let mut pixels = frame.snapshot();
            for p in pixels.chunks_exact_mut(4) {
                p.swap(0, 2);
            }
            image::save_buffer(
                crate::model::root().join(".scratch/native-notes-inline.png"),
                &pixels,
                frame.width as u32,
                frame.height as u32,
                image::ColorType::Rgba8,
            )
            .unwrap();
            for design in model::DESIGNS {
                s.board.design = design.into();
                s.paint();
                assert!(s.layout().iter().all(|(_, r)| r[0] >= 0. && r[2] <= 240.));
            }
            let before = (
                s.board.size,
                s.board.position,
                s.board.design.clone(),
                s.board.notes.len(),
            );
            s.open_settings();
            let settings_hwnd = s.settings.as_ref().unwrap().hwnd();
            assert_ne!(settings_hwnd, hwnd);
            assert!(
                s.editor.is_some(),
                "Opening settings must retain the inline editor"
            );
            s.open_settings();
            assert_eq!(
                s.settings.as_ref().unwrap().hwnd(),
                settings_hwnd,
                "Reopening must reuse settings HWND"
            );
            assert_eq!(
                (
                    s.board.size,
                    s.board.position,
                    s.board.design.clone(),
                    s.board.notes.len()
                ),
                before
            );
            assert!(Rc::ptr_eq(&s.glass, &glass));
            settings::apply(
                &mut s.board,
                crate::settings_ui::Change {
                    id: 4,
                    value: crate::settings_ui::Value::Number(24.),
                },
            );
            s.update_local_blur();
            assert!(
                Rc::ptr_eq(&s.source_glass(), &glass),
                "Notes shares the global Lumen Glass instance"
            );
            s.hide();
            assert!(s.editor.is_none());
            drop(s);
            drop(host);
            assert!(!root.join("config/native-notes.json").exists());
        }
    }
    #[test]
    fn restored_bounds_preserve_negative_monitors_and_recover_disconnected_positions() {
        let left_monitor = RECT {
            left: -1920,
            top: -200,
            right: 0,
            bottom: 880,
        };
        let valid = restored_bounds([-1700, -100], [720, 620], left_monitor);
        assert_eq!(
            [valid.left, valid.top, valid.right, valid.bottom],
            [-1700, -100, -980, 520]
        );
        let primary = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1040,
        };
        let disconnected = restored_bounds([-3000, -1500], [720, 620], primary);
        assert_eq!(
            [
                disconnected.left,
                disconnected.top,
                disconnected.right,
                disconnected.bottom
            ],
            [0, 0, 720, 620]
        );
        let oversized = restored_bounds([5000, 5000], [2600, 1800], primary);
        assert_eq!(
            [
                oversized.left,
                oversized.top,
                oversized.right,
                oversized.bottom
            ],
            [0, 0, 1920, 1040]
        );
        let right_edge = restored_bounds([1800, 900], [720, 620], primary);
        assert_eq!(
            [
                right_edge.left,
                right_edge.top,
                right_edge.right,
                right_edge.bottom
            ],
            [1200, 420, 1920, 1040]
        );
    }
    #[test]
    fn board_renders_designs_edits_and_restores_deleted_note() {
        let _ui = crate::native_ui_test_lock();
        unsafe {
            let _graphics = crate::render::Runtime::start().unwrap();
            let root = std::env::temp_dir().join(format!(
                "lumen-notes-board-{}-{}",
                std::process::id(),
                model::now()
            ));
            let glass = Rc::new(RefCell::new(Glass::new(13., 1.)));
            glass.borrow_mut().refresh();
            let mut host = Host::create(&root, glass, true, true).unwrap();
            assert_eq!(window_text(host.hwnd()), "Lumen · Sticky Notes");
            {
                let mut s = host.state.borrow_mut();
                for body in [
                    "<b>Today</b><br>Review the launch checklist<br>Take a walk and clear your head.",
                    "Small idea<br>A quiet space for thoughts, right on the desktop.",
                    "Tiếng Việt 😀<br>Ghi chú được lưu riêng, giữ nguyên bản cũ.",
                    "<b>Groceries</b><br><ul><li>Coffee beans</li><li>Sourdough</li></ul>",
                ] {
                    s.board.create().unwrap();
                    s.board.notes.last_mut().unwrap().body = body.into();
                }
                s.board.notes[0].pinned = true;
            }
            host.show();
            {
                let mut s = host.state.borrow_mut();
                let mut before: RECT = zeroed();
                GetWindowRect(s.hwnd, &mut before);
                for _ in 0..8 {
                    s.paint();
                    let mut after: RECT = zeroed();
                    GetWindowRect(s.hwnd, &mut after);
                    assert_eq!(
                        [after.left, after.top, after.right, after.bottom],
                        [before.left, before.top, before.right, before.bottom],
                        "Repeated layered paints must not shrink or move the native window"
                    );
                }
                // Stateless NC handling must also work with a live RefMut.
                let mut client = before;
                assert_eq!(
                    SendMessageW(s.hwnd, WM_NCCALCSIZE, 0, &mut client as *mut _ as isize),
                    0
                );
                assert_eq!(
                    [client.left, client.top, client.right, client.bottom],
                    [before.left, before.top, before.right, before.bottom]
                );
                let size = s.board.size;
                let position = s.board.position;
                for design in ["notebook", "index", "lumen"] {
                    assert!(settings::apply(
                        &mut s.board,
                        crate::settings_ui::Change {
                            id: 7,
                            value: crate::settings_ui::Value::Choice(design.into())
                        }
                    ));
                    s.background_key.clear();
                    assert_eq!(s.board.design, design);
                    assert_eq!(s.board.size, size);
                    assert_eq!(s.board.position, position);
                    s.paint();
                    assert!(s.frame.is_some());
                }
                s.board.design = "lumen".into();
                s.paint();
                let frame = s.frame.as_ref().unwrap();
                let mut pixels = frame.snapshot();
                for p in pixels.chunks_exact_mut(4) {
                    p.swap(0, 2);
                }
                let folder = crate::model::root().join(".scratch");
                std::fs::create_dir_all(&folder).unwrap();
                image::save_buffer(
                    folder.join("native-notes-preview.png"),
                    &pixels,
                    frame.width as u32,
                    frame.height as u32,
                    image::ColorType::Rgba8,
                )
                .unwrap();
                let id = s.board.notes[0].id.clone();
                s.action(Action::Delete(id.clone()));
                assert_eq!(s.board.notes.len(), 3);
                s.action(Action::Undo);
                assert_eq!(s.board.notes.len(), 4);
                assert!(s.board.notes.iter().any(|n| n.id == id && n.pinned));
                s.query = "tiếng".into();
                assert_eq!(s.layout().len(), 1);
                s.action(Action::Clear);
                assert_eq!(s.layout().len(), 4);
                s.board.opacity = 0.;
                s.paint();
                let frame = s.frame.as_ref().unwrap();
                let pixels = frame.snapshot();
                let alpha = |x: f32, y: f32| {
                    pixels[(((y * s.dpi) as usize) * frame.width as usize + (x * s.dpi) as usize)
                        * 4
                        + 3]
                };
                assert!(
                    alpha(50., 200.) > 200,
                    "Note backing must survive zero chrome opacity"
                );
                assert!(
                    alpha(300., 10.) <= 1,
                    "Chrome must become transparent while preserving a hit target"
                );
                s.hide();
                assert_eq!(IsWindowVisible(s.hwnd), 0);
                assert!(s.frame.is_none() && s.background.is_none() && s.overlay.is_none());
                assert!(s.editor.is_none() && s.shadow.is_none());
                assert!(!s.scroll.moving(s.now()));
            }
            drop(host);
            assert!(
                !root.join("config/native-notes.json").exists(),
                "Smoke mode must never write live data"
            );
        }
    }
    #[test]
    fn pasted_image_scales_to_note_width_and_preserves_channels() {
        let _ui = crate::native_ui_test_lock();
        unsafe {
            let _graphics = crate::render::Runtime::start().unwrap();
            let root = std::env::temp_dir().join(format!(
                "lumen-notes-image-scale-{}-{}",
                std::process::id(),
                model::now()
            ));
            let dir = model::images_dir(&root);
            std::fs::create_dir_all(&dir).unwrap();
            // Solid red 800x400 image (2:1 aspect ratio)
            let mut rgba = vec![0u8; 800 * 400 * 4];
            for p in rgba.chunks_exact_mut(4) {
                p[0] = 240;
                p[1] = 20;
                p[2] = 10;
                p[3] = 255;
            }
            let img = image::RgbaImage::from_raw(800, 400, rgba).unwrap();
            img.save(dir.join("test-wide.png")).unwrap();

            let glass = Rc::new(RefCell::new(Glass::new(13., 1.)));
            glass.borrow_mut().refresh();
            let mut host = Host::create(&root, glass, true, true).unwrap();
            host.show();
            {
                let mut s = host.state.borrow_mut();
                s.board.notes.clear();
                s.board.create().unwrap();
                s.board.notes[0].images.push("test-wide.png".into());

                SetWindowPos(
                    s.hwnd,
                    null_mut(),
                    0,
                    0,
                    (280. * s.dpi).round() as i32,
                    (420. * s.dpi).round() as i32,
                    SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
                let layout_narrow = s.layout();
                let narrow_rect = layout_narrow[0].1;
                let narrow_w = narrow_rect[2] - narrow_rect[0];
                let narrow_text_w = (narrow_w - s.type_scale().left - 16.).max(s.type_scale().body);
                let narrow_img_h = s.images_height(&["test-wide.png".into()], narrow_text_w);
                assert!(
                    (narrow_img_h - narrow_text_w * 0.5).abs() < 0.5,
                    "2:1 image should scale to half of note text width: {narrow_img_h} vs {}",
                    narrow_text_w * 0.5
                );
                assert!(
                    (narrow_rect[3] - narrow_rect[1]) >= narrow_img_h,
                    "Card height must expand to fit scaled image"
                );

                SetWindowPos(
                    s.hwnd,
                    null_mut(),
                    0,
                    0,
                    (380. * s.dpi).round() as i32,
                    (520. * s.dpi).round() as i32,
                    SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
                let layout_wide = s.layout();
                let wide_rect = layout_wide[0].1;
                let wide_w = wide_rect[2] - wide_rect[0];
                let wide_text_w = (wide_w - s.type_scale().left - 16.).max(s.type_scale().body);
                let wide_img_h = s.images_height(&["test-wide.png".into()], wide_text_w);
                assert!(
                    wide_img_h > narrow_img_h,
                    "Scaled image height must grow when note width grows: {wide_img_h} vs {narrow_img_h}"
                );
                assert!(
                    (wide_img_h - wide_text_w * 0.5).abs() < 0.5,
                    "2:1 image should remain proportional to wider note width"
                );

                SetWindowPos(
                    s.hwnd,
                    null_mut(),
                    0,
                    0,
                    (280. * s.dpi).round() as i32,
                    (420. * s.dpi).round() as i32,
                    SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
                s.paint();
                let frame = s.frame.as_ref().unwrap();
                let pixels = frame.snapshot();
                let x = ((narrow_rect[0] + s.type_scale().left + 20.) * s.dpi) as usize;
                let y = ((narrow_rect[1] + s.type_scale().top + 20.) * s.dpi) as usize;
                let idx = (y * frame.width as usize + x) * 4;
                // BGRA in DIBSection: R is at idx + 2, B is at idx + 0
                assert!(
                    pixels[idx + 2] > pixels[idx] + 80,
                    "Red channel must dominate blue for a red image (no R/B swap)"
                );
                s.hide();
            }
            drop(host);
            let _ = std::fs::remove_dir_all(&root);
        }
    }
    #[test]
    fn search_glass_renders_above_background_at_full_and_partial_opacity() {
        let _ui = crate::native_ui_test_lock();
        let prev_lg = crate::glass::liquid_glass();
        let prev_fg = crate::glass::frosted_glass();
        crate::glass::set_liquid_glass(true);
        crate::glass::set_frosted_glass(false);
        unsafe {
            let _graphics = crate::render::Runtime::start().unwrap();
            let root = std::env::temp_dir().join(format!(
                "lumen-notes-search-glass-{}-{}",
                std::process::id(),
                model::now()
            ));
            std::fs::create_dir_all(&root).unwrap();
            let wall_path = root.join("fixture-wall.png");
            image::RgbaImage::from_pixel(64, 64, image::Rgba([24, 34, 52, 255]))
                .save(&wall_path)
                .unwrap();
            let glass = Rc::new(RefCell::new(Glass::fixture_tiled_file(&wall_path, 13., 1.)));
            let mut host = Host::create(&root, glass, true, true).unwrap();
            host.show();
            {
                let mut s = host.state.borrow_mut();
                SetWindowPos(
                    s.hwnd,
                    null_mut(),
                    0,
                    0,
                    (360. * s.dpi).round() as i32,
                    (360. * s.dpi).round() as i32,
                    SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
                s.board.design = "lumen".into();
                s.board.opacity = 100.;
                s.paint();
                let backing = s.background.as_ref().unwrap().snapshot();
                let frame = s.frame.as_ref().unwrap().snapshot();
                let fw = s.frame.as_ref().unwrap().width as usize;
                let search = s.search_rect();
                // Sample a top-rim pixel of the expanded search pill where glass
                // highlight + specular rim must differ from the raw background even
                // at 100% widget opacity.
                let px = (((search[0] + search[2]) * 0.5) * s.dpi).round() as usize;
                let py = ((search[1] + 1.) * s.dpi).round() as usize;
                let i = (py * fw + px) * 4;
                let diff = frame[i].abs_diff(backing[i]) as u32
                    + frame[i + 1].abs_diff(backing[i + 1]) as u32
                    + frame[i + 2].abs_diff(backing[i + 2]) as u32;
                assert!(
                    diff > 8,
                    "Search Notes glass must render above background at 100% opacity (diff={diff})"
                );

                // Lowering opacity restores full 255 alpha inside the search glass.
                s.board.opacity = 80.;
                s.paint();
                let faded = s.frame.as_ref().unwrap().snapshot();
                let cx = (((search[0] + search[2]) * 0.5) * s.dpi).round() as usize;
                let cy = (((search[1] + search[3]) * 0.5) * s.dpi).round() as usize;
                assert_eq!(faded[(cy * fw + cx) * 4 + 3], 255);
                s.hide();
            }
            drop(host);
            let _ = std::fs::remove_dir_all(&root);
        }
        crate::glass::set_liquid_glass(prev_lg);
        crate::glass::set_frosted_glass(prev_fg);
    }
    #[test]
    fn scrollbar_stays_visible_while_pointer_inside_widget_and_editor() {
        let _ui = crate::native_ui_test_lock();
        unsafe {
            let _graphics = crate::render::Runtime::start().unwrap();
            let root = std::env::temp_dir().join(format!(
                "lumen-notes-scrollbar-hover-{}-{}",
                std::process::id(),
                model::now()
            ));
            std::fs::create_dir_all(&root).unwrap();
            let glass = Rc::new(RefCell::new(Glass::new(13., 1.)));
            glass.borrow_mut().refresh();
            let mut host = Host::create(&root, glass, true, true).unwrap();
            host.show();
            {
                let mut s = host.state.borrow_mut();
                s.board.notes.clear();
                s.board.create().unwrap();
                let id = s.board.notes[0].id.clone();
                s.scrollbar_visible = true;

                // Leaving the board HWND while still inside the widget/editor bounds keeps scrollbar visible.
                s.handle_mouse_leave(true);
                assert!(s.scrollbar_visible);

                // Hovering into and across Editor toolbar keeps scrollbar visible while cursor is inside widget.
                s.handle_editor_hover(true, true);
                assert!(s.scrollbar_visible);
                assert!(s.editor_hovered);
                s.handle_editor_hover(false, true);
                assert!(s.scrollbar_visible);

                // Opening the editor gives a gap-free HTCLIENT hit box across the formatting toolbar.
                s.open_editor(Some(id));
                let layout = s.layout();
                let r = layout[0].1;
                let width = r[2] - r[0];
                let height = r[3] - r[1];
                let bw = ((width - 24.) / 6.).min(25.);
                let left = width - 12. - bw * 6.;
                let editor_hwnd = {
                    let e = s.editor.as_ref().unwrap();
                    e.input_hwnd()
                };
                let editor_parent = GetParent(editor_hwnd);
                let mut pt = POINT {
                    x: ((left + bw - 1.5) * s.dpi).round() as i32,
                    y: ((height - 19.) * s.dpi).round() as i32,
                };
                ClientToScreen(editor_parent, &mut pt);
                let lparam = (((pt.y as i16 as u16) as usize) << 16) | (pt.x as i16 as u16) as usize;
                assert_eq!(
                    SendMessageW(editor_parent, WM_NCHITTEST, 0, lparam as isize),
                    HTCLIENT as isize,
                    "3 DIP gaps between formatting buttons must stay HTCLIENT so hover never flickers"
                );
                s.finish_editor();

                // Leaving the outer widget hides the scrollbar.
                s.handle_mouse_leave(false);
                assert!(!s.scrollbar_visible);
                s.hide();
            }
            drop(host);
            let _ = std::fs::remove_dir_all(&root);
        }
    }
    #[test]
    fn exiting_editor_preserves_formatting_fonts_lists_and_images() {
        let _ui = crate::native_ui_test_lock();
        unsafe {
            let _graphics = crate::render::Runtime::start().unwrap();
            let root = std::env::temp_dir().join(format!(
                "lumen-notes-preserve-rich-{}-{}",
                std::process::id(),
                model::now()
            ));
            let dir = model::images_dir(&root);
            std::fs::create_dir_all(&dir).unwrap();
            let img = image::RgbaImage::from_pixel(120, 60, image::Rgba([16, 210, 48, 255]));
            img.save(dir.join("note-pic.png")).unwrap();

            let glass = Rc::new(RefCell::new(Glass::new(13., 1.)));
            glass.borrow_mut().refresh();
            let mut host = Host::create(&root, glass, true, true).unwrap();
            host.show();
            {
                let mut s = host.state.borrow_mut();
                SetWindowPos(
                    s.hwnd,
                    null_mut(),
                    0,
                    0,
                    (360. * s.dpi).round() as i32,
                    (520. * s.dpi).round() as i32,
                    SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
                s.board.notes.clear();
                s.board.create().unwrap();
                let id = s.board.notes[0].id.clone();
                s.board.notes[0].body = "Bold Bullet".into();
                s.board.notes[0].rtf = Some(
                    r#"{\rtf1\ansi\deff0{\fonttbl{\f0\fnil Segoe UI Variable Text;}{\f1\fmodern Consolas;}}\viewkind4\uc1{\*\pn\pnlvlblt\pnf1\pnindent0{\pntxtb\'b7}}\fi-240\li240\f1\fs28\b Bold \i Italic \ul Under\ulnone\i0\b0\par}"#
                        .into(),
                );
                s.board.notes[0].images.push("note-pic.png".into());

                // Enter editor (triggers place_editor -> apply_line_spacing), toggle Strike via click, and exit.
                let pre_rect = s.layout()[0].1;
                let bw = ((pre_rect[2] - pre_rect[0] - 24.) / 6.).min(25.);
                let left = pre_rect[2] - pre_rect[0] - 12. - bw * 6.;
                let height = pre_rect[3] - pre_rect[1];
                s.open_editor(Some(id.clone()));
                let edit_hwnd = s.editor.as_ref().unwrap().input_hwnd();
                let editor_parent = GetParent(edit_hwnd);
                SendMessageW(edit_hwnd, 0x00B1, 0, 4); // EM_SETSEL first 4 chars before clicking Strike
                let click_x = ((left + 3. * bw + 4.) * s.dpi).round() as i32;
                let click_y = ((height - 19.) * s.dpi).round() as i32;
                let click_l = (((click_y as i16 as u16) as usize) << 16) | (click_x as i16 as u16) as usize;
                SendMessageW(editor_parent, WM_LBUTTONDOWN, 1, click_l as isize);
                SendMessageW(editor_parent, WM_LBUTTONUP, 0, click_l as isize);
                s.finish_editor();

                let saved = s.board.notes.iter().find(|n| n.id == id).unwrap().clone();
                let rtf = saved.rtf.as_deref().unwrap();
                assert!(rtf.contains("Consolas"), "Custom font must survive editor roundtrip: {rtf}");
                assert!(rtf.contains("\\b"), "Bold must survive exit");
                assert!(rtf.contains("\\i"), "Italic must survive exit");
                assert!(rtf.contains("\\ul"), "Underline must survive exit");
                assert!(rtf.contains("\\strike"), "Clicked Strike formatting must persist after exit: {rtf}");
                assert_eq!(saved.images, vec!["note-pic.png".to_string()]);

                // Measure rich rendering without entering editor again.
                s.board.notes[0].images.clear();
                s.paint();
                let no_img_frame = s.frame.as_ref().unwrap().snapshot();
                s.board.notes[0].images.push("note-pic.png".into());
                s.card_cache.clear();
                s.text_cache.clear();
                s.paint();
                let card_rect = s.layout()[0].1;
                let rects = s.note_image_rects(&id, card_rect);
                assert_eq!(rects.len(), 1);
                let ir = rects[0];
                let frame = s.frame.as_ref().unwrap();
                let pixels = frame.snapshot();
                let ix = (((ir[0] + ir[2]) * 0.5) * s.dpi) as usize;
                let iy = (((ir[1] + ir[3]) * 0.5) * s.dpi) as usize;
                let pidx = (iy * frame.width as usize + ix) * 4;
                assert!(
                    pixels[pidx + 1] > pixels[pidx] + 60 && pixels[pidx + 1] > no_img_frame[pidx + 1] + 20,
                    "Attached image must render in card after exiting input mode"
                );
                s.hide();
            }
            drop(host);
            let _ = std::fs::remove_dir_all(&root);
        }
    }
    #[test]
    fn popout_button_and_header_strip_hit_targets_are_distinct() {
        let _ui = crate::native_ui_test_lock();
        unsafe {
            let _graphics = crate::render::Runtime::start().unwrap();
            let root = std::env::temp_dir().join(format!(
                "lumen-notes-popout-hit-{}-{}",
                std::process::id(),
                model::now()
            ));
            std::fs::create_dir_all(&root).unwrap();
            let glass = Rc::new(RefCell::new(Glass::new(13., 1.)));
            glass.borrow_mut().refresh();
            let mut host = Host::create(&root, glass, true, true).unwrap();
            host.show();
            {
                let mut s = host.state.borrow_mut();
                s.board.notes.clear();
                s.board.create().unwrap();
                let id = s.board.notes[0].id.clone();
                SetWindowPos(
                    s.hwnd,
                    null_mut(),
                    0,
                    0,
                    (360. * s.dpi).round() as i32,
                    (420. * s.dpi).round() as i32,
                    SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
                let r = s.layout()[0].1;
                let y = r[1] + 16.;
                assert_eq!(s.hit([r[0] + 20., y]), Some(Action::Color(id.clone())));
                assert_eq!(s.hit([r[2] - 20., y]), Some(Action::Delete(id.clone())));
                assert_eq!(s.hit([r[2] - 50., y]), Some(Action::Pin(id.clone())));
                assert_eq!(s.hit([r[2] - 86., y]), Some(Action::PopOut(id.clone())));
                assert_eq!(s.hit([r[0] + 80., y]), Some(Action::Card(id.clone())));
                assert_eq!(
                    s.hit_card_header_strip([r[0] + 80., y]),
                    Some(id.clone())
                );
                assert_eq!(s.hit_card_header_strip([r[2] - 86., y]), None);
                assert_eq!(s.hit_card_header_strip([r[0] + 20., y]), None);
                s.hide();
            }
            drop(host);
            let _ = std::fs::remove_dir_all(&root);
        }
    }
    #[test]
    fn popout_window_is_topmost_unowned_and_reuses_hwnd_per_note() {
        let _ui = crate::native_ui_test_lock();
        unsafe {
            let _graphics = crate::render::Runtime::start().unwrap();
            let root = std::env::temp_dir().join(format!(
                "lumen-notes-popout-topmost-{}-{}",
                std::process::id(),
                model::now()
            ));
            std::fs::create_dir_all(&root).unwrap();
            let glass = Rc::new(RefCell::new(Glass::new(13., 1.)));
            glass.borrow_mut().refresh();
            let mut host = Host::create(&root, glass, true, true).unwrap();
            host.show();
            let id = {
                let mut s = host.state.borrow_mut();
                s.board.notes.clear();
                let id = s.board.create().unwrap();
                s.board.notes[0].body = "Floating note".into();
                s.action(Action::PopOut(id.clone()));
                id
            };
            assert!(popout::is_open(&id));
            let pop_hwnd = popout::open(&root, host.state.borrow().board.notes[0].clone(), None, true, true).unwrap();
            assert_ne!(
                GetWindowLongPtrW(pop_hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST,
                0,
                "Floating sticky note must be WS_EX_TOPMOST"
            );
            assert!(!crate::desktop_layer::contains(pop_hwnd));
            assert_eq!(GetWindowLongPtrW(pop_hwnd, GWLP_HWNDPARENT), 0);
            {
                let mut s = host.state.borrow_mut();
                s.action(Action::PopOut(id.clone()));
            }
            let second_hwnd = popout::open(&root, host.state.borrow().board.notes[0].clone(), None, true, true).unwrap();
            assert_eq!(pop_hwnd, second_hwnd);
            drop(host);
            assert!(!popout::is_open(&id));
            let _ = std::fs::remove_dir_all(&root);
        }
    }
    #[test]
    fn popout_two_way_sync_and_close_preserves_widget_note() {
        let _ui = crate::native_ui_test_lock();
        unsafe {
            let _graphics = crate::render::Runtime::start().unwrap();
            let root = std::env::temp_dir().join(format!(
                "lumen-notes-popout-sync-{}-{}",
                std::process::id(),
                model::now()
            ));
            std::fs::create_dir_all(&root).unwrap();
            let glass = Rc::new(RefCell::new(Glass::new(13., 1.)));
            glass.borrow_mut().refresh();
            let mut host = Host::create(&root, glass, true, true).unwrap();
            host.show();
            let id = {
                let mut s = host.state.borrow_mut();
                s.board.notes.clear();
                let id = s.board.create().unwrap();
                s.board.notes[0].body = "Initial text".into();
                s.action(Action::PopOut(id.clone()));
                id
            };
            let pop_hwnd = popout::open(&root, host.state.borrow().board.notes[0].clone(), None, true, true).unwrap();
            // Edit text in the floating note and verify board receives it.
            let updated_note = {
                let mut n = host.state.borrow().board.notes[0].clone();
                n.body = "Edited from floating".into();
                n
            };
            // Simulate editing via RichEdit in popout window:
            let input_host = GetWindow(pop_hwnd, GW_CHILD);
            let edit_hwnd = GetWindow(input_host, GW_CHILD);
            assert!(!edit_hwnd.is_null());
            SetWindowTextW(edit_hwnd, wide(&updated_note.body).as_ptr());
            {
                let mut s = host.state.borrow_mut();
                s.process_popout_commands();
                assert_eq!(s.board.notes[0].body, "Edited from floating");
                // Change color from board and sync to popout.
                s.action(Action::PickColor(id.clone(), 2)); // "sky"
                assert_eq!(s.board.notes[0].color, "sky");
            }
            // Close floating note via WM_CLOSE and confirm widget still keeps the duplicate note.
            SendMessageW(pop_hwnd, WM_CLOSE, 0, 0);
            assert!(!popout::is_open(&id));
            assert_eq!(IsWindow(pop_hwnd), 0);
            {
                let mut s = host.state.borrow_mut();
                s.process_popout_commands();
                assert_eq!(s.board.notes.len(), 1);
                assert_eq!(s.board.notes[0].body, "Edited from floating");
                assert_eq!(s.board.notes[0].color, "sky");
                assert!(s.board.notes[0].popout.as_ref().is_some_and(|p| !p.open));
                s.hide();
            }
            drop(host);
            let _ = std::fs::remove_dir_all(&root);
        }
    }
    #[test]
    fn hiding_board_keeps_popout_alive_and_deleting_note_closes_popout() {
        let _ui = crate::native_ui_test_lock();
        unsafe {
            let _graphics = crate::render::Runtime::start().unwrap();
            let root = std::env::temp_dir().join(format!(
                "lumen-notes-popout-hide-{}-{}",
                std::process::id(),
                model::now()
            ));
            std::fs::create_dir_all(&root).unwrap();
            let glass = Rc::new(RefCell::new(Glass::new(13., 1.)));
            glass.borrow_mut().refresh();
            let mut host = Host::create(&root, glass, true, true).unwrap();
            host.show();
            let id = {
                let mut s = host.state.borrow_mut();
                s.board.notes.clear();
                let id = s.board.create().unwrap();
                s.action(Action::PopOut(id.clone()));
                id
            };
            assert!(popout::is_open(&id));
            host.hide();
            assert!(
                popout::is_open(&id),
                "Hiding the board widget must keep floating sticky notes open"
            );
            {
                let mut s = host.state.borrow_mut();
                s.action(Action::Delete(id.clone()));
            }
            assert!(
                !popout::is_open(&id),
                "Deleting the note from the board must close its floating window"
            );
            drop(host);
            let _ = std::fs::remove_dir_all(&root);
        }
    }
    #[test]
    fn popout_scrollbar_appears_when_resized_small_and_scrolls_content() {
        let _ui = crate::native_ui_test_lock();
        unsafe {
            let _graphics = crate::render::Runtime::start().unwrap();
            let root = std::env::temp_dir().join(format!(
                "lumen-notes-popout-scroll-{}-{}",
                std::process::id(),
                model::now()
            ));
            std::fs::create_dir_all(&root).unwrap();
            let glass = Rc::new(RefCell::new(Glass::new(13., 1.)));
            glass.borrow_mut().refresh();
            let mut host = Host::create(&root, glass, true, true).unwrap();
            host.show();
            let id = {
                let mut s = host.state.borrow_mut();
                s.board.notes.clear();
                let id = s.board.create().unwrap();
                let lines: String = (1..=24).map(|i| format!("Line {i}<br>")).collect();
                s.board.notes[0].body = lines;
                s.board.notes[0].color = "mint".into();
                s.action(Action::PopOut(id.clone()));
                id
            };
            let pop_hwnd = popout::open(
                &root,
                host.state.borrow().board.notes[0].clone(),
                None,
                true,
                true,
            )
            .unwrap();
            let dpi = crate::geometry::window_dpi(pop_hwnd).max(1.);
            SetWindowPos(
                pop_hwnd,
                null_mut(),
                0,
                0,
                (model::POPOUT_MIN_W as f32 * dpi).round() as i32,
                (model::POPOUT_MIN_H as f32 * dpi).round() as i32,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
            let (val0, max0, bar0, rich_y0, bgra, _) = popout::test_paint_and_inspect(&id).unwrap();
            assert_eq!(val0, 0.);
            assert!(max0 > 20., "Long note in minimum popout must overflow: max={max0}");
            assert!(bar0.is_some(), "Scrollbar thumb must appear on overflow");
            assert_eq!(rich_y0, 0);
            // Opaque mint-tinted widget card center pixel: alpha=255 and G dominates R/B.
            assert_eq!(bgra[3], 255);
            assert!(
                bgra[1] > bgra[2] + 6,
                "Opaque mint tint should match widget card color: bgra={bgra:?}"
            );

            popout::test_scroll_by(&id, 60.);
            let (val1, _, bar1, rich_y1, _, _) = popout::test_paint_and_inspect(&id).unwrap();
            assert!(val1 > 50., "Scroll value should advance: {val1}");
            assert!(rich_y1 > 0, "RichEdit scroll pos should advance: {rich_y1}");
            assert!(bar1.unwrap()[1] > bar0.unwrap()[1], "Scrollbar thumb must move down");

            drop(host);
            let _ = std::fs::remove_dir_all(&root);
        }
    }
    #[test]
    fn popout_status_bar_drag_moves_window_smoothly_and_card_popout_fades_on_idle() {
        let _ui = crate::native_ui_test_lock();
        unsafe {
            let _graphics = crate::render::Runtime::start().unwrap();
            let root = std::env::temp_dir().join(format!(
                "lumen-notes-popout-drag-{}-{}",
                std::process::id(),
                model::now()
            ));
            std::fs::create_dir_all(&root).unwrap();
            let glass = Rc::new(RefCell::new(Glass::new(13., 1.)));
            glass.borrow_mut().refresh();
            let mut host = Host::create(&root, glass, true, true).unwrap();
            host.show();
            let id = {
                let mut s = host.state.borrow_mut();
                s.board.notes.clear();
                let id = s.board.create().unwrap();
                s.board.notes[0].color = "sky".into();
                s.paint();
                let r = s.layout()[0].1;
                // Unhovered card must fade out the pop-out icon identically to pin & trash.
                assert_eq!(s.card_hover(&id, s.now()), 0.);
                let frame = s.frame.as_ref().unwrap().snapshot();
                let fw = s.frame.as_ref().unwrap().width as usize;
                let ix = ((r[2] - 90.) * s.dpi).round() as usize;
                let iy = ((r[1] + 18.) * s.dpi).round() as usize;
                let px_pop = frame[(iy * fw + ix) * 4];
                let px_adj = frame[(iy * fw + ((r[2] - 110.) * s.dpi).round() as usize) * 4];
                assert!(
                    px_pop.abs_diff(px_adj) <= 4,
                    "Idle card pop-out icon must fade out when not hovered (pop={px_pop}, adj={px_adj})"
                );
                s.action(Action::PopOut(id.clone()));
                id
            };
            let pop_hwnd = popout::open(
                &root,
                host.state.borrow().board.notes[0].clone(),
                None,
                true,
                true,
            )
            .unwrap();
            let dpi = crate::geometry::window_dpi(pop_hwnd).max(1.);
            let mut wr: RECT = zeroed();
            GetWindowRect(pop_hwnd, &mut wr);
            let x = (wr.right - wr.left) / 2;
            let y = (20. * dpi).round() as i32;
            let lparam = (((y as i16 as u16) as usize) << 16) | (x as i16 as u16) as usize;
            SendMessageW(pop_hwnd, WM_LBUTTONDOWN, 1, lparam as isize);
            assert!(popout::test_is_dragging(&id));
            SendMessageW(pop_hwnd, WM_LBUTTONUP, 0, lparam as isize);
            assert!(!popout::test_is_dragging(&id));
            drop(host);
            let _ = std::fs::remove_dir_all(&root);
        }
    }

    #[test]
    fn popout_typing_new_lines_auto_scrolls_to_keep_caret_visible() {
        let _ui = crate::native_ui_test_lock();
        unsafe {
            let _graphics = crate::render::Runtime::start().unwrap();
            let root = std::env::temp_dir().join(format!(
                "lumen-popout-autoscroll-{}-{}",
                std::process::id(),
                model::now()
            ));
            std::fs::create_dir_all(&root).unwrap();
            let glass = Rc::new(RefCell::new(Glass::new(13., 1.)));
            glass.borrow_mut().refresh();
            let mut host = Host::create(&root, glass, true, true).unwrap();
            host.show();
            let (id, note) = {
                let mut s = host.state.borrow_mut();
                s.board.notes.clear();
                let id = s.board.create().unwrap();
                s.board.notes[0].body = "Line 1".into();
                s.board.notes[0].popout = Some(model::PopoutBounds {
                    x: 120,
                    y: 120,
                    width: model::POPOUT_MIN_W,
                    height: model::POPOUT_MIN_H,
                    open: true,
                });
                (id, s.board.notes[0].clone())
            };
            let pop_hwnd = popout::open(&root, note, None, true, true).unwrap();
            let edit_hwnd = popout::test_edit_hwnd(&id).unwrap();
            let (_, _, _, initial_rich_y, _, _) = popout::test_paint_and_inspect(&id).unwrap();
            assert_eq!(initial_rich_y, 0);

            // Simulate placing caret at end and typing 20+ new lines so content overflows.
            let extra = (2..=24)
                .map(|i| format!("\r\nTyped line {i}"))
                .collect::<String>();
            let wide: Vec<u16> = extra.encode_utf16().chain(std::iter::once(0)).collect();
            SendMessageW(edit_hwnd, 0x00B1 /* EM_SETSEL */, usize::MAX, -1isize);
            SendMessageW(
                edit_hwnd,
                0x00C2, /* EM_REPLACESEL */
                1,
                wide.as_ptr() as isize,
            );
            // Send POPOUT_REDRAW(w=1) as keyboard typing does in popout_input_proc.
            SendMessageW(pop_hwnd, WM_APP + 109, 1, 0);

            let (scroll_val, scroll_max, bar, rich_y, _, _) =
                popout::test_paint_and_inspect(&id).unwrap();
            assert!(
                scroll_max > 0. && scroll_val > 0. && rich_y > 0,
                "Typing past viewport must auto-scroll floating note (val={scroll_val}, max={scroll_max}, rich_y={rich_y})"
            );
            assert!(
                bar.is_some(),
                "Scrollbar should appear after typing overflowing text"
            );

            // Manual scroll back to top with non-keyboard redraw (w=0) must NOT snap back to caret.
            popout::test_scroll_by(&id, -9999.);
            SendMessageW(pop_hwnd, WM_APP + 109, 0, 0);
            let (after_manual, _, _, after_rich_y, _, _) =
                popout::test_paint_and_inspect(&id).unwrap();
            assert_eq!(after_manual, 0.);
            assert_eq!(after_rich_y, 0);

            popout::close(&id);
            drop(host);
            let _ = std::fs::remove_dir_all(&root);
        }
    }

    struct TempRoot(PathBuf);
    impl TempRoot {
        fn new(prefix: &str) -> Self {
            static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let seq = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "{prefix}-{}-{}-{seq}",
                std::process::id(),
                model::now()
            ));
            Self(path)
        }
        fn path(&self) -> &Path {
            &self.0
        }
    }
    impl Drop for TempRoot {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn pack_client_point(x_dip: f32, y_dip: f32, dpi: f32) -> isize {
        let px = (x_dip * dpi).round() as i32;
        let py = (y_dip * dpi).round() as i32;
        (((py as i16 as u16) as usize) << 16 | (px as i16 as u16) as usize) as isize
    }

    unsafe fn pack_screen_point(hwnd: HWND, x_dip: f32, y_dip: f32, dpi: f32) -> isize {
        let mut pt = POINT {
            x: (x_dip * dpi).round() as i32,
            y: (y_dip * dpi).round() as i32,
        };
        ClientToScreen(hwnd, &mut pt);
        (((pt.y as i16 as u16) as usize) << 16 | (pt.x as i16 as u16) as usize) as isize
    }

    fn rect_center(r: [f32; 4]) -> [f32; 2] {
        [(r[0] + r[2]) * 0.5, (r[1] + r[3]) * 0.5]
    }

    unsafe fn rect_snapshot(frame: &Buffer, dpi: f32, r: [f32; 4]) -> Vec<u8> {
        let pixels = frame.snapshot();
        let x0 = ((r[0] * dpi).ceil() as i32).clamp(0, frame.width) as usize;
        let y0 = ((r[1] * dpi).ceil() as i32).clamp(0, frame.height) as usize;
        let x1 = ((r[2] * dpi).floor() as i32).clamp(0, frame.width) as usize;
        let y1 = ((r[3] * dpi).floor() as i32).clamp(0, frame.height) as usize;
        let mut out = Vec::with_capacity((x1.saturating_sub(x0)) * (y1.saturating_sub(y0)) * 4);
        for y in y0..y1 {
            let row = (y * frame.width as usize + x0) * 4;
            let end = (y * frame.width as usize + x1) * 4;
            out.extend_from_slice(&pixels[row..end]);
        }
        out
    }

    fn snapshot_diff(a: &[u8], b: &[u8]) -> (usize, u32) {
        assert_eq!(a.len(), b.len());
        let mut changed_pixels = 0usize;
        let mut total_delta = 0u32;
        for (pa, pb) in a.chunks_exact(4).zip(b.chunks_exact(4)) {
            let d = pa[0].abs_diff(pb[0]) as u32
                + pa[1].abs_diff(pb[1]) as u32
                + pa[2].abs_diff(pb[2]) as u32
                + pa[3].abs_diff(pb[3]) as u32;
            if d > 0 {
                changed_pixels += 1;
                total_delta += d;
            }
        }
        (changed_pixels, total_delta)
    }

    fn save_test_png(path: &Path, rgba: [u8; 4]) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        image::RgbaImage::from_pixel(16, 16, image::Rgba(rgba))
            .save(path)
            .unwrap();
    }

    unsafe fn make_hdrop(path: &Path) -> windows_sys::Win32::UI::Shell::HDROP {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::System::Memory::{
            GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE, GMEM_ZEROINIT,
        };
        #[repr(C)]
        struct DropFiles {
            p_files: u32,
            pt_x: i32,
            pt_y: i32,
            f_nc: i32,
            f_wide: i32,
        }
        let header_size = std::mem::size_of::<DropFiles>();
        assert_eq!(header_size, 20);
        let wide_path: Vec<u16> = path
            .as_os_str()
            .encode_wide()
            .chain([0u16, 0u16])
            .collect();
        let total_bytes = header_size + wide_path.len() * 2;
        let hmem = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, total_bytes);
        assert!(!hmem.is_null(), "GlobalAlloc for HDROP must succeed");
        let ptr = GlobalLock(hmem) as *mut u8;
        assert!(!ptr.is_null(), "GlobalLock for HDROP must succeed");
        std::ptr::write_unaligned(
            ptr as *mut DropFiles,
            DropFiles {
                p_files: header_size as u32,
                pt_x: 0,
                pt_y: 0,
                f_nc: 0,
                f_wide: 1,
            },
        );
        std::ptr::copy_nonoverlapping(
            wide_path.as_ptr(),
            ptr.add(header_size) as *mut u16,
            wide_path.len(),
        );
        GlobalUnlock(hmem);
        hmem as windows_sys::Win32::UI::Shell::HDROP
    }

    #[test]
    fn open_folder_button_renders_distinct_hover_and_clicked_states() {
        let _ui = crate::native_ui_test_lock();
        let prev_lg = crate::glass::liquid_glass();
        let prev_fg = crate::glass::frosted_glass();
        crate::glass::set_liquid_glass(true);
        crate::glass::set_frosted_glass(false);
        unsafe {
            let _graphics = crate::render::Runtime::start().unwrap();
            let temp = TempRoot::new("lumen-notes-folder-states");
            std::fs::create_dir_all(temp.path()).unwrap();
            let wall_path = temp.path().join("fixture-wall.png");
            save_test_png(&wall_path, [24, 34, 52, 255]);
            let glass = Rc::new(RefCell::new(Glass::fixture_tiled_file(&wall_path, 13., 1.)));
            let host = Host::create(temp.path(), glass, true, true).unwrap();
            let hwnd = host.hwnd();

            {
                let mut s = host.state.borrow_mut();
                s.board.design = "lumen".into();
                s.board.notes.clear();
                for i in 0..8 {
                    s.board.create().unwrap();
                    s.board.notes[i].body = format!("Scrollable note {i}");
                }
                let deleted = s.board.notes[0].clone();
                s.undo = Some(deleted);
            }

            for (label, [w, h], tiny_expected, opacity) in [
                ("normal-100", [420, 520], false, 100.),
                ("normal-70", [420, 520], false, 70.),
                ("tiny-70", [220, 200], true, 70.),
            ] {
                let dpi = host.state.borrow().dpi;
                SetWindowPos(
                    hwnd,
                    null_mut(),
                    0,
                    0,
                    (w as f32 * dpi).round() as i32,
                    (h as f32 * dpi).round() as i32,
                    SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
                );

                // Reset pointer state to idle and paint twice so header_base cache is populated.
                let outside_pt = [10., 10.];
                SendMessageW(
                    hwnd,
                    WM_MOUSEMOVE,
                    0,
                    pack_client_point(outside_pt[0], outside_pt[1], dpi),
                );
                let folder_rect = {
                    let mut s = host.state.borrow_mut();
                    assert_eq!(s.chrome().tiny(), tiny_expected, "{label}: tiny mismatch");
                    s.board.opacity = opacity;
                    s.pressed = None;
                    s.hover = None;
                    s.background_key.clear();
                    s.header_base_key.clear();
                    s.paint();
                    s.paint();
                    assert!(
                        s.header_base.is_some() && !s.header_base_key.is_empty(),
                        "{label}: header_base cache must populate on idle paint"
                    );
                    s.paint();
                    s.footer_folder()
                };
                assert!(
                    (folder_rect[2] - folder_rect[0] - (folder_rect[3] - folder_rect[1])).abs()
                        < 0.01,
                    "{label}: Open folder button must be icon-only square"
                );
                let folder_center = rect_center(folder_rect);
                let idle_px = {
                    let s = host.state.borrow();
                    rect_snapshot(s.frame.as_ref().unwrap(), s.dpi, folder_rect)
                };

                // Hover via real WM_MOUSEMOVE at footer_folder() center.
                SendMessageW(
                    hwnd,
                    WM_MOUSEMOVE,
                    0,
                    pack_client_point(folder_center[0], folder_center[1], dpi),
                );
                let hover_px = {
                    let mut s = host.state.borrow_mut();
                    assert_eq!(s.hover, Some(Action::Folder), "{label}: hover must hit Folder");
                    assert_eq!(s.pressed, None);
                    s.paint();
                    let frame = s.frame.as_ref().unwrap();
                    if opacity < 100. {
                        let half = ((folder_rect[3] - folder_rect[1]) * 0.25).max(2.);
                        let inner = rect_snapshot(
                            frame,
                            s.dpi,
                            [
                                folder_center[0] - half,
                                folder_center[1] - half,
                                folder_center[0] + half,
                                folder_center[1] + half,
                            ],
                        );
                        assert!(
                            !inner.is_empty() && inner.chunks_exact(4).all(|p| p[3] == 255),
                            "{label}: hovered Folder control backing must keep alpha == 255"
                        );
                    }
                    rect_snapshot(frame, s.dpi, folder_rect)
                };
                let (h_changed, h_delta) = snapshot_diff(&idle_px, &hover_px);
                assert!(
                    h_changed > 8 && h_delta > 64,
                    "{label}: hovered Open folder pixels must differ from idle (changed={h_changed}, delta={h_delta})"
                );

                // Click/press via real WM_LBUTTONDOWN at footer_folder() center.
                SendMessageW(
                    hwnd,
                    WM_LBUTTONDOWN,
                    1,
                    pack_client_point(folder_center[0], folder_center[1], dpi),
                );
                let down_px = {
                    let mut s = host.state.borrow_mut();
                    assert_eq!(s.hover, Some(Action::Folder));
                    assert_eq!(s.pressed, Some(Action::Folder));
                    s.paint();
                    let frame = s.frame.as_ref().unwrap();
                    if opacity < 100. {
                        let half = ((folder_rect[3] - folder_rect[1]) * 0.25).max(2.);
                        let inner = rect_snapshot(
                            frame,
                            s.dpi,
                            [
                                folder_center[0] - half,
                                folder_center[1] - half,
                                folder_center[0] + half,
                                folder_center[1] + half,
                            ],
                        );
                        assert!(
                            !inner.is_empty() && inner.chunks_exact(4).all(|p| p[3] == 255),
                            "{label}: pressed Folder control backing must keep alpha == 255"
                        );
                    }
                    rect_snapshot(frame, s.dpi, folder_rect)
                };
                let (di_changed, di_delta) = snapshot_diff(&idle_px, &down_px);
                let (dh_changed, dh_delta) = snapshot_diff(&hover_px, &down_px);
                assert!(
                    di_changed > 8 && di_delta > 64,
                    "{label}: pressed Open folder pixels must differ from idle (changed={di_changed}, delta={di_delta})"
                );
                assert!(
                    dh_changed > 8 && dh_delta > 64,
                    "{label}: pressed Open folder pixels must differ from hover (changed={dh_changed}, delta={dh_delta})"
                );

                // Off-target WM_LBUTTONUP clears pressed without triggering Action::Folder and restores non-pressed pixels.
                let off_target = {
                    let s = host.state.borrow();
                    [w as f32 * 0.5, s.content_top() - 4.]
                };
                SendMessageW(
                    hwnd,
                    WM_MOUSEMOVE,
                    1,
                    pack_client_point(off_target[0], off_target[1], dpi),
                );
                SendMessageW(
                    hwnd,
                    WM_LBUTTONUP,
                    0,
                    pack_client_point(off_target[0], off_target[1], dpi),
                );
                {
                    let mut s = host.state.borrow_mut();
                    assert_eq!(s.pressed, None, "{label}: off-target LBUTTONUP must clear pressed");
                    assert_eq!(
                        s.last_opened_folder, None,
                        "{label}: off-target LBUTTONUP must not trigger Action::Folder"
                    );
                    s.paint();
                    let released_px = rect_snapshot(s.frame.as_ref().unwrap(), s.dpi, folder_rect);
                    let (rd_changed, _) = snapshot_diff(&down_px, &released_px);
                    assert!(rd_changed > 8, "{label}: releasing off-target must clear pressed pixels");
                    assert_eq!(
                        released_px, idle_px,
                        "{label}: releasing off-target must restore idle pixels"
                    );
                }

                // Scrollbar-drag WM_LBUTTONDOWN clears/does not set pressed.
                let bar_center = {
                    let mut s = host.state.borrow_mut();
                    s.pressed = Some(Action::Folder);
                    let bar = crate::geometry::scrollbar(
                        w,
                        (s.viewport()[1] + 40.) as i32,
                        s.viewport()[0] as i32,
                        s.scroll.max,
                        s.scroll.value(s.now()),
                    )
                    .expect("8 notes should produce a scrollbar");
                    rect_center(bar)
                };
                SendMessageW(
                    hwnd,
                    WM_LBUTTONDOWN,
                    1,
                    pack_client_point(bar_center[0], bar_center[1], dpi),
                );
                {
                    let s = host.state.borrow();
                    assert!(s.scrollbar_drag.is_some(), "{label}: scrollbar drag should start");
                    assert_eq!(
                        s.pressed, None,
                        "{label}: scrollbar-drag LBUTTONDOWN must clear pressed"
                    );
                }
                SendMessageW(
                    hwnd,
                    WM_LBUTTONUP,
                    0,
                    pack_client_point(bar_center[0], bar_center[1], dpi),
                );
                assert_eq!(host.state.borrow().scrollbar_drag, None);

                // Check Action::Undo (normal) / Action::Done (tiny with editor) hover vs clicked consistency.
                if tiny_expected {
                    let note_id = host.state.borrow().board.notes[0].id.clone();
                    host.state.borrow_mut().open_editor(Some(note_id));
                }
                let undo_rect = {
                    let mut s = host.state.borrow_mut();
                    s.paint();
                    s.footer_undo()
                };
                let expected_action = if tiny_expected {
                    Action::Done
                } else {
                    Action::Undo
                };
                let undo_center = rect_center(undo_rect);
                SendMessageW(
                    hwnd,
                    WM_MOUSEMOVE,
                    0,
                    pack_client_point(outside_pt[0], outside_pt[1], dpi),
                );
                let undo_idle = {
                    let mut s = host.state.borrow_mut();
                    s.paint();
                    rect_snapshot(s.frame.as_ref().unwrap(), s.dpi, undo_rect)
                };
                SendMessageW(
                    hwnd,
                    WM_MOUSEMOVE,
                    0,
                    pack_client_point(undo_center[0], undo_center[1], dpi),
                );
                let undo_hover = {
                    let mut s = host.state.borrow_mut();
                    assert_eq!(s.hover, Some(expected_action.clone()));
                    s.paint();
                    rect_snapshot(s.frame.as_ref().unwrap(), s.dpi, undo_rect)
                };
                SendMessageW(
                    hwnd,
                    WM_LBUTTONDOWN,
                    1,
                    pack_client_point(undo_center[0], undo_center[1], dpi),
                );
                let undo_down = {
                    let mut s = host.state.borrow_mut();
                    assert_eq!(s.pressed, Some(expected_action));
                    s.paint();
                    rect_snapshot(s.frame.as_ref().unwrap(), s.dpi, undo_rect)
                };
                assert!(
                    snapshot_diff(&undo_idle, &undo_hover).0 > 8,
                    "{label}: Undo/Done hover must differ from idle"
                );
                assert!(
                    snapshot_diff(&undo_hover, &undo_down).0 > 8,
                    "{label}: Undo/Done pressed must differ from hover"
                );
                assert!(
                    snapshot_diff(&undo_idle, &undo_down).0 > 8,
                    "{label}: Undo/Done pressed must differ from idle"
                );
                SendMessageW(
                    hwnd,
                    WM_LBUTTONUP,
                    0,
                    pack_client_point(outside_pt[0], outside_pt[1], dpi),
                );
                if tiny_expected {
                    host.state.borrow_mut().finish_editor();
                }
            }

            drop(host);
        }
        crate::glass::set_liquid_glass(prev_lg);
        crate::glass::set_frosted_glass(prev_fg);
    }

    #[test]
    fn open_folder_action_resolves_and_creates_notes_storage_dir() {
        let _ui = crate::native_ui_test_lock();
        unsafe {
            let _graphics = crate::render::Runtime::start().unwrap();
            let temp = TempRoot::new("lumen-notes-open-folder");
            std::fs::create_dir_all(temp.path()).unwrap();
            let storage = temp.path().join("config").join("notes");
            assert_eq!(model::storage_dir(temp.path()), storage);
            let expected_abs = std::path::absolute(&storage).unwrap();
            assert!(!storage.exists(), "config/notes must be absent initially");

            let glass = Rc::new(RefCell::new(Glass::new(13., 1.)));
            glass.borrow_mut().refresh();
            let host = Host::create(temp.path(), glass, true, true).unwrap();
            let hwnd = host.hwnd();
            assert!(
                !storage.exists(),
                "smoke=true Host::create must not pre-create config/notes"
            );

            for (label, [w, h], tiny_expected) in [
                ("normal", [420, 520], false),
                ("tiny", [220, 200], true),
            ] {
                if storage.exists() {
                    std::fs::remove_dir_all(&storage).unwrap();
                }
                let dpi = host.state.borrow().dpi;
                SetWindowPos(
                    hwnd,
                    null_mut(),
                    0,
                    0,
                    (w as f32 * dpi).round() as i32,
                    (h as f32 * dpi).round() as i32,
                    SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
                let center = {
                    let mut s = host.state.borrow_mut();
                    s.last_opened_folder = None;
                    assert_eq!(s.chrome().tiny(), tiny_expected, "{label}: tiny layout mismatch");
                    rect_center(s.footer_folder())
                };
                assert!(
                    !storage.exists(),
                    "{label}: config/notes must be absent before clicking Open folder"
                );

                let screen_l = pack_screen_point(hwnd, center[0], center[1], dpi);
                assert_eq!(
                    SendMessageW(hwnd, WM_NCHITTEST, 0, screen_l),
                    HTCLIENT as isize,
                    "{label}: footer_folder() center must return HTCLIENT"
                );

                let client_l = pack_client_point(center[0], center[1], dpi);
                SendMessageW(hwnd, WM_LBUTTONDOWN, 1, client_l);
                SendMessageW(hwnd, WM_LBUTTONUP, 0, client_l);

                assert!(
                    storage.is_dir(),
                    "{label}: clicking Open folder must create model::storage_dir(&root)"
                );
                assert_eq!(
                    host.state.borrow().last_opened_folder.as_ref(),
                    Some(&expected_abs),
                    "{label}: last_opened_folder must match std::path::absolute(storage_dir)"
                );
            }

            drop(host);
        }
    }

    #[test]
    fn deleting_note_removes_note_and_associated_images_from_storage() {
        let _ui = crate::native_ui_test_lock();
        unsafe {
            let _graphics = crate::render::Runtime::start().unwrap();
            let temp = TempRoot::new("lumen-notes-delete-storage");
            let root = temp.path();
            let img_dir = model::images_dir(root);
            let legacy_dir = model::legacy_images_dir(root);
            std::fs::create_dir_all(&img_dir).unwrap();
            std::fs::create_dir_all(&legacy_dir).unwrap();

            save_test_png(&img_dir.join("a-unique-1.png"), [230, 60, 40, 255]);
            save_test_png(&legacy_dir.join("a-unique-2.png"), [40, 190, 80, 255]);
            save_test_png(&img_dir.join("shared.png"), [50, 120, 235, 255]);
            save_test_png(&img_dir.join("popout-board.png"), [240, 190, 40, 255]);

            let legacy_bytes = br#"{"version":1,"notes":[{"id":"legacy-keep","body":"Legacy"}]}"#;
            std::fs::write(model::config_dir(root).join("notes.json"), legacy_bytes).unwrap();

            let mut board = model::Board::default();
            board.size = [420, 650];
            board.position = Some([140, 100]);
            board.notes = vec![
                model::Note {
                    id: "note-a".into(),
                    body: "Note A with unique + shared images".into(),
                    rtf: None,
                    images: vec![
                        "a-unique-1.png".into(),
                        "a-unique-2.png".into(),
                        "shared.png".into(),
                    ],
                    color: "amber".into(),
                    pinned: false,
                    popout: None,
                    created_at: 1000,
                    updated_at: 4000,
                },
                model::Note {
                    id: "note-b".into(),
                    body: "Note B without images".into(),
                    rtf: None,
                    images: vec![],
                    color: "mint".into(),
                    pinned: false,
                    popout: None,
                    created_at: 1000,
                    updated_at: 3000,
                },
                model::Note {
                    id: "note-c".into(),
                    body: "Note C sharing image".into(),
                    rtf: None,
                    images: vec!["shared.png".into()],
                    color: "sky".into(),
                    pinned: false,
                    popout: None,
                    created_at: 1000,
                    updated_at: 2000,
                },
                model::Note {
                    id: "note-d".into(),
                    body: "Note D with popout".into(),
                    rtf: None,
                    images: vec!["popout-board.png".into()],
                    color: "rose".into(),
                    pinned: false,
                    popout: None,
                    created_at: 1000,
                    updated_at: 1000,
                },
            ];
            board.save(root).unwrap();
            for id in ["note-a", "note-b", "note-c", "note-d"] {
                assert!(
                    model::note_file_path(root, id).is_file(),
                    "{id}.txt must exist in config/notes/ after save"
                );
            }
            assert!(
                img_dir.join("a-unique-2.png").is_file()
                    && !legacy_dir.join("a-unique-2.png").exists(),
                "a-unique-2.png must migrate from config/notes-images/ to config/notes/"
            );

            let glass = Rc::new(RefCell::new(Glass::new(13., 1.)));
            glass.borrow_mut().refresh();
            let mut host = Host::create(root, glass, true, false).unwrap();
            let hwnd = host.hwnd();
            host.show();

            // Paint once so note-a images are loaded into image_cache and locate note-a's trash target.
            let (dpi, trash_pt) = {
                let mut s = host.state.borrow_mut();
                s.paint();
                assert!(s.image_cache.contains_key("a-unique-1.png"));
                assert!(s.image_cache.contains_key("a-unique-2.png"));
                assert!(s.image_cache.contains_key("shared.png"));
                let rect_a = s
                    .layout()
                    .into_iter()
                    .find(|(id, _)| id == "note-a")
                    .expect("note-a in layout")
                    .1;
                let trash = [rect_a[2] - 18., rect_a[1] + 16.];
                assert_eq!(s.hit(trash), Some(Action::Delete("note-a".into())));
                (s.dpi, trash)
            };

            // Delete note A via real mouse click on its trash target.
            let trash_l = pack_client_point(trash_pt[0], trash_pt[1], dpi);
            SendMessageW(hwnd, WM_LBUTTONDOWN, 1, trash_l);
            SendMessageW(hwnd, WM_LBUTTONUP, 0, trash_l);

            // Immediately verify storage, disk images, image_cache, and Board::load.
            {
                let s = host.state.borrow();
                assert!(!s.board.notes.iter().any(|n| n.id == "note-a"));
                assert!(!s.image_cache.contains_key("a-unique-1.png"));
                assert!(!s.image_cache.contains_key("a-unique-2.png"));
                assert!(
                    s.image_cache.contains_key("shared.png"),
                    "shared.png still used by note-c must stay in image_cache"
                );
            }
            assert!(
                !model::note_file_path(root, "note-a").exists(),
                "note-a.txt must be deleted from config/notes/"
            );
            assert!(
                !img_dir.join("a-unique-1.png").exists(),
                "a-unique-1.png must be deleted immediately"
            );
            assert!(
                !img_dir.join("a-unique-2.png").exists()
                    && !legacy_dir.join("a-unique-2.png").exists(),
                "a-unique-2.png must be deleted immediately"
            );
            assert!(
                img_dir.join("shared.png").exists(),
                "shared.png referenced by note-c must be preserved on disk"
            );
            let loaded_after_a = model::Board::load(root).unwrap();
            let ids_after_a: Vec<&str> = loaded_after_a.notes.iter().map(|n| n.id.as_str()).collect();
            assert_eq!(ids_after_a, vec!["note-b", "note-c", "note-d"]);

            // Undo must restore note-a without re-introducing deleted image references.
            {
                let mut s = host.state.borrow_mut();
                s.action(Action::Undo);
                let restored_a = s
                    .board
                    .notes
                    .iter()
                    .find(|n| n.id == "note-a")
                    .expect("Undo restores note-a");
                assert_eq!(restored_a.images, vec!["shared.png".to_string()]);
            }
            assert!(
                model::note_file_path(root, "note-a").is_file(),
                "Undo must restore note-a.txt in config/notes/"
            );
            let loaded_after_undo = model::Board::load(root).unwrap();
            let disk_a = loaded_after_undo
                .notes
                .iter()
                .find(|n| n.id == "note-a")
                .unwrap();
            assert_eq!(disk_a.images, vec!["shared.png".to_string()]);

            // Re-delete note-a cleanly before testing note-b.
            host.state
                .borrow_mut()
                .action(Action::Delete("note-a".into()));
            assert!(img_dir.join("shared.png").exists());

            // Delete note B (0 images).
            host.state
                .borrow_mut()
                .action(Action::Delete("note-b".into()));
            let loaded_after_b = model::Board::load(root).unwrap();
            let ids_after_b: Vec<&str> = loaded_after_b.notes.iter().map(|n| n.id.as_str()).collect();
            assert_eq!(ids_after_b, vec!["note-c", "note-d"]);
            assert!(img_dir.join("shared.png").exists());

            // Open popout for note D, drop an extra image onto the popout window (unflushed to board),
            // and also stream an RTF edit in popout before deleting note D on the board.
            host.state
                .borrow_mut()
                .action(Action::PopOut("note-d".into()));
            assert!(popout::is_open("note-d"));

            let pop_hwnd = popout::open(
                root,
                host.state
                    .borrow()
                    .board
                    .notes
                    .iter()
                    .find(|n| n.id == "note-d")
                    .unwrap()
                    .clone(),
                None,
                true,
                false,
            )
            .unwrap();
            let drop_src = root.join("drop-source.png");
            save_test_png(&drop_src, [180, 70, 220, 255]);
            let hdrop = make_hdrop(&drop_src);
            SendMessageW(pop_hwnd, WM_DROPFILES, hdrop as usize, 0);

            // Identify the popout-created image file before deleting note D.
            let files_before_d_delete: std::collections::HashSet<String> =
                std::fs::read_dir(&img_dir)
                    .unwrap()
                    .filter_map(|e| e.ok().and_then(|e| e.file_name().into_string().ok()))
                    .collect();
            assert!(
                files_before_d_delete.len() >= 3,
                "Expected shared.png, popout-board.png, and dropped img-*.png in notes-images"
            );
            assert!(files_before_d_delete.contains("popout-board.png"));

            // Also test RTF \pict extraction path on popout close_for_delete via stream_note_rtf if retained,
            // or text edit queued before delete.
            if let Some(edit_hwnd) = popout::test_edit_hwnd("note-d") {
                let pic_png_path = root.join("rtf-pic.png");
                save_test_png(&pic_png_path, [10, 200, 200, 255]);
                let png_bytes = std::fs::read(&pic_png_path).unwrap();
                let hex: String = png_bytes.iter().map(|b| format!("{b:02x}")).collect();
                let rtf_note = model::Note {
                    id: "note-d".into(),
                    body: "Updated in popout".into(),
                    rtf: Some(format!(
                        "{{\\rtf1\\ansi Updated in popout{{\\pict\\pngblip\\picw16\\pich16 {hex}}}\\par}}"
                    )),
                    images: vec![],
                    color: "rose".into(),
                    pinned: false,
                    popout: None,
                    created_at: 1000,
                    updated_at: 5000,
                };
                let _ = editor::stream_note_rtf(edit_hwnd, &rtf_note);
            }

            {
                let mut s = host.state.borrow_mut();
                s.action(Action::Delete("note-d".into()));
                // Any queued popout commands must have been purged so process_popout_commands does not resurrect note-d.
                s.process_popout_commands();
                assert!(!s.board.notes.iter().any(|n| n.id == "note-d"));
            }

            assert!(
                !popout::is_open("note-d"),
                "Deleting note D must close its open popout window"
            );
            assert!(
                !img_dir.join("popout-board.png").exists(),
                "popout-board.png must be deleted"
            );
            assert!(
                !model::note_file_path(root, "note-d").exists(),
                "note-d.txt must be deleted from config/notes/"
            );
            let mut remaining_files: Vec<String> = std::fs::read_dir(&img_dir)
                .unwrap()
                .filter_map(|e| e.ok().and_then(|e| e.file_name().into_string().ok()))
                .collect();
            remaining_files.sort();
            assert_eq!(
                remaining_files,
                vec!["note-c.txt".to_string(), "shared.png".to_string()],
                "All note-d files and images (board + popout/RTF) must be deleted while note-c.txt and shared.png remain"
            );

            // Undo after deleting a popped-out note must keep popout.open == false and drop deleted images.
            {
                let mut s = host.state.borrow_mut();
                s.action(Action::Undo);
                let restored_d = s
                    .board
                    .notes
                    .iter()
                    .find(|n| n.id == "note-d")
                    .expect("Undo restores note-d");
                assert!(
                    restored_d.popout.as_ref().is_none_or(|p| !p.open),
                    "popout.open must be cleared on undo after popout deletion"
                );
                assert!(
                    restored_d.images.is_empty(),
                    "Undo must not re-introduce deleted images for note-d"
                );
                s.action(Action::Delete("note-d".into()));
                s.hide();
            }

            let final_board = model::Board::load(root).unwrap();
            let final_ids: Vec<&str> = final_board.notes.iter().map(|n| n.id.as_str()).collect();
            assert_eq!(final_ids, vec!["note-c"]);
            assert_eq!(
                std::fs::read(model::config_dir(root).join("notes.json")).unwrap(),
                legacy_bytes,
                "Legacy config/notes.json must remain untouched"
            );

            drop(host);
        }
    }
}

pub(crate) mod package;
