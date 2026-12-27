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
const WALLPAPER_READY: u32 = WM_APP + 111;
const SAVE: usize = 101;
const ANIMATE: usize = 102;
const DELETE_CRUMPLE_MS: f64 = 720.0;
const CRUMPLE_COLS: usize = 5;
const CRUMPLE_ROWS: usize = 5;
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
    ConfirmDelete(String),
    CancelDelete,
    PickColor(String, usize),
}
struct ConfirmDelete {
    note_id: String,
    open_alpha: crate::motion::Tween,
    open_scale: crate::motion::Tween,
}
struct DeletingNote {
    sprite: crate::render::Image,
    rect: [f32; 4],
    seed: u64,
    progress: crate::motion::Tween,
    slide_started: bool,
}
struct CrumpleFrame {
    vertices: Vec<crate::render::MeshVertex>,
    opacity: f32,
    crease_strength: f32,
    #[cfg_attr(not(test), allow(dead_code))]
    centroid: [f32; 2],
    shadow_rect: [f32; 4],
    shadow_radius: f32,
    shadow_alpha: u8,
}
fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9e3779b97f4a7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d049bb133111eb);
    x ^ (x >> 31)
}
fn crumple_seed(id: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in id.as_bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    splitmix64(h)
}
fn crumple_rand01(seed: u64, salt: u64) -> f32 {
    (splitmix64(seed ^ salt) >> 40) as f32 / ((1u64 << 24) as f32)
}
fn crumple_signed(seed: u64, salt: u64) -> f32 {
    crumple_rand01(seed, salt) * 2.0 - 1.0
}
fn new_deleting_tween(now: f64) -> crate::motion::Tween {
    let mut progress = crate::motion::Tween::default();
    progress.target(0., now, 0., [0., 0., 1., 1.]);
    progress.target(1., now, DELETE_CRUMPLE_MS, [0.25, 0.05, 0.75, 1.]);
    progress
}
fn crumple_mesh(rect: [f32; 4], t: f32, seed: u64) -> CrumpleFrame {
    let t = t.clamp(0.0, 1.0);
    let w = (rect[2] - rect[0]).max(1.0);
    let h = (rect[3] - rect[1]).max(1.0);
    let cx = (rect[0] + rect[2]) * 0.5;
    let cy = (rect[1] + rect[3]) * 0.5;
    let dim = w.min(h);

    // Phase 1 (0.00..0.55): asymmetric corner/edge curl, pinch, multi-ridge crinkle, and twist.
    let p1 = (t / 0.55).clamp(0.0, 1.0);
    let e1 = p1 * p1 * (3.0 - 2.0 * p1);
    // Phase 2 (0.45..0.84): wad collapse with irregular radial/angular perturbation and gravity settle.
    let p2 = ((t - 0.45) / (0.84 - 0.45)).clamp(0.0, 1.0);
    let e2 = p2 * p2 * (3.0 - 2.0 * p2);
    // Phase 3 (0.72..1.00): smooth vanish fade while continuing slight inward cinch.
    let p3 = ((t - 0.72) / 0.28).clamp(0.0, 1.0);
    let opacity = if t >= 1.0 {
        0.0
    } else {
        (1.0 - p3 * p3).clamp(0.0, 1.0)
    };

    let ridges: [(f32, f32, f32, f32); 3] = std::array::from_fn(|k| {
        let angle = k as f32 * 1.047 + crumple_signed(seed, 10 + k as u64) * 0.45;
        let c = crumple_signed(seed, 20 + k as u64) * 0.24;
        let sign = if k % 2 == 0 { 1.0 } else { -0.85 };
        let amp = sign * (0.75 + 0.35 * crumple_rand01(seed, 30 + k as u64));
        (angle.cos(), angle.sin(), c, amp)
    });
    let twist_sign = if (splitmix64(seed ^ 40) & 1) == 0 {
        1.0
    } else {
        -1.0
    };
    let twist_deg = twist_sign * (6.0 + 8.0 * crumple_rand01(seed, 41));
    let gravity = 6.0 + 4.0 * crumple_rand01(seed, 42);
    let drift_x = crumple_signed(seed, 43) * (w * 0.04);
    let corner_speed: [f32; 4] =
        std::array::from_fn(|q| 0.85 + 0.35 * crumple_rand01(seed, 50 + q as u64));
    let corner_skew: [f32; 4] =
        std::array::from_fn(|q| crumple_signed(seed, 60 + q as u64) * 0.35);

    let twist = (twist_deg * (0.85 * e1 + 0.15 * e2)).to_radians();
    let (sin_t, cos_t) = twist.sin_cos();

    let count = (CRUMPLE_COLS + 1) * (CRUMPLE_ROWS + 1);
    let mut vertices = Vec::with_capacity(count);
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    let mut sum_x = 0.0f32;
    let mut sum_y = 0.0f32;

    for iy in 0..=CRUMPLE_ROWS {
        let v = iy as f32 / CRUMPLE_ROWS as f32;
        let dv = v - 0.5;
        for ix in 0..=CRUMPLE_COLS {
            let u = ix as f32 / CRUMPLE_COLS as f32;
            let du = u - 0.5;
            let q = usize::from(du >= 0.0) | (usize::from(dv >= 0.0) << 1);
            let r_norm = ((du * du + dv * dv) * 2.0).sqrt().clamp(0.0, 1.0);
            let corner_weight = r_norm.powf(2.2);
            let corner_tip = ((du.abs() * 2.0) * (dv.abs() * 2.0)).powf(1.2);

            let vid = (iy * (CRUMPLE_COLS + 1) + ix) as u64 + 100;
            let jx = crumple_signed(seed, vid * 3);
            let jy = crumple_signed(seed, vid * 3 + 1);
            let jz = crumple_signed(seed, vid * 3 + 2);

            let pinch = e1 * (0.14 * corner_weight + 0.24 * corner_tip * corner_speed[q]);
            let skew = e1 * corner_tip * corner_skew[q];
            let du1 = du * (1.0 - pinch) - dv * skew + e1 * 0.045 * jx * (0.35 + 0.65 * r_norm);
            let dv1 = dv * (1.0 - pinch) + du * skew + e1 * 0.045 * jy * (0.35 + 0.65 * r_norm);

            let px1 = du1 * w;
            let py1 = dv1 * h;
            let rx1 = px1 * cos_t - py1 * sin_t;
            let ry1 = px1 * sin_t + py1 * cos_t;

            let wad_scale = (0.13 + 0.07 * crumple_rand01(seed, vid * 7 + 1)) * (1.0 - 0.22 * p3);
            let ang_jitter = crumple_signed(seed, vid * 7 + 2) * 0.42;
            let (sj, cj) = ang_jitter.sin_cos();
            let wx_rel = (rx1 * cj - ry1 * sj) * wad_scale + jx * dim * 0.045;
            let wy_rel = (rx1 * sj + ry1 * cj) * wad_scale + jy * dim * 0.045;

            let x = cx + drift_x * e2 + rx1 * (1.0 - e2) + wx_rel * e2;
            let y = cy + gravity * e2 + ry1 * (1.0 - e2) + wy_rel * e2;

            let mut ridge = 0.0f32;
            for &(a, b, c, amp) in &ridges {
                let d = (a * du + b * dv + c).abs();
                ridge += amp * (0.34 - d);
            }
            let crinkle = 0.28 * jz + 0.18 * (0.5 - r_norm);
            let z_env = e1 * (1.0 - 0.45 * e2) * (1.0 - 0.25 * p3);
            let z = (ridge + crinkle) * dim * 0.16 * z_env;

            min_x = min_x.min(x);
            min_y = min_y.min(y);
            max_x = max_x.max(x);
            max_y = max_y.max(y);
            sum_x += x;
            sum_y += y;

            vertices.push(crate::render::MeshVertex { x, y, z, u, v });
        }
    }

    let inv_n = 1.0 / vertices.len() as f32;
    let centroid = [sum_x * inv_n, sum_y * inv_n];
    let crease_strength = (0.95 * e1 + 0.85 * e2).clamp(0.0, 1.8);

    let wad_w = (max_x - min_x).max(12.0);
    let wad_h = (max_y - min_y).max(12.0);
    let shadow_w = (wad_w * (0.72 + 0.14 * e2)).max(14.0);
    let shadow_h = (wad_h * 0.14).clamp(6.0, 16.0) * (1.0 - 0.35 * e2);
    let shadow_cx = centroid[0];
    let shadow_cy = max_y + shadow_h * 0.15;
    let shadow_rect = [
        shadow_cx - shadow_w * 0.5,
        shadow_cy - shadow_h * 0.5,
        shadow_cx + shadow_w * 0.5,
        shadow_cy + shadow_h * 0.5,
    ];
    let shadow_radius = shadow_h * 0.5;
    let shadow_alpha = (38.0 * (t / 0.22).clamp(0.0, 1.0) * opacity)
        .round()
        .clamp(0.0, 255.0) as u8;

    CrumpleFrame {
        vertices,
        opacity,
        crease_strength,
        centroid,
        shadow_rect,
        shadow_radius,
        shadow_alpha,
    }
}
struct ImageDrag {
    note_id: String,
    index: usize,
    start: [f32; 2],
    current: [f32; 2],
    active: bool,
}
struct NoteDrag {
    note_id: String,
    pinned: bool,
    start: [f32; 2],
    current: [f32; 2],
    grab_offset: [f32; 2],
    card_size: [f32; 2],
    active: bool,
    auto_scroll: f32,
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
    confirm_delete: Option<ConfirmDelete>,
    events: editor::Events,
    query: String,
    undo: Option<model::Note>,
    settings: Option<crate::settings_ui::Host>,
    local_glass: Option<Rc<RefCell<Glass>>>,
    pressed: Option<Action>,
    hover: Option<Action>,
    card_hovers: std::collections::HashMap<String, crate::motion::Tween>,
    card_offsets: std::collections::HashMap<String, [crate::motion::Tween; 2]>,
    card_scales: std::collections::HashMap<String, crate::motion::Tween>,
    deleting_notes: Vec<DeletingNote>,
    drag_lift: crate::motion::Tween,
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
    note_drag: Option<NoteDrag>,
    last_opened_folder: Option<PathBuf>,
    active_settings_hwnd: HWND,
}
pub struct Host {
    hwnd: HWND,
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
            confirm_delete: None,
            events: Rc::new(RefCell::new(vec![])),
            query: String::new(),
            undo: None,
            settings: None,
            local_glass: None,
            pressed: None,
            hover: None,
            card_hovers: Default::default(),
            card_offsets: Default::default(),
            card_scales: Default::default(),
            deleting_notes: Vec::new(),
            drag_lift: Default::default(),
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
            note_drag: None,
            last_opened_folder: None,
            active_settings_hwnd: null_mut(),
        }));
        let (size, saved_pos) = {
            let state = s.borrow();
            (state.board.size, state.board.position)
        };
        let (r, mon_dpi, clamped) = crate::geometry::resolve_startup_rect(
            saved_pos,
            [160, 120],
            size,
            [model::MIN_SIZE, model::MIN_SIZE],
        );
        let w = (r.right - r.left).max(1);
        let h = (r.bottom - r.top).max(1);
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
        let (live_dpi, live_clamped) = crate::geometry::clamp_window_to_work(
            hwnd,
            [model::MIN_SIZE, model::MIN_SIZE],
            mon_dpi,
        );
        {
            let mut state = s.borrow_mut();
            state.hwnd = hwnd;
            state.dpi = live_dpi;
            if saved_pos.is_none()
                || ((clamped || live_clamped)
                    && !crate::multi_monitor::is_primary_displaced("notes"))
            {
                // Keep the actual restored geometry for the next normal save.
                state.bounds();
            }
            state.shadow = WindowShadow::new(hwnd);
            state.update_local_blur();
        }
        if !smoke
            && !s
                .borrow()
                .glass
                .try_borrow()
                .is_ok_and(|g| g.available())
        {
            if let Ok(mut g) = s.borrow().glass.try_borrow_mut() {
                g.refresh_async(hwnd, WALLPAPER_READY);
            }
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
        Ok(Self { hwnd, state: s })
    }
    pub unsafe fn show(&mut self) {
        let hwnd = self.hwnd;
        let is_dup = crate::multi_monitor::is_duplicate(hwnd);
        {
            let Ok(mut s) = self.state.try_borrow_mut() else {
                return;
            };
            if s.shadow.is_none() {
                s.shadow = WindowShadow::new(hwnd);
            }
            if !is_dup {
                s.board.open = true;
            }
        }
        let on_desktop = crate::desktop_layer::contains(hwnd);
        ShowWindow(
            hwnd,
            if on_desktop {
                SW_SHOWNOACTIVATE
            } else {
                SW_SHOW
            },
        );
        let app_window = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_APPWINDOW != 0;
        crate::window::apply_window_mode(hwnd, false, app_window);
        if let Ok(s) = self.state.try_borrow() {
            if let Some(e) = &s.editor {
                e.floating(false);
            }
        }
        if !crate::desktop_layer::contains(hwnd) {
            SetForegroundWindow(hwnd);
        }
        State::paint_and_pace(&self.state);
        if !is_dup {
            if let Ok(mut s) = self.state.try_borrow_mut() {
                s.schedule_bounds_only();
            }
        }
    }
    /// Entry points for the shared widget manager; preserve notes and bounds.
    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }
    pub unsafe fn is_visible(&self) -> bool {
        IsWindowVisible(self.hwnd) != 0
    }
    pub unsafe fn show_settings(&mut self) {
        let (hwnd, glass, color, light, rows, mut existing) = {
            let Ok(mut s) = self.state.try_borrow_mut() else {
                return;
            };
            let color = s.surface_color_safe();
            let light = crate::accent::light(color);
            let rows = settings::rows(&s.board);
            let existing = s.settings.take();
            if let Some(host) = &existing {
                s.active_settings_hwnd = host.hwnd();
            }
            (s.hwnd, s.source_glass(), color, light, rows, existing)
        };
        if existing.is_none() {
            match crate::settings_ui::Host::create(
                hwnd,
                "Notes settings",
                "Changes here apply only to Sticky Notes.",
                glass,
                rows.clone(),
                settings::MESSAGE,
            ) {
                Ok(host) => {
                    if let Ok(mut s) = self.state.try_borrow_mut() {
                        s.active_settings_hwnd = host.hwnd();
                    }
                    existing = Some(host);
                }
                Err(e) => {
                    if let Ok(mut s) = self.state.try_borrow_mut() {
                        s.status = e;
                    }
                    return;
                }
            }
        }
        if let Some(host) = &mut existing {
            host.set_rows(rows);
            host.set_surface(color, light);
            host.show();
        }
        if let Ok(mut s) = self.state.try_borrow_mut() {
            s.active_settings_hwnd = null_mut();
            if s.settings.is_none() {
                s.settings = existing;
            }
        }
    }
    pub unsafe fn hide(&mut self) {
        State::hide_cell(&self.state);
    }
    pub unsafe fn refresh(&mut self) {
        let hwnd = self.hwnd;
        let mut settings = {
            let Ok(mut s) = self.state.try_borrow_mut() else {
                return;
            };
            if let Some(glass) = &s.local_glass {
                if let (Ok(mut lg), Ok(g)) = (glass.try_borrow_mut(), s.glass.try_borrow()) {
                    lg.sync_from(&g);
                }
            }
            s.background_key.clear();
            s.header_base_key.clear();
            s.bg_ink = None;
            s.ink = None;
            s.overlay = None;
            s.card_cache.clear();
            s.text_cache.clear();
            s.settings.take()
        };
        if IsWindowVisible(hwnd) != 0 {
            InvalidateRect(hwnd, null(), 0);
        }
        if let Some(host) = &mut settings {
            let color = self
                .state
                .try_borrow()
                .map(|s| s.surface_color_safe())
                .unwrap_or(0x24201e);
            let light = crate::accent::light(color);
            host.set_surface(color, light);
            if let Ok(mut s) = self.state.try_borrow_mut() {
                if s.settings.is_none() {
                    s.settings = settings;
                }
            }
        }
    }
    pub unsafe fn apply_common(&mut self, opacity: Option<f32>, floating: Option<bool>) {
        let hwnd = self.hwnd;
        let (rows, mut settings, has_editor) = {
            let Ok(mut s) = self.state.try_borrow_mut() else {
                return;
            };
            if let Some(opacity) = opacity.filter(|v| v.is_finite()) {
                s.board.opacity = opacity.clamp(0., 100.);
            }
            if let Some(floating) = floating {
                s.board.floating = floating;
            }
            let rows = settings::rows(&s.board);
            s.schedule();
            (rows, s.settings.take(), s.editor.is_some())
        };
        if floating.is_some() {
            let app_window = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_APPWINDOW != 0;
            crate::window::apply_window_mode(hwnd, false, app_window);
            if has_editor {
                if let Ok(s) = self.state.try_borrow() {
                    if let Some(e) = &s.editor {
                        e.floating(false);
                    }
                }
            }
        }
        if let Some(host) = &mut settings {
            host.set_rows(rows);
            if let Ok(mut s) = self.state.try_borrow_mut() {
                if s.settings.is_none() {
                    s.settings = settings;
                }
            }
        }
        InvalidateRect(hwnd, null(), 0);
    }
}
impl Drop for Host {
    fn drop(&mut self) {
        unsafe {
            let hwnd = self.hwnd;
            let taken = if let Ok(mut s) = self.state.try_borrow_mut() {
                let editor = s.editor.take();
                s.consume();
                s.flush();
                let settings = s.settings.take();
                let shadow = s.shadow.take();
                let rich_raster = s.rich_raster.take();
                s.text_cache.clear();
                Some((editor, settings, shadow, rich_raster, s.root.clone(), s.smoke))
            } else {
                None
            };
            if let Some((editor, settings, shadow, rich_raster, root, smoke)) = taken {
                if let Some(e) = editor {
                    e.flush();
                    drop(e);
                }
                drop(settings);
                drop(shadow);
                drop(rich_raster);
                popout::unregister_board(hwnd, &root, smoke);
            }
            DestroyWindow(hwnd);
        }
    }
}
impl State {
    pub(super) unsafe fn live_state(
        hwnd: HWND,
        ptr: *const RefCell<State>,
    ) -> Option<std::cell::RefMut<'static, State>> {
        if IsWindow(hwnd) == 0 || GetWindowLongPtrW(hwnd, GWLP_USERDATA) != ptr as isize {
            return None;
        }
        (*ptr).try_borrow_mut().ok()
    }
    pub(super) fn surface_color_safe(&self) -> u32 {
        let accent = self
            .glass
            .try_borrow()
            .map(|g| g.wallpaper_accent_for(self.hwnd))
            .unwrap_or(0x24201e);
        if self.board.palette != crate::accent::THEME {
            return crate::surface::color(&self.board.palette, accent);
        }
        match self.board.design.as_str() {
            "notebook" => rgb(235, 226, 207),
            "index" => rgb(15, 41, 42),
            "honey" => rgb(255, 195, 59),
            _ => accent,
        }
    }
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
    unsafe fn reload_from_shared_cell(hwnd: HWND, ptr: *const RefCell<State>) {
        let work = {
            let Some(mut s) = Self::live_state(hwnd, ptr) else {
                return;
            };
            let Ok(mut loaded) = model::Board::load(&s.root) else {
                return;
            };
            loaded.position = s.board.position;
            loaded.size = s.board.size;
            loaded.open = s.board.open;
            let focus = GetFocus();
            if s.editor.as_ref().is_some_and(|e| focus != e.input_hwnd())
                && s.board.notes != loaded.notes
            {
                s.finish_editor();
            }
            if let Some(pid) = &s.palette_note {
                if !loaded.notes.iter().any(|n| &n.id == pid) {
                    s.palette_note = None;
                }
            }
            if let Some((nid, idx)) = &s.selected_image {
                let valid = loaded
                    .notes
                    .iter()
                    .find(|n| &n.id == nid)
                    .is_some_and(|n| *idx < n.images.len());
                if !valid {
                    s.selected_image = None;
                }
            }
            if let Some(drag) = &s.image_drag {
                let valid = loaded
                    .notes
                    .iter()
                    .find(|n| n.id == drag.note_id)
                    .is_some_and(|n| drag.index < n.images.len());
                if !valid {
                    s.image_drag = None;
                }
            }
            let blur_changed =
                loaded.blur != s.board.blur || loaded.frosted != s.board.frosted;
            let floating_changed = loaded.floating != s.board.floating;
            let removed_ids: Vec<String> = s
                .board
                .notes
                .iter()
                .filter(|old| !loaded.notes.iter().any(|n| n.id == old.id))
                .map(|old| old.id.clone())
                .collect();
            let sync_notes = loaded.notes.clone();
            let s = &mut *s;
            s.board = loaded;
            s.image_cache.retain(|name, _| {
                s.board
                    .notes
                    .iter()
                    .any(|n| n.images.iter().any(|img| img == name))
            });
            s.card_cache.clear();
            s.text_cache.clear();
            s.layout_cache = None;
            s.background_key.clear();
            s.header_base_key.clear();
            s.bg_ink = None;
            s.overlay = None;
            s.background = None;
            s.header_base = None;
            s.list_base = None;
            s.rich_raster = None;
            if blur_changed {
                s.update_local_blur();
            }
            if floating_changed {
                s.apply_floating();
            }
            let settings_host = s.settings.take();
            let settings_info = settings_host.map(|host| {
                let color = s.surface_color_safe();
                let light = crate::accent::light(color);
                let rows = settings::rows(&s.board);
                s.active_settings_hwnd = host.hwnd();
                (host, color, light, rows)
            });
            (removed_ids, sync_notes, settings_info)
        };
        let (removed_ids, sync_notes, settings_info) = work;
        for id in removed_ids {
            popout::close(&id);
        }
        for note in &sync_notes {
            popout::sync_note(note);
        }
        if let Some((mut host, color, light, rows)) = settings_info {
            host.set_rows(rows);
            host.set_surface(color, light);
            if let Some(mut s) = Self::live_state(hwnd, ptr) {
                s.active_settings_hwnd = null_mut();
                if s.settings.is_none() {
                    s.settings = Some(host);
                } else {
                    drop(s);
                    drop(host);
                }
            }
        }
        InvalidateRect(hwnd, null(), 0);
    }
    #[cfg(test)]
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
        let events = self
            .events
            .try_borrow_mut()
            .map(|mut e| std::mem::take(&mut *e))
            .unwrap_or_default();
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
    unsafe fn process_popout_commands_cell(hwnd: HWND, ptr: *const RefCell<State>) {
        let is_dup = crate::multi_monitor::is_duplicate(hwnd);
        let commands = popout::take_commands(hwnd);
        if commands.is_empty() {
            return;
        }
        let pending_opens = {
            let Some(mut s) = Self::live_state(hwnd, ptr) else {
                return;
            };
            let mut need_save = false;
            let mut need_bounds = false;
            let mut flush_now = false;
            let mut pending_opens = Vec::new();
            for cmd in commands {
                match cmd {
                    popout::Command::UpdateNote(mut updated) => {
                        if s.editor
                            .as_ref()
                            .and_then(|e| e.note_id())
                            .as_deref()
                            == Some(updated.id.as_str())
                        {
                            if let Some(e) = s.editor.take() {
                                drop(e);
                            }
                            s.edit_order = None;
                        }
                        if let Some(existing) =
                            s.board.notes.iter_mut().find(|n| n.id == updated.id)
                        {
                            if updated.popout.is_none() {
                                updated.popout = existing.popout.clone();
                            }
                            *existing = updated.clone();
                            s.card_cache.remove(&updated.id);
                            s.text_cache.remove(&updated.id);
                            s.layout_cache = None;
                            need_save = true;
                        }
                    }
                    popout::Command::UpdateBounds { id, bounds } => {
                        if let Some(existing) = s.board.notes.iter_mut().find(|n| n.id == id) {
                            if !bounds.open {
                                flush_now = true;
                            }
                            existing.popout = Some(bounds);
                            s.card_cache.remove(&id);
                            need_bounds = true;
                        }
                    }
                    popout::Command::CreateNew { anchor_rect } => {
                        if !is_dup {
                            s.finish_editor();
                            match s.board.create() {
                                Ok(id) => {
                                    s.query.clear();
                                    s.scroll.snap(0.);
                                    need_save = true;
                                    if let Some(note) =
                                        s.board.notes.iter().find(|n| n.id == id).cloned()
                                    {
                                        let inspect =
                                            (GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32
                                                & WS_EX_APPWINDOW)
                                                != 0;
                                        pending_opens.push((
                                            s.root.clone(),
                                            note,
                                            popout::Anchor::Cascade([
                                                anchor_rect[0],
                                                anchor_rect[1],
                                            ]),
                                            inspect,
                                            s.smoke,
                                        ));
                                    }
                                }
                                Err(e) => s.status = e,
                            }
                        }
                    }
                    popout::Command::Closed(id) => {
                        s.card_cache.remove(&id);
                    }
                }
            }
            if !is_dup {
                if need_save {
                    s.schedule();
                } else if need_bounds {
                    s.schedule_bounds_only();
                }
                if flush_now {
                    s.flush();
                }
            }
            pending_opens
        };
        for (root, note, anchor, inspect, smoke) in pending_opens {
            if let Err(e) = popout::open(&root, note, Some(anchor), inspect, smoke) {
                if let Some(mut s) = Self::live_state(hwnd, ptr) {
                    s.status = e;
                }
            }
        }
        InvalidateRect(hwnd, null(), 0);
    }
    #[cfg(test)]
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
        self.dpi = crate::geometry::window_dpi(self.hwnd).max(1.);
        if crate::multi_monitor::record_duplicate_bounds(self.hwnd, self.dpi) {
            return;
        }
        if !crate::multi_monitor::is_primary_displaced("notes") {
            let mut r: RECT = zeroed();
            GetWindowRect(self.hwnd, &mut r);
            self.board.position = Some([r.left, r.top]);
            self.board.size = [
                ((r.right - r.left) as f32 / self.dpi).round() as i32,
                ((r.bottom - r.top) as f32 / self.dpi).round() as i32,
            ];
            self.dirty = true;
            self.flush();
        }
        crate::multi_monitor::record_primary_bounds(self.hwnd, "notes", self.dpi);
    }
    unsafe fn hide_cell(cell: &RefCell<State>) {
        let (hwnd, was_visible, smoke, editor, mut settings, shadow) = {
            let Ok(mut s) = cell.try_borrow_mut() else {
                return;
            };
            let hwnd = s.hwnd;
            let was_visible = IsWindowVisible(hwnd) != 0;
            let editor = s.editor.take();
            s.edit_order = None;
            s.palette_note = None;
            let settings = s.settings.take();
            if !crate::multi_monitor::is_duplicate(hwnd) {
                s.board.open = false;
                s.schedule_bounds_only();
                s.flush();
            }
            let offset = s.scroll.value(s.now());
            s.scroll.snap(offset);
            let shadow = s.shadow.take();
            s.frame.take();
            s.background.take();
            s.header_base.take();
            s.list_base.take();
            s.overlay.take();
            s.typography.clear();
            s.button_lenses.clear();
            s.card_cache.clear();
            s.rich_raster.take();
            s.text_cache.clear();
            s.background_key.clear();
            s.header_base_key.clear();
            s.bg_ink = None;
            (hwnd, was_visible, s.smoke, editor, settings, shadow)
        };
        if let Some(e) = editor {
            e.flush();
            drop(e);
        }
        if let Ok(mut s) = cell.try_borrow_mut() {
            s.consume();
        }
        if let Some(host) = &mut settings {
            host.hide();
        }
        if let Ok(mut s) = cell.try_borrow_mut() {
            if s.settings.is_none() {
                s.settings = settings;
            }
        }
        ShowWindow(hwnd, SW_HIDE);
        KillTimer(hwnd, ANIMATE);
        drop(shadow);
        if was_visible && !smoke {
            crate::multi_monitor::request_hide_widget("notes");
        }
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
        let mut r = self.chrome().search();
        let chrome = self.chrome();
        if !chrome.tiny() && !chrome.search_icon() && !(chrome.w < 320. && chrome.search_open) {
            let header_alpha = if self.smoke {
                1.
            } else {
                crate::widget_header::visual(self.hwnd).alpha.clamp(0., 1.)
            };
            r[2] = (chrome.w - 18.) - header_alpha * (96. - 18.);
        }
        r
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
    fn card_offset(&self, id: &str, now: f64) -> [f32; 2] {
        self.card_offsets
            .get(id)
            .map_or([0., 0.], |[tx, ty]| [tx.sample(now), ty.sample(now)])
    }
    fn card_scale(&self, id: &str, now: f64) -> f32 {
        self.card_scales.get(id).map_or(1., |t| t.sample(now))
    }
    fn animating(&self, now: f64) -> bool {
        self.scroll.moving(now)
            || self.card_hovers.values().any(|t| t.moving(now))
            || self
                .card_offsets
                .values()
                .any(|[tx, ty]| tx.moving(now) || ty.moving(now))
            || self.card_scales.values().any(|t| t.moving(now))
            || !self.deleting_notes.is_empty()
            || self.drag_lift.moving(now)
            || self
                .confirm_delete
                .as_ref()
                .is_some_and(|d| d.open_alpha.moving(now) || d.open_scale.moving(now))
            || self
                .note_drag
                .as_ref()
                .is_some_and(|d| d.active && d.auto_scroll.abs() > 0.01)
    }
    unsafe fn step_deleting_notes(&mut self) {
        if self.deleting_notes.is_empty() {
            return;
        }
        let now = self.now();
        let mut start_slide = false;
        for d in &mut self.deleting_notes {
            if !d.slide_started && d.progress.sample(now) >= 0.42 {
                d.slide_started = true;
                start_slide = true;
            }
        }
        if start_slide {
            for [tx, ty] in self.card_offsets.values_mut() {
                let cx = tx.sample(now);
                let cy = ty.sample(now);
                if cx.abs() > 0.25 {
                    tx.target(cx, now, 0., [0., 0., 1., 1.]);
                    tx.target(0., now, 300., [0.22, 1., 0.36, 1.]);
                }
                if cy.abs() > 0.25 {
                    ty.target(cy, now, 0., [0., 0., 1., 1.]);
                    ty.target(0., now, 300., [0.22, 1., 0.36, 1.]);
                }
            }
        }
        self.deleting_notes.retain(|d| d.progress.moving(now));
        self.card_scales.retain(|_, t| t.moving(now));
        self.card_offsets
            .retain(|_, [tx, ty]| tx.moving(now) || ty.moving(now));
    }
    unsafe fn animate_displaced_cards(
        &mut self,
        prev_rects: &std::collections::HashMap<String, [f32; 2]>,
        skip_id: Option<&str>,
        hold_only: bool,
        ms: f64,
    ) {
        let now = self.now();
        let new_layout = self.layout();
        for (id, nr) in &new_layout {
            if skip_id == Some(id.as_str()) {
                continue;
            }
            if let Some(pr) = prev_rects.get(id) {
                let dx = pr[0] - nr[0];
                let dy = pr[1] - nr[1];
                if dx.abs() > 0.25 || dy.abs() > 0.25 {
                    let mut tx = crate::motion::Tween::default();
                    tx.target(dx, now, 0., [0., 0., 1., 1.]);
                    if !hold_only {
                        tx.target(0., now, ms, [0.22, 1., 0.36, 1.]);
                    }
                    let mut ty = crate::motion::Tween::default();
                    ty.target(dy, now, 0., [0., 0., 1., 1.]);
                    if !hold_only {
                        ty.target(0., now, ms, [0.22, 1., 0.36, 1.]);
                    }
                    self.card_offsets.insert(id.clone(), [tx, ty]);
                }
            }
        }
    }
    unsafe fn arm_animation(&mut self) {
        if self.animating(self.now()) {
            if self.scroll_clock.is_none() {
                self.scroll_clock = Some(crate::motion::FrameClock::start());
            }
            SetTimer(self.hwnd, ANIMATE, crate::motion::frame_interval_ms(), None);
            if !self.frame_queued {
                InvalidateRect(self.hwnd, null(), 0);
            }
        }
    }
    unsafe fn step_note_drag(&mut self, p: [f32; 2]) {
        let Some((drag_id, drag_pinned, grab_offset, card_size)) = self.note_drag.as_mut().map(|d| {
            d.current = p;
            (d.note_id.clone(), d.pinned, d.grab_offset, d.card_size)
        }) else {
            return;
        };
        let vp = self.viewport();
        let now = self.now();
        let scroll_val = self.scroll.value(now);
        let auto_scroll = if p[1] < vp[0] + 28. && scroll_val > 0.5 {
            -((vp[0] + 28. - p[1]) / 28.).clamp(0.15, 1.) * 6.5
        } else if p[1] > vp[1] - 28. && scroll_val < self.scroll.max - 0.5 {
            ((p[1] - (vp[1] - 28.)) / 28.).clamp(0.15, 1.) * 6.5
        } else {
            0.
        };
        if let Some(d) = &mut self.note_drag {
            d.auto_scroll = auto_scroll;
        }
        let cx = p[0] - grab_offset[0] + card_size[0] * 0.5;
        let cy = p[1] - grab_offset[1] + card_size[1] * 0.5;
        let cur_layout = self.layout();
        let Some(cur_pos) = cur_layout.iter().position(|(id, _)| *id == drag_id) else {
            return;
        };
        let mut target_pos = None;
        for (idx, (id, r)) in cur_layout.iter().enumerate() {
            if idx == cur_pos {
                continue;
            }
            let same_group = self
                .board
                .notes
                .iter()
                .find(|n| n.id == *id)
                .is_some_and(|n| n.pinned == drag_pinned);
            if !same_group {
                continue;
            }
            if cx >= r[0] && cx <= r[2] && cy >= r[1] && cy <= r[3] {
                target_pos = Some(idx);
                break;
            }
        }
        if target_pos.is_none() {
            let mut best: Option<(usize, f32)> = None;
            for (idx, (id, r)) in cur_layout.iter().enumerate() {
                let same_group = self
                    .board
                    .notes
                    .iter()
                    .find(|n| n.id == *id)
                    .is_some_and(|n| n.pinned == drag_pinned);
                if !same_group {
                    continue;
                }
                let mx = (r[0] + r[2]) * 0.5;
                let my = (r[1] + r[3]) * 0.5;
                let d2 = (cx - mx) * (cx - mx) + (cy - my) * (cy - my);
                if best.is_none_or(|(_, bd)| d2 < bd) {
                    best = Some((idx, d2));
                }
            }
            if let Some((idx, _)) = best {
                if idx != cur_pos {
                    target_pos = Some(idx);
                }
            }
        }
        if let Some(target) = target_pos {
            if target != cur_pos {
                let mut prev_rects = std::collections::HashMap::with_capacity(cur_layout.len());
                for (id, r) in &cur_layout {
                    let off = self.card_offset(id, now);
                    prev_rects.insert(id.clone(), [r[0] + off[0], r[1] + off[1]]);
                }
                if self.board.reorder_note(&drag_id, target) {
                    let new_layout = self.layout();
                    for (id, nr) in &new_layout {
                        if *id == drag_id {
                            continue;
                        }
                        if let Some(pr) = prev_rects.get(id) {
                            let dx = pr[0] - nr[0];
                            let dy = pr[1] - nr[1];
                            if dx.abs() > 0.25 || dy.abs() > 0.25 {
                                let mut tx = crate::motion::Tween::default();
                                tx.target(dx, now, 0., [0., 0., 1., 1.]);
                                tx.target(0., now, 180., [0.22, 1., 0.36, 1.]);
                                let mut ty = crate::motion::Tween::default();
                                ty.target(dy, now, 0., [0., 0., 1., 1.]);
                                ty.target(0., now, 180., [0.22, 1., 0.36, 1.]);
                                self.card_offsets.insert(id.clone(), [tx, ty]);
                            }
                        }
                    }
                    self.dirty = true;
                    self.dirty_since = Some(std::time::Instant::now());
                }
            }
        }
        self.arm_animation();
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
    unsafe fn confirm_dialog_rects(&self) -> Option<([f32; 4], [f32; 4], [f32; 4])> {
        let _ = self.confirm_delete.as_ref()?;
        let [w, h] = self.dimensions();
        let dw = (w - 36.).clamp(136., 248.);
        let dh = if h < 180. { 104. } else { 116. };
        let dialog = [(w - dw) * 0.5, (h - dh) * 0.5, (w + dw) * 0.5, (h + dh) * 0.5];
        let by1 = dialog[3] - 12.;
        let by0 = by1 - 30.;
        let mid = (dialog[0] + dialog[2]) * 0.5;
        let cancel = [dialog[0] + 12., by0, mid - 4., by1];
        let confirm = [mid + 4., by0, dialog[2] - 12., by1];
        Some((dialog, cancel, confirm))
    }
    unsafe fn hit(&mut self, p: [f32; 2]) -> Option<Action> {
        if let Some((dialog, cancel, confirm)) = self.confirm_dialog_rects() {
            let id = self.confirm_delete.as_ref().unwrap().note_id.clone();
            if inside(p, cancel) {
                return Some(Action::CancelDelete);
            }
            if inside(p, confirm) {
                return Some(Action::ConfirmDelete(id));
            }
            if inside(p, dialog) {
                return None;
            }
            return Some(Action::CancelDelete);
        }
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
    unsafe fn action_cell(hwnd: HWND, ptr: *const RefCell<State>, a: Action) {
        match a {
            Action::Settings => {
                if let Some(mut s) = Self::live_state(hwnd, ptr) {
                    if let Some(e) = &s.editor {
                        e.flush();
                    }
                    s.consume();
                }
                Self::open_settings_cell(hwnd, ptr);
                InvalidateRect(hwnd, null(), 0);
            }
            Action::Hide => {
                Self::hide_cell(&*ptr);
            }
            Action::PopOut(id) => {
                let open_req = {
                    let Some(mut s) = Self::live_state(hwnd, ptr) else {
                        return;
                    };
                    s.finish_editor();
                    s.board.notes.iter().find(|n| n.id == id).cloned().map(|note| {
                        let mut wr: RECT = zeroed();
                        GetWindowRect(hwnd, &mut wr);
                        let inspect = (GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32
                            & WS_EX_APPWINDOW)
                            != 0;
                        (
                            s.root.clone(),
                            note,
                            popout::Anchor::Beside([wr.left, wr.top, wr.right, wr.bottom]),
                            inspect,
                            s.smoke,
                        )
                    })
                };
                if let Some((root, note, anchor, inspect, smoke)) = open_req {
                    let res = popout::open(&root, note, Some(anchor), inspect, smoke);
                    if let Some(mut s) = Self::live_state(hwnd, ptr) {
                        match res {
                            Ok(_) => {
                                s.card_cache.remove(&id);
                            }
                            Err(e) => s.status = e,
                        }
                    }
                }
                InvalidateRect(hwnd, null(), 0);
            }
            Action::Delete(id) => {
                let delete_now = {
                    let Some(mut s) = Self::live_state(hwnd, ptr) else {
                        return;
                    };
                    s.finish_editor();
                    let has_data = s
                        .board
                        .notes
                        .iter()
                        .find(|n| n.id == id)
                        .is_some_and(|n| !n.plain().trim().is_empty() || !n.images.is_empty());
                    if !cfg!(test) && !s.smoke && has_data {
                        let now = s.now();
                        let mut open_alpha = crate::motion::Tween::default();
                        open_alpha.target(0., now, 0., [0., 0., 1., 1.]);
                        open_alpha.target(1., now, 140., [0.22, 1., 0.36, 1.]);
                        let mut open_scale = crate::motion::Tween::default();
                        open_scale.target(0.94, now, 0., [0., 0., 1., 1.]);
                        open_scale.target(1., now, 140., [0.22, 1., 0.36, 1.]);
                        s.confirm_delete = Some(ConfirmDelete {
                            note_id: id.clone(),
                            open_alpha,
                            open_scale,
                        });
                        s.hover = None;
                        s.pressed = None;
                        s.arm_animation();
                        false
                    } else {
                        true
                    }
                };
                if delete_now {
                    Self::delete_note_now_cell(hwnd, ptr, &id);
                }
                InvalidateRect(hwnd, null(), 0);
            }
            Action::ConfirmDelete(id) => {
                if let Some(mut s) = Self::live_state(hwnd, ptr) {
                    s.confirm_delete = None;
                }
                Self::delete_note_now_cell(hwnd, ptr, &id);
                InvalidateRect(hwnd, null(), 0);
            }
            other => {
                if let Some(mut s) = Self::live_state(hwnd, ptr) {
                    s.action(other);
                }
            }
        }
    }
    unsafe fn delete_note_now_cell(hwnd: HWND, ptr: *const RefCell<State>, id: &str) {
        let popout_images = popout::close_for_delete(hwnd, id);
        if let Some(mut s) = Self::live_state(hwnd, ptr) {
            s.delete_note_now_with_popout_images(id, popout_images);
        }
    }
    unsafe fn action(&mut self, a: Action) {
        if !matches!(&a, Action::Color(_) | Action::PickColor(..)) {
            self.palette_note = None;
        }
        match a.clone() {
            Action::New => {
                self.finish_editor();
                let now = self.now();
                let prev_rects: std::collections::HashMap<String, [f32; 2]> = if !cfg!(test) && !self.smoke {
                    self.layout()
                        .into_iter()
                        .map(|(id, r)| {
                            let off = self.card_offset(&id, now);
                            (id, [r[0] + off[0], r[1] + off[1]])
                        })
                        .collect()
                } else {
                    Default::default()
                };
                match self.board.create() {
                    Ok(id) => {
                        self.query.clear();
                        self.scroll.snap(0.);
                        if !cfg!(test) && !self.smoke {
                            let mut grow = crate::motion::Tween::default();
                            grow.target(0.78, now, 0., [0., 0., 1., 1.]);
                            grow.target(1., now, 220., [0.22, 1., 0.36, 1.]);
                            self.card_scales.insert(id.clone(), grow);
                            self.animate_displaced_cards(&prev_rects, Some(&id), false, 200.);
                            self.arm_animation();
                        }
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
                        let now = self.now();
                        let prev_rects: std::collections::HashMap<String, [f32; 2]> =
                            if !cfg!(test) && !self.smoke {
                                self.layout()
                                    .into_iter()
                                    .map(|(id, r)| {
                                        let off = self.card_offset(&id, now);
                                        (id, [r[0] + off[0], r[1] + off[1]])
                                    })
                                    .collect()
                            } else {
                                Default::default()
                            };
                        let restored_id = n.id.clone();
                        if self.board.manual_order {
                            self.board.notes.insert(0, n);
                        } else {
                            self.board.notes.push(n);
                        }
                        self.layout_cache = None;
                        self.card_cache.clear();
                        if !cfg!(test) && !self.smoke {
                            let mut grow = crate::motion::Tween::default();
                            grow.target(0.78, now, 0., [0., 0., 1., 1.]);
                            grow.target(1., now, 220., [0.22, 1., 0.36, 1.]);
                            self.card_scales.insert(restored_id.clone(), grow);
                            self.animate_displaced_cards(
                                &prev_rects,
                                Some(&restored_id),
                                false,
                                200.,
                            );
                            self.arm_animation();
                        }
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
                #[cfg(test)]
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
                let has_data = self
                    .board
                    .notes
                    .iter()
                    .find(|n| n.id == id)
                    .is_some_and(|n| !n.plain().trim().is_empty() || !n.images.is_empty());
                if !cfg!(test) && !self.smoke && has_data {
                    let now = self.now();
                    let mut open_alpha = crate::motion::Tween::default();
                    open_alpha.target(0., now, 0., [0., 0., 1., 1.]);
                    open_alpha.target(1., now, 140., [0.22, 1., 0.36, 1.]);
                    let mut open_scale = crate::motion::Tween::default();
                    open_scale.target(0.94, now, 0., [0., 0., 1., 1.]);
                    open_scale.target(1., now, 140., [0.22, 1., 0.36, 1.]);
                    self.confirm_delete = Some(ConfirmDelete {
                        note_id: id,
                        open_alpha,
                        open_scale,
                    });
                    self.hover = None;
                    self.pressed = None;
                    self.arm_animation();
                    InvalidateRect(self.hwnd, null(), 0);
                    return;
                }
                self.delete_note_now(&id);
            }
            Action::ConfirmDelete(id) => {
                self.confirm_delete = None;
                self.delete_note_now(&id);
            }
            Action::CancelDelete => {
                self.confirm_delete = None;
                self.hover = None;
                self.pressed = None;
            }
        }
        InvalidateRect(self.hwnd, null(), 0);
    }
    unsafe fn delete_note_now(&mut self, id: &str) {
        let popout_images = popout::close_for_delete(self.hwnd, id);
        self.delete_note_now_with_popout_images(id, popout_images);
    }
    unsafe fn delete_note_now_with_popout_images(
        &mut self,
        id: &str,
        popout_images: Vec<String>,
    ) {
        let now = self.now();
        let animate_delete = !cfg!(test) && !self.smoke;
        let mut prev_rects: std::collections::HashMap<String, [f32; 2]> = Default::default();
        let mut deleted_rect: Option<[f32; 4]> = None;
        if animate_delete {
            for (nid, r) in self.layout() {
                let off = self.card_offset(&nid, now);
                let shifted = [r[0] + off[0], r[1] + off[1], r[2] + off[0], r[3] + off[1]];
                if nid == id {
                    deleted_rect = Some(shifted);
                } else {
                    prev_rects.insert(nid, [shifted[0], shifted[1]]);
                }
            }
        }
        if let Some(i) = self.board.notes.iter().position(|n| n.id == id) {
            let mut removed = self.board.notes.remove(i);
            if animate_delete {
                if let Some(rect) = deleted_rect {
                    let cw_px = ((rect[2] - rect[0]) * self.dpi).round().max(1.) as u32;
                    let ch_px = ((rect[3] - rect[1]) * self.dpi).round().max(1.) as u32;
                    let color = Self::color(&removed);
                    let paper = self.board.design == "notebook";
                    let index = self.board.design == "index";
                    let honey = self.board.design == "honey";
                    let tiny = self.chrome().tiny();
                    let type_scale = self.type_scale();
                    let (ink, muted) = self
                        .bg_ink
                        .unwrap_or_else(|| crate::contrast::inks(0.2, None));
                    let card_size = [cw_px as f32 / self.dpi, ch_px as f32 / self.dpi];
                    let text_w = (card_size[0] - type_scale.left - 16.).max(type_scale.body);
                    let images_h =
                        Self::cached_note_images_height(&removed, text_w, &self.image_cache);
                    let rich_text = if !removed.body.trim().is_empty() {
                        Self::cached_rich_text(
                            self.hwnd,
                            &mut self.rich_raster,
                            &mut self.text_cache,
                            &removed,
                            card_size,
                            images_h,
                            self.dpi,
                            &type_scale,
                            ink,
                        )
                    } else {
                        None
                    };
                    let dpi = self.dpi;
                    let typography = &mut self.typography;
                    let image_cache = &self.image_cache;
                    if let Some(sprite) = Canvas::render_sprite(cw_px, ch_px, dpi, |c| {
                        Self::draw_card_contents(
                            c,
                            &removed,
                            [0., 0., card_size[0], card_size[1]],
                            color,
                            ink,
                            muted,
                            paper,
                            index,
                            honey,
                            tiny,
                            None,
                            0.,
                            false,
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
                    }) {
                        let progress = new_deleting_tween(now);
                        self.deleting_notes.push(DeletingNote {
                            sprite,
                            rect,
                            seed: crumple_seed(&removed.id),
                            progress,
                            slide_started: false,
                        });
                    }
                }
            }
            if let Some(p) = &mut removed.popout {
                p.open = false;
            }
            if self
                .selected_image
                .as_ref()
                .is_some_and(|(nid, _)| nid == id)
            {
                self.selected_image = None;
            }
            if self.image_drag.as_ref().is_some_and(|d| d.note_id == id) {
                self.image_drag = None;
            }
                    self.card_cache.remove(id);
            self.text_cache.remove(id);
            self.card_hovers.remove(id);
            self.card_scales.remove(id);
            self.layout_cache = None;

            if animate_delete {
                self.animate_displaced_cards(&prev_rects, None, true, 300.);
                self.arm_animation();
            }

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
                model::delete_note_file(&self.root, id);
                model::delete_unreferenced_note_images(
                    &self.root,
                    &candidate_images,
                    &self.board.notes,
                );
            }
        }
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
    #[cfg(test)]
    unsafe fn paint(&mut self) {
        let _ = self.paint_inner();
    }
    unsafe fn paint_and_pace(cell: &RefCell<State>) {
        let pace = {
            let Ok(mut s) = cell.try_borrow_mut() else {
                return;
            };
            s.paint_inner().map(|started| (s.hwnd, started, s.frame_queued))
        };
        if let Some((hwnd, frame_started, mut frame_queued)) = pace {
            crate::motion::pace_vsync(
                hwnd,
                frame_started,
                &mut frame_queued,
                crate::motion::VSYNC_FRAME,
            );
            if let Ok(mut s) = cell.try_borrow_mut() {
                s.frame_queued = frame_queued;
            }
        }
    }
    unsafe fn paint_inner(&mut self) -> Option<std::time::Instant> {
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
            return None;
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
        let base = self.surface_color_safe();
        let frosted = crate::glass::frosted_glass();
        let source_glass = self.source_glass();
        let (glass_available, glass_revision) = source_glass
            .try_borrow()
            .map(|g| (g.available(), g.revision()))
            .unwrap_or((false, 0));
        let key = format!(
            "{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}",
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
            glass_available,
            self.board.tint,
            self.board.frost_strength,
            glass_revision,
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
            let solid = theme::solid_material(&self.board.design);
            let fill_base = if !solid && frosted && !glass_available {
                rgb(22, 27, 35)
            } else {
                base
            };
            let brush = CreateSolidBrush(fill_base);
            FillRect(frame.dc, &r, brush);
            DeleteObject(brush);
            if solid {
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
                if frosted && glass_available {
                    if let Ok(g) = source_glass.try_borrow() {
                        g.draw_blended(
                            frame.dc,
                            self.hwnd,
                            r.right,
                            r.bottom,
                            (self.board.frost_strength * 2.55).round() as u8,
                        );
                    }
                }
                let tint = if frosted {
                    self.board.tint / 100.
                } else {
                    1.
                };
                let fused = crate::fusion::fused(self.hwnd);
                let pane = [0., 0., w, h];
                let paint_r = if fused { 0. } else { 30. };
                frame.paint_frosted_chrome_for(
                    self.hwnd,
                    frosted && glass_available,
                    |chrome_dc| {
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
                    },
                );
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
            let search_accent = source_glass
                .try_borrow()
                .map(|g| g.raw_wallpaper_accent_for(self.hwnd))
                .unwrap_or(base);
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
        let dragging_id = self
            .note_drag
            .as_ref()
            .filter(|d| d.active)
            .map(|d| d.note_id.clone());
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
            let mut dragged_slot: Option<(usize, [f32; 4])> = None;
            for (pos, (id, rect)) in layout.iter().enumerate() {
                if dragging_id.as_deref() == Some(id.as_str()) {
                    dragged_slot = Some((pos, *rect));
                    let card_r = if paper {
                        14.
                    } else if index {
                        0.
                    } else {
                        18.
                    };
                    if rect[3] >= self.viewport()[0] && rect[1] <= self.viewport()[1] {
                        batch.take();
                        let c = Canvas::new(frame.dc, self.dpi);
                        c.round(*rect, card_r, ink, 36, false, true);
                    }
                    continue;
                }
                let off = self.card_offset(id, now);
                let scale = self.card_scale(id, now);
                let base_rect = [
                    rect[0] + off[0],
                    rect[1] + off[1],
                    rect[2] + off[0],
                    rect[3] + off[1],
                ];
                let card_rect = if scale < 0.999 {
                    let cx = (base_rect[0] + base_rect[2]) * 0.5;
                    let cy = (base_rect[1] + base_rect[3]) * 0.5;
                    let hw = (base_rect[2] - base_rect[0]) * 0.5 * scale;
                    let hh = (base_rect[3] - base_rect[1]) * 0.5 * scale;
                    [cx - hw, cy - hh, cx + hw, cy + hh]
                } else {
                    base_rect
                };
                if card_rect[3] < self.viewport()[0] || card_rect[1] > self.viewport()[1] {
                    continue;
                }
                let Some(note_idx) = self.board.notes.iter().position(|n| n.id == *id) else {
                    continue;
                };
                let hover_t = if scrolling || dragging_id.is_some() {
                    0.
                } else {
                    self.card_hover(id, now)
                };
                let note = &self.board.notes[note_idx];
                let [x, y, right, bottom] = card_rect;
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
                if !has_editor
                    && hover_t <= 0.001
                    && !popout_hover
                    && !pin_hover
                    && !delete_hover
                    && scale >= 0.999
                {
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
                            if scrolling || off[0].abs() > 0.01 || off[1].abs() > 0.01 {
                                backing.restore_glass_card_fast(frame.dc, card_rect, card_r);
                            } else {
                                backing.restore_glass_card(frame.dc, card_rect, card_r);
                            }
                        }
                        let [sw, sh] = sprite.pixel_size();
                        let ay = if scrolling || off[1].abs() > 0.01 {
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
                    if scrolling || off[0].abs() > 0.01 || off[1].abs() > 0.01 {
                        backing.restore_glass_card_fast(frame.dc, card_rect, card_r);
                    } else {
                        backing.restore_glass_card(frame.dc, card_rect, card_r);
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
                    card_rect,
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
            if !self.deleting_notes.is_empty() {
                let vp = self.viewport();
                let b = batch.get_or_insert_with(|| crate::render::Batch::new(frame.dc, self.dpi));
                for d in &self.deleting_notes {
                    let t = d.progress.sample(now).clamp(0., 1.);
                    let crumple = crumple_mesh(d.rect, t, d.seed);
                    if crumple.opacity <= 0.01 {
                        continue;
                    }
                    let sr = crumple.shadow_rect;
                    if crumple.shadow_alpha > 0 && sr[3] > vp[0] && sr[1] < vp[1] {
                        if sr[1] >= vp[0] && sr[3] <= vp[1] {
                            frame.fill_round(
                                sr,
                                crumple.shadow_radius,
                                rgb(0, 0, 0),
                                crumple.shadow_alpha,
                            );
                        } else {
                            fill_round_clipped_y(
                                &mut frame,
                                sr,
                                crumple.shadow_radius,
                                rgb(0, 0, 0),
                                crumple.shadow_alpha,
                                vp,
                            );
                        }
                    }
                    if self.board.opacity < 100. {
                        let scope = crate::render::AlphaTargetScope::new(frame.dc, self.dpi);
                        if let Some(ab) = scope.batch() {
                            ab.blit_crumpled_paper(
                                &d.sprite,
                                &crumple.vertices,
                                CRUMPLE_COLS,
                                CRUMPLE_ROWS,
                                crumple.opacity,
                                crumple.crease_strength,
                            );
                        }
                    } else {
                        b.blit_crumpled_paper(
                            &d.sprite,
                            &crumple.vertices,
                            CRUMPLE_COLS,
                            CRUMPLE_ROWS,
                            crumple.opacity,
                            crumple.crease_strength,
                        );
                    }
                }
            }
            if let (Some(drag), Some((pos, slot_rect))) = (
                self.note_drag.as_ref().filter(|d| d.active),
                dragged_slot,
            ) {
                if let Some(note) = self.board.notes.iter().find(|n| n.id == drag.note_id) {
                    let lift = self.drag_lift.sample(now);
                    let drag_rect = [
                        drag.current[0] - drag.grab_offset[0],
                        drag.current[1] - drag.grab_offset[1],
                        drag.current[0] - drag.grab_offset[0] + (slot_rect[2] - slot_rect[0]),
                        drag.current[1] - drag.grab_offset[1] + (slot_rect[3] - slot_rect[1]),
                    ];
                    let card_r = if paper {
                        14.
                    } else if index {
                        0.
                    } else {
                        18.
                    };
                    let color = Self::color(note);
                    let popped_out = popout::is_open(&drag.note_id);
                    let number = (index && !tiny).then_some(pos + 1);
                    let cw_px = ((drag_rect[2] - drag_rect[0]) * self.dpi).round().max(1.) as u32;
                    let ch_px = ((drag_rect[3] - drag_rect[1]) * self.dpi).round().max(1.) as u32;
                    let card_size = [cw_px as f32 / self.dpi, ch_px as f32 / self.dpi];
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
                            self.dpi,
                            &type_scale,
                            ink,
                        )
                    } else {
                        None
                    };
                    batch.take();
                    if self.board.opacity < 100. {
                        backing.restore_glass_card_fast(frame.dc, drag_rect, card_r);
                    }
                    let c = Canvas::new(frame.dc, self.dpi);
                    c.round(
                        [
                            drag_rect[0] - 1.5 * lift,
                            drag_rect[1] + 4. * lift,
                            drag_rect[2] + 1.5 * lift,
                            drag_rect[3] + 8. * lift,
                        ],
                        card_r + 2.,
                        rgb(0, 0, 0),
                        (46. * lift).round() as u8,
                        false,
                        false,
                    );
                    Self::draw_card_contents(
                        &c,
                        note,
                        drag_rect,
                        color,
                        ink,
                        muted,
                        paper,
                        index,
                        honey,
                        tiny,
                        number,
                        lift,
                        popped_out,
                        false,
                        false,
                        false,
                        &type_scale,
                        &mut self.typography,
                        &self.image_cache,
                        self.dpi,
                        true,
                        rich_text,
                    );
                    if lift > 0.02 {
                        c.round(
                            drag_rect,
                            card_r,
                            ink,
                            (90. * lift).round() as u8,
                            false,
                            true,
                        );
                    }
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
        if let Some((raw, _, _)) = self.confirm_dialog_rects() {
            let confirm = self.confirm_delete.as_ref().unwrap();
            let now = self.now();
            let open_a = confirm.open_alpha.sample(now).clamp(0., 1.);
            if open_a > 0.001 {
                let open_s = confirm.open_scale.sample(now);
                let cx = (raw[0] + raw[2]) * 0.5;
                let cy = (raw[1] + raw[3]) * 0.5;
                let hw = (raw[2] - raw[0]) * 0.5 * open_s;
                let hh = (raw[3] - raw[1]) * 0.5 * open_s;
                let r = [cx - hw, cy - hh, cx + hw, cy + hh];
                let c = Canvas::new(frame.dc, self.dpi);
                c.soft_shadow(r, 18., 84. * open_a, 14., 6.);
                c.soft_shadow(r, 18., 44. * open_a, 24., 8.);
                c.round(
                    r,
                    18.,
                    rgb(30, 32, 36),
                    (255. * open_a).round() as u8,
                    false,
                    false,
                );
                c.round(r, 18., 0xffffff, (22. * open_a).round() as u8, true, false);
                let text = rgb(241, 242, 248);
                let muted = rgb(172, 188, 199);
                c.text(
                    "Delete note?",
                    [r[0] + 16., r[1] + 14., r[2] - 16., r[1] + 34.],
                    12.,
                    true,
                    text,
                    0,
                );
                c.text(
                    "This note has content.",
                    [r[0] + 16., r[1] + 36., r[2] - 16., r[1] + 54.],
                    10.5,
                    false,
                    muted,
                    0,
                );
                let by1 = r[3] - 12.;
                let by0 = by1 - 30.;
                let mid = (r[0] + r[2]) * 0.5;
                let cancel_r = [r[0] + 12., by0, mid - 4., by1];
                let del_r = [mid + 4., by0, r[2] - 12., by1];
                let cancel_hover = self.hover.as_ref() == Some(&Action::CancelDelete);
                let cancel_down =
                    cancel_hover && self.pressed.as_ref() == Some(&Action::CancelDelete);
                let cancel_alpha = if cancel_down {
                    28
                } else if cancel_hover {
                    18
                } else {
                    0
                };
                if cancel_alpha > 0 {
                    c.round(cancel_r, 9., text, cancel_alpha, false, false);
                }
                c.text("Cancel", cancel_r, 11.5, true, text, 1);

                let del_hover = matches!(self.hover.as_ref(), Some(Action::ConfirmDelete(_)));
                let del_down = del_hover
                    && matches!(self.pressed.as_ref(), Some(Action::ConfirmDelete(_)));
                let del_alpha = if del_down {
                    64
                } else if del_hover {
                    42
                } else {
                    22
                };
                c.round(del_r, 9., rgb(239, 68, 68), del_alpha, false, false);
                c.text("Delete", del_r, 11.5, true, rgb(248, 113, 113), 1);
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
        (IsWindowVisible(self.hwnd) != 0 && self.animating(self.now())).then_some(frame_started)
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
unsafe fn fill_round_clipped_y(
    frame: &mut Buffer,
    r: [f32; 4],
    radius: f32,
    color: u32,
    alpha: u8,
    vp: [f32; 2],
) {
    if alpha == 0 || r[3] <= vp[0] || r[1] >= vp[1] {
        return;
    }
    GdiFlush();
    let dpi = frame.dpi;
    let [l, t, right, b] = r.map(|v| v * dpi);
    let rad = radius * dpi;
    let vp_top = (vp[0] * dpi).ceil() as i32;
    let vp_bot = (vp[1] * dpi).floor() as i32;
    let x0 = (l.floor() as i32 - 1).max(0);
    let y0 = (t.floor() as i32 - 1).max(vp_top).max(0);
    let x1 = (right.ceil() as i32 + 1).min(frame.width);
    let y1 = (b.ceil() as i32 + 1).min(vp_bot).min(frame.height);
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let cr = (color & 0xff) as u32;
    let cg = ((color >> 8) & 0xff) as u32;
    let cb = ((color >> 16) & 0xff) as u32;
    let fw = frame.width;
    let pixels = frame.pixels_mut();
    let w = right - l;
    let h = b - t;
    for y in y0..y1 {
        let py = y as f32 + 0.5 - t;
        for x in x0..x1 {
            let px = x as f32 + 0.5 - l;
            let cov = (0.5 - crate::compositor::distance(px, py, w, h, rad, 0.)).clamp(0., 1.);
            let a = (alpha as f32 * cov).round() as u32;
            if a == 0 {
                continue;
            }
            let i = ((y * fw + x) * 4) as usize;
            let inv = 255 - a;
            pixels[i] = ((cb * a + pixels[i] as u32 * inv + 127) / 255).min(255) as u8;
            pixels[i + 1] = ((cg * a + pixels[i + 1] as u32 * inv + 127) / 255).min(255) as u8;
            pixels[i + 2] = ((cr * a + pixels[i + 2] as u32 * inv + 127) / 255).min(255) as u8;
        }
    }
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
            let pace = s.paint_inner().map(|started| (started, s.frame_queued));
            drop(s);
            if let Some((frame_started, mut frame_queued)) = pace {
                crate::motion::pace_vsync(
                    hwnd,
                    frame_started,
                    &mut frame_queued,
                    crate::motion::VSYNC_FRAME,
                );
                if let Some(mut s) = State::live_state(hwnd, ptr) {
                    s.frame_queued = frame_queued;
                }
            }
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
            s.note_drag = None;
            if let Some(Action::Card(ref id)) = hit {
                if s.query.is_empty() {
                    if let Some(card_rect) = s.layout().into_iter().find(|(cid, _)| cid == id).map(|(_, r)| r) {
                        let pinned = s.board.notes.iter().find(|n| n.id == *id).is_some_and(|n| n.pinned);
                        s.note_drag = Some(NoteDrag {
                            note_id: id.clone(),
                            pinned,
                            start: p,
                            current: p,
                            grab_offset: [p[0] - card_rect[0], p[1] - card_rect[1]],
                            card_size: [card_rect[2] - card_rect[0], card_rect[3] - card_rect[1]],
                            active: false,
                            auto_scroll: 0.,
                        });
                    }
                }
            }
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
            let dpi = s.dpi;
            let p = point(l).map(|v| v / dpi);
            let image_drag = s.image_drag.take();
            let note_drag = if image_drag.is_none() {
                s.note_drag.take()
            } else {
                None
            };
            let scrollbar_drag =
                if image_drag.is_none() && !note_drag.as_ref().is_some_and(|d| d.active) {
                    s.scrollbar_drag.take()
                } else {
                    None
                };
            let a = if image_drag.is_none()
                && !note_drag.as_ref().is_some_and(|d| d.active)
                && scrollbar_drag.is_none()
            {
                s.pressed.take()
            } else {
                None
            };
            let hit = s.hit(p);
            drop(s);
            ReleaseCapture();
            let Some(mut s) = State::live_state(hwnd, ptr) else {
                return 0;
            };
            if let Some(drag) = image_drag {
                if drag.active {
                    s.move_image(&drag.note_id, drag.index, p);
                }
                InvalidateRect(hwnd, null(), 0);
                return 0;
            }
            if let Some(drag) = note_drag {
                if drag.active {
                    s.pressed = None;
                    let now = s.now();
                    s.drag_lift.target(0., now, 160., [0.22, 1., 0.36, 1.]);
                    if let Some(target_rect) = s
                        .layout()
                        .into_iter()
                        .find(|(id, _)| *id == drag.note_id)
                        .map(|(_, r)| r)
                    {
                        let cur_x = drag.current[0] - drag.grab_offset[0];
                        let cur_y = drag.current[1] - drag.grab_offset[1];
                        let dx = cur_x - target_rect[0];
                        let dy = cur_y - target_rect[1];
                        if dx.abs() > 0.25 || dy.abs() > 0.25 {
                            let mut tx = crate::motion::Tween::default();
                            tx.target(dx, now, 0., [0., 0., 1., 1.]);
                            tx.target(0., now, 180., [0.22, 1., 0.36, 1.]);
                            let mut ty = crate::motion::Tween::default();
                            ty.target(dy, now, 0., [0., 0., 1., 1.]);
                            ty.target(0., now, 180., [0.22, 1., 0.36, 1.]);
                            s.card_offsets.insert(drag.note_id.clone(), [tx, ty]);
                        }
                    }
                    s.flush();
                    s.arm_animation();
                    InvalidateRect(hwnd, null(), 0);
                    return 0;
                }
            }
            if scrollbar_drag.is_some() {
                s.pressed = None;
                if !s.cursor_in_widget() {
                    s.handle_mouse_leave(false);
                } else {
                    InvalidateRect(hwnd, null(), 0);
                }
                return 0;
            }
            if a.is_some() && a == hit {
                drop(s);
                State::action_cell(hwnd, ptr, a.unwrap());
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
            s.note_drag = None;
            if s.moving || s.resizing {
                let st = &mut *s;
                crate::widget_interaction::exit_size_move(hwnd, &mut st.moving, &mut st.resizing);
                st.background_key.clear();
            }
            if msg == WM_CANCELMODE {
                drop(s);
                ReleaseCapture();
                InvalidateRect(hwnd, null(), 0);
                return DefWindowProcW(hwnd, msg, w, l);
            }
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_LBUTTONDBLCLK => {
            let dpi = s.dpi;
            let p = point(l).map(|v| v / dpi);
            if let Some(id) = s.hit_card_header_strip(p) {
                drop(s);
                State::action_cell(hwnd, ptr, Action::PopOut(id));
            } else if s.hit(p).is_none() {
                drop(s);
                State::action_cell(hwnd, ptr, Action::New);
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
            let start_note_drag = s.note_drag.as_mut().map(|drag| {
                drag.current = p;
                let moved = (p[0] - drag.start[0]).hypot(p[1] - drag.start[1]) > 5.;
                let newly_activated = !drag.active && moved;
                if moved {
                    drag.active = true;
                }
                (drag.active, newly_activated)
            });
            if let Some((true, newly_activated)) = start_note_drag {
                if newly_activated {
                    s.pressed = None;
                    s.palette_note = None;
                    s.finish_editor();
                    let now = s.now();
                    s.drag_lift.target(1., now, 120., [0.22, 1., 0.36, 1.]);
                }
                s.step_note_drag(p);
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
            if let Some(id) = s.confirm_delete.as_ref().map(|d| d.note_id.clone()) {
                if w == VK_ESCAPE as usize {
                    drop(s);
                    State::action_cell(hwnd, ptr, Action::CancelDelete);
                    return 0;
                }
                if w == VK_RETURN as usize {
                    drop(s);
                    State::action_cell(hwnd, ptr, Action::ConfirmDelete(id));
                    return 0;
                }
                return 0;
            }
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
            s.step_deleting_notes();
            if let Some((delta, cur)) = s
                .note_drag
                .as_ref()
                .filter(|d| d.active && d.auto_scroll.abs() > 0.01)
                .map(|d| (d.auto_scroll, d.current))
            {
                let now = s.now();
                let next = (s.scroll.value(now) + delta).clamp(0., s.scroll.max);
                s.scroll.snap(next);
                s.step_note_drag(cur);
            }
            let mut frame_queued = s.frame_queued;
            drop(s);
            crate::motion::reclaim_stale_frame(
                hwnd,
                crate::motion::VSYNC_FRAME,
                &mut frame_queued,
            );
            let Some(mut s) = State::live_state(hwnd, ptr) else {
                return 0;
            };
            s.frame_queued = frame_queued;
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
            s.step_deleting_notes();
            if let Some((delta, cur)) = s
                .note_drag
                .as_ref()
                .filter(|d| d.active && d.auto_scroll.abs() > 0.01)
                .map(|d| (d.auto_scroll, d.current))
            {
                let now = s.now();
                let next = (s.scroll.value(now) + delta).clamp(0., s.scroll.max);
                s.scroll.snap(next);
                s.step_note_drag(cur);
            }
            if !s.animating(s.now()) {
                KillTimer(hwnd, ANIMATE);
                s.scroll_clock = None;
            }
            InvalidateRect(hwnd, null(), 0);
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
            drop(s);
            State::process_popout_commands_cell(hwnd, ptr);
            0
        }
        settings::MESSAGE => {
            drop(s);
            State::settings_changed_cell(hwnd, ptr);
            0
        }
        WALLPAPER_READY => {
            if s.glass.try_borrow_mut().is_ok_and(|mut g| g.finish_async()) {
                s.background_key.clear();
                s.header_base_key.clear();
                s.bg_ink = None;
                s.ink = None;
                s.overlay = None;
                s.card_cache.clear();
                s.text_cache.clear();
                drop(s);
                crate::multi_monitor::notify_glass_ready();
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        m if m == crate::multi_monitor::WIDGET_SYNC_MESSAGE => {
            drop(s);
            State::reload_from_shared_cell(hwnd, ptr);
            0
        }
        REDRAW => {
            InvalidateRect(hwnd, null(), 0);
            0
        }
        KEY => {
            match w {
                0x4e => {
                    drop(s);
                    State::action_cell(hwnd, ptr, Action::New);
                }
                0x46 => {
                    drop(s);
                    State::action_cell(hwnd, ptr, Action::Search);
                }
                0x57 => {
                    drop(s);
                    State::hide_cell(&*ptr);
                }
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
                if let (Ok(mut lg), Ok(g)) = (glass.try_borrow_mut(), s.glass.try_borrow()) {
                    lg.sync_from(&g);
                }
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
            let settings_host = if let Some(mut s) = State::live_state(hwnd, ptr) {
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
                s.settings.take()
            } else {
                None
            };
            if let Some(mut host) = settings_host {
                host.refit();
                if let Some(mut s) = State::live_state(hwnd, ptr) {
                    if s.settings.is_none() {
                        s.settings = Some(host);
                    } else {
                        drop(s);
                        drop(host);
                    }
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
            let to_settings = (!target.is_null() && s.active_settings_hwnd == target)
                || s.settings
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
            drop(s);
            State::hide_cell(&*ptr);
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
            let wall_path = root.join("uniform-wall.png");
            save_test_png(&wall_path, [28, 38, 56, 255]);
            let glass = Rc::new(RefCell::new(Glass::fixture_tiled_file(&wall_path, 13., 1.)));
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

    #[test]
    fn crumple_animation_deforms_non_uniformly_and_differs_from_uniform_scaling() {
        let _ui = crate::native_ui_test_lock();
        unsafe {
            let _graphics = crate::render::Runtime::start().unwrap();
            assert!(
                DELETE_CRUMPLE_MS >= 650.0,
                "Crumple animation duration must be >= 650ms (got {DELETE_CRUMPLE_MS})"
            );
            let tween = new_deleting_tween(100.0);
            assert!(
                tween.moving(100.0 + 640.0),
                "Tween must still be active past 640ms"
            );
            assert!(
                !tween.moving(100.0 + DELETE_CRUMPLE_MS + 5.0),
                "Tween must finish after DELETE_CRUMPLE_MS"
            );

            let rect = [20.0, 40.0, 260.0, 220.0];
            let w = rect[2] - rect[0];
            let h = rect[3] - rect[1];
            let cx = (rect[0] + rect[2]) * 0.5;
            let cy = (rect[1] + rect[3]) * 0.5;
            let seed_a = crumple_seed("note-alpha");
            let seed_b = crumple_seed("note-beta");
            assert_ne!(seed_a, seed_b);

            let f0 = crumple_mesh(rect, 0.0, seed_a);
            assert_eq!(f0.vertices.len(), (CRUMPLE_COLS + 1) * (CRUMPLE_ROWS + 1));
            assert!((f0.opacity - 1.0).abs() < 1e-5);
            assert!(f0.crease_strength.abs() < 1e-5);
            assert!(f0.vertices.iter().all(|v| v.z.abs() < 1e-5));

            let f1 = crumple_mesh(rect, 0.35, seed_a);
            let f1_b = crumple_mesh(rect, 0.35, seed_b);
            assert_ne!(f1.vertices, f1_b.vertices, "Seeds must yield distinct crumples");
            let stride = CRUMPLE_COLS + 1;
            let tl = f1.vertices[0];
            let tr = f1.vertices[CRUMPLE_COLS];
            let top_mid = f1.vertices[CRUMPLE_COLS / 2];
            let left_mid = f1.vertices[(CRUMPLE_ROWS / 2) * stride];
            let center_ix = CRUMPLE_COLS / 2;
            let center_iy = CRUMPLE_ROWS / 2;
            let center = f1.vertices[center_iy * stride + center_ix];
            let center_init_x = rect[0] + (center_ix as f32 / CRUMPLE_COLS as f32) * w;
            let center_init_y = rect[1] + (center_iy as f32 / CRUMPLE_ROWS as f32) * h;
            let top_mid_init_x = rect[0] + ((CRUMPLE_COLS / 2) as f32 / CRUMPLE_COLS as f32) * w;
            let top_mid_init_y = rect[1];
            // Corners deform much more than interior vertices and edge midpoints.
            let tl_disp = (tl.x - rect[0]).hypot(tl.y - rect[1]);
            let top_mid_disp = (top_mid.x - top_mid_init_x).hypot(top_mid.y - top_mid_init_y);
            let center_disp = (center.x - center_init_x).hypot(center.y - center_init_y);
            assert!(
                tl_disp > center_disp * 2.0,
                "Corner displacement ({tl_disp}) must exceed interior ({center_disp})"
            );
            assert!(
                tl_disp > top_mid_disp * 1.25,
                "Corner displacement ({tl_disp}) must exceed edge midpoint ({top_mid_disp})"
            );
            assert!(
                (tl.y - top_mid.y).abs() > 2.0 || (tl.x - left_mid.x).abs() > 2.0,
                "Boundary must break out of rectangle at t=0.35"
            );
            let _ = tr;
            let min_z = f1.vertices.iter().map(|v| v.z).fold(f32::INFINITY, f32::min);
            let max_z = f1.vertices.iter().map(|v| v.z).fold(f32::NEG_INFINITY, f32::max);
            assert!(
                max_z - min_z > 8.0,
                "Must have distinct 3D Z elevation (span={})",
                max_z - min_z
            );

            let f2 = crumple_mesh(rect, 0.65, seed_a);
            let wad_min_x = f2.vertices.iter().map(|v| v.x).fold(f32::INFINITY, f32::min);
            let wad_max_x = f2.vertices.iter().map(|v| v.x).fold(f32::NEG_INFINITY, f32::max);
            let wad_min_y = f2.vertices.iter().map(|v| v.y).fold(f32::INFINITY, f32::min);
            let wad_max_y = f2.vertices.iter().map(|v| v.y).fold(f32::NEG_INFINITY, f32::max);
            assert!(wad_max_x - wad_min_x < w * 0.65);
            assert!(wad_max_y - wad_min_y < h * 0.65);
            assert!(f2.centroid[1] > cy + 1.0, "Gravity settle should lower centroid");
            assert!(f2.crease_strength > f1.crease_strength);

            let f3 = crumple_mesh(rect, 0.86, seed_a);
            assert!(f3.opacity > 0.05 && f3.opacity < 0.95);
            let f4 = crumple_mesh(rect, 1.0, seed_a);
            assert_eq!(f4.opacity, 0.0);

            // Render crumpled mesh vs uniform scale-down and confirm distinct output.
            let sprite = Canvas::render_sprite(w as u32, h as u32, 1.0, |c| {
                c.round([0.0, 0.0, w, h], 18.0, rgb(255, 211, 110), 255, false, false);
                c.round([16.0, 20.0, w - 16.0, 52.0], 8.0, rgb(32, 40, 56), 220, false, false);
            })
            .expect("card sprite");

            let crumpled_buf = Buffer::plain(300, 260, 1.0).unwrap();
            let uniform_buf = Buffer::plain(300, 260, 1.0).unwrap();
            let mid = crumple_mesh(rect, 0.45, seed_a);
            {
                let b1 = crate::render::Batch::new(crumpled_buf.dc, 1.0);
                assert!(b1.blit_crumpled_paper(
                    &sprite,
                    &mid.vertices,
                    CRUMPLE_COLS,
                    CRUMPLE_ROWS,
                    mid.opacity,
                    mid.crease_strength,
                ));
            }
            {
                let b2 = crate::render::Batch::new(uniform_buf.dc, 1.0);
                assert!(b2.blit_scaled(&sprite, rect, [cx, cy], 0.72));
            }
            let (changed, delta) = snapshot_diff(&crumpled_buf.snapshot(), &uniform_buf.snapshot());
            assert!(
                changed > 1500 && delta > 50_000,
                "Crumpled render must differ starkly from uniform scaling (changed={changed}, delta={delta})"
            );
        }
    }

    #[test]
    fn deleting_note_vsync_completion_invalidates_and_clears_final_frame() {
        let _ui = crate::native_ui_test_lock();
        unsafe {
            let _graphics = crate::render::Runtime::start().unwrap();
            let temp = TempRoot::new("lumen-notes-vsync-complete");
            std::fs::create_dir_all(temp.path()).unwrap();
            let wall_path = temp.path().join("wall.png");
            save_test_png(&wall_path, [24, 34, 52, 255]);
            let glass = Rc::new(RefCell::new(Glass::fixture_tiled_file(&wall_path, 13., 1.)));
            let mut host = Host::create(temp.path(), glass, true, true).unwrap();
            host.show();
            let hwnd = host.hwnd();

            let (card_rect, mid_pixels, clean_pixels) = {
                let mut s = host.state.borrow_mut();
                s.board.notes.clear();
                s.board.create().unwrap();
                s.paint();
                let card_rect = s.layout()[0].1;
                let cw = ((card_rect[2] - card_rect[0]) * s.dpi).round().max(1.) as u32;
                let ch = ((card_rect[3] - card_rect[1]) * s.dpi).round().max(1.) as u32;
                let sprite = Canvas::render_sprite(cw, ch, s.dpi, |c| {
                    c.round(
                        [0.0, 0.0, card_rect[2] - card_rect[0], card_rect[3] - card_rect[1]],
                        18.0,
                        rgb(255, 211, 110),
                        255,
                        false,
                        false,
                    );
                })
                .expect("delete sprite");
                s.board.notes.clear();
                s.layout_cache = None;

                // Paint empty board baseline (no deleting notes).
                s.paint();
                let clean_pixels = rect_snapshot(s.frame.as_ref().unwrap(), s.dpi, card_rect);

                // Push DeletingNote mid-animation (t = 0.45) and paint.
                let now = s.now();
                let mid_progress = new_deleting_tween(now - 0.45 * DELETE_CRUMPLE_MS);
                s.deleting_notes.push(DeletingNote {
                    sprite,
                    rect: card_rect,
                    seed: crumple_seed("vsync-test-note"),
                    progress: mid_progress,
                    slide_started: false,
                });
                s.paint();
                let mid_pixels = rect_snapshot(s.frame.as_ref().unwrap(), s.dpi, card_rect);
                let (mid_changed, _) = snapshot_diff(&clean_pixels, &mid_pixels);
                assert!(
                    mid_changed > 500,
                    "Mid-animation paint must draw crumpled paper over empty board"
                );

                // Advance tween past completion (t >= 1.0) so VSYNC_FRAME removes it.
                let done_progress = new_deleting_tween(now - DELETE_CRUMPLE_MS - 40.0);
                s.deleting_notes[0].progress = done_progress;
                s.frame_queued = true;
                (card_rect, mid_pixels, clean_pixels)
            };

            // Clear any prior update region, then deliver VSYNC_FRAME.
            ValidateRect(hwnd, null());
            SendMessageW(hwnd, crate::motion::VSYNC_FRAME, 0, 0);

            {
                let mut s = host.state.borrow_mut();
                assert!(
                    s.deleting_notes.is_empty(),
                    "VSYNC_FRAME must retire completed DeletingNote"
                );
                assert!(!s.animating(s.now()));
                assert_ne!(
                    GetUpdateRect(hwnd, null_mut(), 0),
                    0,
                    "VSYNC_FRAME must invalidate the window when animation finishes so the final frame repaints"
                );
                s.paint();
                let final_pixels = rect_snapshot(s.frame.as_ref().unwrap(), s.dpi, card_rect);
                assert_eq!(
                    final_pixels, clean_pixels,
                    "Final paint after VSYNC_FRAME completion must clear crumpled card and shadow cleanly"
                );
                assert_ne!(final_pixels, mid_pixels);
            }
            drop(host);
        }
    }

    #[test]
    fn startup_lumen_afterglow_renders_dark_before_wallpaper_and_refreshes_on_glass_ready() {
        let _ui = crate::native_ui_test_lock();
        let prev_fg = crate::glass::frosted_glass();
        crate::glass::set_frosted_glass(true);
        unsafe {
            let _graphics = crate::render::Runtime::start().unwrap();
            let temp = TempRoot::new("lumen-notes-startup-theme");
            std::fs::create_dir_all(temp.path()).unwrap();
            let mut board = model::Board::default();
            board.design = "lumen".into();
            board.palette = "gradient:afterglow".into();
            board.tint = 0.0;
            board.frosted = true;
            board.size = [320, 320];
            board.position = Some([80, 80]);
            board.create().unwrap();
            board.save(temp.path()).unwrap();

            let glass = Rc::new(RefCell::new(Glass::new(13., 1.)));
            assert!(!glass.borrow().available());
            let mut host = Host::create(temp.path(), glass.clone(), true, true).unwrap();

            // Pre-wallpaper paint must render dark frosted fallback (light ink), not light lavender.
            {
                let mut s = host.state.borrow_mut();
                s.paint();
                let ink = s.ink.expect("ink computed during paint");
                assert!(
                    crate::contrast::luminance(ink) > 0.55,
                    "Pre-wallpaper dark fallback must pick light ink (ink={ink:#08x})"
                );
                let bg = s.background.as_ref().expect("background buffer cached");
                let px = rect_snapshot(bg, s.dpi, [100.0, 120.0, 180.0, 180.0]);
                let avg_lum: f32 = px
                    .chunks_exact(4)
                    .map(|p| {
                        (0.2126 * p[2] as f32 + 0.7152 * p[1] as f32 + 0.0722 * p[0] as f32)
                            / 255.0
                    })
                    .sum::<f32>()
                    / (px.len() / 4) as f32;
                assert!(
                    avg_lum < 0.25,
                    "Pre-wallpaper chrome must stay dark (avg_lum={avg_lum:.3})"
                );
            }

            // Once Glass becomes available and Host::refresh() runs, caches clear and wallpaper paints.
            // Drain any background PENDING_WALLPAPER from earlier non-smoke tests via WALLPAPER_READY
            // before installing the deterministic bright fixture wallpaper.
            assert_eq!(SendMessageW(host.hwnd(), WALLPAPER_READY, 0, 0), 0);
            let wall_path = temp.path().join("bright-wall.png");
            image::RgbaImage::from_pixel(256, 256, image::Rgba([232, 236, 244, 255]))
                .save(&wall_path)
                .unwrap();
            let loaded_glass = Glass::fixture_file(&wall_path, 4., 1.);
            assert!(glass.borrow_mut().sync_from(&loaded_glass));
            assert!(glass.borrow().available());
            host.refresh();
            {
                let mut s = host.state.borrow_mut();
                assert!(s.background_key.is_empty());
                assert!(s.header_base_key.is_empty());
                assert!(s.bg_ink.is_none());
                assert!(s.ink.is_none());
                assert!(s.card_cache.is_empty());
                assert!(s.text_cache.is_empty());
                s.paint();
                let bg = s.background.as_ref().expect("background buffer refreshed");
                let px = rect_snapshot(bg, s.dpi, [100.0, 120.0, 180.0, 180.0]);
                let avg_lum: f32 = px
                    .chunks_exact(4)
                    .map(|p| {
                        (0.2126 * p[2] as f32 + 0.7152 * p[1] as f32 + 0.0722 * p[0] as f32)
                            / 255.0
                    })
                    .sum::<f32>()
                    / (px.len() / 4) as f32;
                assert!(
                    avg_lum > 0.65,
                    "Post-wallpaper chrome must reflect bright wallpaper (avg_lum={avg_lum:.3})"
                );
                let ink = s.ink.expect("ink recomputed after wallpaper ready");
                assert!(
                    crate::contrast::luminance(ink) < 0.45,
                    "Bright wallpaper after refresh must update ink to dark (ink={ink:#08x})"
                );
            }
            drop(host);
        }
        crate::glass::set_frosted_glass(prev_fg);
    }

    #[test]
    fn multi_monitor_negative_coordinates_and_mixed_dpi_startup_and_bounds() {
        let _ui = crate::native_ui_test_lock();
        unsafe {
            let _graphics = crate::render::Runtime::start().unwrap();
            // Pure target-monitor startup rect resolution at negative coords and 150% DPI.
            let left_hi_dpi = [-1920, -120, 0, 960];
            let (r_neg, dpi_neg, clamped_neg) = crate::geometry::resolve_startup_rect_in_work(
                Some([-1700, 40]),
                [40, 40],
                [320, 400],
                [model::MIN_SIZE, model::MIN_SIZE],
                1.5,
                Some(left_hi_dpi),
            );
            assert_eq!(dpi_neg, 1.5);
            assert!(!clamped_neg);
            assert_eq!(
                [r_neg.left, r_neg.top, r_neg.right, r_neg.bottom],
                [-1700, 40, -1700 + 480, 40 + 600]
            );

            // Clamping near edge stays inside the negative-coordinate monitor work area.
            let (r_edge, _, clamped_edge) = crate::geometry::resolve_startup_rect_in_work(
                Some([-200, 600]),
                [40, 40],
                [320, 400],
                [model::MIN_SIZE, model::MIN_SIZE],
                1.5,
                Some(left_hi_dpi),
            );
            assert!(clamped_edge);
            assert!(r_edge.left >= left_hi_dpi[0] && r_edge.right <= left_hi_dpi[2]);
            assert!(r_edge.top >= left_hi_dpi[1] && r_edge.bottom <= left_hi_dpi[3]);

            // Live Host startup + move save roundtrip preserves size & updates moved position.
            let temp = TempRoot::new("lumen-notes-bounds-roundtrip");
            let root = temp.path();
            std::fs::create_dir_all(root).unwrap();
            let mon = MonitorFromPoint(POINT { x: 80, y: 80 }, MONITOR_DEFAULTTONEAREST);
            let mut mi: MONITORINFO = zeroed();
            mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
            assert_ne!(GetMonitorInfoW(mon, &mut mi), 0);
            let work_rect = mi.rcWork;
            let start_pos = [work_rect.left + 60, work_rect.top + 60];

            let mut board = model::Board::default();
            board.position = Some(start_pos);
            board.size = [320, 360];
            board.save(root).unwrap();

            let glass = Rc::new(RefCell::new(Glass::new(13., 1.)));
            glass.borrow_mut().refresh();
            let host = Host::create(root, glass, true, false).unwrap();
            let hwnd = host.hwnd();
            let expected_pos = [start_pos[0] + 15, start_pos[1] + 20];
            SetWindowPos(
                hwnd,
                null_mut(),
                expected_pos[0],
                expected_pos[1],
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
            {
                let mut s = host.state.borrow_mut();
                s.bounds();
                assert_eq!(s.board.position, Some(expected_pos));
                assert_eq!(s.board.size, [320, 360]);
            }
            drop(host);
            let reloaded = model::Board::load(root).unwrap();
            assert_eq!(reloaded.position, Some(expected_pos));
            assert_eq!(reloaded.size, [320, 360]);
        }
    }

    #[test]
    fn host_methods_and_popout_are_reentrant_safe_during_paint_and_lifecycle() {
        let _ui = crate::native_ui_test_lock();
        use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
        struct Probe {
            state: *const RefCell<State>,
            saw_winpos: std::cell::Cell<bool>,
            free_on_winpos: std::cell::Cell<bool>,
        }
        unsafe extern "system" fn probe_proc(
            hwnd: HWND,
            msg: u32,
            wp: WPARAM,
            lp: LPARAM,
            _: usize,
            data: usize,
        ) -> LRESULT {
            let probe = &*(data as *const Probe);
            if matches!(msg, WM_WINDOWPOSCHANGING | WM_WINDOWPOSCHANGED) {
                probe.saw_winpos.set(true);
                probe
                    .free_on_winpos
                    .set((*probe.state).try_borrow_mut().is_ok());
            }
            DefSubclassProc(hwnd, msg, wp, lp)
        }
        unsafe {
            let _graphics = crate::render::Runtime::start().unwrap();
            crate::motion::clear_pending_vsync();
            let temp = TempRoot::new("lumen-notes-reentrant-safe");
            std::fs::create_dir_all(temp.path()).unwrap();
            let glass = Rc::new(RefCell::new(Glass::new(13., 1.)));
            glass.borrow_mut().refresh();
            let mut host = Host::create(temp.path(), glass.clone(), true, true).unwrap();
            let hwnd = host.hwnd();
            SetWindowPos(
                hwnd,
                null_mut(),
                -20000,
                -20000,
                320,
                360,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            let probe = Box::new(Probe {
                state: &*host.state,
                saw_winpos: false.into(),
                free_on_winpos: false.into(),
            });
            assert_ne!(
                SetWindowSubclass(
                    hwnd,
                    Some(probe_proc),
                    0x4e4f5452,
                    &*probe as *const Probe as usize
                ),
                0
            );

            // Create a note and trigger animating WM_PAINT -> pace_vsync on the board.
            let note_id = {
                let mut s = host.state.borrow_mut();
                s.board.notes.clear();
                let id = s.board.create().unwrap();
                s.board.notes[0].body = "Reentrant safety note".into();
                let now = s.now();
                s.scroll.max = 100.;
                s.scroll.by(40., now);
                s.frame_queued = true;
                id
            };
            InvalidateRect(hwnd, null(), 0);
            SendMessageW(hwnd, WM_PAINT, 0, 0);

            // While State is mutably borrowed, Host methods, Glass borrows, and Win32 callbacks must never panic.
            {
                let state_ptr = &*host.state as *const RefCell<State>;
                let _state_guard = (*state_ptr).borrow_mut();
                let _glass_guard = glass.borrow_mut();
                assert_eq!(host.hwnd(), hwnd);
                let _ = host.is_visible();
                host.refresh();
                host.apply_common(Some(85.), Some(false));
                host.hide();
                host.show_settings();
                SendMessageW(hwnd, WM_PAINT, 0, 0);
                SendMessageW(hwnd, WM_DISPLAYCHANGE, 0, 0);
                let wp = WINDOWPOS {
                    hwnd,
                    hwndInsertAfter: null_mut(),
                    x: -20000,
                    y: -20000,
                    cx: 320,
                    cy: 360,
                    flags: SWP_NOZORDER | SWP_NOACTIVATE,
                };
                SendMessageW(hwnd, WM_WINDOWPOSCHANGED, 0, &wp as *const _ as isize);
            }
            // Glass mutably borrowed while calling Host::refresh() and State::paint() directly.
            {
                let _glass_guard = glass.borrow_mut();
                host.refresh();
                host.state.borrow_mut().paint();
            }

            // Host::apply_common and Host::hide must release State before SetWindowPos/ShowWindow sends WM_WINDOWPOSCHANGING/CHANGED.
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            probe.saw_winpos.set(false);
            probe.free_on_winpos.set(false);
            host.apply_common(Some(90.), Some(true));
            if probe.saw_winpos.get() {
                assert!(probe.free_on_winpos.get());
            }
            probe.saw_winpos.set(false);
            probe.free_on_winpos.set(false);
            host.hide();
            assert!(probe.saw_winpos.get());
            assert!(probe.free_on_winpos.get());

            // Popout open, scrolling paint+pace_vsync, sync_note, reentrant messages while PopoutState borrowed, and close.
            let note = host.state.borrow().board.notes[0].clone();
            let pop_hwnd = popout::open(temp.path(), note.clone(), None, true, true).unwrap();
            SetWindowPos(
                pop_hwnd,
                null_mut(),
                -20000,
                -20000,
                320,
                268,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            assert!(popout::test_trigger_scrolling_paint_and_pace(&note_id));
            assert!(popout::test_with_state_borrowed(&note_id, || {
                let mut updated = note;
                updated.body = "Updated during reentrancy".into();
                popout::sync_note(&updated);
                SendMessageW(pop_hwnd, WM_PAINT, 0, 0);
                SendMessageW(pop_hwnd, WM_DISPLAYCHANGE, 0, 0);
                let wp = WINDOWPOS {
                    hwnd: pop_hwnd,
                    hwndInsertAfter: null_mut(),
                    x: -20000,
                    y: -20000,
                    cx: 320,
                    cy: 268,
                    flags: SWP_NOZORDER | SWP_NOACTIVATE,
                };
                SendMessageW(pop_hwnd, WM_WINDOWPOSCHANGING, 0, &wp as *const _ as isize);
            }));
            popout::close(&note_id);
            assert!(!popout::is_open(&note_id));

            RemoveWindowSubclass(hwnd, Some(probe_proc), 0x4e4f5452);
            drop(host);
            crate::motion::clear_pending_vsync();
        }
    }
}

pub(crate) mod package;
