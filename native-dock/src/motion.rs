//! Time-based motion copied from the original dock's CSS/FLIP timings.
use std::{
    collections::HashMap,
    sync::atomic::{AtomicBool, Ordering},
};
pub type Point = [f32; 2];
static LOW_POWER: AtomicBool = AtomicBool::new(false);
pub fn set_low_power(enabled: bool) {
    LOW_POWER.store(enabled, Ordering::Relaxed);
}
pub fn low_power() -> bool {
    LOW_POWER.load(Ordering::Relaxed)
}
#[link(name = "winmm")]
extern "system" {
    fn timeBeginPeriod(period: u32) -> u32;
    fn timeEndPeriod(period: u32) -> u32;
}
// Request precise pacing only while an animation is active, never while idle.
pub struct FrameClock(bool);
impl FrameClock {
    pub fn start() -> Self {
        Self(unsafe { timeBeginPeriod(1) == 0 })
    }
}
pub fn frame_interval_ms() -> u32 {
    if low_power() { 16 } else { 10 }
}
impl Drop for FrameClock {
    fn drop(&mut self) {
        if self.0 {
            unsafe {
                timeEndPeriod(1);
            }
        }
    }
}
pub const VSYNC_FRAME: u32 = windows_sys::Win32::UI::WindowsAndMessaging::WM_APP + 19;
struct FramePacing {
    period: std::time::Duration,
    checked: Option<std::time::Instant>,
    avoid_flush_until: Option<std::time::Instant>,
    timer: windows_sys::Win32::Foundation::HANDLE,
}
impl FramePacing {
    fn new() -> Self {
        Self {
            period: std::time::Duration::from_nanos(8_333_333),
            checked: None,
            avoid_flush_until: None,
            timer: std::ptr::null_mut(),
        }
    }
    fn budget(&self, low: bool) -> std::time::Duration {
        if low { self.period.max(std::time::Duration::from_nanos(16_666_667)) } else { self.period }
    }
    fn can_flush(&self, cost_ms: f64, now: std::time::Instant, low: bool) -> bool {
        cost_ms < (if low { 4.0 } else { 5.5 })
            && self.avoid_flush_until.is_none_or(|until| now >= until)
    }
    fn record_flush(&mut self, elapsed: std::time::Duration, now: std::time::Instant, low: bool) -> bool {
        if elapsed > self.budget(low).mul_f64(1.35) {
            self.avoid_flush_until = Some(now + std::time::Duration::from_secs(1));
            true
        } else {
            false
        }
    }
    unsafe fn refresh(&mut self, now: std::time::Instant) {
        if self.checked.is_some_and(|last| now.duration_since(last).as_secs_f32() < 2.) { return; }
        self.checked = Some(now);
        use windows_sys::Win32::Graphics::Dwm::{DwmGetCompositionTimingInfo, DWM_TIMING_INFO};
        let mut info: DWM_TIMING_INFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<DWM_TIMING_INFO>() as u32;
        if DwmGetCompositionTimingInfo(std::ptr::null_mut(), &mut info) >= 0 {
            let ratio = info.rateRefresh;
            let hz = ratio.uiNumerator as f64 / (ratio.uiDenominator as f64).max(1.);
            if (30.0..=500.0).contains(&hz) {
                self.period = std::time::Duration::from_secs_f64(1. / hz);
            }
        }
    }
    unsafe fn arm_timer(
        &mut self,
        remaining: std::time::Duration,
    ) -> Option<windows_sys::Win32::Foundation::HANDLE> {
        use windows_sys::Win32::System::Threading::*;
        if self.timer.is_null() {
            self.timer = CreateWaitableTimerExW(
                std::ptr::null(),
                std::ptr::null(),
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_MODIFY_STATE | SYNCHRONIZATION_SYNCHRONIZE,
            );
        }
        if !self.timer.is_null() {
            let due = -((remaining.as_nanos() / 100).max(1).min(i64::MAX as u128) as i64);
            if SetWaitableTimer(self.timer, &due, 0, None, std::ptr::null(), 0) != 0 {
                return Some(self.timer);
            }
        }
        None
    }
    unsafe fn wait_until(&mut self, started: std::time::Instant, low: bool) {
        let remaining = self.budget(low).saturating_sub(started.elapsed());
        if remaining < std::time::Duration::from_micros(100) {
            return;
        }
        if let Some(timer) = self.arm_timer(remaining) {
            windows_sys::Win32::System::Threading::WaitForSingleObject(
                timer,
                windows_sys::Win32::System::Threading::INFINITE,
            );
            return;
        }
        std::thread::sleep(remaining);
    }
}
impl Drop for FramePacing {
    fn drop(&mut self) {
        if !self.timer.is_null() { unsafe { windows_sys::Win32::Foundation::CloseHandle(self.timer); } }
    }
}
struct ScheduledVsync {
    deadline: std::time::Instant,
    queued: Vec<(usize, u32)>,
}
thread_local! {
    static PENDING_VSYNC: std::cell::RefCell<Vec<(usize, u32)>> = const { std::cell::RefCell::new(Vec::new()) };
    static PENDING_VSYNC_START: std::cell::Cell<Option<std::time::Instant>> = const { std::cell::Cell::new(None) };
    static SCHEDULED_VSYNC: std::cell::RefCell<Option<ScheduledVsync>> = const { std::cell::RefCell::new(None) };
    static FRAME_PACING: std::cell::RefCell<FramePacing> = std::cell::RefCell::new(FramePacing::new());
}
unsafe fn post_vsync_batch(queued: Vec<(usize, u32)>) {
    for (hwnd, message) in queued {
        windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(
            hwnd as windows_sys::Win32::Foundation::HWND,
            message,
            0,
            0,
        );
    }
}
pub unsafe fn flush_pending_vsync(frame_started: std::time::Instant) {
    let mut queued = PENDING_VSYNC.with(|q| {
        let mut q = q.borrow_mut();
        if q.is_empty() {
            Vec::new()
        } else {
            std::mem::take(&mut *q)
        }
    });
    if let Some(sched) = SCHEDULED_VSYNC.with(|s| s.borrow_mut().take()) {
        for entry in sched.queued {
            if !queued.contains(&entry) {
                queued.push(entry);
            }
        }
    }
    if queued.is_empty() {
        return;
    }
    let started = PENDING_VSYNC_START
        .with(|c| c.take())
        .unwrap_or(frame_started);
    let now = std::time::Instant::now();
    let present_ms = now.saturating_duration_since(started).as_secs_f64() * 1000.;
    let low = low_power();
    let use_dwm = !low
        && FRAME_PACING.with(|p| {
            let mut p = p.borrow_mut();
            p.refresh(now);
            p.can_flush(present_ms, now, false)
        });
    if use_dwm {
        let hr = windows_sys::Win32::Graphics::Dwm::DwmFlush();
        let done = std::time::Instant::now();
        FRAME_PACING.with(|p| {
            let mut p = p.borrow_mut();
            // A successful DwmFlush can still wait TWO refreshes for a layered
            // window. Detect that measured miss instead of halving 120Hz scroll.
            if hr < 0 || p.record_flush(done.saturating_duration_since(started), done, false) {
                p.avoid_flush_until = Some(done + std::time::Duration::from_secs(1));
            }
        });
    } else {
        FRAME_PACING.with(|p| p.borrow_mut().wait_until(started, low));
    }
    post_vsync_batch(queued);
}
pub unsafe fn step_pending_vsync(
    frame_started: std::time::Instant,
) -> Option<windows_sys::Win32::Foundation::HANDLE> {
    let queued = PENDING_VSYNC.with(|q| {
        let mut q = q.borrow_mut();
        if q.is_empty() {
            Vec::new()
        } else {
            std::mem::take(&mut *q)
        }
    });
    let started = PENDING_VSYNC_START
        .with(|c| c.take())
        .unwrap_or(frame_started);
    if let Some(mut sched) = SCHEDULED_VSYNC.with(|s| s.borrow_mut().take()) {
        for entry in queued {
            if !sched.queued.contains(&entry) {
                sched.queued.push(entry);
            }
        }
        let now = std::time::Instant::now();
        if now + std::time::Duration::from_micros(250) >= sched.deadline {
            post_vsync_batch(sched.queued);
            return None;
        }
        let remaining = sched.deadline.saturating_duration_since(now);
        if let Some(handle) = FRAME_PACING.with(|p| p.borrow_mut().arm_timer(remaining)) {
            SCHEDULED_VSYNC.with(|s| *s.borrow_mut() = Some(sched));
            return Some(handle);
        }
        std::thread::sleep(remaining);
        post_vsync_batch(sched.queued);
        return None;
    }
    if queued.is_empty() {
        return None;
    }
    let low = low_power();
    let now = std::time::Instant::now();
    let present_ms = now.saturating_duration_since(started).as_secs_f64() * 1000.;
    let (use_dwm, budget) = FRAME_PACING.with(|p| {
        let mut p = p.borrow_mut();
        p.refresh(now);
        (!low && p.can_flush(present_ms, now, false), p.budget(low))
    });
    if use_dwm {
        let hr = windows_sys::Win32::Graphics::Dwm::DwmFlush();
        let done = std::time::Instant::now();
        FRAME_PACING.with(|p| {
            let mut p = p.borrow_mut();
            if hr < 0 || p.record_flush(done.saturating_duration_since(started), done, false) {
                p.avoid_flush_until = Some(done + std::time::Duration::from_secs(1));
            }
        });
        post_vsync_batch(queued);
        return None;
    }
    let deadline = started + budget;
    if now + std::time::Duration::from_micros(250) >= deadline {
        post_vsync_batch(queued);
        return None;
    }
    if let Some(handle) = FRAME_PACING
        .with(|p| p.borrow_mut().arm_timer(deadline.saturating_duration_since(now)))
    {
        SCHEDULED_VSYNC.with(|s| {
            *s.borrow_mut() = Some(ScheduledVsync { deadline, queued });
        });
        return Some(handle);
    }
    FRAME_PACING.with(|p| p.borrow_mut().wait_until(started, low));
    post_vsync_batch(queued);
    None
}
pub fn clear_pending_vsync() {
    PENDING_VSYNC.with(|q| q.borrow_mut().clear());
    PENDING_VSYNC_START.with(|c| c.set(None));
    SCHEDULED_VSYNC.with(|s| *s.borrow_mut() = None);
}
pub unsafe fn is_frame_in_flight(
    hwnd: windows_sys::Win32::Foundation::HWND,
    message: u32,
) -> bool {
    let entry = (hwnd as usize, message);
    if PENDING_VSYNC.with(|q| q.borrow().contains(&entry))
        || SCHEDULED_VSYNC.with(|s| s.borrow().as_ref().is_some_and(|v| v.queued.contains(&entry)))
    {
        return true;
    }
    if hwnd.is_null() {
        return false;
    }
    use windows_sys::Win32::UI::WindowsAndMessaging::{MSG, PM_NOREMOVE, PM_NOYIELD, PeekMessageW};
    let mut msg: MSG = std::mem::zeroed();
    PeekMessageW(&mut msg, hwnd, message, message, PM_NOREMOVE | PM_NOYIELD) != 0
}
pub unsafe fn reclaim_stale_frame(
    hwnd: windows_sys::Win32::Foundation::HWND,
    message: u32,
    frame_queued: &mut bool,
) -> bool {
    if *frame_queued && !is_frame_in_flight(hwnd, message) {
        *frame_queued = false;
        true
    } else {
        false
    }
}
pub unsafe fn pace_vsync(
    hwnd: windows_sys::Win32::Foundation::HWND,
    frame_started: std::time::Instant,
    frame_queued: &mut bool,
    message: u32,
) {
    if *frame_queued && is_frame_in_flight(hwnd, message) {
        return;
    }
    *frame_queued = true;
    if PENDING_VSYNC_START.with(|c| c.get().is_none()) {
        PENDING_VSYNC_START.with(|c| c.set(Some(frame_started)));
    }
    PENDING_VSYNC.with(|q| {
        let mut q = q.borrow_mut();
        let entry = (hwnd as usize, message);
        if !q.contains(&entry) {
            q.push(entry);
        }
    });
    // The host batches every widget's tick and paint before one shared wait.
    // Waiting here normally makes independently animated HWNDs wait separate
    // refreshes. Native move/menu loops do not run the host pump, so retain a
    // local flush there to keep the other widgets alive during a modal loop.
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    let mut gui: GUITHREADINFO = std::mem::zeroed();
    gui.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
    if GetGUIThreadInfo(windows_sys::Win32::System::Threading::GetCurrentThreadId(), &mut gui) != 0
        && gui.flags & (GUI_INMOVESIZE | GUI_INMENUMODE) != 0
    {
        flush_pending_vsync(frame_started);
    }
}
pub fn bezier(t: f32, curve: [f32; 4]) -> f32 {
    let t = t.clamp(0., 1.);
    let [x1, y1, x2, y2] = curve;
    let component = |s: f32, a: f32, b: f32| {
        3. * (1. - s).powi(2) * s * a + 3. * (1. - s) * s * s * b + s * s * s
    };
    let (mut low, mut high) = (0., 1.);
    for _ in 0..18 {
        let middle = (low + high) * 0.5;
        if component(middle, x1, x2) < t {
            low = middle;
        } else {
            high = middle;
        }
    }
    if t == 0. {
        0.
    } else if t == 1. {
        1.
    } else {
        component((low + high) * 0.5, y1, y2)
    }
}
const EASE: [f32; 4] = [0.25, 0.1, 0.25, 1.];
const HOVER_FADE: [f32; 4] = [0.37, 0., 0.63, 1.];
const LIFT: [f32; 4] = [0.2, 0.9, 0.2, 1.];
const MOVE: [f32; 4] = [0.22, 0.9, 0.24, 1.];
#[derive(Clone, Copy)]
pub struct Tween {
    from: f32,
    to: f32,
    start: f64,
    ms: f64,
    curve: [f32; 4],
}
impl Default for Tween {
    fn default() -> Self {
        Self::fixed(0.)
    }
}
impl Tween {
    pub fn fixed(value: f32) -> Self {
        Self {
            from: value,
            to: value,
            start: 0.,
            ms: 0.,
            curve: EASE,
        }
    }
    pub fn sample(&self, now: f64) -> f32 {
        if self.ms == 0. {
            return self.to;
        }
        self.from
            + (self.to - self.from) * bezier(((now - self.start) / self.ms) as f32, self.curve)
    }
    pub fn target(&mut self, to: f32, now: f64, ms: f64, curve: [f32; 4]) {
        if (self.to - to).abs() < 0.0001 {
            return;
        }
        *self = Self {
            from: self.sample(now),
            to,
            start: now,
            ms,
            curve,
        };
    }
    pub fn moving(&self, now: f64) -> bool {
        (self.to - self.from).abs() > 0.0001 && now < self.start + self.ms
    }
}
pub struct SmoothScroll {
    from: f32,
    velocity: f32,
    target: f32,
    start: f64,
    pub max: f32,
}
impl Default for SmoothScroll {
    fn default() -> Self {
        Self {
            from: 0.,
            velocity: 0.,
            target: 0.,
            start: 0.,
            max: 0.,
        }
    }
}
impl SmoothScroll {
    fn state(&self, now: f64) -> (f32, f32) {
        let t = ((now - self.start) / 1000.).max(0.) as f32;
        let omega = 22.;
        let displacement = self.from - self.target;
        let c = self.velocity + omega * displacement;
        let decay = (-omega * t).exp();
        let value = self.target + (displacement + c * t) * decay;
        let velocity = (self.velocity - omega * c * t) * decay;
        if (value - self.target).abs() < 0.025 && velocity.abs() < 0.5 {
            (self.target, 0.)
        } else {
            (value, velocity)
        }
    }
    pub fn value(&self, now: f64) -> f32 {
        self.state(now).0.clamp(0., self.max)
    }
    pub fn target(&self) -> f32 {
        self.target
    }
    pub fn snap(&mut self, value: f32) {
        self.from = value.clamp(0., self.max);
        self.target = self.from;
        self.velocity = 0.;
    }
    pub fn bounds(&mut self, max: f32, now: f64) {
        self.max = max.max(0.);
        if self.target > self.max {
            self.snap(self.value(now));
        }
    }
    pub fn to(&mut self, value: f32, now: f64) {
        let target = value.clamp(0., self.max);
        if (target - self.target).abs() < 0.001 {
            return;
        }
        let (position, velocity) = self.state(now);
        self.from = position;
        let delta = target - position;
        if velocity.abs() < 80. || velocity * delta <= 0. {
            self.velocity = (delta * 10.).clamp(-3600., 3600.)
                + if velocity * delta > 0. {
                    velocity * 0.5
                } else {
                    0.
                };
            self.start = now - 8.;
        } else {
            self.velocity = velocity;
            self.start = now;
        }
        self.target = target;
    }
    pub fn by(&mut self, delta: f32, now: f64) {
        self.to(self.target + delta, now);
    }
    pub fn moving(&self, now: f64) -> bool {
        let (p, v) = self.state(now);
        (p - self.target).abs() >= 0.025 || v.abs() >= 0.5
    }
}
pub struct Node {
    pub x: Tween,
    pub y: Tween,
    pub hover: Tween,
    pub scale: Tween,
    pub lift: Tween,
    pub alpha: Tween,
    pub pointer: Point,
}
impl Node {
    fn new(point: Point) -> Self {
        Self {
            x: Tween::fixed(point[0]),
            y: Tween::fixed(point[1]),
            hover: Tween::fixed(0.),
            scale: Tween::fixed(1.),
            lift: Tween::fixed(0.),
            alpha: Tween::fixed(1.),
            pointer: point,
        }
    }
}
pub const LAUNCH_DURATION_MS: f64 = 420.;
pub const LAUNCH_MAX_SCALE: f32 = 2.0; // 200%
pub const LAUNCH_SCALE_CURVE: [f32; 4] = [0.16, 1.0, 0.3, 1.0];
pub const LAUNCH_FADE_CURVE: [f32; 4] = [0.4, 0.0, 0.2, 1.0];

#[derive(Clone, Copy, Debug)]
pub struct LaunchFrame {
    pub progress: f32,
    pub scale: f32,
    pub alpha: f32,
}

#[derive(Clone, Copy)]
pub struct Visual {
    pub position: Point,
    pub hover: f32,
    pub scale: f32,
    pub lift: f32,
    pub alpha: f32,
    pub pointer: Point,
    pub launch: f32,
}
pub struct Landing {
    pub id: String,
    pub from: Point,
    pub to: Point,
    pub start: f64,
}
impl Landing {
    pub fn point(&self, now: f64) -> Point {
        let t = bezier(((now - self.start) / 260.) as f32, MOVE);
        [
            self.from[0] + (self.to[0] - self.from[0]) * t,
            self.from[1] + (self.to[1] - self.from[1]) * t,
        ]
    }
}
pub const HIGHLIGHT_GLIDE_MS: f64 = 200.0;
pub const HIGHLIGHT_EXPAND_MS: f64 = 105.0;
pub const TILE_ZOOM_IN_MS: f64 = HIGHLIGHT_EXPAND_MS;
pub const TILE_ZOOM_OUT_MS: f64 = 220.0;
pub const HIGHLIGHT_EXIT_MS: f64 = 140.0;
pub const HIGHLIGHT_SQUEEZE_PREP_MS: f64 = 80.0;
pub const HIGHLIGHT_SQUEEZE: f32 = 0.95;
const MAX_SHRINKING_TILES: usize = 32;

fn smoothstep(u: f32) -> f32 {
    let t = u.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn ease_out_cubic(u: f32) -> f32 {
    let t = u.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

fn ease_out_quart(u: f32) -> f32 {
    let t = u.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(4)
}

fn ease_out_v0(from: Point, to: Point) -> Point {
    let t_ms = HIGHLIGHT_GLIDE_MS as f32;
    [
        3.0 * (to[0] - from[0]) / t_ms,
        3.0 * (to[1] - from[1]) / t_ms,
    ]
}

fn glide_squeeze_at(squeeze_from: f32, squeeze_start: f64, now: f64) -> f32 {
    let u = ((now - squeeze_start) / HIGHLIGHT_SQUEEZE_PREP_MS).clamp(0.0, 1.0) as f32;
    let e = 1.0 - (1.0 - u).powi(3);
    squeeze_from + (HIGHLIGHT_SQUEEZE - squeeze_from) * e
}

fn opacity_at(opacity_from: f32, opacity_start: f64, now: f64) -> f32 {
    if opacity_from >= 0.9999 {
        return 1.0;
    }
    let u = ((now - opacity_start) / HIGHLIGHT_EXPAND_MS).clamp(0.0, 1.0) as f32;
    opacity_from + (1.0 - opacity_from) * ease_out_quart(u)
}

fn hermite_axis(p0: f32, p1: f32, v0: f32, t_ms: f32, u: f32) -> (f32, f32) {
    let u = u.clamp(0.0, 1.0);
    let u2 = u * u;
    let u3 = u2 * u;
    let h01 = -2.0 * u3 + 3.0 * u2;
    let h10 = u3 - 2.0 * u2 + u;
    let delta = p1 - p0;
    let pos = p0 + h01 * delta + h10 * (t_ms * v0);
    let vel = (6.0 * u * (1.0 - u) / t_ms) * delta + (3.0 * u2 - 4.0 * u + 1.0) * v0;
    (pos, vel)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum HighlightPhase {
    #[default]
    Hidden,
    Entering,
    Gliding,
    Expanding,
    Settled,
    Exiting,
}

#[derive(Clone, Debug, PartialEq)]
pub struct HighlightSample {
    pub phase: HighlightPhase,
    pub visible: bool,
    pub target_id: Option<String>,
    pub center: Point,
    pub velocity: Point,
    pub squeeze: f32,
    pub expand: f32,
    pub opacity: f32,
}

#[derive(Clone, Debug, Default)]
enum HighlightState {
    #[default]
    Hidden,
    Entering {
        target_id: String,
        center: Point,
        opacity_from: f32,
        opacity_start: f64,
        squeeze_from: f32,
        expand_from: f32,
        expand_start: Option<f64>,
    },
    Gliding {
        target_id: String,
        glide_from: Point,
        glide_to: Point,
        v0: Point,
        glide_start: f64,
        squeeze_from: f32,
        squeeze_start: f64,
        opacity_from: f32,
        opacity_start: f64,
    },
    Expanding {
        target_id: String,
        center: Point,
        start: f64,
        squeeze_from: f32,
        expand_from: f32,
        opacity_from: f32,
        opacity_start: f64,
    },
    Settled {
        target_id: String,
        center: Point,
    },
    Exiting {
        last_target_id: Option<String>,
        pos: Point,
        squeeze_from: f32,
        expand_from: f32,
        opacity_from: f32,
        start: f64,
    },
}

#[derive(Clone, Debug)]
struct TileZoom {
    id: String,
    from: f32,
    to: f32,
    start: f64,
}

impl TileZoom {
    fn duration(&self) -> f64 {
        if self.to > self.from {
            TILE_ZOOM_IN_MS
        } else {
            TILE_ZOOM_OUT_MS
        }
    }

    fn value(&self, now: f64) -> f32 {
        if now <= self.start {
            return self.from;
        }
        let dur = self.duration();
        if now >= self.start + dur {
            return self.to;
        }
        let u = ((now - self.start) / dur).clamp(0.0, 1.0) as f32;
        let e = if self.to > self.from {
            ease_out_cubic(u)
        } else {
            smoothstep(u)
        };
        self.from + (self.to - self.from) * e
    }
}

#[derive(Clone, Debug)]
pub struct DockHighlight {
    state: HighlightState,
    suppress_expand: bool,
    track_tile_zoom: bool,
    shrinking: Vec<(String, f32, f64)>,
    tile_zooms: Vec<TileZoom>,
}

impl Default for DockHighlight {
    fn default() -> Self {
        Self {
            state: HighlightState::default(),
            suppress_expand: false,
            track_tile_zoom: true,
            shrinking: Vec::new(),
            tile_zooms: Vec::new(),
        }
    }
}

impl DockHighlight {
    pub fn without_tile_zoom() -> Self {
        Self {
            track_tile_zoom: false,
            ..Self::default()
        }
    }

    pub fn active_target_id(&self) -> Option<&str> {
        match &self.state {
            HighlightState::Entering { target_id, .. }
            | HighlightState::Gliding { target_id, .. }
            | HighlightState::Expanding { target_id, .. }
            | HighlightState::Settled { target_id, .. } => Some(target_id.as_str()),
            HighlightState::Hidden | HighlightState::Exiting { .. } => None,
        }
    }

    fn push_shrinking(&mut self, id: String, expand: f32, now: f64) {
        if !self.track_tile_zoom {
            return;
        }
        self.shrinking.retain(|(existing, _, start)| {
            existing != &id && now < *start + HIGHLIGHT_EXPAND_MS
        });
        if expand <= 0.0001 {
            return;
        }
        if self.shrinking.len() >= MAX_SHRINKING_TILES {
            let overflow = self.shrinking.len() + 1 - MAX_SHRINKING_TILES;
            self.shrinking.drain(0..overflow);
        }
        self.shrinking.push((id, expand, now));
    }

    fn take_shrinking(&mut self, id: &str, now: f64) -> f32 {
        if !self.track_tile_zoom {
            return 0.0;
        }
        let mut resumed = 0.0;
        self.shrinking.retain(|(existing, initial, start)| {
            if existing == id {
                let elapsed = now - *start;
                resumed = if elapsed <= 0.0 {
                    *initial
                } else if elapsed >= HIGHLIGHT_EXPAND_MS {
                    0.0
                } else {
                    *initial * (1.0 - smoothstep((elapsed / HIGHLIGHT_EXPAND_MS) as f32))
                };
                false
            } else {
                true
            }
        });
        resumed
    }

    pub fn shrinking_expand(&self, id: &str, now: f64) -> f32 {
        for (existing, initial, start) in &self.shrinking {
            if existing == id {
                let elapsed = now - *start;
                if elapsed <= 0.0 {
                    return *initial;
                }
                if elapsed >= HIGHLIGHT_EXPAND_MS {
                    return 0.0;
                }
                let u = (elapsed / HIGHLIGHT_EXPAND_MS) as f32;
                return *initial * (1.0 - smoothstep(u));
            }
        }
        0.0
    }

    pub fn shrinking_ids(&self) -> impl Iterator<Item = &str> {
        self.shrinking.iter().map(|(id, _, _)| id.as_str())
    }

    pub fn active_tile_zoom_ids(&self) -> impl Iterator<Item = &str> {
        self.tile_zooms.iter().map(|tz| tz.id.as_str())
    }

    pub fn tile_zoom(&self, id: &str, now: f64) -> f32 {
        self.tile_zooms
            .iter()
            .find(|tz| tz.id == id)
            .map_or(0.0, |tz| tz.value(now))
    }

    fn set_tile_zoom(&mut self, id: &str, target: f32, now: f64) {
        if !self.track_tile_zoom {
            return;
        }
        let cur = self.tile_zoom(id, now);
        self.tile_zooms
            .retain(|tz| tz.id != id && (tz.to > 0.0001 || now < tz.start + tz.duration()));
        if (cur - target).abs() <= 0.0001 {
            if target > 0.0001 {
                if self.tile_zooms.len() >= MAX_SHRINKING_TILES {
                    let overflow = self.tile_zooms.len() + 1 - MAX_SHRINKING_TILES;
                    self.tile_zooms.drain(0..overflow);
                }
                self.tile_zooms.push(TileZoom {
                    id: id.to_string(),
                    from: target,
                    to: target,
                    start: now,
                });
            }
            return;
        }
        if self.tile_zooms.len() >= MAX_SHRINKING_TILES {
            let overflow = self.tile_zooms.len() + 1 - MAX_SHRINKING_TILES;
            self.tile_zooms.drain(0..overflow);
        }
        self.tile_zooms.push(TileZoom {
            id: id.to_string(),
            from: cur,
            to: target,
            start: now,
        });
    }

    fn shrink_all_tile_zooms_except(&mut self, keep: Option<&str>, now: f64) {
        if !self.track_tile_zoom {
            return;
        }
        for tz in &mut self.tile_zooms {
            if Some(tz.id.as_str()) != keep && tz.to > 0.0001 {
                tz.from = tz.value(now);
                tz.to = 0.0;
                tz.start = now;
            }
        }
        self.tile_zooms.retain(|tz| {
            tz.to > 0.0001 || (tz.from > 0.0001 && now < tz.start + tz.duration())
        });
    }

    fn promote(&mut self, now: f64) {
        let next = match &self.state {
            HighlightState::Entering {
                target_id,
                center,
                opacity_from,
                opacity_start,
                expand_start: Some(es),
                ..
            } if now >= *es + HIGHLIGHT_EXPAND_MS
                && (*opacity_from >= 0.9999 || now >= *opacity_start + HIGHLIGHT_EXPAND_MS) =>
            {
                Some(HighlightState::Settled {
                    target_id: target_id.clone(),
                    center: *center,
                })
            }
            HighlightState::Gliding {
                target_id,
                glide_to,
                glide_start,
                squeeze_from,
                squeeze_start,
                opacity_from,
                opacity_start,
                ..
            } if now >= *glide_start + HIGHLIGHT_GLIDE_MS => {
                let t_arrived = *glide_start + HIGHLIGHT_GLIDE_MS;
                let squeeze_at_arrival =
                    glide_squeeze_at(*squeeze_from, *squeeze_start, t_arrived);
                if self.suppress_expand {
                    None
                } else if now >= t_arrived + HIGHLIGHT_EXPAND_MS
                    && (*opacity_from >= 0.9999 || now >= *opacity_start + HIGHLIGHT_EXPAND_MS)
                {
                    Some(HighlightState::Settled {
                        target_id: target_id.clone(),
                        center: *glide_to,
                    })
                } else {
                    Some(HighlightState::Expanding {
                        target_id: target_id.clone(),
                        center: *glide_to,
                        start: t_arrived,
                        squeeze_from: squeeze_at_arrival,
                        expand_from: 0.0,
                        opacity_from: *opacity_from,
                        opacity_start: *opacity_start,
                    })
                }
            }
            HighlightState::Expanding {
                target_id,
                center,
                start,
                opacity_from,
                opacity_start,
                ..
            } if now >= *start + HIGHLIGHT_EXPAND_MS
                && (*opacity_from >= 0.9999 || now >= *opacity_start + HIGHLIGHT_EXPAND_MS) =>
            {
                Some(HighlightState::Settled {
                    target_id: target_id.clone(),
                    center: *center,
                })
            }
            HighlightState::Exiting { start, .. } if now >= *start + HIGHLIGHT_EXIT_MS => {
                Some(HighlightState::Hidden)
            }
            _ => None,
        };
        if let Some(state) = next {
            self.state = state;
        }
    }

    pub fn sample(&self, now: f64) -> HighlightSample {
        match &self.state {
            HighlightState::Hidden => HighlightSample {
                phase: HighlightPhase::Hidden,
                visible: false,
                target_id: None,
                center: [0.0, 0.0],
                velocity: [0.0, 0.0],
                squeeze: HIGHLIGHT_SQUEEZE,
                expand: 0.0,
                opacity: 0.0,
            },
            HighlightState::Entering {
                target_id,
                center,
                opacity_from,
                opacity_start,
                squeeze_from,
                expand_from,
                expand_start,
            } => {
                let opacity = opacity_at(*opacity_from, *opacity_start, now);
                if let Some(es) = expand_start {
                    let u = ((now - *es) / HIGHLIGHT_EXPAND_MS).clamp(0.0, 1.0) as f32;
                    let e = ease_out_quart(u);
                    let squeeze = *squeeze_from + (1.0 - *squeeze_from) * e;
                    let expand = *expand_from + (1.0 - *expand_from) * e;
                    let phase = if now >= *es + HIGHLIGHT_EXPAND_MS && opacity >= 1.0 {
                        HighlightPhase::Settled
                    } else {
                        HighlightPhase::Entering
                    };
                    HighlightSample {
                        phase,
                        visible: true,
                        target_id: Some(target_id.clone()),
                        center: *center,
                        velocity: [0.0, 0.0],
                        squeeze,
                        expand,
                        opacity,
                    }
                } else {
                    HighlightSample {
                        phase: HighlightPhase::Entering,
                        visible: true,
                        target_id: Some(target_id.clone()),
                        center: *center,
                        velocity: [0.0, 0.0],
                        squeeze: *squeeze_from,
                        expand: *expand_from,
                        opacity,
                    }
                }
            }
            HighlightState::Gliding {
                target_id,
                glide_from,
                glide_to,
                v0,
                glide_start,
                squeeze_from,
                squeeze_start,
                opacity_from,
                opacity_start,
            } => {
                let t_arrived = *glide_start + HIGHLIGHT_GLIDE_MS;
                let opacity = opacity_at(*opacity_from, *opacity_start, now);
                if now < t_arrived {
                    let u = ((now - *glide_start) / HIGHLIGHT_GLIDE_MS).clamp(0.0, 1.0) as f32;
                    let t_ms = HIGHLIGHT_GLIDE_MS as f32;
                    let (px, vx) = hermite_axis(glide_from[0], glide_to[0], v0[0], t_ms, u);
                    let (py, vy) = hermite_axis(glide_from[1], glide_to[1], v0[1], t_ms, u);
                    HighlightSample {
                        phase: HighlightPhase::Gliding,
                        visible: true,
                        target_id: Some(target_id.clone()),
                        center: [px, py],
                        velocity: [vx, vy],
                        squeeze: glide_squeeze_at(*squeeze_from, *squeeze_start, now),
                        expand: 0.0,
                        opacity,
                    }
                } else {
                    let squeeze_at_arrival =
                        glide_squeeze_at(*squeeze_from, *squeeze_start, t_arrived);
                    if self.suppress_expand {
                        HighlightSample {
                            phase: HighlightPhase::Gliding,
                            visible: true,
                            target_id: Some(target_id.clone()),
                            center: *glide_to,
                            velocity: [0.0, 0.0],
                            squeeze: squeeze_at_arrival,
                            expand: 0.0,
                            opacity,
                        }
                    } else if now < t_arrived + HIGHLIGHT_EXPAND_MS || opacity < 1.0 {
                        let u = ((now - t_arrived) / HIGHLIGHT_EXPAND_MS).clamp(0.0, 1.0) as f32;
                        let e = ease_out_quart(u);
                        HighlightSample {
                            phase: HighlightPhase::Expanding,
                            visible: true,
                            target_id: Some(target_id.clone()),
                            center: *glide_to,
                            velocity: [0.0, 0.0],
                            squeeze: squeeze_at_arrival + (1.0 - squeeze_at_arrival) * e,
                            expand: e,
                            opacity,
                        }
                    } else {
                        HighlightSample {
                            phase: HighlightPhase::Settled,
                            visible: true,
                            target_id: Some(target_id.clone()),
                            center: *glide_to,
                            velocity: [0.0, 0.0],
                            squeeze: 1.0,
                            expand: 1.0,
                            opacity: 1.0,
                        }
                    }
                }
            }
            HighlightState::Expanding {
                target_id,
                center,
                start,
                squeeze_from,
                expand_from,
                opacity_from,
                opacity_start,
            } => {
                let opacity = opacity_at(*opacity_from, *opacity_start, now);
                if now >= *start + HIGHLIGHT_EXPAND_MS && opacity >= 1.0 {
                    HighlightSample {
                        phase: HighlightPhase::Settled,
                        visible: true,
                        target_id: Some(target_id.clone()),
                        center: *center,
                        velocity: [0.0, 0.0],
                        squeeze: 1.0,
                        expand: 1.0,
                        opacity: 1.0,
                    }
                } else {
                    let u = ((now - *start) / HIGHLIGHT_EXPAND_MS).clamp(0.0, 1.0) as f32;
                    let e = ease_out_quart(u);
                    HighlightSample {
                        phase: HighlightPhase::Expanding,
                        visible: true,
                        target_id: Some(target_id.clone()),
                        center: *center,
                        velocity: [0.0, 0.0],
                        squeeze: *squeeze_from + (1.0 - *squeeze_from) * e,
                        expand: *expand_from + (1.0 - *expand_from) * e,
                        opacity,
                    }
                }
            }
            HighlightState::Settled { target_id, center } => HighlightSample {
                phase: HighlightPhase::Settled,
                visible: true,
                target_id: Some(target_id.clone()),
                center: *center,
                velocity: [0.0, 0.0],
                squeeze: 1.0,
                expand: 1.0,
                opacity: 1.0,
            },
            HighlightState::Exiting {
                pos,
                squeeze_from,
                expand_from,
                opacity_from,
                start,
                ..
            } => {
                if now >= *start + HIGHLIGHT_EXIT_MS {
                    HighlightSample {
                        phase: HighlightPhase::Hidden,
                        visible: false,
                        target_id: None,
                        center: [0.0, 0.0],
                        velocity: [0.0, 0.0],
                        squeeze: HIGHLIGHT_SQUEEZE,
                        expand: 0.0,
                        opacity: 0.0,
                    }
                } else {
                    let u = ((now - *start) / HIGHLIGHT_EXIT_MS).clamp(0.0, 1.0) as f32;
                    let e = smoothstep(u);
                    let u_exp = ((now - *start) / HIGHLIGHT_EXPAND_MS).clamp(0.0, 1.0) as f32;
                    let e_exp = smoothstep(u_exp);
                    HighlightSample {
                        phase: HighlightPhase::Exiting,
                        visible: true,
                        target_id: None,
                        center: *pos,
                        velocity: [0.0, 0.0],
                        squeeze: *squeeze_from + (HIGHLIGHT_SQUEEZE - *squeeze_from) * e,
                        expand: *expand_from * (1.0 - e_exp),
                        opacity: *opacity_from * (1.0 - e),
                    }
                }
            }
        }
    }

    pub fn set_suppress_expand(&mut self, suppress: bool, now: f64) {
        self.promote(now);
        let was = self.suppress_expand;
        self.suppress_expand = suppress;
        if was && !suppress {
            match &mut self.state {
                HighlightState::Entering { expand_start, .. } if expand_start.is_none() => {
                    *expand_start = Some(now);
                }
                HighlightState::Gliding {
                    target_id,
                    glide_to,
                    glide_start,
                    squeeze_from,
                    squeeze_start,
                    opacity_from,
                    opacity_start,
                    ..
                } if now >= *glide_start + HIGHLIGHT_GLIDE_MS => {
                    let t_arrived = *glide_start + HIGHLIGHT_GLIDE_MS;
                    let cur_squeeze = glide_squeeze_at(*squeeze_from, *squeeze_start, t_arrived);
                    let id = target_id.clone();
                    let dest = *glide_to;
                    let op_from = *opacity_from;
                    let op_start = *opacity_start;
                    let resume_expand = if self.track_tile_zoom {
                        self.take_shrinking(&id, now)
                    } else {
                        0.0
                    };
                    self.state = HighlightState::Expanding {
                        target_id: id,
                        center: dest,
                        start: now,
                        squeeze_from: cur_squeeze,
                        expand_from: resume_expand,
                        opacity_from: op_from,
                        opacity_start: op_start,
                    };
                }
                _ => {}
            }
            if self.track_tile_zoom {
                if let Some(id) = self.active_target_id().map(str::to_string) {
                    self.set_tile_zoom(&id, 1.0, now);
                }
            }
        }
    }

    pub fn sync_target_bounds(
        &mut self,
        id: &str,
        center: Point,
        suppress_expand: bool,
        now: f64,
    ) {
        self.set_suppress_expand(suppress_expand, now);
        match &mut self.state {
            HighlightState::Entering {
                target_id,
                center: c,
                ..
            }
            | HighlightState::Expanding {
                target_id,
                center: c,
                ..
            }
            | HighlightState::Settled {
                target_id,
                center: c,
            } if target_id == id => {
                *c = center;
            }
            HighlightState::Gliding {
                target_id,
                glide_to,
                ..
            } if target_id == id => {
                *glide_to = center;
            }
            _ => {}
        }
    }

    pub fn to(&mut self, id: &str, center: Point, suppress_expand: bool, now: f64) {
        self.promote(now);
        if self.active_target_id() == Some(id) {
            self.sync_target_bounds(id, center, suppress_expand, now);
            return;
        }
        let cur = self.sample(now);
        self.suppress_expand = suppress_expand;
        if self.track_tile_zoom {
            self.shrink_all_tile_zooms_except(Some(id), now);
            if !suppress_expand {
                self.set_tile_zoom(id, 1.0, now);
            } else {
                let cur_zoom = self.tile_zoom(id, now);
                self.set_tile_zoom(id, cur_zoom, now);
            }
        }
        match &self.state {
            HighlightState::Hidden => {
                let resume_expand = if self.track_tile_zoom {
                    self.take_shrinking(id, now)
                } else {
                    0.0
                };
                self.state = HighlightState::Entering {
                    target_id: id.to_string(),
                    center,
                    opacity_from: 0.0,
                    opacity_start: now,
                    squeeze_from: HIGHLIGHT_SQUEEZE,
                    expand_from: resume_expand,
                    expand_start: if suppress_expand { None } else { Some(now) },
                };
            }
            HighlightState::Exiting {
                last_target_id,
                pos,
                ..
            } => {
                let dist = (center[0] - pos[0]).hypot(center[1] - pos[1]);
                if last_target_id.as_deref() == Some(id) && dist < 1.0 {
                    let resumed = if self.track_tile_zoom {
                        self.take_shrinking(id, now).max(cur.expand)
                    } else {
                        cur.expand
                    };
                    self.state = HighlightState::Entering {
                        target_id: id.to_string(),
                        center,
                        opacity_from: cur.opacity,
                        opacity_start: now,
                        squeeze_from: cur.squeeze,
                        expand_from: resumed,
                        expand_start: if suppress_expand { None } else { Some(now) },
                    };
                } else {
                    self.state = HighlightState::Gliding {
                        target_id: id.to_string(),
                        glide_from: cur.center,
                        glide_to: center,
                        v0: ease_out_v0(cur.center, center),
                        glide_start: now,
                        squeeze_from: cur.squeeze,
                        squeeze_start: now,
                        opacity_from: cur.opacity,
                        opacity_start: now,
                    };
                }
            }
            HighlightState::Entering { target_id, .. }
            | HighlightState::Expanding { target_id, .. }
            | HighlightState::Settled { target_id, .. } => {
                let old_id = target_id.clone();
                if self.track_tile_zoom {
                    self.push_shrinking(old_id, cur.expand, now);
                }
                self.state = HighlightState::Gliding {
                    target_id: id.to_string(),
                    glide_from: cur.center,
                    glide_to: center,
                    v0: ease_out_v0(cur.center, center),
                    glide_start: now,
                    squeeze_from: cur.squeeze,
                    squeeze_start: now,
                    opacity_from: cur.opacity,
                    opacity_start: now,
                };
            }
            HighlightState::Gliding { .. } => {
                let t_ms = HIGHLIGHT_GLIDE_MS as f32;
                let mut v0 = [0.0f32; 2];
                for a in 0..2 {
                    let delta = center[a] - cur.center[a];
                    let v = cur.velocity[a];
                    if v * delta > 0.0 {
                        let v_max = (3.0 * delta.abs()) / t_ms;
                        v0[a] = delta.signum() * v.abs().min(v_max);
                    }
                }
                self.state = HighlightState::Gliding {
                    target_id: id.to_string(),
                    glide_from: cur.center,
                    glide_to: center,
                    v0,
                    glide_start: now,
                    squeeze_from: cur.squeeze,
                    squeeze_start: now,
                    opacity_from: cur.opacity,
                    opacity_start: now,
                };
            }
        }
    }

    pub fn exit(&mut self, now: f64) {
        self.promote(now);
        match &self.state {
            HighlightState::Hidden | HighlightState::Exiting { .. } => {}
            HighlightState::Entering { target_id, .. }
            | HighlightState::Gliding { target_id, .. }
            | HighlightState::Expanding { target_id, .. }
            | HighlightState::Settled { target_id, .. } => {
                let old_id = target_id.clone();
                let cur = self.sample(now);
                if self.track_tile_zoom {
                    self.shrink_all_tile_zooms_except(None, now);
                    if cur.expand > 0.0001 {
                        self.push_shrinking(old_id.clone(), cur.expand, now);
                    }
                }
                self.state = HighlightState::Exiting {
                    last_target_id: Some(old_id),
                    pos: cur.center,
                    squeeze_from: cur.squeeze,
                    expand_from: cur.expand,
                    opacity_from: cur.opacity,
                    start: now,
                };
            }
        }
    }

    pub fn hide(&mut self) {
        self.state = HighlightState::Hidden;
        self.shrinking.clear();
        self.tile_zooms.clear();
    }

    pub fn moving(&self, now: f64) -> bool {
        if self
            .shrinking
            .iter()
            .any(|(_, _, start)| now < *start + HIGHLIGHT_EXPAND_MS)
            || self
                .tile_zooms
                .iter()
                .any(|tz| (tz.from - tz.to).abs() > 0.0001 && now < tz.start + tz.duration())
        {
            return true;
        }
        match &self.state {
            HighlightState::Hidden | HighlightState::Settled { .. } => false,
            HighlightState::Entering {
                opacity_from,
                opacity_start,
                expand_start,
                ..
            } => {
                (*opacity_from < 0.9999 && now < *opacity_start + HIGHLIGHT_EXPAND_MS)
                    || expand_start.is_some_and(|s| now < s + HIGHLIGHT_EXPAND_MS)
            }
            HighlightState::Gliding {
                glide_start,
                opacity_from,
                opacity_start,
                ..
            } => {
                let arrival = *glide_start + HIGHLIGHT_GLIDE_MS;
                let expand_end = arrival + HIGHLIGHT_EXPAND_MS;
                now < arrival
                    || (*opacity_from < 0.9999 && now < *opacity_start + HIGHLIGHT_EXPAND_MS)
                    || (!self.suppress_expand && now < expand_end)
            }
            HighlightState::Expanding {
                start,
                opacity_from,
                opacity_start,
                ..
            } => {
                now < *start + HIGHLIGHT_EXPAND_MS
                    || (*opacity_from < 0.9999 && now < *opacity_start + HIGHLIGHT_EXPAND_MS)
            }
            HighlightState::Exiting { start, .. } => now < *start + HIGHLIGHT_EXIT_MS,
        }
    }

    pub fn tick(&mut self, now: f64) -> bool {
        self.promote(now);
        self.shrinking
            .retain(|(_, _, start)| now < *start + HIGHLIGHT_EXPAND_MS);
        for tz in &mut self.tile_zooms {
            if now >= tz.start + tz.duration() {
                tz.from = tz.to;
            }
        }
        self.tile_zooms
            .retain(|tz| tz.to > 0.0001 || now < tz.start + tz.duration());
        self.moving(now)
    }
}

pub const HOVER_REVEAL_DELAY_MS: f64 = 200.0;
pub const HOVER_REVEAL_ANIM_MS: f64 = 160.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum HoverRevealPhase {
    #[default]
    Hidden,
    Pending,
    Revealing,
    Revealed,
}

#[derive(Clone, Debug, PartialEq)]
pub struct HoverRevealSample {
    pub phase: HoverRevealPhase,
    pub target_id: Option<String>,
    pub reveal: f32,
}

#[derive(Clone, Debug, Default)]
enum HoverRevealState {
    #[default]
    Hidden,
    Pending {
        target_id: String,
        entered_at: f64,
    },
    Revealing {
        target_id: String,
        start: f64,
    },
    Revealed {
        target_id: String,
    },
}

#[derive(Clone, Debug, Default)]
pub struct HoverReveal {
    state: HoverRevealState,
    suppress: bool,
}

impl HoverReveal {
    pub fn active_id(&self) -> Option<&str> {
        match &self.state {
            HoverRevealState::Pending { target_id, .. }
            | HoverRevealState::Revealing { target_id, .. }
            | HoverRevealState::Revealed { target_id } => Some(target_id.as_str()),
            HoverRevealState::Hidden => None,
        }
    }

    fn promote(&mut self, now: f64) {
        if self.suppress {
            self.state = HoverRevealState::Hidden;
            return;
        }
        let next = match &self.state {
            HoverRevealState::Pending {
                target_id,
                entered_at,
            } if now >= *entered_at + HOVER_REVEAL_DELAY_MS => {
                let start = *entered_at + HOVER_REVEAL_DELAY_MS;
                if now >= start + HOVER_REVEAL_ANIM_MS {
                    Some(HoverRevealState::Revealed {
                        target_id: target_id.clone(),
                    })
                } else {
                    Some(HoverRevealState::Revealing {
                        target_id: target_id.clone(),
                        start,
                    })
                }
            }
            HoverRevealState::Revealing { target_id, start }
                if now >= *start + HOVER_REVEAL_ANIM_MS =>
            {
                Some(HoverRevealState::Revealed {
                    target_id: target_id.clone(),
                })
            }
            _ => None,
        };
        if let Some(state) = next {
            self.state = state;
        }
    }

    pub fn to(&mut self, id: &str, truncated: bool, suppress: bool, now: f64) {
        self.promote(now);
        self.suppress = suppress;
        if !truncated || suppress {
            self.exit(now);
            return;
        }
        if self.active_id() == Some(id) {
            return;
        }
        self.state = HoverRevealState::Pending {
            target_id: id.to_string(),
            entered_at: now,
        };
    }

    pub fn set_suppress(&mut self, suppress: bool, now: f64) {
        self.promote(now);
        self.suppress = suppress;
        if suppress {
            self.exit(now);
        }
    }

    pub fn exit(&mut self, _now: f64) {
        self.state = HoverRevealState::Hidden;
    }

    pub fn hide(&mut self) {
        self.state = HoverRevealState::Hidden;
    }

    pub fn pending_remaining_ms(&self, now: f64) -> Option<f64> {
        match &self.state {
            HoverRevealState::Pending { entered_at, .. } => {
                Some((*entered_at + HOVER_REVEAL_DELAY_MS - now).max(0.0))
            }
            _ => None,
        }
    }

    pub fn force_reveal_if_due(&mut self, now: f64, tolerance_ms: f64) -> bool {
        if self.suppress {
            self.state = HoverRevealState::Hidden;
            return false;
        }
        let tol = tolerance_ms.max(0.0);
        match &self.state {
            HoverRevealState::Pending {
                target_id,
                entered_at,
            } => {
                let reveal_at = *entered_at + HOVER_REVEAL_DELAY_MS;
                if now >= reveal_at {
                    if now >= reveal_at + HOVER_REVEAL_ANIM_MS {
                        self.state = HoverRevealState::Revealed {
                            target_id: target_id.clone(),
                        };
                    } else {
                        self.state = HoverRevealState::Revealing {
                            target_id: target_id.clone(),
                            start: reveal_at,
                        };
                    }
                    true
                } else if now + tol >= reveal_at {
                    self.state = HoverRevealState::Revealing {
                        target_id: target_id.clone(),
                        start: now,
                    };
                    true
                } else {
                    false
                }
            }
            _ => {
                self.promote(now);
                false
            }
        }
    }

    pub fn sample(&self, now: f64) -> HoverRevealSample {
        if self.suppress {
            return HoverRevealSample {
                phase: HoverRevealPhase::Hidden,
                target_id: None,
                reveal: 0.0,
            };
        }
        match &self.state {
            HoverRevealState::Hidden => HoverRevealSample {
                phase: HoverRevealPhase::Hidden,
                target_id: None,
                reveal: 0.0,
            },
            HoverRevealState::Pending {
                target_id,
                entered_at,
            } => {
                let reveal_at = *entered_at + HOVER_REVEAL_DELAY_MS;
                if now < reveal_at {
                    HoverRevealSample {
                        phase: HoverRevealPhase::Pending,
                        target_id: Some(target_id.clone()),
                        reveal: 0.0,
                    }
                } else if now < reveal_at + HOVER_REVEAL_ANIM_MS {
                    let u = ((now - reveal_at) / HOVER_REVEAL_ANIM_MS).clamp(0.0, 1.0) as f32;
                    HoverRevealSample {
                        phase: HoverRevealPhase::Revealing,
                        target_id: Some(target_id.clone()),
                        reveal: ease_out_quart(u),
                    }
                } else {
                    HoverRevealSample {
                        phase: HoverRevealPhase::Revealed,
                        target_id: Some(target_id.clone()),
                        reveal: 1.0,
                    }
                }
            }
            HoverRevealState::Revealing { target_id, start } => {
                if now >= *start + HOVER_REVEAL_ANIM_MS {
                    HoverRevealSample {
                        phase: HoverRevealPhase::Revealed,
                        target_id: Some(target_id.clone()),
                        reveal: 1.0,
                    }
                } else {
                    let u = ((now - *start) / HOVER_REVEAL_ANIM_MS).clamp(0.0, 1.0) as f32;
                    HoverRevealSample {
                        phase: HoverRevealPhase::Revealing,
                        target_id: Some(target_id.clone()),
                        reveal: ease_out_quart(u),
                    }
                }
            }
            HoverRevealState::Revealed { target_id } => HoverRevealSample {
                phase: HoverRevealPhase::Revealed,
                target_id: Some(target_id.clone()),
                reveal: 1.0,
            },
        }
    }

    pub fn tick(&mut self, now: f64) -> bool {
        self.promote(now);
        matches!(self.state, HoverRevealState::Revealing { .. })
    }
}

pub struct Motion {
    pub nodes: HashMap<String, Node>,
    pub hovered: Option<String>,
    pub pressed: Option<String>,
    pub landing: Option<Landing>,
    pub launching: Option<(String, f64)>,
    pub group: HashMap<String, Tween>,
    pub timer_running: bool,
    pub clock: Option<FrameClock>,
    pub toolbar: HashMap<usize, Tween>,
    pub toolbar_rotation: HashMap<usize, Tween>,
    pub toolbar_press: HashMap<usize, Tween>,
    pub search_focus: Tween,
    pub search_clear: Tween,
    pub status_alpha: Tween,
    pub scrollbar: Tween,
    pub highlight: DockHighlight,
    pub toolbar_highlight: DockHighlight,
    pub hover_reveal: HoverReveal,
}
impl Default for Motion {
    fn default() -> Self {
        Self {
            nodes: HashMap::default(),
            hovered: None,
            pressed: None,
            landing: None,
            launching: None,
            group: HashMap::default(),
            timer_running: false,
            clock: None,
            toolbar: HashMap::default(),
            toolbar_rotation: HashMap::default(),
            toolbar_press: HashMap::default(),
            search_focus: Tween::default(),
            search_clear: Tween::default(),
            status_alpha: Tween::default(),
            scrollbar: Tween::default(),
            highlight: DockHighlight::default(),
            toolbar_highlight: DockHighlight::without_tile_zoom(),
            hover_reveal: HoverReveal::default(),
        }
    }
}
impl Motion {
    pub fn search_clear_hover(&mut self, hovered: bool, now: f64) {
        self.search_clear
            .target(if hovered { 1. } else { 0. }, now, 180., EASE);
    }
    pub fn status_visible(&mut self, visible: bool, now: f64) {
        self.status_alpha
            .target(if visible { 1. } else { 0. }, now, 180., EASE);
    }
    pub fn toolbar_hover(&mut self, index: Option<usize>, now: f64) {
        self.toolbar_hover_count(index, 5, now);
    }
    pub fn toolbar_hover_count(&mut self, index: Option<usize>, count: usize, now: f64) {
        for i in 0..count {
            self.toolbar_rotation
                .entry(i)
                .or_insert_with(|| Tween::fixed(0.))
                .target(if index == Some(i) { 60. } else { 0. }, now, 600., LIFT);
            self.toolbar
                .entry(i)
                .or_insert_with(|| Tween::fixed(0.))
                .target(
                    if index == Some(i) { 1. } else { 0. },
                    now,
                    if index == Some(i) { 240. } else { 300. },
                    HOVER_FADE,
                );
        }
    }
    pub fn toolbar_press(&mut self, index: Option<usize>, count: usize, now: f64) {
        for i in 0..count {
            self.toolbar_press
                .entry(i)
                .or_insert_with(|| Tween::fixed(1.))
                .target(if index == Some(i) { 0.88 } else { 1. }, now, 140., LIFT);
        }
    }
    pub fn sync(&mut self, layout: &[(String, Point)], now: f64, animate: bool) {
        let had_any = !self.nodes.is_empty();
        for (id, p) in layout {
            let is_new = !self.nodes.contains_key(id);
            let node = self
                .nodes
                .entry(id.clone())
                .or_insert_with(|| {
                    let mut n = Node::new(*p);
                    if animate && had_any {
                        n.alpha = Tween::fixed(0.);
                    }
                    n
                });
            if animate {
                node.x.target(p[0], now, 260., MOVE);
                node.y.target(p[1], now, 260., MOVE);
                if is_new && had_any {
                    node.alpha.target(1., now, 180., EASE);
                } else {
                    node.alpha.target(1., now, 180., EASE);
                }
            } else {
                node.x = Tween::fixed(p[0]);
                node.y = Tween::fixed(p[1]);
                node.alpha = Tween::fixed(1.);
            }
        }
    }
    fn retarget(&mut self, now: f64) {
        for (id, node) in &mut self.nodes {
            let hovered = self.hovered.as_deref() == Some(id);
            let pressed = self.pressed.as_deref() == Some(id);
            node.hover.target(
                if hovered { 1. } else { 0. },
                now,
                if hovered { 90. } else { 180. },
                if hovered { LIFT } else { HOVER_FADE },
            );
            node.scale.target(
                if pressed {
                    0.97
                } else if hovered {
                    1.055
                } else {
                    1.
                },
                now,
                if pressed {
                    100.
                } else if hovered {
                    160.
                } else {
                    200.
                },
                LIFT,
            );
            node.lift.target(
                if hovered && !pressed { -1.5 } else { 0. },
                now,
                if hovered && !pressed { 160. } else { 200. },
                LIFT,
            );
        }
    }
    pub fn hover(&mut self, id: Option<String>, pointer: Point, now: f64) {
        self.hovered = id;
        if let Some(node) = self.hovered.as_ref().and_then(|id| self.nodes.get_mut(id)) {
            node.pointer = pointer;
        }
        self.retarget(now);
    }
    pub fn press(&mut self, id: Option<String>, now: f64) {
        self.pressed = id;
        self.retarget(now);
    }
    pub fn group_target(&mut self, id: Option<&str>, now: f64) {
        if let Some(id) = id {
            self.group
                .entry(id.into())
                .or_insert_with(|| Tween::fixed(0.));
        }
        for (key, tween) in &mut self.group {
            tween.target(
                if id == Some(key.as_str()) { 1. } else { 0. },
                now,
                if id == Some(key.as_str()) { 240. } else { 300. },
                HOVER_FADE,
            );
        }
    }
    pub fn group_alpha(&self, id: &str, now: f64) -> f32 {
        self.group.get(id).map_or(0., |t| t.sample(now))
    }
    pub fn launch(&mut self, id: String, now: f64) {
        self.launching = Some((id, now));
    }
    pub fn launch_finished(&mut self, _now: f64) {}
    pub fn launch_frame(&self, now: f64) -> Option<(&str, LaunchFrame)> {
        let (id, start) = self.launching.as_ref()?;
        let elapsed = now - *start;
        if elapsed < 0. || elapsed >= LAUNCH_DURATION_MS {
            return None;
        }
        let progress = (elapsed / LAUNCH_DURATION_MS).clamp(0., 1.) as f32;
        let scale_t = bezier(progress, LAUNCH_SCALE_CURVE);
        let fade_t = bezier(progress, LAUNCH_FADE_CURVE);
        Some((
            id.as_str(),
            LaunchFrame {
                progress,
                scale: 1.0 + (LAUNCH_MAX_SCALE - 1.0) * scale_t,
                alpha: (1.0 - fade_t).clamp(0.0, 1.0),
            },
        ))
    }
    pub fn visual(&self, id: &str, fallback: Point, now: f64) -> Visual {
        let launch = self
            .launch_frame(now)
            .filter(|(key, _)| *key == id)
            .map_or(0., |(_, f)| f.alpha);
        if let Some(n) = self.nodes.get(id) {
            Visual {
                position: [n.x.sample(now), n.y.sample(now)],
                hover: n.hover.sample(now),
                scale: n.scale.sample(now),
                lift: n.lift.sample(now),
                alpha: n.alpha.sample(now),
                pointer: n.pointer,
                launch,
            }
        } else {
            Visual {
                position: fallback,
                hover: 0.,
                scale: 1.,
                lift: 0.,
                alpha: 1.,
                pointer: fallback,
                launch,
            }
        }
    }
    pub fn dock_highlight_to(
        &mut self,
        id: &str,
        center: Point,
        suppress_expand: bool,
        now: f64,
    ) {
        self.highlight.to(id, center, suppress_expand, now);
    }
    pub fn dock_highlight_exit(&mut self, now: f64) {
        self.highlight.exit(now);
    }
    pub fn dock_highlight_hide(&mut self) {
        self.highlight.hide();
    }
    pub fn dock_highlight_sync(
        &mut self,
        id: &str,
        center: Point,
        suppress_expand: bool,
        now: f64,
    ) {
        self.highlight
            .sync_target_bounds(id, center, suppress_expand, now);
    }
    pub fn dock_highlight_set_suppress_expand(&mut self, suppress: bool, now: f64) {
        self.highlight.set_suppress_expand(suppress, now);
    }
    pub fn dock_highlight_active_target_id(&self) -> Option<&str> {
        self.highlight.active_target_id()
    }
    pub fn dock_highlight_sample(&self, now: f64) -> HighlightSample {
        self.highlight.sample(now)
    }
    pub fn dock_highlight_shrinking_expand(&self, id: &str, now: f64) -> f32 {
        self.highlight.shrinking_expand(id, now)
    }
    pub fn dock_highlight_shrinking_ids(&self) -> Vec<&str> {
        self.highlight.shrinking_ids().collect()
    }
    pub fn dock_highlight_tile_zoom_ids(&self) -> Vec<&str> {
        self.highlight.active_tile_zoom_ids().collect()
    }
    pub fn dock_highlight_tile_zoom(&self, id: &str, now: f64) -> f32 {
        self.highlight.tile_zoom(id, now)
    }
    pub fn toolbar_highlight_to(&mut self, id: &str, center: Point, now: f64) {
        self.toolbar_highlight.to(id, center, false, now);
    }
    pub fn toolbar_highlight_exit(&mut self, now: f64) {
        self.toolbar_highlight.exit(now);
    }
    pub fn toolbar_highlight_hide(&mut self) {
        self.toolbar_highlight.hide();
    }
    pub fn toolbar_highlight_sync(&mut self, id: &str, center: Point, now: f64) {
        self.toolbar_highlight
            .sync_target_bounds(id, center, false, now);
    }
    pub fn toolbar_highlight_active_target_id(&self) -> Option<&str> {
        self.toolbar_highlight.active_target_id()
    }
    pub fn toolbar_highlight_sample(&self, now: f64) -> HighlightSample {
        self.toolbar_highlight.sample(now)
    }
    pub fn hover_reveal_to(&mut self, id: &str, truncated: bool, suppress: bool, now: f64) {
        self.hover_reveal.to(id, truncated, suppress, now);
    }
    pub fn hover_reveal_exit(&mut self, now: f64) {
        self.hover_reveal.exit(now);
    }
    pub fn hover_reveal_hide(&mut self) {
        self.hover_reveal.hide();
    }
    pub fn hover_reveal_set_suppress(&mut self, suppress: bool, now: f64) {
        self.hover_reveal.set_suppress(suppress, now);
    }
    pub fn hover_reveal_sample(&self, now: f64) -> HoverRevealSample {
        self.hover_reveal.sample(now)
    }
    pub fn hover_reveal_active_id(&self) -> Option<&str> {
        self.hover_reveal.active_id()
    }
    pub fn hover_reveal_pending_remaining_ms(&self, now: f64) -> Option<f64> {
        self.hover_reveal.pending_remaining_ms(now)
    }
    pub fn hover_reveal_force_if_due(&mut self, now: f64, tolerance_ms: f64) -> bool {
        self.hover_reveal.force_reveal_if_due(now, tolerance_ms)
    }
    pub fn tick(&mut self, now: f64) -> bool {
        let highlight_active = self.highlight.tick(now);
        let toolbar_highlight_active = self.toolbar_highlight.tick(now);
        let reveal_active = self.hover_reveal.tick(now);
        if self.landing.as_ref().is_some_and(|l| now >= l.start + 260.) {
            self.landing = None;
        }
        if self
            .launching
            .as_ref()
            .is_some_and(|(_, start)| now >= *start + LAUNCH_DURATION_MS)
        {
            self.launching = None;
        }
        highlight_active
            || toolbar_highlight_active
            || reveal_active
            || self.landing.is_some()
            || self.launching.is_some()
            || self.nodes.values().any(|n| {
                [n.x, n.y, n.hover, n.scale, n.lift, n.alpha]
                    .iter()
                    .any(|t| t.moving(now))
            })
            || self.group.values().any(|t| t.moving(now))
            || self.toolbar.values().any(|t| t.moving(now))
            || self.toolbar_rotation.values().any(|t| t.moving(now))
            || self.toolbar_press.values().any(|t| t.moving(now))
            || self.search_focus.moving(now)
            || self.search_clear.moving(now)
            || self.status_alpha.moving(now)
            || self.scrollbar.moving(now)
    }
}
pub struct Drag {
    pub id: String,
    pub start: Point,
    pub pointer: Point,
    pub origin: Point,
    pub active: bool,
    pub preview: Vec<String>,
    pub target_group: Option<String>,
    pub scrolled: f64,
}
impl Drag {
    pub fn new(id: String, start: Point, origin: Point, preview: Vec<String>) -> Self {
        Self {
            id,
            start,
            pointer: start,
            origin,
            active: false,
            preview,
            target_group: None,
            scrolled: 0.,
        }
    }
    pub fn update(&mut self, p: Point) -> bool {
        self.pointer = p;
        if !self.active && (p[0] - self.start[0]).hypot(p[1] - self.start[1]) >= 4. {
            self.active = true;
        }
        self.active
    }
    pub fn point(&self) -> Point {
        [
            self.origin[0] + self.pointer[0] - self.start[0],
            self.origin[1] + self.pointer[1] - self.start[1],
        ]
    }
    pub fn reorder(&mut self, index: usize) -> bool {
        let Some(old) = self.preview.iter().position(|id| id == &self.id) else {
            return false;
        };
        let index = index.min(self.preview.len().saturating_sub(1));
        if old == index {
            return false;
        }
        let id = self.preview.remove(old);
        self.preview.insert(index, id);
        true
    }
}
pub fn nearest_slot(
    count: usize,
    columns: usize,
    cell: f32,
    row: f32,
    top: f32,
    scroll: f32,
    p: Point,
) -> Option<usize> {
    (0..count).min_by(|a, b| {
        let d = |i: usize| {
            let x = 16. + (i % columns) as f32 * cell + (cell - 6.) / 2.;
            let y = top + (i / columns) as f32 * row - scroll + (row - 4.) / 2.;
            (p[0] - x).powi(2) + (p[1] - y).powi(2)
        };
        d(*a).total_cmp(&d(*b))
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pacing_bypasses_measured_double_refresh_waits_then_retries() {
        use std::time::{Duration, Instant};
        let now = Instant::now();
        let mut pacing = FramePacing::new();
        assert!(pacing.can_flush(5., now, false));
        assert!(!pacing.can_flush(5.5, now, false));
        assert!(!pacing.record_flush(Duration::from_micros(8333), now, false));
        assert!(pacing.can_flush(5., now, false));
        assert!(pacing.record_flush(Duration::from_micros(16667), now, false));
        assert!(!pacing.can_flush(5., now + Duration::from_millis(999), false));
        assert!(pacing.can_flush(5., now + Duration::from_secs(1), false));
        assert!(!pacing.can_flush(4., now + Duration::from_secs(1), true));
        assert_eq!(pacing.budget(true), Duration::from_nanos(16_666_667));
        assert_eq!(pacing.budget(false).saturating_sub(Duration::from_millis(12)), Duration::ZERO);
    }
    #[test]
    fn toolbar_uses_original_rotation_and_returns_to_rest() {
        let mut motion = Motion::default();
        motion.toolbar_hover(Some(2), 0.);
        assert!(motion.tick(300.));
        assert_eq!(motion.toolbar_rotation[&2].sample(600.), 60.);
        assert_eq!(motion.toolbar_rotation[&1].sample(600.), 0.);
        assert!(!motion.tick(601.));
        motion.toolbar_hover(None, 700.);
        assert_eq!(motion.toolbar_rotation[&2].sample(1300.), 0.);
        assert!(!motion.tick(1301.));
    }
    #[test]
    fn scroll_retargets_without_jumping_and_clamps() {
        let mut s = SmoothScroll::default();
        s.bounds(250., 0.);
        s.by(72., 0.);
        let first = s.value(60.);
        assert!(first > 0. && first < 72.);
        let speed = s.state(60.).1;
        s.by(72., 60.);
        assert!((speed - s.state(60.).1).abs() < 0.001);
        assert!((first - s.value(60.)).abs() < 0.0001);
        assert_eq!(144., s.value(1000.));
        s.by(500., 1000.);
        assert_eq!(250., s.value(2000.));
        s.bounds(25., 2000.);
        assert_eq!(25., s.value(2000.));
    }
    #[test]
    fn drag_targets_follow_fractional_pixel_scrolling() {
        assert_eq!(
            nearest_slot(12, 4, 90., 90., 80., 45.5, [58., 165.]),
            Some(4)
        );
        assert_eq!(nearest_slot(12, 4, 90., 90., 80., 0., [58., 165.]), Some(0));
    }
    #[test]
    fn hover_and_press_use_old_dock_values_and_then_stop() {
        let mut m = Motion::default();
        m.sync(&[("a".into(), [16., 80.])], 0., false);
        m.hover(Some("a".into()), [30., 100.], 0.);
        assert!(m.tick(150.));
        let v = m.visual("a", [0.; 2], 300.);
        assert!((v.scale - 1.055).abs() < 0.0001);
        assert!((v.lift + 1.5).abs() < 0.0001);
        assert!(!m.tick(301.));
        m.press(Some("a".into()), 400.);
        assert!((m.visual("a", [0.; 2], 700.).scale - 0.97).abs() < 0.0001);
    }
    #[test]
    fn retargeting_never_jumps() {
        let mut t = Tween::fixed(0.);
        t.target(1., 0., 200., EASE);
        let before = t.sample(70.);
        t.target(0., 70., 200., EASE);
        assert!((before - t.sample(70.)).abs() < 0.0001);
        assert_eq!(t.sample(300.), 0.);
    }
    #[test]
    fn placeholder_prevents_stationary_pointer_reordering_back() {
        let mut d = Drag::new(
            "a".into(),
            [0.; 2],
            [0.; 2],
            vec!["a".into(), "b".into(), "c".into()],
        );
        assert!(!d.update([3.9, 0.]));
        assert!(d.update([4., 0.]));
        assert!(d.reorder(2));
        assert!(!d.reorder(2));
        assert_eq!(d.preview, vec!["b", "c", "a"]);
    }
    #[test]
    fn flipped_positions_settle_after_260_ms() {
        let mut m = Motion::default();
        m.sync(&[("a".into(), [16., 80.])], 0., false);
        m.sync(&[("a".into(), [106., 80.])], 10., true);
        assert_eq!(m.visual("a", [0.; 2], 10.).position, [16., 80.]);
        assert_eq!(m.visual("a", [0.; 2], 270.).position, [106., 80.]);
        assert!(!m.tick(271.));
    }
    #[test]
    fn bezier_has_exact_endpoints() {
        assert_eq!(bezier(0., LIFT), 0.);
        assert_eq!(bezier(1., LIFT), 1.);
        assert!(bezier(0.5, LIFT) > 0.8);
    }
    #[test]
    fn low_power_scroll_and_animation_stay_at_least_60hz() {
        let _ui = crate::native_ui_test_lock();
        struct Reset(bool);
        impl Drop for Reset {
            fn drop(&mut self) {
                set_low_power(self.0);
            }
        }
        let _reset = Reset(low_power());
        set_low_power(true);
        assert!(frame_interval_ms() <= 16);
        set_low_power(false);
        assert_eq!(frame_interval_ms(), 10);
    }
    #[test]
    fn low_power_step_pending_vsync_targets_60hz_without_blocking() {
        let _ui = crate::native_ui_test_lock();
        struct Reset(bool);
        impl Drop for Reset {
            fn drop(&mut self) {
                clear_pending_vsync();
                set_low_power(self.0);
                unsafe {
                    use windows_sys::Win32::UI::WindowsAndMessaging::*;
                    let mut msg: MSG = std::mem::zeroed();
                    while PeekMessageW(&mut msg, std::ptr::null_mut(), VSYNC_FRAME, VSYNC_FRAME, PM_REMOVE) != 0 {}
                }
            }
        }
        let _reset = Reset(low_power());
        clear_pending_vsync();
        set_low_power(true);

        let start = std::time::Instant::now();
        let mut queued = false;
        unsafe {
            pace_vsync(std::ptr::null_mut(), start, &mut queued, VSYNC_FRAME);
            assert!(queued);
            let handle = step_pending_vsync(start);
            assert!(handle.is_some());
            assert!(start.elapsed() < std::time::Duration::from_millis(12));

            let mut handle = step_pending_vsync(start);
            assert!(handle.is_some());

            for _ in 0..5 {
                let Some(h) = handle else {
                    break;
                };
                windows_sys::Win32::System::Threading::WaitForSingleObject(h, 100);
                handle = step_pending_vsync(start);
            }
            assert!(handle.is_none());
            assert!(start.elapsed() >= std::time::Duration::from_millis(15));
        }
    }
    #[test]
    fn launch_scales_to_two_x_and_fades_along_curves() {
        let mut m = Motion::default();
        m.launch("app".into(), 100.);

        let (_, start) = m.launch_frame(100.).expect("frame at start");
        assert!((start.scale - 1.0).abs() < 0.0001);
        assert!((start.alpha - 1.0).abs() < 0.0001);

        let mid_time = 100. + LAUNCH_DURATION_MS * 0.5;
        let (_, mid) = m.launch_frame(mid_time).expect("frame at midpoint");
        assert!(mid.scale > 1.5 && mid.scale < LAUNCH_MAX_SCALE);
        assert!(mid.alpha > 0.0 && mid.alpha < 1.0);
        assert!(m.tick(mid_time));

        let (_, near_end) = m
            .launch_frame(100. + LAUNCH_DURATION_MS - 0.1)
            .expect("frame just before completion");
        assert!(near_end.scale > 1.98 && near_end.scale <= LAUNCH_MAX_SCALE);
        assert!(near_end.alpha < 0.02 && near_end.alpha >= 0.0);

        let end_time = 100. + LAUNCH_DURATION_MS;
        assert!(m.launch_frame(end_time).is_none());
        assert!(!m.tick(end_time));
        assert!(m.launching.is_none());
    }
    #[test]
    fn stale_frame_queued_recovers_when_posted_frame_is_dropped() {
        let _ui = crate::native_ui_test_lock();
        use windows_sys::Win32::UI::WindowsAndMessaging::*;

        struct Guard(windows_sys::Win32::Foundation::HWND, bool);
        impl Drop for Guard {
            fn drop(&mut self) {
                clear_pending_vsync();
                set_low_power(self.1);
                unsafe {
                    if !self.0.is_null() {
                        let mut msg: MSG = std::mem::zeroed();
                        while PeekMessageW(&mut msg, self.0, VSYNC_FRAME, VSYNC_FRAME, PM_REMOVE) != 0 {}
                        DestroyWindow(self.0);
                    }
                }
            }
        }

        clear_pending_vsync();
        let prev_low = low_power();
        set_low_power(true);

        unsafe {
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                crate::model::wide("Static").as_ptr(),
                crate::model::wide("Lumen stale frame test").as_ptr(),
                WS_POPUP,
                0,
                0,
                10,
                10,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            );
            assert!(!hwnd.is_null());
            let _guard = Guard(hwnd, prev_low);

            let start = std::time::Instant::now();
            let mut queued = false;
            pace_vsync(hwnd, start, &mut queued, VSYNC_FRAME);
            assert!(queued);
            assert!(is_frame_in_flight(hwnd, VSYNC_FRAME));
            assert!(!reclaim_stale_frame(hwnd, VSYNC_FRAME, &mut queued));
            assert!(queued);

            flush_pending_vsync(start);
            assert!(is_frame_in_flight(hwnd, VSYNC_FRAME));
            assert!(!reclaim_stale_frame(hwnd, VSYNC_FRAME, &mut queued));
            assert!(queued);

            // Simulate a dropped VSYNC_FRAME (e.g. skipped during a re-entrant modal loop).
            let mut msg: MSG = std::mem::zeroed();
            assert_ne!(PeekMessageW(&mut msg, hwnd, VSYNC_FRAME, VSYNC_FRAME, PM_REMOVE), 0);
            assert!(!is_frame_in_flight(hwnd, VSYNC_FRAME));
            assert!(reclaim_stale_frame(hwnd, VSYNC_FRAME, &mut queued));
            assert!(!queued);
        }
    }

    #[test]
    fn dock_highlight_entry_hermite_glide_and_zero_dwell_expand() {
        let mut m = Motion::default();
        assert_eq!(m.dock_highlight_active_target_id(), None);
        assert_eq!(m.dock_highlight_sample(0.).phase, HighlightPhase::Hidden);
        assert!(!m.tick(0.));

        // Enter tile A over 105 ms.
        m.dock_highlight_to("a", [100., 200.], false, 0.);
        assert_eq!(m.dock_highlight_active_target_id(), Some("a"));
        let s0 = m.dock_highlight_sample(0.);
        assert_eq!(s0.phase, HighlightPhase::Entering);
        assert!(s0.visible);
        assert!((s0.squeeze - 0.95).abs() < 1e-5);
        assert!(s0.expand.abs() < 1e-5);
        assert!(s0.opacity.abs() < 1e-5);
        assert!(m.tick(50.));

        let s_settled = m.dock_highlight_sample(105.);
        assert_eq!(s_settled.phase, HighlightPhase::Settled);
        assert!((s_settled.squeeze - 1.0).abs() < 1e-5);
        assert!((s_settled.expand - 1.0).abs() < 1e-5);
        assert!((s_settled.opacity - 1.0).abs() < 1e-5);
        assert!(!m.tick(220.));

        // Glide A [100, 200] -> B [200, 200] at t=200.
        m.dock_highlight_to("b", [200., 200.], false, 200.);
        assert_eq!(m.dock_highlight_active_target_id(), Some("b"));

        // 17 ms (u = 0.085): ease_out_cubic(0.085) ~= 23.395% of 100 DIP = 123.395.
        let s17 = m.dock_highlight_sample(217.);
        assert_eq!(s17.phase, HighlightPhase::Gliding);
        assert!(
            (s17.center[0] - (100.0 + 100.0 * (1.0 - (1.0 - 0.085_f32).powi(3)))).abs() < 0.01,
            "at 17 ms: {}",
            s17.center[0]
        );
        assert!((s17.opacity - 1.0).abs() < 1e-5);
        assert!(s17.expand.abs() < 1e-5);

        // 50 ms (u = 0.25): ease_out_cubic(0.25) = 57.8125% of 100 DIP = 157.8125.
        let s50 = m.dock_highlight_sample(250.);
        assert_eq!(s50.phase, HighlightPhase::Gliding);
        assert!(
            (s50.center[0] - (100.0 + 100.0 * (1.0 - 0.75_f32.powi(3)))).abs() < 0.01,
            "at 50 ms: {}",
            s50.center[0]
        );
        assert!(s50.squeeze < 1.0 && s50.squeeze >= 0.95);

        // 100 ms: squeezed to 0.95 and still gliding (expand == 0.0).
        let s100 = m.dock_highlight_sample(300.);
        assert!((s100.squeeze - 0.95).abs() < 1e-5);
        assert!(s100.expand.abs() < 1e-5);

        // 200 ms (t=400): arrives at B and begins Expanding with zero dwell delay.
        let s200 = m.dock_highlight_sample(400.);
        assert_eq!(s200.phase, HighlightPhase::Expanding);
        assert!((s200.center[0] - 200.).abs() < 1e-4);
        assert!((s200.center[1] - 200.).abs() < 1e-4);
        assert!(s200.velocity[0].abs() < 1e-5);
        assert!((s200.squeeze - 0.95).abs() < 1e-5);
        assert!(s200.expand.abs() < 1e-5);
        assert!((s200.opacity - 1.0).abs() < 1e-5);
        assert!(m.tick(400.));

        // Mid-expansion (252.5 ms -> t=452.5): ease_out_quart(0.5) == 0.9375.
        let s252 = m.dock_highlight_sample(452.5);
        assert!((s252.expand - 0.9375).abs() < 1e-4);
        assert!((s252.squeeze - 0.996875).abs() < 1e-4);

        // 305 ms (t=505): settled completely; tick stops scheduling.
        let s305 = m.dock_highlight_sample(505.);
        assert_eq!(s305.phase, HighlightPhase::Settled);
        assert!((s305.squeeze - 1.0).abs() < 1e-5);
        assert!((s305.expand - 1.0).abs() < 1e-5);
        assert!((s305.opacity - 1.0).abs() < 1e-5);
        assert!(!m.tick(505.));
    }

    #[test]
    fn dock_highlight_same_direction_retarget_velocity_continuity_and_short_hop_no_overshoot() {
        let mut m = Motion::default();
        m.dock_highlight_to("a", [100., 100.], false, 0.);
        m.tick(105.);

        // Start glide toward B [200, 100] at t=200.
        m.dock_highlight_to("b", [200., 100.], false, 200.);
        let eps = 0.001;
        let t_retarget = 280.;
        let before = m.dock_highlight_sample(t_retarget - eps);

        // Far same-direction retarget to C [450, 100]: forward velocity preserved continuously.
        m.dock_highlight_to("c", [450., 100.], false, t_retarget);
        let after = m.dock_highlight_sample(t_retarget + eps);
        assert!((after.center[0] - before.center[0]).abs() < 0.01);
        assert!(
            (after.velocity[0] - before.velocity[0]).abs() < 0.01,
            "before_vx={}, after_vx={}",
            before.velocity[0],
            after.velocity[0]
        );
        assert!(after.squeeze <= 0.9501);
        assert!(after.expand.abs() < 1e-5);
        assert!((after.opacity - 1.0).abs() < 1e-5);

        // Rapid fly-by continues squeezed and full opacity.
        m.dock_highlight_to("d", [700., 100.], false, 340.);
        let fly = m.dock_highlight_sample(341.);
        assert_eq!(fly.phase, HighlightPhase::Gliding);
        assert!((fly.squeeze - 0.95).abs() < 1e-4);
        assert!((fly.opacity - 1.0).abs() < 1e-5);

        // Short-hop retarget in same direction: |v0| clamped to 3*|delta|/T so never overshoots.
        let mut short = Motion::default();
        short.dock_highlight_to("a", [0., 100.], false, 0.);
        short.tick(105.);
        short.dock_highlight_to("far", [400., 100.], false, 200.);
        let at_mid = short.dock_highlight_sample(290.);
        let near_dest = at_mid.center[0] + 15.0; // tiny hop forward while moving fast
        short.dock_highlight_to("near", [near_dest, 100.], false, 290.);
        let right_after = short.dock_highlight_sample(290.);
        let max_v = 3.0 * 15.0 / (HIGHLIGHT_GLIDE_MS as f32);
        assert!((right_after.center[0] - at_mid.center[0]).abs() < 1e-4);
        assert!(right_after.velocity[0] <= max_v + 1e-4);
        for step in 0..=200 {
            let s = short.dock_highlight_sample(290. + step as f64);
            assert!(
                s.center[0] >= at_mid.center[0] - 1e-3 && s.center[0] <= near_dest + 1e-3,
                "overshoot at step {}: x={} (range [{}..{}])",
                step,
                s.center[0],
                at_mid.center[0],
                near_dest
            );
        }
        let landed = short.dock_highlight_sample(490.);
        assert!((landed.center[0] - near_dest).abs() < 1e-4);
    }

    #[test]
    fn dock_highlight_reversal_and_perpendicular_turn_ease_without_kick() {
        let mut m = Motion::default();
        m.dock_highlight_to("a", [100., 100.], false, 0.);
        m.tick(105.);
        m.dock_highlight_to("b", [300., 100.], false, 200.);
        let mid = m.dock_highlight_sample(290.);
        assert!(mid.velocity[0] > 0.5);

        // Reverse X and turn perpendicularly on Y simultaneously.
        m.dock_highlight_to("c", [100., 250.], false, 290.);
        let start = m.dock_highlight_sample(290.);
        assert!((start.center[0] - mid.center[0]).abs() < 1e-4);
        assert!(start.velocity[0].abs() < 1e-5);
        assert!(start.velocity[1].abs() < 1e-5);
        for step in 0..=200 {
            let s = m.dock_highlight_sample(290. + step as f64);
            assert!(s.center[0] <= mid.center[0] + 1e-3 && s.center[0] >= 100. - 1e-3);
            assert!(s.center[1] >= 100. - 1e-3 && s.center[1] <= 250. + 1e-3);
        }
        let end = m.dock_highlight_sample(490.);
        assert!((end.center[0] - 100.).abs() < 1e-4);
        assert!((end.center[1] - 250.).abs() < 1e-4);
    }

    #[test]
    fn dock_highlight_opacity_continuity_exit_and_mid_exit_reentry() {
        // 1. Retargeting mid-Entering carries opacity_from -> 1.0 continuously during Gliding.
        let mut m = Motion::default();
        m.dock_highlight_to("a", [100., 100.], false, 0.);
        let enter_mid = m.dock_highlight_sample(40.);
        assert!(enter_mid.opacity > 0.2 && enter_mid.opacity < 0.95);
        m.dock_highlight_to("b", [220., 100.], false, 40.);
        let glide_start = m.dock_highlight_sample(40.);
        assert_eq!(glide_start.phase, HighlightPhase::Gliding);
        assert!((glide_start.opacity - enter_mid.opacity).abs() < 1e-4);
        assert!((m.dock_highlight_sample(145.).opacity - 1.0).abs() < 1e-4);

        // 2. Exit freezes position and fades over 140 ms; active_target_id is immediately None.
        m.tick(400.);
        let settled = m.dock_highlight_sample(400.);
        assert_eq!(settled.phase, HighlightPhase::Settled);
        m.dock_highlight_exit(400.);
        assert_eq!(m.dock_highlight_active_target_id(), None);
        let exit_mid = m.dock_highlight_sample(470.);
        assert_eq!(exit_mid.phase, HighlightPhase::Exiting);
        assert_eq!(exit_mid.center, [220., 100.]);
        assert!((exit_mid.opacity - 0.5).abs() < 1e-4);
        assert!((exit_mid.squeeze - 0.975).abs() < 1e-4);

        // 3. Mid-exit re-entry onto the SAME tile continues smoothly from current visual state.
        m.dock_highlight_to("b", [220., 100.], false, 470.);
        assert_eq!(m.dock_highlight_active_target_id(), Some("b"));
        let reentry_same = m.dock_highlight_sample(470.);
        assert_eq!(reentry_same.phase, HighlightPhase::Entering);
        assert!((reentry_same.opacity - exit_mid.opacity).abs() < 1e-4);
        assert!((reentry_same.squeeze - exit_mid.squeeze).abs() < 1e-4);
        assert!((reentry_same.expand - exit_mid.expand).abs() < 1e-4);
        assert_eq!(m.dock_highlight_sample(575.).phase, HighlightPhase::Settled);

        // 4. Mid-exit re-entry onto a DIFFERENT tile glides smoothly from cur_pos with cur_opacity -> 1.0.
        m.dock_highlight_exit(600.);
        let exit2 = m.dock_highlight_sample(670.);
        m.dock_highlight_to("c", [350., 100.], false, 670.);
        let reentry_diff = m.dock_highlight_sample(670.);
        assert_eq!(reentry_diff.phase, HighlightPhase::Gliding);
        assert_eq!(reentry_diff.center, exit2.center);
        assert!((reentry_diff.opacity - exit2.opacity).abs() < 1e-4);
        assert!((reentry_diff.squeeze - exit2.squeeze).abs() < 1e-4);
        assert!(reentry_diff.velocity[0] > 0.0);
        assert!(reentry_diff.velocity[1].abs() < 1e-5);
        assert!((m.dock_highlight_sample(775.).opacity - 1.0).abs() < 1e-4);
        assert_eq!(m.dock_highlight_sample(975.).phase, HighlightPhase::Settled);

        // Full exit completes to Hidden at 140 ms; tile zoom shrink finishes at 220 ms.
        m.dock_highlight_exit(1000.);
        assert!(m.tick(1139.));
        assert_eq!(m.dock_highlight_sample(1140.).phase, HighlightPhase::Hidden);
        assert!(!m.tick(1220.));
    }

    #[test]
    fn dock_highlight_multi_tile_shrinking_and_resumption() {
        let mut m = Motion::default();
        m.dock_highlight_to("a", [100., 100.], false, 0.);
        m.tick(105.);

        // Leave A while settled -> A shrinks over 105 ms.
        m.dock_highlight_to("b", [200., 100.], false, 200.);
        assert!((m.dock_highlight_shrinking_expand("a", 200.) - 1.0).abs() < 1e-4);
        assert_eq!(m.dock_highlight_shrinking_ids(), vec!["a"]);

        // Arrive at B (t=400), expand halfway (t=452.5), then leave B for C -> both A and B shrink smoothly.
        m.tick(452.5);
        let b_mid = m.dock_highlight_sample(452.5).expand;
        assert!((b_mid - 0.9375).abs() < 1e-4);
        m.dock_highlight_to("c", [300., 100.], false, 452.5);
        assert!((m.dock_highlight_shrinking_expand("b", 452.5) - 0.9375).abs() < 1e-4);

        // A -> B -> A within 105 ms: A remains shrinking cleanly while gliding back (no snap).
        let mut m2 = Motion::default();
        m2.dock_highlight_to("a", [100., 100.], false, 0.);
        m2.tick(105.);
        m2.dock_highlight_to("b", [200., 100.], false, 200.);
        let a_at_240 = m2.dock_highlight_shrinking_expand("a", 240.);
        assert!(a_at_240 > 0.5 && a_at_240 < 0.8);
        m2.dock_highlight_to("a", [100., 100.], false, 240.);
        assert!((m2.dock_highlight_shrinking_expand("a", 240.) - a_at_240).abs() < 1e-4);
        assert!(m2.tick(304.));
        assert!(m2.tick(305.)); // still gliding back to A
        assert!(m2.dock_highlight_shrinking_ids().is_empty());

        // A -> exit -> A within 105 ms: resumes expansion smoothly from current expand.
        let mut m3 = Motion::default();
        m3.dock_highlight_to("a", [100., 100.], false, 0.);
        m3.tick(105.);
        m3.dock_highlight_exit(200.);
        let a_exit_40 = m3.dock_highlight_shrinking_expand("a", 240.);
        m3.dock_highlight_to("a", [100., 100.], false, 240.);
        assert!(m3.dock_highlight_shrinking_ids().is_empty());
        assert!((m3.dock_highlight_sample(240.).expand - a_exit_40).abs() < 1e-4);
    }

    #[test]
    fn dock_highlight_suppress_expand_and_sync_and_hide() {
        let mut m = Motion::default();
        // Settled tile does NOT collapse when suppress_expand becomes true.
        m.dock_highlight_to("a", [100., 100.], false, 0.);
        m.tick(105.);
        m.dock_highlight_set_suppress_expand(true, 120.);
        let settled = m.dock_highlight_sample(120.);
        assert_eq!(settled.phase, HighlightPhase::Settled);
        assert!((settled.expand - 1.0).abs() < 1e-5);
        assert!((settled.squeeze - 1.0).abs() < 1e-5);

        // Gliding while suppressed holds squeeze=0.95, expand=0.0 upon arrival.
        m.dock_highlight_to("b", [200., 100.], true, 150.);
        let arrived_suppressed = m.dock_highlight_sample(360.);
        assert_eq!(arrived_suppressed.phase, HighlightPhase::Gliding);
        assert_eq!(arrived_suppressed.center, [200., 100.]);
        assert!((arrived_suppressed.squeeze - 0.95).abs() < 1e-5);
        assert!(arrived_suppressed.expand.abs() < 1e-5);
        assert!(!m.tick(370.));

        // Scroll ends -> suppress_expand flips false -> immediately starts Expanding with zero dwell delay.
        m.dock_highlight_set_suppress_expand(false, 400.);
        let start_expand = m.dock_highlight_sample(400.);
        assert_eq!(start_expand.phase, HighlightPhase::Expanding);
        assert!(start_expand.expand.abs() < 1e-5);
        assert!(m.tick(450.));
        let mid_expand = m.dock_highlight_sample(452.5);
        assert!((mid_expand.expand - 0.9375).abs() < 1e-4);
        assert_eq!(m.dock_highlight_sample(505.).phase, HighlightPhase::Settled);
        assert!(!m.tick(620.));

        // Sync updates content-space center without restarting animation.
        m.dock_highlight_sync("b", [210., 135.], false, 510.);
        let synced = m.dock_highlight_sample(510.);
        assert_eq!(synced.phase, HighlightPhase::Settled);
        assert_eq!(synced.center, [210., 135.]);

        // Hide clears immediately.
        m.dock_highlight_hide();
        assert_eq!(m.dock_highlight_active_target_id(), None);
        assert_eq!(m.dock_highlight_sample(510.).phase, HighlightPhase::Hidden);
        assert!(!m.tick(510.));
    }

    #[test]
    fn hover_reveal_delay_coalesce_cancel_suppress_and_jitter_tolerance() {
        let mut m = Motion::default();
        assert_eq!(m.hover_reveal_active_id(), None);
        assert_eq!(m.hover_reveal_pending_remaining_ms(0.0), None);
        let hidden = m.hover_reveal_sample(0.0);
        assert_eq!(hidden.phase, HoverRevealPhase::Hidden);
        assert_eq!(hidden.target_id, None);
        assert_eq!(hidden.reveal, 0.0);
        assert!(!m.tick(0.0));

        // 1. Non-truncated item never enters Pending.
        m.hover_reveal_to("short", false, false, 10.0);
        assert_eq!(m.hover_reveal_active_id(), None);
        assert_eq!(m.hover_reveal_sample(300.0).phase, HoverRevealPhase::Hidden);

        // 2. Truncated item stays Pending for 0..200 ms, tick() returns false during Pending.
        m.hover_reveal_to("long_a", true, false, 100.0);
        assert_eq!(m.hover_reveal_active_id(), Some("long_a"));
        assert_eq!(m.hover_reveal_pending_remaining_ms(100.0), Some(200.0));
        assert_eq!(m.hover_reveal_pending_remaining_ms(250.0), Some(50.0));
        for t in [100.0, 150.0, 299.9] {
            let s = m.hover_reveal_sample(t);
            assert_eq!(s.phase, HoverRevealPhase::Pending);
            assert_eq!(s.target_id.as_deref(), Some("long_a"));
            assert_eq!(s.reveal, 0.0);
            assert!(!m.tick(t), "tick() must return false while Pending at t={t}");
        }

        // Coalescing on same ID does NOT reset entered_at.
        m.hover_reveal_to("long_a", true, false, 260.0);
        assert_eq!(m.hover_reveal_pending_remaining_ms(260.0), Some(40.0));
        assert_eq!(m.hover_reveal_sample(299.0).phase, HoverRevealPhase::Pending);

        // 3. At t=300 (dt=200 ms) promotes to Revealing; animates 200..360 ms, then settles to Revealed.
        assert!(m.tick(300.0));
        assert_eq!(m.hover_reveal_pending_remaining_ms(300.0), None);
        let s_start = m.hover_reveal_sample(300.0);
        assert_eq!(s_start.phase, HoverRevealPhase::Revealing);
        assert!((s_start.reveal - 0.0).abs() < 1e-6);

        assert!(m.tick(380.0)); // 50% of 160 ms -> ease_out_quart(0.5) = 0.9375
        let s_mid = m.hover_reveal_sample(380.0);
        assert_eq!(s_mid.phase, HoverRevealPhase::Revealing);
        assert!((s_mid.reveal - 0.9375).abs() < 1e-5);

        // Coalescing on same ID while Revealing/Revealed does not restart.
        m.hover_reveal_to("long_a", true, false, 380.0);
        assert!((m.hover_reveal_sample(380.0).reveal - 0.9375).abs() < 1e-5);

        // At t=460 (200 + 160 ms): settles to Revealed, tick() returns false.
        assert!(!m.tick(460.0));
        let s_settled = m.hover_reveal_sample(460.0);
        assert_eq!(s_settled.phase, HoverRevealPhase::Revealed);
        assert_eq!(s_settled.target_id.as_deref(), Some("long_a"));
        assert!((s_settled.reveal - 1.0).abs() < 1e-6);
        assert!(!m.tick(1000.0));

        // 4. Target change immediately drops prior reveal and starts fresh 200 ms Pending.
        m.hover_reveal_to("long_b", true, false, 500.0);
        assert_eq!(m.hover_reveal_active_id(), Some("long_b"));
        assert_eq!(m.hover_reveal_pending_remaining_ms(500.0), Some(200.0));
        let s_b = m.hover_reveal_sample(500.0);
        assert_eq!(s_b.phase, HoverRevealPhase::Pending);
        assert_eq!(s_b.target_id.as_deref(), Some("long_b"));
        assert_eq!(s_b.reveal, 0.0);

        // 5. Exit and Hide drop immediately.
        m.hover_reveal_exit(550.0);
        assert_eq!(m.hover_reveal_active_id(), None);
        assert_eq!(m.hover_reveal_sample(550.0).phase, HoverRevealPhase::Hidden);

        // 6. Suppress drops active/revealed state immediately and blocks new Pending.
        m.hover_reveal_to("long_a", true, false, 600.0);
        assert!(!m.tick(799.0));
        assert!(m.tick(800.0));
        assert!(!m.tick(960.0));
        assert_eq!(m.hover_reveal_sample(960.0).phase, HoverRevealPhase::Revealed);
        m.hover_reveal_set_suppress(true, 970.0);
        assert_eq!(m.hover_reveal_active_id(), None);
        assert_eq!(m.hover_reveal_sample(970.0).phase, HoverRevealPhase::Hidden);
        m.hover_reveal_to("long_a", true, true, 980.0);
        assert_eq!(m.hover_reveal_active_id(), None);
        m.hover_reveal_set_suppress(false, 990.0);

        // 7. force_reveal_if_due handles ~15.6ms Windows timer jitter tolerance.
        m.hover_reveal_to("long_c", true, false, 1000.0);
        assert!(!m.hover_reveal_force_if_due(1187.0, 12.0)); // 13 ms left > 12 ms tolerance
        assert_eq!(m.hover_reveal_sample(1187.0).phase, HoverRevealPhase::Pending);
        assert!(m.hover_reveal_force_if_due(1189.0, 12.0)); // 11 ms left <= 12 ms tolerance
        let s_forced = m.hover_reveal_sample(1189.0);
        assert_eq!(s_forced.phase, HoverRevealPhase::Revealing);
        assert!((s_forced.reveal - 0.0).abs() < 1e-6);
        assert!(m.tick(1269.0)); // 80 ms after 1189 -> still Revealing
        assert!(!m.tick(1349.0)); // 160 ms after 1189 -> settled
        assert_eq!(m.hover_reveal_sample(1349.0).phase, HoverRevealPhase::Revealed);

        // 8. Calling hover_reveal_hide clears immediately and DockHighlight remains independent.
        m.hover_reveal_to("long_d", true, false, 2000.0);
        m.hover_reveal_hide();
        assert_eq!(m.hover_reveal_active_id(), None);
        m.dock_highlight_to("long_d", [100.0, 100.0], false, 2000.0);
        assert_eq!(m.dock_highlight_active_target_id(), Some("long_d"));
        assert!(m.tick(2050.0));
        assert_eq!(m.hover_reveal_sample(2050.0).phase, HoverRevealPhase::Hidden);
    }

    #[test]
    fn dock_highlight_without_tile_zoom_tracks_no_shrinking_or_zooms() {
        let default_hl = DockHighlight::default();
        assert!(default_hl.track_tile_zoom);

        let mut hl = DockHighlight::without_tile_zoom();
        assert!(!hl.track_tile_zoom);

        hl.to("a", [100.0, 36.0], false, 0.0);
        assert!(hl.shrinking.is_empty());
        assert!(hl.tile_zooms.is_empty());
        assert!(hl.tick(50.0));

        hl.to("b", [139.0, 36.0], false, 120.0);
        assert!(hl.shrinking.is_empty());
        assert!(hl.tile_zooms.is_empty());

        hl.set_suppress_expand(true, 150.0);
        hl.set_suppress_expand(false, 160.0);
        assert!(hl.shrinking.is_empty());
        assert!(hl.tile_zooms.is_empty());

        hl.exit(400.0);
        assert!(hl.shrinking.is_empty());
        assert!(hl.tile_zooms.is_empty());

        // Same-target exit re-entry must preserve visual continuity without touching shrinking/tile_zooms.
        let mid_exit = hl.sample(470.0);
        hl.to("b", [139.0, 36.0], false, 470.0);
        assert!(hl.shrinking.is_empty());
        assert!(hl.tile_zooms.is_empty());
        let reentered = hl.sample(470.0);
        assert_eq!(reentered.phase, HighlightPhase::Entering);
        assert!((reentered.opacity - mid_exit.opacity).abs() < 1e-4);
        assert!((reentered.squeeze - mid_exit.squeeze).abs() < 1e-4);
        assert!((reentered.expand - mid_exit.expand).abs() < 1e-4);

        // Exit completes cleanly at HIGHLIGHT_EXIT_MS (140 ms) without trailing 220 ms tile zoom.
        hl.tick(600.0);
        hl.exit(600.0);
        assert!(hl.tick(739.0));
        assert_eq!(hl.sample(740.0).phase, HighlightPhase::Hidden);
        assert!(!hl.tick(740.0));
        assert!(hl.shrinking.is_empty());
        assert!(hl.tile_zooms.is_empty());
    }

    #[test]
    fn motion_toolbar_highlight_enter_glide_retarget_exit_sync_and_hide() {
        let mut m = Motion::default();
        assert!(m.highlight.track_tile_zoom);
        assert!(!m.toolbar_highlight.track_tile_zoom);
        assert_eq!(m.toolbar_highlight_active_target_id(), None);
        assert_eq!(m.toolbar_highlight_sample(0.0).phase, HighlightPhase::Hidden);
        assert!(!m.tick(0.0));

        // 1. Enter over 105 ms.
        m.toolbar_highlight_to("__apps", [200.0, 36.0], 0.0);
        assert_eq!(m.toolbar_highlight_active_target_id(), Some("__apps"));
        let s0 = m.toolbar_highlight_sample(0.0);
        assert_eq!(s0.phase, HighlightPhase::Entering);
        assert!(s0.visible);
        assert!((s0.squeeze - HIGHLIGHT_SQUEEZE).abs() < 1e-5);
        assert!(s0.opacity.abs() < 1e-5);
        assert!(m.tick(50.0));
        assert_eq!(m.toolbar_highlight_sample(105.0).phase, HighlightPhase::Settled);
        assert!(!m.tick(105.0));

        // 2. Glide to another toolbar button.
        m.toolbar_highlight_to("widget:calendar", [239.0, 36.0], 200.0);
        assert_eq!(m.toolbar_highlight_active_target_id(), Some("widget:calendar"));
        let s_mid = m.toolbar_highlight_sample(250.0);
        assert_eq!(s_mid.phase, HighlightPhase::Gliding);
        assert!(s_mid.center[0] > 200.0 && s_mid.center[0] < 239.0);
        assert!(s_mid.velocity[0] > 0.0);
        assert!(m.tick(250.0));

        // 3. Mid-glide retarget preserves position and positive velocity continuously.
        let before = m.toolbar_highlight_sample(280.0);
        m.toolbar_highlight_to("__settings", [356.0, 36.0], 280.0);
        let after = m.toolbar_highlight_sample(280.0);
        assert_eq!(after.phase, HighlightPhase::Gliding);
        assert!((after.center[0] - before.center[0]).abs() < 1e-4);
        assert!((after.velocity[0] - before.velocity[0]).abs() < 1e-4);
        assert!(m.toolbar_highlight.shrinking.is_empty());
        assert!(m.toolbar_highlight.tile_zooms.is_empty());

        // Settle at __settings (280 + 200 + 105 = 585 ms).
        assert!(m.tick(480.0));
        assert_eq!(m.toolbar_highlight_sample(585.0).phase, HighlightPhase::Settled);
        assert!(!m.tick(585.0));

        // 4. Sync updates target center without restarting animation.
        m.toolbar_highlight_sync("__settings", [190.0, 85.0], 600.0);
        let synced = m.toolbar_highlight_sample(600.0);
        assert_eq!(synced.phase, HighlightPhase::Settled);
        assert_eq!(synced.center, [190.0, 85.0]);
        assert!(!m.tick(600.0));

        // 5. Same-target exit re-entry resumes smoothly.
        m.toolbar_highlight_exit(700.0);
        assert_eq!(m.toolbar_highlight_active_target_id(), None);
        let exiting = m.toolbar_highlight_sample(770.0);
        assert_eq!(exiting.phase, HighlightPhase::Exiting);
        assert!((exiting.opacity - 0.5).abs() < 1e-4);
        m.toolbar_highlight_to("__settings", [190.0, 85.0], 770.0);
        let resumed = m.toolbar_highlight_sample(770.0);
        assert_eq!(resumed.phase, HighlightPhase::Entering);
        assert!((resumed.opacity - exiting.opacity).abs() < 1e-4);
        assert_eq!(m.toolbar_highlight_sample(875.0).phase, HighlightPhase::Settled);
        assert!(!m.tick(875.0));

        // 6. Full exit completes in exactly HIGHLIGHT_EXIT_MS (140 ms) with empty tile_zooms.
        m.toolbar_highlight_exit(1000.0);
        assert!(m.tick(1139.0));
        assert!(!m.tick(1140.0));
        assert_eq!(m.toolbar_highlight_sample(1140.0).phase, HighlightPhase::Hidden);
        assert!(m.toolbar_highlight.shrinking.is_empty());
        assert!(m.toolbar_highlight.tile_zooms.is_empty());

        // 7. Hide clears immediately, and dock_highlight still tracks tile zoom independently.
        m.toolbar_highlight_to("__apps", [200.0, 36.0], 1200.0);
        m.toolbar_highlight_hide();
        assert_eq!(m.toolbar_highlight_active_target_id(), None);
        assert_eq!(m.toolbar_highlight_sample(1200.0).phase, HighlightPhase::Hidden);
        assert!(!m.tick(1200.0));

        m.dock_highlight_to("tile_a", [100.0, 200.0], false, 1300.0);
        assert!(!m.highlight.tile_zooms.is_empty());
        assert!(m.toolbar_highlight.tile_zooms.is_empty());
    }
}
