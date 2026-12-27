//! Calendar shares the dock's UI thread, wallpaper source and native compositor.
mod artwork;
mod layout;
mod model;
mod reference;
mod typography;
mod view;
use crate::{
    compositor::{Buffer, WindowShadow},
    glass::Glass,
    model::wide,
    render::{self, Canvas},
};
use model::{Config, Date, MONTHS, THEMES};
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
    UI::{
        Controls::WM_MOUSELEAVE,
        HiDpi::*,
        Input::KeyboardAndMouse::{
            ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
        },
        WindowsAndMessaging::*,
    },
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Previous,
    Next,
    Today,
    Day(usize),
    WeekDay(usize),
    Weekly(bool),
    Month(i32),
    Settings,
    Hide,
}
const APPLY_MODE: u32 = WM_APP + 82;
const SETTINGS_CHANGED: u32 = WM_APP + 84;
const WALLPAPER_READY: u32 = WM_APP + 85;
struct Button {
    rect: [f32; 4],
    action: Action,
}
struct Drag {
    edge: u32,
    start: POINT,
    bounds: RECT,
}
struct State {
    #[cfg(test)]
    size_events: u32,
    hwnd: HWND,
    root: PathBuf,
    config: Config,
    glass: Rc<RefCell<Glass>>,
    dpi: f32,
    today: Date,
    cursor: Date,
    selected: Date,
    keyboard_day: bool,
    settings_host: Option<crate::settings_ui::Host>,
    inspect: bool,
    smoke: bool,
    frame: Option<Buffer>,
    frame_radius: f32,
    artwork: artwork::Artwork,
    typo: typography::Typography,
    backdrop: Option<Buffer>,
    key: String,
    shadow: Option<WindowShadow>,
    pressed: Option<Action>,
    hover: Option<Action>,
    hover_alpha: f32,
    hover_updated: std::time::Instant,
    hover_clock: Option<crate::motion::FrameClock>,
    frame_queued: bool,
    drag: Option<Drag>,
    ink: Option<u32>,
}
pub struct Host {
    hwnd: HWND,
    state: Box<RefCell<State>>,
}
pub fn should_open(root: &Path) -> bool {
    Config::load(root).map(|c| c.open).unwrap_or(false)
}
impl Host {
    pub unsafe fn create(
        root: &Path,
        glass: Rc<RefCell<Glass>>,
        inspect: bool,
        smoke: bool,
    ) -> Result<Self, String> {
        let config = Config::load(root)?;
        let today = Date::today();
        let class = wide("LumenNativeCalendarWindow");
        let instance = GetModuleHandleW(null());
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: instance,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            lpszClassName: class.as_ptr(),
            ..zeroed()
        };
        if RegisterClassW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let sys_dpi = GetDpiForSystem() as f32 / 96.;
        if smoke {
            if let Ok(mut g) = glass.try_borrow_mut() {
                g.refresh();
            }
        }
        let mut work: RECT = zeroed();
        SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut work as *mut _ as _, 0);
        let default_w = (config.size[0] as f32 * sys_dpi).round() as i32;
        let had_position = config.position.is_some();
        let (bounds, dpi, clamped) = crate::geometry::resolve_startup_rect(
            config.position,
            [work.right - default_w - 32, work.top + 60],
            config.size,
            [model::MIN_WIDTH, model::MIN_HEIGHT],
        );
        let (left, top, cw, ch) = (
            bounds.left,
            bounds.top,
            bounds.right - bounds.left,
            bounds.bottom - bounds.top,
        );
        let mut state = Box::new(RefCell::new(State {
            #[cfg(test)]
            size_events: 0,
            hwnd: null_mut(),
            root: root.into(),
            config,
            glass,
            dpi,
            today,
            cursor: Date { day: 1, ..today },
            selected: today,
            keyboard_day: false,
            settings_host: None,
            inspect,
            smoke,
            frame: None,
            frame_radius: layout::CHROME_RADIUS,
            artwork: artwork::Artwork::default(),
            typo: typography::Typography::default(),
            backdrop: None,
            key: String::new(),
            shadow: None,
            pressed: None,
            hover: None,
            hover_alpha: 0.,
            hover_updated: std::time::Instant::now(),
            hover_clock: None,
            frame_queued: false,
            drag: None,
            ink: None,
        }));
        let hwnd = CreateWindowExW(
            crate::gpu::window_ex_style()
                | if inspect {
                    WS_EX_APPWINDOW
                } else {
                    WS_EX_TOOLWINDOW
                },
            class.as_ptr(),
            wide("Lumen · Calendar").as_ptr(),
            WS_POPUP,
            left,
            top,
            cw,
            ch,
            null_mut(),
            null_mut(),
            instance,
            &mut *state as *mut _ as _,
        );
        if hwnd.is_null() {
            return Err(std::io::Error::last_os_error().to_string());
        }
        // WM_NCCREATE installs our state before default title initialization.
        // Set it explicitly so window discovery/accessibility sees the name.
        SetWindowTextW(hwnd, wide("Lumen · Calendar").as_ptr());
        let (live_dpi, live_clamped) = crate::geometry::clamp_window_to_work(
            hwnd,
            [model::MIN_WIDTH, model::MIN_HEIGHT],
            dpi,
        );
        {
            let mut s = state.borrow_mut();
            s.hwnd = hwnd;
            s.dpi = live_dpi;
            if !had_position
                || ((clamped || live_clamped)
                    && !crate::multi_monitor::is_primary_displaced("calendar"))
            {
                s.bounds();
            }
            if !smoke {
                if let Ok(mut g) = s.glass.try_borrow_mut() {
                    g.refresh_async(hwnd, WALLPAPER_READY);
                }
            }
        }
        Ok(Self { hwnd, state })
    }
    pub unsafe fn show(&mut self) {
        let hwnd = self.hwnd;
        let (floating, inspect) = {
            let Ok(mut s) = self.state.try_borrow_mut() else {
                return;
            };
            if !crate::multi_monitor::is_duplicate(hwnd) {
                s.config.open = true;
                s.save_local();
            }
            s.today = Date::today();
            if s.shadow.is_none() {
                s.shadow = WindowShadow::new(hwnd);
            }
            (s.config.floating, s.inspect)
        };
        SetTimer(hwnd, 1, 60_000, None);
        ShowWindow(
            hwnd,
            if inspect {
                SW_SHOW
            } else {
                SW_SHOWNOACTIVATE
            },
        );
        crate::window::apply_window_mode(hwnd, floating, inspect);
        State::paint_and_pace(&self.state);
        println!(
            "native-calendar-ready pid={} shared_wallpaper=true",
            std::process::id()
        );
    }
    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }
    pub unsafe fn is_visible(&self) -> bool {
        IsWindowVisible(self.hwnd) != 0
    }
    pub unsafe fn hide(&mut self) {
        State::hide_cell(&self.state);
    }
    pub unsafe fn show_settings(&mut self) {
        self.show();
        let (hwnd, glass, rows, surface, light, mut existing) = {
            let Ok(mut s) = self.state.try_borrow_mut() else {
                return;
            };
            let rows = s.settings_rows();
            let accent = s
                .glass
                .try_borrow()
                .map(|g| g.wallpaper_accent_for(s.hwnd))
                .unwrap_or(0x24201e);
            let surface = crate::surface::color(&s.config.palette, accent);
            let light = crate::contrast::luminance(surface) > 0.42;
            (s.hwnd, s.glass.clone(), rows, surface, light, s.settings_host.take())
        };
        if existing.is_none() {
            match crate::settings_ui::Host::create(
                hwnd,
                "Calendar settings",
                "Changes here apply only to Calendar.",
                glass,
                rows.clone(),
                SETTINGS_CHANGED,
            ) {
                Ok(host) => existing = Some(host),
                Err(e) => {
                    eprintln!("calendar-settings: {e}");
                    return;
                }
            }
        }
        if let Some(host) = &mut existing {
            host.set_rows(rows);
            host.set_surface(surface, light);
            host.show();
        }
        if let Ok(mut s) = self.state.try_borrow_mut() {
            if s.settings_host.is_none() {
                s.settings_host = existing;
            }
        }
    }
    pub unsafe fn refresh(&mut self) {
        let hwnd = self.hwnd;
        let (surface, light, mut settings) = {
            let Ok(mut s) = self.state.try_borrow_mut() else {
                return;
            };
            s.key.clear();
            let accent = s
                .glass
                .try_borrow()
                .map(|g| g.wallpaper_accent_for(s.hwnd))
                .unwrap_or(0x24201e);
            let surface = crate::surface::color(&s.config.palette, accent);
            let light = crate::contrast::luminance(surface) > 0.42;
            (surface, light, s.settings_host.take())
        };
        if IsWindowVisible(hwnd) != 0 {
            InvalidateRect(hwnd, null(), 0);
        }
        if let Some(host) = &mut settings {
            host.set_surface(surface, light);
            if let Ok(mut s) = self.state.try_borrow_mut() {
                if s.settings_host.is_none() {
                    s.settings_host = settings;
                }
            }
        }
    }
    /// Apply an explicit General Settings action; absent fields stay unchanged.
    pub unsafe fn apply_common(&mut self, opacity: Option<f32>, floating: Option<bool>) {
        let hwnd = self.hwnd;
        let (rows, mut settings, inspect) = {
            let Ok(mut s) = self.state.try_borrow_mut() else {
                return;
            };
            if let Some(opacity) = opacity.filter(|v| v.is_finite()) {
                s.config.opacity = opacity.clamp(0., 100.);
            }
            if let Some(floating) = floating {
                s.config.floating = floating;
            }
            s.save();
            s.key.clear();
            let rows = s.settings_rows();
            (rows, s.settings_host.take(), s.inspect)
        };
        if let Some(host) = &mut settings {
            host.set_rows(rows);
            if let Ok(mut s) = self.state.try_borrow_mut() {
                if s.settings_host.is_none() {
                    s.settings_host = settings;
                }
            }
        }
        if let Some(floating) = floating {
            crate::window::apply_window_mode(hwnd, floating, inspect);
        }
        if IsWindowVisible(hwnd) != 0 {
            InvalidateRect(hwnd, null(), 0);
        }
    }
}
impl Drop for Host {
    fn drop(&mut self) {
        unsafe {
            let taken = self.state.try_borrow_mut().ok().map(|mut s| {
                (s.settings_host.take(), s.shadow.take())
            });
            drop(taken);
            if IsWindow(self.hwnd) != 0 {
                DestroyWindow(self.hwnd);
            }
        }
    }
}
fn contains(r: [f32; 4], p: [f32; 2]) -> bool {
    p[0] >= r[0] && p[0] < r[2] && p[1] >= r[1] && p[1] < r[3]
}
fn point(l: LPARAM) -> POINT {
    POINT {
        x: l as i16 as i32,
        y: (l >> 16) as i16 as i32,
    }
}
fn color(r: u32, g: u32, b: u32) -> u32 {
    r | (g << 8) | (b << 16)
}
impl State {
    unsafe fn size(&self) -> [f32; 2] {
        let mut r: RECT = zeroed();
        GetClientRect(self.hwnd, &mut r);
        [r.right as f32 / self.dpi, r.bottom as f32 / self.dpi]
    }
    fn settings_rows(&self) -> Vec<crate::settings_ui::Row> {
        use crate::settings_ui::{Choice, Row};
        let c = &self.config;
        let rows = vec![
            Row::section("Background"),
            Row::slider(2, "Glass tint", c.tint, 0., 100., "%"),
            Row::slider(3, "Frost strength", c.frost_strength, 0., 100., "%"),
            Row::slider(5, "Background opacity", c.opacity, 0., 100., "%"),
            Row::note("Background opacity lets desktop windows show through; dates stay clear."),
            Row::choices(
                6,
                "Surface palette",
                &c.palette,
                crate::settings_ui::palette_choices(),
            ),
            Row::section("Calendar"),
            Row::choices(
                7,
                "Theme",
                &c.theme,
                THEMES
                    .iter()
                    .map(|t| Choice::new(*t, format!("{}{}", t[..1].to_uppercase(), &t[1..]), None))
                    .collect(),
            ),
            Row::choices(
                8,
                "Week starts",
                if c.week_starts_on == 1 {
                    "monday"
                } else {
                    "sunday"
                },
                vec![
                    Choice::new("monday", "Monday", None),
                    Choice::new("sunday", "Sunday", None),
                ],
            ),
            Row::section("Window"),
        ];
        rows
    }
    unsafe fn live_state(
        hwnd: HWND,
        ptr: *const RefCell<State>,
    ) -> Option<std::cell::RefMut<'static, State>> {
        if IsWindow(hwnd) == 0 || GetWindowLongPtrW(hwnd, GWLP_USERDATA) != ptr as isize {
            return None;
        }
        (*ptr).try_borrow_mut().ok()
    }
    unsafe fn prepare_settings_cell(hwnd: HWND, ptr: *const RefCell<State>, show: bool) {
        let Some((glass, rows, surface, light, existing)) =
            Self::live_state(hwnd, ptr).map(|mut s| {
                let rows = s.settings_rows();
                let surface = crate::surface::color(
                    &s.config.palette,
                    s_glass_accent(&s.glass, s.hwnd),
                );
                let light = crate::contrast::luminance(surface) > 0.42;
                (
                    s.glass.clone(),
                    rows,
                    surface,
                    light,
                    s.settings_host.take(),
                )
            })
        else {
            return;
        };
        let mut host = match existing {
            Some(host) => host,
            None => match crate::settings_ui::Host::create(
                hwnd,
                "Calendar settings",
                "Changes here apply only to Calendar.",
                glass,
                rows.clone(),
                SETTINGS_CHANGED,
            ) {
                Ok(host) => host,
                Err(e) => {
                    eprintln!("calendar-settings: {e}");
                    return;
                }
            },
        };
        host.set_rows(rows);
        host.set_surface(surface, light);
        if show {
            host.show();
        }
        if let Some(mut s) = Self::live_state(hwnd, ptr) {
            if s.settings_host.is_none() {
                s.settings_host = Some(host);
            } else {
                drop(s);
                drop(host);
            }
        }
    }
    #[cfg(test)]
    unsafe fn prepare_settings(&mut self, show: bool) {
        let rows = self.settings_rows();
        if self.settings_host.is_none() {
            match crate::settings_ui::Host::create(
                self.hwnd,
                "Calendar settings",
                "Changes here apply only to Calendar.",
                self.glass.clone(),
                rows.clone(),
                SETTINGS_CHANGED,
            ) {
                Ok(host) => self.settings_host = Some(host),
                Err(e) => {
                    eprintln!("calendar-settings: {e}");
                    return;
                }
            }
        }
        let surface = crate::surface::color(
            &self.config.palette,
            s_glass_accent(&self.glass, self.hwnd),
        );
        if let Some(host) = &mut self.settings_host {
            host.set_rows(rows);
            host.set_surface(surface, crate::contrast::luminance(surface) > 0.42);
            if show {
                host.show();
            }
        }
    }
    unsafe fn settings_changed_cell(hwnd: HWND, ptr: *const RefCell<State>) {
        let Some(mut host) = Self::live_state(hwnd, ptr).and_then(|mut s| s.settings_host.take())
        else {
            return;
        };
        let changes = host.take_changes();
        let sync_data = {
            let Some(mut s) = Self::live_state(hwnd, ptr) else {
                drop(host);
                return;
            };
            s.apply_settings_data(changes)
        };
        if let Some((rows, surface, light)) = sync_data {
            if let Some(rows) = rows {
                host.set_rows(rows);
            }
            host.set_surface(surface, light);
        }
        if let Some(mut s) = Self::live_state(hwnd, ptr) {
            if s.settings_host.is_none() {
                s.settings_host = Some(host);
            } else {
                drop(s);
                drop(host);
            }
        }
        InvalidateRect(hwnd, null(), 0);
    }
    unsafe fn apply_settings_data(
        &mut self,
        changes: Vec<crate::settings_ui::Change>,
    ) -> Option<(Option<Vec<crate::settings_ui::Row>>, u32, bool)> {
        use crate::settings_ui::Value;
        let mut structural = false;
        for change in changes {
            match (change.id, change.value) {
                (1, Value::Bool(v)) => {
                    self.config.frosted = v;
                    structural = true;
                }
                (2, Value::Number(v)) => self.config.tint = v.clamp(0., 100.),
                (3, Value::Number(v)) => self.config.frost_strength = v.clamp(0., 100.),
                (4, Value::Number(v)) => {
                    self.config.blur = v.clamp(0., 80.);
                }
                (5, Value::Number(v)) => self.config.opacity = v.clamp(0., 100.),
                (6, Value::Choice(v)) if crate::surface::valid(&v) => {
                    self.config.palette = crate::surface::normalize(&v).unwrap_or(v);
                    structural = true;
                }
                (7, Value::Choice(v)) if THEMES.contains(&v.as_str()) => {
                    self.config.theme = v;
                    structural = true;
                }
                (8, Value::Choice(v)) => {
                    self.config.week_starts_on = if v == "sunday" { 0 } else { 1 };
                    structural = true;
                }
                (9, Value::Bool(v)) => {
                    self.config.floating = v;
                    PostMessageW(self.hwnd, APPLY_MODE, 0, 0);
                    structural = true;
                }
                _ => {}
            }
        }
        SetTimer(self.hwnd, 99, 180, None);
        let rows = structural.then(|| self.settings_rows());
        let surface = crate::surface::color(
            &self.config.palette,
            s_glass_accent(&self.glass, self.hwnd),
        );
        Some((rows, surface, crate::contrast::luminance(surface) > 0.42))
    }
    #[cfg(test)]
    unsafe fn apply_settings_changes(&mut self, changes: Vec<crate::settings_ui::Change>) {
        if let Some((rows, surface, light)) = self.apply_settings_data(changes) {
            if let Some(host) = &mut self.settings_host {
                if let Some(rows) = rows {
                    host.set_rows(rows);
                }
                host.set_surface(surface, light);
            }
        }
        InvalidateRect(self.hwnd, null(), 0);
    }
    fn save_local(&self) {
        if !self.smoke {
            if let Err(e) = self.config.save(&self.root) {
                eprintln!("native-calendar save: {e}");
            }
        }
    }
    fn save(&self) {
        if self.smoke {
            return;
        }
        let res = if crate::multi_monitor::is_duplicate(self.hwnd) {
            let mut shared = self.config.clone();
            if let Ok(disk) = Config::load(&self.root) {
                shared.position = disk.position;
                shared.size = disk.size;
                shared.open = disk.open;
            }
            shared.save(&self.root)
        } else {
            self.config.save(&self.root)
        };
        match res {
            Ok(()) => unsafe { crate::multi_monitor::notify_peers("calendar", self.hwnd) },
            Err(e) => eprintln!("native-calendar save: {e}"),
        }
    }
    unsafe fn reload_from_shared_cell(hwnd: HWND, ptr: *const RefCell<State>) {
        let settings_info = {
            let Some(mut s) = Self::live_state(hwnd, ptr) else {
                return;
            };
            let Ok(mut loaded) = Config::load(&s.root) else {
                return;
            };
            loaded.position = s.config.position;
            loaded.size = s.config.size;
            loaded.open = s.config.open;
            let floating_changed = loaded.floating != s.config.floating;
            s.config = loaded;
            s.key.clear();
            s.backdrop = None;
            s.artwork.clear();
            s.typo.clear();
            if floating_changed {
                PostMessageW(hwnd, APPLY_MODE, 0, 0);
            }
            s.settings_host.take().map(|host| {
                let rows = s.settings_rows();
                let surface = crate::surface::color(
                    &s.config.palette,
                    s_glass_accent(&s.glass, hwnd),
                );
                let light = crate::contrast::luminance(surface) > 0.42;
                (host, rows, surface, light)
            })
        };
        if let Some((mut host, rows, surface, light)) = settings_info {
            host.set_rows(rows);
            host.set_surface(surface, light);
            if let Some(mut s) = Self::live_state(hwnd, ptr) {
                if s.settings_host.is_none() {
                    s.settings_host = Some(host);
                } else {
                    drop(s);
                    drop(host);
                }
            }
        }
        InvalidateRect(hwnd, null(), 0);
    }
    unsafe fn bounds(&mut self) {
        self.dpi = crate::geometry::window_dpi(self.hwnd).max(1.);
        if crate::multi_monitor::record_duplicate_bounds(self.hwnd, self.dpi) {
            return;
        }
        if !crate::multi_monitor::is_primary_displaced("calendar") {
            let mut r: RECT = zeroed();
            GetWindowRect(self.hwnd, &mut r);
            self.config.position = Some([r.left, r.top]);
            self.config.size = [
                ((r.right - r.left) as f32 / self.dpi).round() as i32,
                ((r.bottom - r.top) as f32 / self.dpi).round() as i32,
            ];
            self.save_local();
        }
        crate::multi_monitor::record_primary_bounds(self.hwnd, "calendar", self.dpi);
    }
    unsafe fn buttons(&self) -> Vec<Button> {
        let [w, h] = self.size();
        let layout = layout::Layout::new(&self.config.theme, w, h);
        let header = crate::settings_ui::widget_header_hits(w);
        let mut b = vec![
            Button {
                rect: header[0].1,
                action: Action::Settings,
            },
            Button {
                rect: header[1].1,
                action: Action::Hide,
            },
            Button {
                rect: layout.previous,
                action: Action::Previous,
            },
            Button {
                rect: layout.next,
                action: Action::Next,
            },
            Button {
                rect: layout.today,
                action: Action::Today,
            },
        ];
        for i in 0..42 {
            b.push(Button {
                rect: layout.day(i),
                action: Action::Day(i),
            });
        }
        if layout::is_reference(&self.config.theme) && !layout::tiny(w, h) {
            let r = layout::ReferenceLayout::new(&self.config.theme, w, h);
            if self.config.theme == "mist" {
                b.push(Button {
                    rect: r.weekly,
                    action: Action::Weekly(true),
                });
                b.push(Button {
                    rect: r.monthly,
                    action: Action::Weekly(false),
                });
                if self.config.mist_weekly {
                    b.retain(|b| !matches!(b.action, Action::Day(_)));
                    for i in 0..7 {
                        b.push(Button {
                            rect: r.week_day(i),
                            action: Action::WeekDay(i),
                        });
                    }
                }
            }
            if self.config.theme == "agenda" {
                for i in 0..12 {
                    b.push(Button {
                        rect: r.months[i],
                        action: Action::Month(i as i32 + 1),
                    });
                }
            }
        }
        b
    }
    unsafe fn hit(&self, p: POINT) -> Option<Action> {
        self.buttons()
            .iter()
            .find(|b| contains(b.rect, [p.x as f32 / self.dpi, p.y as f32 / self.dpi]))
            .map(|b| b.action)
    }
    unsafe fn activate_cell(hwnd: HWND, ptr: *const RefCell<State>, a: Action) {
        match a {
            Action::Settings => Self::prepare_settings_cell(hwnd, ptr, true),
            Action::Hide => Self::hide_cell(&*ptr),
            other => {
                if let Some(mut s) = Self::live_state(hwnd, ptr) {
                    s.activate(other);
                }
            }
        }
    }
    unsafe fn activate(&mut self, a: Action) {
        match a {
            Action::Previous | Action::Next => {
                let delta = if a == Action::Previous { -1 } else { 1 };
                let [w, h] = self.size();
                let tiny = layout::tiny(w, h);
                if self.config.theme == "mist" && self.config.mist_weekly && !tiny {
                    self.selected = self.selected.add_days(delta * 7);
                    self.cursor = Date {
                        day: 1,
                        ..self.selected
                    };
                } else {
                    self.cursor =
                        self.cursor
                            .month_offset(if self.config.theme == "agenda" && !tiny {
                                delta * 12
                            } else {
                                delta
                            });
                    if layout::is_reference(&self.config.theme) {
                        self.selected = Date {
                            day: self.selected.day.min(self.cursor.days_in_month()),
                            ..self.cursor
                        };
                    }
                }
            }
            Action::Today => {
                self.today = Date::today();
                self.selected = self.today;
                self.cursor = Date {
                    day: 1,
                    ..self.today
                };
            }
            Action::Day(i) => {
                self.selected = self.cursor.matrix(self.config.week_starts_on == 1)[i];
                if layout::is_reference(&self.config.theme) {
                    self.cursor = Date {
                        day: 1,
                        ..self.selected
                    };
                }
            }
            Action::WeekDay(i) => {
                self.selected = self.selected.week(self.config.week_starts_on == 1)[i];
                self.cursor = Date {
                    day: 1,
                    ..self.selected
                };
            }
            Action::Weekly(weekly) => self.config.mist_weekly = weekly,
            Action::Month(month) => {
                self.cursor.month = month;
                self.selected = Date {
                    day: self.selected.day.min(self.cursor.days_in_month()),
                    ..self.cursor
                };
            }
            Action::Settings => {
                #[cfg(test)]
                self.prepare_settings(true);
            }
            Action::Hide => {
                let was_visible = IsWindowVisible(self.hwnd) != 0;
                if let Some(settings) = &mut self.settings_host {
                    settings.hide();
                }
                let is_dup = crate::multi_monitor::is_duplicate(self.hwnd);
                if !is_dup {
                    self.config.open = false;
                }
                KillTimer(self.hwnd, 1);
                KillTimer(self.hwnd, 2);
                self.hover_clock = None;
                self.frame_queued = false;
                self.pressed = None;
                self.hover = None;
                self.drag = None;
                crate::glass::set_resizing(self.hwnd, false);
                if !is_dup {
                    self.save_local();
                }
                ShowWindow(self.hwnd, SW_HIDE);
                self.frame = None;
                self.artwork.clear();
                self.typo.clear();
                self.backdrop = None;
                self.shadow = None;
                self.key.clear();
                if was_visible && !self.smoke {
                    crate::multi_monitor::request_hide_widget("calendar");
                }
                return;
            }
        }
        self.save();
        InvalidateRect(self.hwnd, null(), 0);
    }
    unsafe fn hide_cell(cell: &RefCell<State>) {
        let (hwnd, was_visible, smoke, mut settings, hover_clock, shadow) = {
            let Ok(mut s) = cell.try_borrow_mut() else {
                return;
            };
            let hwnd = s.hwnd;
            let was_visible = IsWindowVisible(hwnd) != 0;
            let settings = s.settings_host.take();
            let is_dup = crate::multi_monitor::is_duplicate(hwnd);
            if !is_dup {
                s.config.open = false;
            }
            let hover_clock = s.hover_clock.take();
            s.frame_queued = false;
            s.pressed = None;
            s.hover = None;
            s.drag = None;
            if !is_dup {
                s.save_local();
            }
            s.frame = None;
            s.artwork.clear();
            s.typo.clear();
            s.backdrop = None;
            let shadow = s.shadow.take();
            s.key.clear();
            (hwnd, was_visible, s.smoke, settings, hover_clock, shadow)
        };
        if let Some(host) = &mut settings {
            host.hide();
        }
        if let Ok(mut s) = cell.try_borrow_mut() {
            if s.settings_host.is_none() {
                s.settings_host = settings;
            }
        }
        KillTimer(hwnd, 1);
        KillTimer(hwnd, 2);
        crate::glass::set_resizing(hwnd, false);
        ShowWindow(hwnd, SW_HIDE);
        drop(hover_clock);
        drop(shadow);
        if was_visible && !smoke {
            crate::multi_monitor::request_hide_widget("calendar");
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
        let mut ps = zeroed();
        BeginPaint(self.hwnd, &mut ps);
        let mut r: RECT = zeroed();
        GetClientRect(self.hwnd, &mut r);
        let [w, h] = self.size();
        let radius = layout::Layout::new(&self.config.theme, w, h).outer_radius;
        if radius != self.frame_radius {
            self.frame = None;
            self.backdrop = None;
            self.frame_radius = radius;
        }
        crate::fusion::prepare(self.hwnd, radius);
        let Some(mut frame) = self
            .frame
            .take()
            .filter(|f| f.matches_geometry(r.right, r.bottom, self.dpi, radius))
            .or_else(|| Buffer::new(r.right, r.bottom, self.dpi, radius))
        else {
            EndPaint(self.hwnd, &ps);
            return None;
        };
        let position = crate::fusion::window_rect(self.hwnd);
        let theme = self.config.theme.as_str();
        let (wallpaper_accent, glass_revision) = self
            .glass
            .try_borrow()
            .map(|g| (g.wallpaper_accent_for(self.hwnd), g.revision()))
            .unwrap_or((0x24201e, 0));
        let accent = if self.config.palette == crate::accent::THEME {
            wallpaper_accent
        } else {
            crate::accent::vivid(crate::surface::color(&self.config.palette, wallpaper_accent))
        };
        let light = matches!(theme, "almanac" | "agenda" | "soft");
        let material = match theme {
            "almanac" => Some(artwork::Material::Almanac),
            "blocks" => Some(artwork::Material::Blocks),
            "pop" => Some(artwork::Material::Pop),
            "prism" => Some(artwork::Material::Prism),
            "grove" => Some(artwork::Material::Grove),
            "mist" => Some(artwork::Material::Mist),
            "agenda" => Some(artwork::Material::Agenda),
            "soft" => Some(artwork::Material::Soft),
            _ => None,
        };
        let base = material
            .map(|m| {
                let c = artwork::sample(m, 0.5, 0.5, w, h);
                color(c[0] as u32, c[1] as u32, c[2] as u32)
            })
            .unwrap_or(color(18, 22, 30));
        let frosted = crate::glass::frosted_glass();
        let key = format!(
            "{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}",
            if frosted { position.left } else { 0 },
            if frosted { position.top } else { 0 },
            r.right,
            r.bottom,
            self.dpi,
            theme,
            frosted,
            self.config.tint,
            glass_revision,
            crate::fusion::revision(self.hwnd),
            self.config.frost_strength,
            self.config.palette,
            crate::motion::low_power() && crate::fusion::is_moving(self.hwnd)
        );
        let backdrop_reusable = self
            .backdrop
            .as_ref()
            .is_some_and(|b| b.width == r.right && b.height == r.bottom && b.dpi == self.dpi);
        if !backdrop_reusable || self.key != key {
            let brush = CreateSolidBrush(base);
            FillRect(frame.dc, &r, brush);
            DeleteObject(brush);
            if frosted {
                if let Ok(g) = self.glass.try_borrow() {
                    g.draw_blended(
                        frame.dc,
                        self.hwnd,
                        r.right,
                        r.bottom,
                        (self.config.frost_strength * 2.55).round() as u8,
                    );
                }
            }
            // Fill the complete backing. The compositor owns the single rounded
            // contour; independently rounding this material multiplies edge alpha.
            let fused = crate::fusion::fused(self.hwnd);
            let pane = layout::background_rect(w, h);
            let chrome = if fused {
                [0., 0., w, h]
            } else {
                [4., 4., w - 4., h - 4.]
            };
            let chrome_r = if fused { 0. } else { radius };
            let blend = if frosted {
                self.config.tint / 100.
            } else {
                1.
            };
            let hwnd = self.hwnd;
            let is_lumen = theme == "lumen";
            frame.paint_frosted_chrome_for(hwnd, frosted, |chrome_dc| {
                if let Some(material) = material {
                    self.artwork
                        .draw(chrome_dc, self.dpi, pane, 0., material, blend);
                }
                {
                    let c = Canvas::new(chrome_dc, self.dpi);
                    if !crate::surface::managed(&self.config.palette)
                        && (is_lumen && material.is_none()
                            || self.config.palette != "wallpaper-auto")
                    {
                        c.round(pane, 0., accent, (blend * 255.).round() as u8, false, false);
                    }
                    crate::surface::paint(&c, pane, &self.config.palette, blend);
                }
                self.paint_agenda_sidebar(chrome_dc, w, h);
                {
                    let c = Canvas::new(chrome_dc, self.dpi);
                    c.coating(chrome, chrome_r);
                    c.draw_pane_overlay(
                        [r.right as u32, r.bottom as u32],
                        self.dpi,
                        self.config.tint / 100.,
                        light,
                        [0., 0., w, h],
                    );
                    c.widget_corner_reflection_for(hwnd, chrome, chrome_r, light);
                }
            });
            self.ink = Some(
                crate::contrast::inks(
                    crate::contrast::sample(frame.dc, self.dpi, [20., 48., w - 20., h - 20.]),
                    self.ink,
                )
                .0,
            );
            if let Some(back) = self
                .backdrop
                .take()
                .filter(|b| b.width == r.right && b.height == r.bottom && b.dpi == self.dpi)
                .or_else(|| Buffer::plain(r.right, r.bottom, self.dpi))
            {
                back.copy_from(frame.dc);
                self.backdrop = Some(back);
            }
            self.key = key;
        } else if let Some(back) = &self.backdrop {
            frame.copy_from(back.dc);
        }
        frame.background_alpha_for(self.hwnd, (self.config.opacity * 2.55).round() as u8);
        let _batch = render::AlphaBatch::new(frame.dc, self.dpi);
        let ink = self.ink.unwrap_or(color(248, 250, 253));
        self.paint_calendar(frame.dc, w, h, ink, accent);
        drop(_batch);
        if let Some(bg) = &self.backdrop {
            let tiny = layout::tiny(w, h);
            let layout = layout::Layout::new(&self.config.theme, w, h);
            let reference = !tiny && layout::is_reference(&self.config.theme);
            let month_days = self.cursor.matrix(self.config.week_starts_on == 1);
            let week_days = self.selected.week(self.config.week_starts_on == 1);
            let centered_box = |rect: [f32; 4], max_size: f32, soft: bool| -> ([f32; 4], f32) {
                let cx = (rect[0] + rect[2]) * 0.5;
                let cy = (rect[1] + rect[3]) * 0.5;
                let size = (rect[2] - rect[0] - 4.)
                    .min(rect[3] - rect[1] - 3.)
                    .min(max_size);
                (
                    [cx - size / 2., cy - size / 2., cx + size / 2., cy + size / 2.],
                    if soft { 5. } else { size / 2. },
                )
            };
            for button in self.buttons() {
                let selected = matches!(button.action, Action::Today)
                    || matches!(button.action, Action::Day(i) if month_days[i] == self.selected)
                    || matches!(button.action, Action::WeekDay(i) if week_days[i] == self.selected)
                    || self.hover == Some(button.action)
                    || self.pressed == Some(button.action);
                if selected && !matches!(button.action, Action::Settings | Action::Hide) {
                    let (rect, radius) = match button.action {
                        Action::Day(i) => {
                            if reference {
                                centered_box(button.rect, 28., self.config.theme == "soft")
                            } else {
                                let (r, rad, _) =
                                    view::day_cell_shape(&self.config.theme, &layout, i, tiny);
                                (r, rad)
                            }
                        }
                        Action::WeekDay(_) => centered_box(button.rect, 40., false),
                        Action::Today => (
                            button.rect,
                            if tiny {
                                10.
                            } else if reference {
                                8.
                            } else {
                                12.
                            },
                        ),
                        Action::Previous | Action::Next => (
                            button.rect,
                            if tiny {
                                7.
                            } else if reference {
                                8.
                            } else {
                                9.
                            },
                        ),
                        Action::Weekly(_) => (button.rect, 7.),
                        _ => (button.rect, 8.),
                    };
                    frame.retain_control_backing(
                        bg,
                        rect,
                        radius,
                        if self.hover == Some(button.action)
                            && !matches!(button.action, Action::Today)
                        {
                            self.hover_alpha
                        } else {
                            1.
                        },
                    );
                }
            }
            crate::settings_ui::retain_header_backing(&mut frame, bg, self.hwnd, w);
        }
        frame.present_with_alpha(self.hwnd, true);
        self.frame = Some(frame);
        if let Some(shadow) = &mut self.shadow {
            if self.drag.as_ref().is_some_and(|d| d.edge != HTCAPTION) {
                shadow.hide();
            } else {
                shadow.sync_with_radius(
                    self.hwnd,
                    self.dpi,
                    (self.config.opacity * 2.55).round() as u8,
                    radius,
                );
            }
        }
        EndPaint(self.hwnd, &ps);
        (IsWindowVisible(self.hwnd) != 0 && self.hover_clock.is_some()).then_some(frame_started)
    }
}
unsafe fn s_glass_accent(glass: &RefCell<Glass>, hwnd: HWND) -> u32 {
    glass
        .try_borrow()
        .map(|g| g.wallpaper_accent_for(hwnd))
        .unwrap_or(0x24201e)
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_NCCREATE {
        let create = &*(lp as *const CREATESTRUCTW);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize);
        return 1;
    }
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<State>;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wp, lp);
    }
    if msg == WM_NCDESTROY {
        KillTimer(hwnd, 1);
        KillTimer(hwnd, 2);
        crate::gpu::remove_surface(hwnd);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        return DefWindowProcW(hwnd, msg, wp, lp);
    }
    let Ok(mut s) = (*ptr).try_borrow_mut() else {
        return DefWindowProcW(hwnd, msg, wp, lp);
    };
    match msg {
        SETTINGS_CHANGED => {
            drop(s);
            State::settings_changed_cell(hwnd, ptr);
            0
        }
        m if m == crate::multi_monitor::WIDGET_SYNC_MESSAGE => {
            drop(s);
            State::reload_from_shared_cell(hwnd, ptr);
            0
        }
        WM_GETMINMAXINFO => {
            let p = &mut *(lp as *mut MINMAXINFO);
            p.ptMinTrackSize = POINT {
                x: (model::MIN_WIDTH as f32 * s.dpi).ceil() as i32,
                y: (model::MIN_HEIGHT as f32 * s.dpi).ceil() as i32,
            };
            0
        }
        APPLY_MODE => {
            let floating = s.config.floating;
            let inspect = s.inspect;
            drop(s);
            crate::window::apply_window_mode(hwnd, floating, inspect);
            InvalidateRect(hwnd, null(), 0);
            0
        }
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
        WM_ERASEBKGND => 1,
        WM_CLOSE => {
            drop(s);
            State::hide_cell(&*ptr);
            0
        }
        WM_NCHITTEST => {
            let mut p = point(lp);
            ScreenToClient(hwnd, &mut p);
            let [w, h] = s.size();
            crate::geometry::widget_edge(p.x as f32 / s.dpi, p.y as f32 / s.dpi, w, h) as isize
        }
        WM_NCLBUTTONDOWN if wp as u32 != HTCLIENT => {
            let mut r = zeroed();
            GetWindowRect(hwnd, &mut r);
            let mut p = zeroed();
            GetCursorPos(&mut p);
            let edge = wp as u32;
            if edge != HTCAPTION {
                crate::glass::set_resizing(hwnd, true);
                if let Some(shadow) = &s.shadow {
                    shadow.hide();
                }
            }
            s.drag = Some(Drag {
                edge,
                start: p,
                bounds: r,
            });
            SetCapture(hwnd);
            0
        }
        WM_LBUTTONDOWN => {
            s.keyboard_day = false;
            let p = point(lp);
            s.pressed = s.hit(p);
            if s.pressed.is_none() {
                let mut r = zeroed();
                GetWindowRect(hwnd, &mut r);
                let mut p = zeroed();
                GetCursorPos(&mut p);
                s.drag = Some(Drag {
                    edge: HTCAPTION,
                    start: p,
                    bounds: r,
                });
            }
            SetCapture(hwnd);
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_MOUSEMOVE => {
            let p = point(lp);
            if let Some(d) = &s.drag {
                let mut pos = zeroed();
                GetCursorPos(&mut pos);
                let dx = pos.x - d.start.x;
                let dy = pos.y - d.start.y;
                let mut r = if d.edge == HTCAPTION {
                    RECT {
                        left: d.bounds.left + dx,
                        top: d.bounds.top + dy,
                        right: d.bounds.right + dx,
                        bottom: d.bounds.bottom + dy,
                    }
                } else {
                    crate::geometry::resized(
                        d.bounds,
                        d.edge,
                        dx,
                        dy,
                        [
                            (model::MIN_WIDTH as f32 * s.dpi).ceil() as i32,
                            (model::MIN_HEIGHT as f32 * s.dpi).ceil() as i32,
                        ],
                    )
                };
                if d.edge == HTCAPTION {
                    drop(s);
                    crate::fusion::move_captured_widget(hwnd, r);
                } else {
                    let min = [
                        (model::MIN_WIDTH as f32 * s.dpi).ceil() as i32,
                        (model::MIN_HEIGHT as f32 * s.dpi).ceil() as i32,
                    ];
                    let edge = d.edge;
                    drop(s);
                    if !crate::fusion::snap_resize_rect(hwnd, &mut r, edge, min) {
                        return 0;
                    }
                    SetWindowPos(
                        hwnd,
                        null_mut(),
                        r.left,
                        r.top,
                        r.right - r.left,
                        r.bottom - r.top,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                    if let Some(s) = State::live_state(hwnd, ptr) {
                        if let Some(shadow) = &s.shadow {
                            shadow.hide();
                        }
                    }
                    if crate::glass::resize_paint_due(hwnd) {
                        InvalidateRect(hwnd, null(), 0);
                    }
                }
            } else {
                let hover = s.hit(p);
                if hover != s.hover {
                    s.hover = hover;
                    s.hover_alpha = 0.;
                    s.hover_updated = std::time::Instant::now();
                    if s.hover_clock.is_none() {
                        s.hover_clock = Some(crate::motion::FrameClock::start());
                    }
                    SetTimer(hwnd, 2, crate::motion::frame_interval_ms(), None);
                    InvalidateRect(hwnd, null(), 0);
                }
                let mut track = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                TrackMouseEvent(&mut track);
            }
            0
        }
        WM_LBUTTONUP => {
            let a = s.pressed.take();
            let moved = s.drag.take().is_some();
            crate::glass::set_resizing(hwnd, false);
            drop(s);
            ReleaseCapture();
            if moved {
                if let Some(mut s) = State::live_state(hwnd, ptr) {
                    s.key.clear();
                    s.bounds();
                }
            } else if let Some(a) = a {
                let hit_match = State::live_state(hwnd, ptr).is_some_and(|s| s.hit(point(lp)) == Some(a));
                if hit_match {
                    State::activate_cell(hwnd, ptr, a);
                }
            }
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_CAPTURECHANGED | WM_CANCELMODE => {
            if s.drag.take().is_some() {
                crate::glass::set_resizing(hwnd, false);
                s.key.clear();
                s.bounds();
            }
            s.pressed = None;
            if msg == WM_CANCELMODE {
                drop(s);
                ReleaseCapture();
            }
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_MOUSELEAVE => {
            s.hover = None;
            s.hover_alpha = 0.;
            KillTimer(hwnd, 2);
            s.hover_clock = None;
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_TIMER if wp == 99 => {
            KillTimer(hwnd, 99);
            s.save();
            0
        }
        WM_TIMER if wp == 2 => {
            let dt = s.hover_updated.elapsed().as_secs_f32().clamp(0., 0.1);
            s.hover_updated = std::time::Instant::now();
            s.hover_alpha = (s.hover_alpha + dt / 0.14).min(1.);
            if s.hover_alpha >= 1. {
                KillTimer(hwnd, 2);
                s.hover_clock = None;
            }
            let mut frame_queued = s.frame_queued;
            drop(s);
            crate::motion::reclaim_stale_frame(
                hwnd,
                crate::motion::VSYNC_FRAME,
                &mut frame_queued,
            );
            if let Some(mut s) = State::live_state(hwnd, ptr) {
                s.frame_queued = frame_queued;
            }
            if !frame_queued {
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        m if m == crate::motion::VSYNC_FRAME => {
            s.frame_queued = false;
            if s.hover_clock.is_some() {
                let dt = s.hover_updated.elapsed().as_secs_f32().clamp(0., 0.1);
                s.hover_updated = std::time::Instant::now();
                s.hover_alpha = (s.hover_alpha + dt / 0.14).min(1.);
                if s.hover_alpha >= 1. {
                    KillTimer(hwnd, 2);
                    s.hover_clock = None;
                }
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        m if m == WALLPAPER_READY => {
            if s.glass.try_borrow_mut().is_ok_and(|mut g| g.finish_async()) {
                s.key.clear();
                drop(s);
                crate::multi_monitor::notify_glass_ready();
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_TIMER if wp == 1 => {
            let next = Date::today();
            let changed = next != s.today;
            s.today = next;
            if changed {
                s.key.clear();
                InvalidateRect(hwnd, null(), 0);
            }
            let should_pin = !s.config.floating && !s.inspect && IsWindowVisible(hwnd) != 0;
            drop(s);
            if should_pin {
                crate::window::pin_to_desktop(hwnd);
            }
            0
        }
        WM_KEYDOWN => {
            match wp as u32 {
                0x1B => {
                    s.pressed = None;

                    if let Some(d) = s.drag.take() {
                        crate::glass::set_resizing(hwnd, false);
                        s.key.clear();
                        drop(s);
                        SetWindowPos(
                            hwnd,
                            null_mut(),
                            d.bounds.left,
                            d.bounds.top,
                            d.bounds.right - d.bounds.left,
                            d.bounds.bottom - d.bounds.top,
                            SWP_NOZORDER | SWP_NOACTIVATE,
                        );
                        ReleaseCapture();
                    }
                }
                key @ (0x21 | 0x22) => {
                    s.cursor = s.cursor.month_offset(if key == 0x21 { -1 } else { 1 });
                    if layout::is_reference(&s.config.theme) {
                        s.selected = Date {
                            day: s.selected.day.min(s.cursor.days_in_month()),
                            ..s.cursor
                        };
                    }
                }
                0x24 => {
                    s.keyboard_day = true;
                    s.activate(Action::Today);
                }
                key @ (0x25..=0x28) => {
                    s.keyboard_day = true;
                    s.selected = s.selected.add_days(match key {
                        0x25 => -1,
                        0x26 => -7,
                        0x27 => 1,
                        _ => 7,
                    });
                    s.cursor = Date {
                        day: 1,
                        ..s.selected
                    };
                }
                _ => {}
            }
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_SIZE => {
            #[cfg(test)]
            {
                s.size_events += 1;
            }
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_EXITSIZEMOVE => {
            s.bounds();
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_KILLFOCUS => {
            s.keyboard_day = false;
            InvalidateRect(hwnd, null(), 0);
            0
        }
        windows_sys::Win32::UI::WindowsAndMessaging::WM_MOVE => {
            if !crate::fusion::is_atomic_moving(hwnd)
                && crate::glass::frosted_glass()
                && crate::glass::move_paint_due(hwnd)
            {
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_WINDOWPOSCHANGING | WM_WINDOWPOSCHANGED => {
            let dpi = s.dpi;
            let resizing = s.drag.as_ref().is_some_and(|d| d.edge != HTCAPTION);
            crate::widget_interaction::on_window_pos_changed(
                &*(lp as *const WINDOWPOS),
                resizing,
                &mut s.shadow,
                dpi,
            );
            drop(s);
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_DPICHANGED => {
            let new_dpi = ((wp as u16) as f32 / 96.).max(1.);
            s.dpi = new_dpi;
            s.key.clear();
            let r = crate::geometry::clamp_dpi_rect(
                *(lp as *const RECT),
                [model::MIN_WIDTH, model::MIN_HEIGHT],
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
        WM_DISPLAYCHANGE | WM_SETTINGCHANGE => {
            s.key.clear();
            let prev_dpi = s.dpi;
            let live_dpi = crate::geometry::window_dpi(hwnd);
            let pre_dpi_changed = (prev_dpi - live_dpi).abs() > 0.005;
            s.dpi = live_dpi;
            drop(s);
            let (dpi, changed) = crate::geometry::clamp_window_to_work(
                hwnd,
                [model::MIN_WIDTH, model::MIN_HEIGHT],
                prev_dpi,
            );
            let settings_host = if let Some(mut s) = State::live_state(hwnd, ptr) {
                s.dpi = dpi;
                if pre_dpi_changed || changed {
                    s.frame = None;
                    s.backdrop = None;
                    s.key.clear();
                }
                s.settings_host.take()
            } else {
                None
            };
            if let Some(mut host) = settings_host {
                host.refit();
                if let Some(mut s) = State::live_state(hwnd, ptr) {
                    if s.settings_host.is_none() {
                        s.settings_host = Some(host);
                    } else {
                        drop(s);
                        drop(host);
                    }
                }
            }
            InvalidateRect(hwnd, null(), 0);
            0
        }
        _ => {
            drop(s);
            DefWindowProcW(hwnd, msg, wp, lp)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compact_themes_keep_all_date_targets_inside_bounds_and_blur_is_private() {
        let _lock = crate::native_ui_test_lock();
        let _runtime = render::Runtime::start().unwrap();
        let root =
            std::env::temp_dir().join(format!("lumen-calendar-compact-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        unsafe {
            let shared = Rc::new(RefCell::new(Glass::new(13., 1.)));
            let host = Host::create(&root, shared.clone(), true, true).unwrap();
            let revision = shared.borrow().revision();
            assert!(Rc::ptr_eq(&host.state.borrow().glass, &shared));
            for dpi in [1., 1.25, 1.5, 2.] {
                for size in [
                    [168, 190],
                    [168, 520],
                    [800, 190],
                    [240, 280],
                    [240, 520],
                    [800, 280],
                    [420, 460],
                ] {
                    host.state.borrow_mut().dpi = dpi;
                    SetWindowPos(
                        host.hwnd(),
                        null_mut(),
                        0,
                        0,
                        (size[0] as f32 * dpi).round() as i32,
                        (size[1] as f32 * dpi).round() as i32,
                        SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                    for theme in THEMES {
                        let mut s = host.state.borrow_mut();
                        s.config.theme = theme.into();
                        let [w, h] = s.size();
                        s.paint();
                        let days: Vec<_> = s
                            .buttons()
                            .into_iter()
                            .filter(|b| matches!(b.action, Action::Day(_) | Action::WeekDay(_)))
                            .collect();
                        let tiny = layout::tiny(w, h);
                        assert_eq!(days.len(), if theme == "mist" && !tiny { 7 } else { 42 });
                        let minimum_day = if tiny {
                            [18., 12.]
                        } else if layout::is_reference(theme) {
                            [24., 12.]
                        } else {
                            [24., 20.]
                        };
                        for day in days {
                            assert!(
                                day.rect[0] >= 10.
                                    && day.rect[2] <= w - 10.
                                    && day.rect[1] >= 48.
                                    && day.rect[3] <= h - 10.
                            );
                            assert!(
                                day.rect[2] - day.rect[0] >= minimum_day[0]
                                    && day.rect[3] - day.rect[1] >= minimum_day[1]
                            );
                        }
                        assert!(s
                            .frame
                            .as_ref()
                            .unwrap()
                            .snapshot()
                            .chunks_exact(4)
                            .any(|p| p[3] > 200));
                    }
                }
            }
            let mut s = host.state.borrow_mut();
            let size = s.size();
            let selected = s.selected;
            s.apply_settings_changes(vec![
                crate::settings_ui::Change {
                    id: 4,
                    value: crate::settings_ui::Value::Number(42.),
                },
                crate::settings_ui::Change {
                    id: 5,
                    value: crate::settings_ui::Value::Number(33.),
                },
                crate::settings_ui::Change {
                    id: 6,
                    value: crate::settings_ui::Value::Choice("gradient:afterglow".into()),
                },
            ]);
            assert_eq!(s.config.blur, 42.);
            assert_eq!(s.config.opacity, 33.);
            assert_eq!(s.config.palette, "gradient:afterglow");
            s.paint();
            s.apply_settings_changes(vec![crate::settings_ui::Change {
                id: 6,
                value: crate::settings_ui::Value::Choice("custom:#12abef".into()),
            }]);
            assert_eq!(s.config.palette, "custom:#12ABEF");
            s.paint();
            assert_eq!(s.size(), size);
            assert_eq!(s.selected, selected);
            assert_eq!(shared.borrow().revision(), revision);
            assert_eq!(s.config.theme, *THEMES.last().unwrap());
        }
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn hidden_calendar_settings_preserve_geometry_and_hide_releases_surfaces() {
        let _ui = crate::native_ui_test_lock();
        let _runtime = render::Runtime::start().unwrap();
        let root =
            std::env::temp_dir().join(format!("lumen-calendar-hidden-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        unsafe {
            let glass = Rc::new(RefCell::new(Glass::new(13., 1.)));
            let host = Host::create(&root, glass, true, true).unwrap();
            let mut title = [0u16; 80];
            let length = GetWindowTextW(host.hwnd(), title.as_mut_ptr(), title.len() as i32);
            assert_eq!(
                String::from_utf16_lossy(&title[..length as usize]),
                "Lumen · Calendar"
            );
            // SetWindowPos synchronously enters WM_WINDOWPOSCHANGED, whose
            // default handling sends WM_SIZE back into this same state cell.
            let before_events = host.state.borrow().size_events;
            let mut bounds: RECT = zeroed();
            GetWindowRect(host.hwnd(), &mut bounds);
            SetWindowPos(
                host.hwnd(),
                null_mut(),
                0,
                0,
                bounds.right - bounds.left + 20,
                bounds.bottom - bounds.top + 20,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
            assert!(
                host.state.borrow().size_events > before_events,
                "nested WM_SIZE must not be suppressed by a RefCell guard"
            );
            let mut s = host.state.borrow_mut();
            let before = s.size();
            s.prepare_settings(false);
            assert_eq!(s.size(), before);
            let settings_hwnd = s.settings_host.as_ref().unwrap().hwnd();
            assert_ne!(settings_hwnd, s.hwnd);
            s.prepare_settings(false);
            assert_eq!(s.settings_host.as_ref().unwrap().hwnd(), settings_hwnd);
            s.paint();
            assert!(s.frame.is_some() && s.backdrop.is_some());
            s.activate(Action::Hide);
            assert!(s.frame.is_none() && s.backdrop.is_none() && s.shadow.is_none());
            assert!(!s.config.open);
        }
        assert!(!root.join("config/native-calendar.json").exists());
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn native_calendar_renders_themes_settings_and_transparency_without_writing_old_state() {
        let _ui = crate::native_ui_test_lock();
        let _runtime = render::Runtime::start().unwrap();
        let root =
            std::env::temp_dir().join(format!("lumen-calendar-render-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        unsafe {
            let glass = Rc::new(RefCell::new(Glass::new(13., 1.)));
            glass.borrow_mut().refresh();
            let host = Host::create(&root, glass, true, true).unwrap();
            let hit_dpi = host.state.borrow().dpi;
            crate::geometry::assert_widget_corner_hits(host.hwnd(), hit_dpi);
            let hwnd = host.state.borrow().hwnd;
            assert_eq!(IsWindowVisible(hwnd), 0);
            {
                let mut state = host.state.borrow_mut();
                for i in 0..THEMES.len() {
                    state.config.theme = THEMES[i].into();
                    state.paint();
                    let frame = state.frame.as_ref().unwrap();
                    assert!(frame.snapshot().chunks_exact(4).any(|p| p[3] > 200));
                    assert_eq!(
                        state
                            .buttons()
                            .iter()
                            .filter(|b| matches!(b.action, Action::Day(_) | Action::WeekDay(_)))
                            .count(),
                        if state.config.theme == "mist" && state.config.mist_weekly {
                            7
                        } else {
                            42
                        }
                    );
                }
                let today = state.today;
                state.activate(Action::Next);
                state.activate(Action::Day(15));
                state.activate(Action::Today);
                assert_eq!(state.selected, today);
                assert_eq!(state.cursor.month, today.month);
                state.config.week_starts_on = 0;
                assert_eq!(state.config.week_starts_on, 0);
                assert!(state
                    .settings_rows()
                    .iter()
                    .any(|r| matches!(r, crate::settings_ui::Row::Slider { id: 5, .. })));
                state.config.opacity = 0.;
                state.paint();
                let pixels = state.frame.as_ref().unwrap().snapshot();
                assert!(pixels
                    .chunks_exact(4)
                    .all(|p| p[..3].iter().all(|v| *v <= p[3].saturating_add(1))));
                assert!(pixels.chunks_exact(4).any(|p| p[3] == 255));
                assert!(pixels.chunks_exact(4).any(|p| p[3] == 1));
                state.activate(Action::Hide);
            }
            assert_eq!(IsWindowVisible(hwnd), 0);
            drop(host);
            assert_eq!(IsWindow(hwnd), 0);
        }
        assert!(!root.join("config/native-calendar.json").exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[ignore = "Writes a development preview from the widget-owned render buffer"]
    fn render_calendar_preview() {
        let _ui = crate::native_ui_test_lock();
        let _runtime = render::Runtime::start().unwrap();
        let root = crate::model::root();
        unsafe {
            let glass = Rc::new(RefCell::new(Glass::new(13., 1.)));
            glass.borrow_mut().refresh();
            let host = Host::create(&root, glass, true, true).unwrap();
            let mut sheet = image::RgbaImage::new(1260, 1380);
            for i in 0..THEMES.len() {
                let mut s = host.state.borrow_mut();
                s.dpi = 1.;
                s.config.size = [420, 460];
                SetWindowPos(
                    s.hwnd,
                    null_mut(),
                    80,
                    80,
                    420,
                    460,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                s.config.opacity = 100.;
                s.config.tint = 18.;
                s.config.theme = THEMES[i].into();
                s.paint();
                let frame = s.frame.as_ref().unwrap();
                let mut pixels = frame.snapshot();
                for p in pixels.chunks_exact_mut(4) {
                    p.swap(0, 2);
                    let alpha = p[3] as u32;
                    if alpha > 0 {
                        for c in &mut p[..3] {
                            *c = ((*c as u32 * 255 + alpha / 2) / alpha).min(255) as u8;
                        }
                    }
                }
                let image =
                    image::RgbaImage::from_raw(frame.width as u32, frame.height as u32, pixels)
                        .unwrap();
                image::imageops::overlay(
                    &mut sheet,
                    &image,
                    (i % 3) as i64 * 420,
                    (i / 3) as i64 * 460,
                );
            }
            std::fs::create_dir_all(root.join(".scratch")).unwrap();
            sheet
                .save(root.join(".scratch/calendar-native-themes.png"))
                .unwrap();
        }
    }
}

pub(crate) mod package;
