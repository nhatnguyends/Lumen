//! Clock schema/adaptor for the single shared App Dock settings implementation.
use super::*;
use crate::settings_ui::{Change, Choice, Row, Value};
pub(super) const SETTINGS_CHANGED: u32 = WM_APP + 185;
const FROST: u32 = 1;
const TINT: u32 = 2;
const STRENGTH: u32 = 3;
const BLUR: u32 = 4;
const OPACITY: u32 = 5;
const PALETTE: u32 = 6;
const THEME: u32 = 10;
const ZONE: u32 = 11;
const HOUR12: u32 = 12;
const SECONDS: u32 = 13;
const FLOAT: u32 = 14;
const MOTION: u32 = 20;
const ANIMATION_MODE: u32 = 21;
impl State {
    pub(super) fn surface_color(&self) -> u32 {
        self.surface_color_safe()
    }
    fn palette_choices(&self) -> Vec<Choice> {
        let mut choices = vec![Choice::new(
            "theme",
            "Theme material",
            Some(face::color(&self.config.theme)),
        )];
        choices.extend(crate::settings_ui::palette_choices());
        let wallpaper_accent = self
            .glass
            .try_borrow()
            .map(|g| g.wallpaper_accent_for(self.hwnd))
            .unwrap_or(0x24201e);
        for item in &mut choices {
            if item.key == crate::accent::THEME {
                item.color = Some(wallpaper_accent);
            }
        }
        choices
    }
    pub(super) fn settings_rows(&self) -> Vec<Row> {
        let c = &self.config;
        let mut rows = vec![
            Row::section("Background"),
            Row::slider(TINT, "Glass tint", c.tint, 0., 100., "%"),
            Row::slider(STRENGTH, "Frost strength", c.frost_strength, 0., 100., "%"),
            Row::slider(OPACITY, "Background opacity", c.opacity, 0., 100., "%"),
            Row::choices(
                PALETTE,
                "Surface palette",
                &c.palette,
                self.palette_choices(),
            ),
            Row::section("Clock face"),
            Row::choices(
                THEME,
                "Theme",
                &c.theme,
                THEMES
                    .iter()
                    .map(|(key, name)| Choice::new(*key, *name, Some(face::color(key))))
                    .collect(),
            ),
            Row::toggle(
                HOUR12,
                "12-hour time",
                "Show AM or PM alongside the time",
                c.hour12,
            ),
            Row::toggle(
                SECONDS,
                "Show seconds",
                "Update seconds and the companion dial",
                c.show_seconds,
            ),
            Row::section("Window"),
        ];
        if c.theme == "sunset" {
            let at = rows.len() - 2;
            rows.splice(
                at..at,
                [
                    Row::section("Afterglow motion"),
                    Row::toggle(
                        MOTION,
                        "Dynamic animation",
                        "Gentle sun rays, stars and a sun-to-moon transition",
                        c.dynamic_animation,
                    ),
                    Row::choices(
                        ANIMATION_MODE,
                        "Sun and moon",
                        &c.animation_mode,
                        vec![
                            Choice::new("clock", "Follow clock time", None),
                            Choice::new("loop", "Decorative loop", None),
                        ],
                    ),
                ],
            );
        }
        rows
    }
    pub(super) unsafe fn open_settings_cell(hwnd: HWND, ptr: *const RefCell<State>) {
        let (glass, rows, color, light, existing) = {
            let Some(mut s) = State::live_state(hwnd, ptr) else {
                return;
            };
            let color = s.surface_color_safe();
            let light = crate::accent::light(color);
            (
                s.glass.clone(),
                s.settings_rows(),
                color,
                light,
                s.settings.take(),
            )
        };
        let mut host = match existing {
            Some(host) => host,
            None => match crate::settings_ui::Host::create(
                hwnd,
                "Clock settings",
                "Changes here apply only to Clock.",
                glass,
                rows.clone(),
                SETTINGS_CHANGED,
            ) {
                Ok(host) => host,
                Err(e) => {
                    eprintln!("native-clock-settings: {e}");
                    if let Some(mut s) = State::live_state(hwnd, ptr) {
                        s.error = e;
                    }
                    return;
                }
            },
        };
        host.set_rows(rows);
        host.set_surface(color, light);
        host.show();
        if let Some(mut s) = State::live_state(hwnd, ptr) {
            if s.settings.is_none() {
                s.settings = Some(host);
            } else {
                drop(s);
                drop(host);
            }
        }
    }
    pub(super) unsafe fn sync_settings_cell(hwnd: HWND, ptr: *const RefCell<State>) {
        let Some((mut host, rows, color, light)) = State::live_state(hwnd, ptr).and_then(|mut s| {
            let host = s.settings.take()?;
            let rows = s.settings_rows();
            let color = s.surface_color_safe();
            let light = crate::accent::light(color);
            Some((host, rows, color, light))
        }) else {
            return;
        };
        host.set_rows(rows);
        host.set_surface(color, light);
        if let Some(mut s) = State::live_state(hwnd, ptr) {
            if s.settings.is_none() {
                s.settings = Some(host);
            } else {
                drop(s);
                drop(host);
            }
        }
    }
    pub(super) unsafe fn settings_changed_cell(hwnd: HWND, ptr: *const RefCell<State>) {
        let Some(mut host) = State::live_state(hwnd, ptr).and_then(|mut s| s.settings.take())
        else {
            return;
        };
        let changes = host.take_changes();
        if changes.is_empty() {
            if let Some(mut s) = State::live_state(hwnd, ptr) {
                if s.settings.is_none() {
                    s.settings = Some(host);
                } else {
                    drop(s);
                    drop(host);
                }
            }
            return;
        }
        let outcome = {
            let Some(mut s) = State::live_state(hwnd, ptr) else {
                drop(host);
                return;
            };
            let mut changed = false;
            let mut mode = false;
            let mut backdrop_changed = false;
            let mut structural = false;
            for change in changes {
                let window_mode = change.id == FLOAT;
                let is_opacity = change.id == OPACITY;
                let is_slider = matches!(change.id, TINT | STRENGTH | BLUR | OPACITY);
                if s.apply_setting(change) {
                    changed = true;
                    mode |= window_mode;
                    backdrop_changed |= !is_opacity;
                    structural |= !is_slider;
                }
            }
            if changed {
                if backdrop_changed {
                    s.key.clear();
                }
                s.arm();
            }
            let sync_data = if changed && structural {
                let color = s.surface_color_safe();
                Some((s.settings_rows(), color, crate::accent::light(color)))
            } else {
                None
            };
            let floating = s.config.floating;
            let inspect = s.inspect;
            if s.settings.is_none() {
                s.settings = Some(host);
            } else {
                drop(s);
                drop(host);
            }
            (changed, mode, floating, inspect, sync_data)
        };
        let (changed, mode, floating, inspect, sync_data) = outcome;
        if changed {
            SetTimer(hwnd, 99, 180, None);
            if mode {
                crate::window::apply_window_mode(hwnd, floating, inspect);
            }
            if let Some((rows, color, light)) = sync_data {
                if let Some(mut host) = State::live_state(hwnd, ptr).and_then(|mut s| s.settings.take())
                {
                    host.set_rows(rows);
                    host.set_surface(color, light);
                    if let Some(mut s) = State::live_state(hwnd, ptr) {
                        if s.settings.is_none() {
                            s.settings = Some(host);
                        } else {
                            drop(s);
                            drop(host);
                        }
                    }
                }
            }
            InvalidateRect(hwnd, null(), 0);
        }
    }
    pub(super) fn apply_setting(&mut self, change: Change) -> bool {
        match (change.id, change.value) {
            (MOTION, Value::Bool(v)) => self.config.dynamic_animation = v,
            (ANIMATION_MODE, Value::Choice(v)) if ["clock", "loop"].contains(&v.as_str()) => {
                self.config.animation_mode = v
            }
            (FROST, Value::Bool(v)) => self.config.frosted_glass = v,
            (HOUR12, Value::Bool(v)) => self.config.hour12 = v,
            (SECONDS, Value::Bool(v)) => self.config.show_seconds = v,
            (FLOAT, Value::Bool(v)) => self.config.floating = v,
            (id, Value::Number(v)) if v.is_finite() => {
                let slot = match id {
                    TINT => &mut self.config.tint,
                    STRENGTH => &mut self.config.frost_strength,
                    BLUR => &mut self.config.blur,
                    OPACITY => &mut self.config.opacity,
                    _ => return false,
                };
                *slot = v.clamp(0., if id == BLUR { 80. } else { 100. });
            }
            (THEME, Value::Choice(v)) if THEMES.iter().any(|t| t.0 == v) => self.config.theme = v,
            (ZONE, Value::Choice(v)) => match zone(&v) {
                Ok(z) => {
                    self.config.time_zone = v;
                    self.zone = z
                }
                Err(e) => {
                    self.error = e;
                    return false;
                }
            },
            (PALETTE, Value::Choice(v)) if v == "theme" || crate::surface::valid(&v) => {
                self.config.palette = if v == "theme" {
                    v
                } else {
                    crate::surface::normalize(&v).unwrap_or(v)
                }
            }
            _ => return false,
        }
        true
    }
}
