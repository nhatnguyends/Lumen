//! App-local header reveal/hover animation. No background repaint loop at rest.
use crate::{
    motion::{FrameClock, Tween},
    settings_ui::widget_header_hits,
};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    mem::zeroed,
    ptr::null,
    time::Instant,
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    UI::{
        Controls::WM_MOUSELEAVE,
        HiDpi::GetDpiForWindow,
        Input::KeyboardAndMouse::*,
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::*,
    },
};
const SUBCLASS: usize = 0x4c484452;
const TIMER: usize = 0x4c4844;
pub(crate) const HEADER_FRAME: u32 = WM_APP + 18;
const EASE: [f32; 4] = [0.25, 0.1, 0.25, 1.];
pub struct Visual {
    pub alpha: f32,
    pub hover: [f32; 2],
    pub rotation: [f32; 2],
}
struct Reveal {
    alpha: Tween,
    hover: [Tween; 2],
    rotation: [Tween; 2],
    inside: bool,
    hot: Option<usize>,
    child_poll: bool,
    clock: Option<FrameClock>,
    period: u32,
    frame_queued: bool,
}
impl Default for Reveal {
    fn default() -> Self {
        Self {
            alpha: Tween::fixed(0.),
            hover: [Tween::fixed(0.); 2],
            rotation: [Tween::fixed(0.); 2],
            inside: false,
            hot: None,
            child_poll: false,
            clock: None,
            period: 0,
            frame_queued: false,
        }
    }
}
impl Reveal {
    fn target(&mut self, inside: bool, hover: Option<usize>, now: f64) {
        self.inside = inside;
        self.hot = hover;
        self.alpha.target(
            if inside { 1. } else { 0. },
            now,
            if inside { 180. } else { 240. },
            EASE,
        );
        for i in 0..2 {
            let hot = inside && hover == Some(i);
            self.hover[i].target(if hot { 1. } else { 0. }, now, 180., EASE);
            self.rotation[i].target(
                if hot {
                    if i == 0 {
                        60.
                    } else {
                        90.
                    }
                } else {
                    0.
                },
                now,
                600.,
                [0.2, 0.9, 0.2, 1.],
            );
        }
    }
    fn moving(&self, now: f64) -> bool {
        self.alpha.moving(now)
            || self
                .hover
                .iter()
                .chain(self.rotation.iter())
                .any(|t| t.moving(now))
    }
    fn visual(&self, now: f64) -> Visual {
        Visual {
            alpha: self.alpha.sample(now),
            hover: self.hover.map(|t| t.sample(now)),
            rotation: self.rotation.map(|t| t.sample(now)),
        }
    }
}
thread_local! {
    static START:Instant=Instant::now();
    static HEADERS:RefCell<HashMap<usize,Reveal>>=RefCell::new(HashMap::new());
    static DESTROYING:RefCell<HashSet<usize>>=RefCell::new(HashSet::new());
    static IN_VISUAL:RefCell<HashSet<usize>>=RefCell::new(HashSet::new());
}
struct VisualGuard(usize);
impl Drop for VisualGuard {
    fn drop(&mut self) {
        IN_VISUAL.with(|s| {
            if let Ok(mut set) = s.try_borrow_mut() {
                set.remove(&self.0);
            }
        });
    }
}
fn is_destroying(key: usize) -> bool {
    DESTROYING.with(|d| d.try_borrow().is_ok_and(|set| set.contains(&key)))
}
fn now() -> f64 {
    START.with(|s| s.elapsed().as_secs_f64() * 1000.)
}
unsafe fn track_leave(hwnd: HWND, nonclient: bool) {
    let mut track = TRACKMOUSEEVENT {
        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
        dwFlags: TME_LEAVE | if nonclient { TME_NONCLIENT } else { 0 },
        hwndTrack: hwnd,
        dwHoverTime: 0,
    };
    TrackMouseEvent(&mut track);
}
fn leave_tracking_flags(msg: u32) -> Option<u32> {
    match msg {
        WM_MOUSEMOVE => Some(TME_LEAVE),
        WM_NCMOUSEMOVE => Some(TME_LEAVE | TME_NONCLIENT),
        _ => None,
    }
}
unsafe fn pointer(hwnd: HWND) -> (bool, Option<usize>, bool) {
    let mut screen = zeroed();
    GetCursorPos(&mut screen);
    let under = WindowFromPoint(screen);
    // A fused cluster has a transparent, disabled decoration surface. Windows
    // can report that sibling instead of the member under its optical fill.
    // Bound the pointer to this member below, then accept our own process's
    // surfaces/children while still excluding unrelated occluding apps.
    let mut under_pid = 0;
    let mut own_pid = 0;
    GetWindowThreadProcessId(under, &mut under_pid);
    GetWindowThreadProcessId(hwnd, &mut own_pid);
    let ours = under == hwnd || IsChild(hwnd, under) != 0 || own_pid != 0 && under_pid == own_pid;
    let mut p = screen;
    ScreenToClient(hwnd, &mut p);
    let mut r: RECT = zeroed();
    GetClientRect(hwnd, &mut r);
    let inside = ours && p.x >= 0 && p.y >= 0 && p.x < r.right && p.y < r.bottom;
    let dpi = (GetDpiForWindow(hwnd) as f32 / 96.).max(1.);
    let hit = inside
        .then(|| {
            widget_header_hits(r.right as f32 / dpi)
                .iter()
                .position(|(_, r)| {
                    p.x as f32 / dpi >= r[0]
                        && p.x as f32 / dpi < r[2]
                        && p.y as f32 / dpi >= r[1]
                        && p.y as f32 / dpi < r[3]
                })
        })
        .flatten();
    (inside, hit, inside && under != hwnd)
}
unsafe fn message_pointer(hwnd: HWND, msg: u32, lp: LPARAM) -> (bool, Option<usize>, bool) {
    let mut p = POINT {
        x: lp as i16 as i32,
        y: (lp >> 16) as i16 as i32,
    };
    if matches!(msg, WM_NCMOUSEMOVE | WM_NCLBUTTONDOWN) {
        ScreenToClient(hwnd, &mut p);
    }
    let mut r: RECT = zeroed();
    GetClientRect(hwnd, &mut r);
    let inside = p.x >= 0 && p.y >= 0 && p.x < r.right && p.y < r.bottom;
    let dpi = (GetDpiForWindow(hwnd) as f32 / 96.).max(1.);
    let hit = if inside {
        widget_header_hits(r.right as f32 / dpi)
            .iter()
            .position(|(_, r)| {
                p.x as f32 / dpi >= r[0]
                    && p.x as f32 / dpi < r[2]
                    && p.y as f32 / dpi >= r[1]
                    && p.y as f32 / dpi < r[3]
            })
    } else {
        None
    };
    (inside, hit, false)
}
#[derive(Default)]
struct TimerPlan {
    drop_clock: Option<FrameClock>,
    start_clock: bool,
    set_timer: Option<u32>,
    kill_timer: bool,
}
fn plan_schedule(s: &mut Reveal, time: f64) -> TimerPlan {
    let mut plan = TimerPlan::default();
    if s.moving(time) {
        if s.clock.is_none() {
            plan.start_clock = true;
        }
        let interval = crate::motion::frame_interval_ms();
        if s.period != interval {
            s.period = interval;
            plan.set_timer = Some(interval);
        }
    } else {
        plan.drop_clock = s.clock.take();
        if s.child_poll {
            if s.period != 50 {
                s.period = 50;
                plan.set_timer = Some(50);
            }
        } else if s.period != 0 {
            s.period = 0;
            plan.kill_timer = true;
        }
    }
    plan
}
unsafe fn apply_schedule(hwnd: HWND, plan: TimerPlan) {
    drop(plan.drop_clock);
    if plan.start_clock {
        let clock = FrameClock::start();
        let stored = HEADERS.with(|h| {
            let Ok(mut map) = h.try_borrow_mut() else {
                return false;
            };
            if let Some(s) = map.get_mut(&(hwnd as usize)) {
                if s.moving(now()) && s.clock.is_none() {
                    s.clock = Some(clock);
                    return true;
                }
            }
            false
        });
        let _ = stored;
    }
    if let Some(interval) = plan.set_timer {
        SetTimer(hwnd, TIMER, interval, None);
    } else if plan.kill_timer {
        KillTimer(hwnd, TIMER);
    }
}
fn fallback_visual() -> Visual {
    Visual {
        alpha: 1.,
        hover: [0.; 2],
        rotation: [0.; 2],
    }
}
pub unsafe fn visual(hwnd: HWND) -> Visual {
    visual_with(hwnd, |h| pointer(h))
}
unsafe fn visual_with(hwnd: HWND, probe: impl FnOnce(HWND) -> (bool, Option<usize>, bool)) -> Visual {
    if hwnd.is_null() || IsWindow(hwnd) == 0 {
        return fallback_visual();
    }
    let key = hwnd as usize;
    if is_destroying(key) {
        return fallback_visual();
    }
    let existing = HEADERS.with(|headers| {
        let Ok(mut headers) = headers.try_borrow_mut() else {
            return Some((fallback_visual(), TimerPlan::default(), false));
        };
        if let Some(s) = headers.get_mut(&key) {
            let t = now();
            let plan = plan_schedule(s, t);
            Some((s.visual(t), plan, true))
        } else {
            None
        }
    });
    if let Some((vis, plan, found)) = existing {
        if found {
            apply_schedule(hwnd, plan);
        }
        return vis;
    }
    let already_entering = IN_VISUAL.with(|s| {
        let Ok(mut set) = s.try_borrow_mut() else {
            return true;
        };
        !set.insert(key)
    });
    if already_entering {
        return fallback_visual();
    }
    let _guard = VisualGuard(key);
    // Perform all Win32 subclass/pointer/tracking calls strictly outside HEADERS borrows.
    SetWindowSubclass(hwnd, Some(proc), SUBCLASS, 0);
    let (inside, hit, child) = probe(hwnd);
    if IsWindow(hwnd) == 0 || is_destroying(key) {
        RemoveWindowSubclass(hwnd, Some(proc), SUBCLASS);
        return fallback_visual();
    }
    let t = now();
    let mut initial = Reveal::default();
    initial.child_poll = child;
    initial.target(inside, hit, t);
    let (vis, plan) = HEADERS.with(|headers| {
        let Ok(mut headers) = headers.try_borrow_mut() else {
            return (initial.visual(t), TimerPlan::default());
        };
        let s = headers.entry(key).or_insert(initial);
        let t2 = now();
        let plan = plan_schedule(s, t2);
        (s.visual(t2), plan)
    });
    if inside {
        track_leave(hwnd, false);
    }
    apply_schedule(hwnd, plan);
    vis
}
unsafe extern "system" fn proc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    if msg == WM_NCDESTROY {
        let key = hwnd as usize;
        DESTROYING.with(|d| {
            if let Ok(mut set) = d.try_borrow_mut() {
                set.insert(key);
            }
        });
        KillTimer(hwnd, TIMER);
        let removed = HEADERS.with(|h| {
            h.try_borrow_mut()
                .ok()
                .and_then(|mut map| map.remove(&key))
        });
        drop(removed);
        RemoveWindowSubclass(hwnd, Some(proc), SUBCLASS);
        let res = DefSubclassProc(hwnd, msg, wp, lp);
        DESTROYING.with(|d| {
            if let Ok(mut set) = d.try_borrow_mut() {
                set.remove(&key);
            }
        });
        return res;
    }
    if msg == WM_SHOWWINDOW && wp == 0 {
        let old = HEADERS.with(|h| {
            h.try_borrow_mut()
                .ok()
                .and_then(|mut map| map.get_mut(&(hwnd as usize)).map(std::mem::take))
        });
        drop(old);
        KillTimer(hwnd, TIMER);
    }
    if matches!(
        msg,
        WM_MOUSEMOVE
            | WM_NCMOUSEMOVE
            | WM_MOUSELEAVE
            | WM_NCMOUSELEAVE
            | WM_LBUTTONDOWN
            | WM_NCLBUTTONDOWN
            | WM_CAPTURECHANGED
            | WM_EXITSIZEMOVE
    ) || msg == WM_TIMER && wp == TIMER
    {
        let time = now();
        let (inside, hit, child) = if matches!(
            msg,
            WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_NCMOUSEMOVE | WM_NCLBUTTONDOWN
        ) {
            message_pointer(hwnd, msg, lp)
        } else if msg == WM_TIMER {
            let saved = HEADERS.with(|h| {
                h.try_borrow()
                    .ok()
                    .and_then(|map| map.get(&(hwnd as usize)).map(|s| (s.inside, s.hot, s.child_poll)))
            });
            match saved {
                Some((inside, hit, false)) => (inside, hit, false),
                _ => pointer(hwnd),
            }
        } else {
            pointer(hwnd)
        };
        let outcome = HEADERS.with(|h| {
            let Ok(mut map) = h.try_borrow_mut() else {
                return None;
            };
            let s = map.get_mut(&(hwnd as usize))?;
            let old = s.visual(time);
            let was_moving = s.moving(time);
            let final_tick = msg == WM_TIMER && s.period > 0 && s.period < 50;
            s.child_poll = child;
            s.target(inside, hit, time);
            // Invalidate only during a transition. Native children need a cheap
            // pointer check after parent leave, but no idle rasterization.
            let need_invalidate = final_tick
                || was_moving
                || s.moving(time)
                || (old.alpha - s.alpha.sample(time)).abs() > 0.001;
            let plan = plan_schedule(s, time);
            Some((need_invalidate, plan))
        });
        if let Some((need_invalidate, plan)) = outcome {
            if need_invalidate {
                InvalidateRect(hwnd, null(), 0);
            }
            apply_schedule(hwnd, plan);
        }
        if msg == WM_TIMER {
            return 0;
        }
        // Track the region that actually delivered the movement. Caption/edge
        // motion is non-client motion. Re-arming CLIENT leave from a leave or
        // timer event while over the caption immediately posts another leave,
        // creating a hot message loop that starves paint and button input.
        if inside {
            if let Some(flags) = leave_tracking_flags(msg) {
                track_leave(hwnd, flags & TME_NONCLIENT != 0);
            }
        }
    }
    // Keep the existing widget press/release actions. An invisible header must
    // not turn empty glass into an unexpected Settings/Hide button.
    if matches!(msg, WM_LBUTTONDOWN | WM_LBUTTONDBLCLK) {
        let (_, hit, _) = message_pointer(hwnd, msg, lp);
        if hit.is_some()
            && HEADERS.with(|h| {
                h.try_borrow()
                    .ok()
                    .and_then(|map| {
                        map.get(&(hwnd as usize))
                            .map(|s| s.alpha.sample(now()) < 0.05)
                    })
                    .unwrap_or(false)
            })
        {
            return 0;
        }
    }
    if msg == HEADER_FRAME {
        let plan = HEADERS.with(|h| {
            let Ok(mut map) = h.try_borrow_mut() else {
                return None;
            };
            let s = map.get_mut(&(hwnd as usize))?;
            s.frame_queued = false;
            Some(plan_schedule(s, now()))
        });
        if let Some(plan) = plan {
            InvalidateRect(hwnd, null(), 0);
            apply_schedule(hwnd, plan);
        }
        return 0;
    }
    if msg == WM_PAINT {
        let paint_started = Instant::now();
        let res = DefSubclassProc(hwnd, msg, wp, lp);
        let pace = HEADERS.with(|h| {
            let Ok(map) = h.try_borrow() else {
                return None;
            };
            let s = map.get(&(hwnd as usize))?;
            s.moving(now()).then_some(s.frame_queued)
        });
        if let Some(mut frame_queued) = pace {
            crate::motion::pace_vsync(hwnd, paint_started, &mut frame_queued, HEADER_FRAME);
            if IsWindow(hwnd) != 0 && !is_destroying(hwnd as usize) {
                HEADERS.with(|h| {
                    if let Ok(mut map) = h.try_borrow_mut() {
                        if let Some(s) = map.get_mut(&(hwnd as usize)) {
                            if s.moving(now()) {
                                s.frame_queued = frame_queued;
                            }
                        }
                    }
                });
            }
        }
        return res;
    }
    DefSubclassProc(hwnd, msg, wp, lp)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn caption_tracking_is_nonclient_and_leave_never_rearms_itself() {
        assert_eq!(leave_tracking_flags(WM_MOUSEMOVE), Some(TME_LEAVE));
        assert_eq!(
            leave_tracking_flags(WM_NCMOUSEMOVE),
            Some(TME_LEAVE | TME_NONCLIENT)
        );
        for msg in [
            WM_MOUSELEAVE,
            WM_NCMOUSELEAVE,
            WM_TIMER,
            WM_CAPTURECHANGED,
            WM_EXITSIZEMOVE,
            WM_NCLBUTTONDOWN,
        ] {
            assert_eq!(
                leave_tracking_flags(msg),
                None,
                "must not restart leave from {msg}"
            );
        }
    }
    #[test]
    fn reveal_retargets_continuously_and_settles_without_idle_animation() {
        let mut s = Reveal::default();
        assert_eq!(s.visual(0.).alpha, 0.);
        s.target(true, Some(0), 0.);
        let mid = s.visual(80.);
        assert!(mid.alpha > 0. && mid.alpha < 1.);
        s.target(false, None, 80.);
        assert!((s.visual(80.).alpha - mid.alpha).abs() < 0.0001);
        assert_eq!(s.visual(800.).alpha, 0.);
        assert!(!s.moving(800.));
        s.target(true, Some(1), 900.);
        assert_eq!(s.visual(1600.).alpha, 1.);
        assert_eq!(s.visual(1600.).rotation[1], 90.);
        assert_eq!(s.visual(1600.).hover[1], 1.);
    }
    #[test]
    fn app_local_hook_and_animation_timer_are_removed_with_the_widget() {
        let _lock = crate::native_ui_test_lock();
        unsafe {
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                crate::model::wide("STATIC").as_ptr(),
                crate::model::wide("Lumen header test").as_ptr(),
                WS_POPUP,
                -20000,
                -20000,
                240,
                180,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            );
            assert!(!hwnd.is_null());
            assert_eq!(visual(hwnd).alpha, 0.);
            SendMessageW(hwnd, WM_MOUSEMOVE, 0, (70isize << 16) | 20);
            HEADERS.with(|h| assert!(h.borrow().get(&(hwnd as usize)).unwrap().inside));
            visual(hwnd);
            HEADERS.with(|h| {
                assert!(
                    h.borrow().get(&(hwnd as usize)).unwrap().inside,
                    "painting must not override a delivered pointer event with a global hit test"
                )
            });
            let plan = HEADERS.with(|h| {
                let mut h = h.borrow_mut();
                let s = h.get_mut(&(hwnd as usize)).unwrap();
                s.target(true, Some(0), now());
                plan_schedule(s, now())
            });
            apply_schedule(hwnd, plan);
            HEADERS.with(|h| {
                let h = h.borrow();
                let s = h.get(&(hwnd as usize)).unwrap();
                assert_eq!(s.period, crate::motion::frame_interval_ms());
                assert!(s.clock.is_some());
            });
            SendMessageW(hwnd, WM_SHOWWINDOW, 0, 0);
            HEADERS.with(|h| {
                let h = h.borrow();
                let s = h.get(&(hwnd as usize)).unwrap();
                assert_eq!(s.period, 0);
                assert!(s.clock.is_none());
                assert_eq!(s.visual(now()).alpha, 0.);
            });
            DestroyWindow(hwnd);
            assert!(!HEADERS.with(|h| h.borrow().contains_key(&(hwnd as usize))));
        }
    }
    #[test]
    fn reentrant_visual_and_second_hwnd_paint_during_pace_vsync_never_panics() {
        let _lock = crate::native_ui_test_lock();
        struct ReentryProbe {
            other: HWND,
            header_free_in_paint: std::cell::Cell<bool>,
            reentered: std::cell::Cell<bool>,
        }
        unsafe extern "system" fn probe_proc(
            hwnd: HWND,
            msg: u32,
            wp: WPARAM,
            lp: LPARAM,
            _: usize,
            data: usize,
        ) -> LRESULT {
            let probe = &*(data as *const ReentryProbe);
            if msg == WM_PAINT && !probe.reentered.get() {
                probe.reentered.set(true);
                probe.header_free_in_paint.set(HEADERS.with(|h| h.try_borrow_mut().is_ok()));
                let _ = visual(probe.other);
                SendMessageW(probe.other, WM_NCHITTEST, 0, 0);
                SendMessageW(probe.other, WM_MOUSEMOVE, 0, (16isize << 16) | 16);
                SendMessageW(probe.other, WM_PAINT, 0, 0);
            }
            DefSubclassProc(hwnd, msg, wp, lp)
        }
        unsafe {
            crate::motion::clear_pending_vsync();
            let make_win = |name: &str| {
                CreateWindowExW(
                    WS_EX_TOOLWINDOW,
                    crate::model::wide("STATIC").as_ptr(),
                    crate::model::wide(name).as_ptr(),
                    WS_POPUP,
                    -20000,
                    -20000,
                    240,
                    180,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null(),
                )
            };
            let hwnd1 = make_win("Lumen header reentry 1");
            let hwnd2 = make_win("Lumen header reentry 2");
            assert!(!hwnd1.is_null() && !hwnd2.is_null());

            let probe = Box::new(ReentryProbe {
                other: hwnd2,
                header_free_in_paint: false.into(),
                reentered: false.into(),
            });
            assert_ne!(
                SetWindowSubclass(
                    hwnd1,
                    Some(probe_proc),
                    0x50524f42,
                    &*probe as *const ReentryProbe as usize
                ),
                0
            );
            let _ = visual(hwnd1);
            let _ = visual(hwnd2);

            let plan = HEADERS.with(|h| {
                let mut h = h.borrow_mut();
                let s = h.get_mut(&(hwnd1 as usize)).unwrap();
                s.target(true, Some(0), now());
                s.frame_queued = true;
                plan_schedule(s, now())
            });
            apply_schedule(hwnd1, plan);

            let target2 = hwnd2 as usize;
            let ready = std::sync::Arc::new(std::sync::Barrier::new(2));
            let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let ready_bg = ready.clone();
            let done_bg = done.clone();
            let sender = std::thread::spawn(move || {
                ready_bg.wait();
                SendMessageW(target2 as HWND, WM_NCHITTEST, 0, 0);
                SendMessageW(target2 as HWND, WM_PAINT, 0, 0);
                done_bg.store(true, std::sync::atomic::Ordering::Release);
            });
            ready.wait();
            std::thread::sleep(std::time::Duration::from_millis(5));
            SendMessageW(hwnd1, WM_PAINT, 0, 0);
            while !done.load(std::sync::atomic::Ordering::Acquire) {
                let mut msg: MSG = zeroed();
                PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_NOREMOVE);
                std::thread::yield_now();
            }
            sender.join().unwrap();

            assert!(probe.reentered.get());
            assert!(
                probe.header_free_in_paint.get(),
                "HEADERS must not be borrowed across DefSubclassProc in WM_PAINT"
            );

            HEADERS.with(|h| {
                let _guard = h.borrow_mut();
                let v = visual(hwnd2);
                assert!((0.0..=1.0).contains(&v.alpha));
                SendMessageW(hwnd2, WM_NCHITTEST, 0, 0);
                SendMessageW(hwnd2, WM_PAINT, 0, 0);
            });

            RemoveWindowSubclass(hwnd1, Some(probe_proc), 0x50524f42);
            DestroyWindow(hwnd1);
            DestroyWindow(hwnd2);
            crate::motion::clear_pending_vsync();
        }
    }
    #[test]
    fn ncdestroy_reentrant_visual_does_not_leak_headers_or_resubclass() {
        let _lock = crate::native_ui_test_lock();
        struct DestroyProbe {
            saw_ncdestroy: std::cell::Cell<bool>,
            was_destroying: std::cell::Cell<bool>,
        }
        unsafe extern "system" fn destroy_probe_proc(
            hwnd: HWND,
            msg: u32,
            wp: WPARAM,
            lp: LPARAM,
            id: usize,
            data: usize,
        ) -> LRESULT {
            let probe = &*(data as *const DestroyProbe);
            if msg == WM_NCDESTROY {
                probe.saw_ncdestroy.set(true);
                probe.was_destroying.set(is_destroying(hwnd as usize));
                // Reentrant visual() during WM_NCDESTROY after RemoveWindowSubclass + DefSubclassProc.
                let v = visual(hwnd);
                assert!((v.alpha - 1.0).abs() < 0.001);
                // Must NOT have re-subclassed or inserted into HEADERS.
                assert_eq!(RemoveWindowSubclass(hwnd, Some(proc), SUBCLASS), 0);
                RemoveWindowSubclass(hwnd, Some(destroy_probe_proc), id);
            }
            DefSubclassProc(hwnd, msg, wp, lp)
        }
        unsafe {
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                crate::model::wide("STATIC").as_ptr(),
                crate::model::wide("Lumen header destroy reentry").as_ptr(),
                WS_POPUP,
                -20000,
                -20000,
                200,
                160,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            );
            assert!(!hwnd.is_null());
            let probe = Box::new(DestroyProbe {
                saw_ncdestroy: false.into(),
                was_destroying: false.into(),
            });
            assert_ne!(
                SetWindowSubclass(
                    hwnd,
                    Some(destroy_probe_proc),
                    0x44535452,
                    &*probe as *const DestroyProbe as usize
                ),
                0
            );
            let _ = visual(hwnd);
            let key = hwnd as usize;
            assert!(HEADERS.with(|h| h.borrow().contains_key(&key)));
            DestroyWindow(hwnd);
            assert!(probe.saw_ncdestroy.get());
            assert!(probe.was_destroying.get());
            assert!(!is_destroying(key));
            assert!(
                !HEADERS.with(|h| h.borrow().contains_key(&key)),
                "HEADERS must not leak entry on reentrant visual() during WM_NCDESTROY"
            );
        }
    }
    #[test]
    fn unregistered_nchittest_calling_visual_does_not_recurse() {
        let _lock = crate::native_ui_test_lock();
        struct HitTestProbe {
            calls: std::cell::Cell<u32>,
        }
        unsafe extern "system" fn hit_probe_proc(
            hwnd: HWND,
            msg: u32,
            wp: WPARAM,
            lp: LPARAM,
            _: usize,
            data: usize,
        ) -> LRESULT {
            let probe = &*(data as *const HitTestProbe);
            if msg == WM_NCHITTEST {
                probe.calls.set(probe.calls.get() + 1);
                let v = visual(hwnd);
                assert!((v.alpha - 1.0).abs() < 0.001);
            }
            DefSubclassProc(hwnd, msg, wp, lp)
        }
        unsafe {
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                crate::model::wide("STATIC").as_ptr(),
                crate::model::wide("Lumen header hittest recursion").as_ptr(),
                WS_POPUP,
                -20000,
                -20000,
                200,
                160,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            );
            assert!(!hwnd.is_null());
            let probe = Box::new(HitTestProbe { calls: 0.into() });
            assert_ne!(
                SetWindowSubclass(
                    hwnd,
                    Some(hit_probe_proc),
                    0x48495452,
                    &*probe as *const HitTestProbe as usize
                ),
                0
            );
            // Simulate WindowFromPoint delivering WM_NCHITTEST before hwnd is in HEADERS.
            let _ = visual_with(hwnd, |h| {
                SendMessageW(h, WM_NCHITTEST, 0, 0);
                (false, None, false)
            });
            assert_eq!(probe.calls.get(), 1);
            assert!(HEADERS.with(|h| h.borrow().contains_key(&(hwnd as usize))));
            assert!(!IN_VISUAL.with(|s| s.borrow().contains(&(hwnd as usize))));
            RemoveWindowSubclass(hwnd, Some(hit_probe_proc), 0x48495452);
            DestroyWindow(hwnd);
        }
    }
}
