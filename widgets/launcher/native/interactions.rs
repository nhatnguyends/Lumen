//! Pointer interactions are local to the dock HWND; no global input polling.
use super::*;
use crate::motion::{Drag, Landing, Point};
pub(super) const MOTION_TIMER: usize = 3;
pub(super) const LAUNCH_TIMER: usize = 4;
pub(super) const CARET_TIMER: usize = 5;
pub(super) const CUT_DIM_OPACITY: f32 = 0.45;
pub(super) const CUT_HOLD_MS: f64 = 5000.0;
pub(super) const CUT_FADE_MS: f64 = 350.0;
impl App {
    pub(super) unsafe fn adaptive_ink(
        &mut self,
        _dc: HDC,
        _rect: [f32; 4],
        _key: &str,
    ) -> (u32, u32) {
        (self.search_ink, self.search_muted)
    }
    pub(super) unsafe fn clear_hit(&self, hwnd: HWND, p: [f32; 2]) -> bool {
        self.search_visible() && !self.query.is_empty()
            && (p[0] - self.header_layout(self.dimensions(hwnd).0).clear_x)
                .hypot(p[1] - 37.)
                < 12.
    }
    pub(super) unsafe fn clear_search(&mut self, hwnd: HWND) {
        SetWindowTextW(self.edit, wide("").as_ptr());
        self.query.clear();
        self.multi_selected.clear();
        self.bump_dock_revision();
        self.selected = 0;
        self.scroll.snap(0.);
        self.layout_edit(hwnd);
        SetFocus(self.edit);
        self.arm_motion(hwnd);
        InvalidateRect(hwnd, null(), 0);
    }
    pub(super) unsafe fn widget_hover(&mut self, hwnd: HWND, inside: bool) {
        let target = if inside { 1. } else { 0. };
        if !self.motion.scrollbar.moving(self.now())
            && (self.motion.scrollbar.sample(self.now()) - target).abs() < 0.001
        {
            return;
        }
        self.motion.scrollbar.target(
            if inside { 1. } else { 0. },
            self.now(),
            200.,
            [0.25, 0.1, 0.25, 1.],
        );
        self.arm_motion(hwnd);
    }
    pub(super) unsafe fn check_widget_pointer(&mut self, hwnd: HWND) {
        let mut point: POINT = zeroed();
        GetCursorPos(&mut point);
        ScreenToClient(hwnd, &mut point);
        let (w, h) = self.dimensions(hwnd);
        let p = [point.x as f32 / self.dpi, point.y as f32 / self.dpi];
        self.widget_hover(
            hwnd,
            crate::compositor::distance(p[0], p[1], w as f32, h as f32, 34., 4.) <= 0.,
        );
    }
    pub(super) fn now(&self) -> f64 {
        self.started.elapsed().as_secs_f64() * 1000.
    }
    pub(super) unsafe fn ensure_motion_timer(&mut self, hwnd: HWND) {
        if crate::motion::reclaim_stale_frame(hwnd, MOTION_FRAME, &mut self.frame_queued) {
            InvalidateRect(hwnd, null(), 0);
        }
        if !self.motion.timer_running {
            self.motion.clock = Some(crate::motion::FrameClock::start());
            // 16 ms rounds to two system ticks on some Windows configurations.
            // A 10 ms wake-up plus DWM presentation pacing avoids the 31 ms cadence.
            SetTimer(hwnd, MOTION_TIMER, crate::motion::frame_interval_ms(), None);
            self.motion.timer_running = true;
            InvalidateRect(hwnd, null(), 0);
        }
    }
    pub(super) unsafe fn arm_motion(&mut self, hwnd: HWND) {
        self.ensure_motion_timer(hwnd);
    }
    pub(super) unsafe fn hover_tile(&mut self, hwnd: HWND, p: Point) {
        let now = self.now();
        let hover = self.hit(hwnd, p[0] as i32, p[1] as i32);
        let width = self.dimensions(hwnd).0;
        let prev_toolbar = self.toolbar_hit(width, self.pointer);
        let next_toolbar = self.toolbar_hit(width, p);
        let prev_clear = !self.query.is_empty() && self.clear_hit(hwnd, self.pointer);
        let next_clear = !self.query.is_empty() && self.clear_hit(hwnd, p);
        if self.pointer == p
            && self.hover == hover
            && prev_toolbar == next_toolbar
            && prev_clear == next_clear
        {
            return;
        }
        let hover_changed = self.hover != hover;
        let toolbar_changed = prev_toolbar != next_toolbar;
        let clear_changed = prev_clear != next_clear;
        self.pointer = p;
        self.hover = hover;
        if toolbar_changed {
            let toolbar_count = self.toolbar_count();
            self.motion
                .toolbar_hover_count(next_toolbar, toolbar_count, now);
        }
        if clear_changed {
            self.motion.search_clear_hover(next_clear, now);
        }
        self.group_selection_move(hwnd, p);
        let id = if let Some(pos) = self.hover {
            let (visible, _) = self.cached_visible_and_layout(hwnd);
            visible
                .get(pos)
                .map(|i| self.dock.items[*i].id.clone())
                .or_else(|| (pos == visible.len()).then(|| "__add".into()))
        } else {
            None
        };
        self.motion.hover(id, p, now);
        self.arm_motion(hwnd);
        if (hover_changed
            || self.hover.is_some()
            || toolbar_changed
            || next_toolbar.is_some()
            || clear_changed)
            && !self.frame_queued
        {
            InvalidateRect(hwnd, null(), 0);
        }
    }
    pub(super) unsafe fn pointer_down(&mut self, hwnd: HWND, pos: usize, p: Point, ctrl: bool) {
        let (visible, grid_layout) = self.cached_visible_and_layout(hwnd);
        let Some(&index) = visible.get(pos) else {
            return;
        };
        let id = self.dock.items[index].id.clone();
        if ctrl {
            if self.keyboard_selection && self.multi_selected.is_empty() {
                if let Some(&prev_idx) = visible.get(self.selected) {
                    let prev_id = &self.dock.items[prev_idx].id;
                    if prev_id != &id {
                        self.multi_selected.insert(prev_id.clone());
                    }
                }
            }
            if !self.multi_selected.remove(&id) {
                self.multi_selected.insert(id.clone());
            }
            self.selected = pos;
            self.keyboard_selection = false;
            self.tile_drag = None;
            self.motion.hover(Some(id), p, self.now());
            SetFocus(hwnd);
            self.arm_motion(hwnd);
            InvalidateRect(hwnd, null(), 0);
            return;
        }
        if !self.multi_selected.is_empty() {
            self.multi_selected.clear();
            InvalidateRect(hwnd, null(), 0);
        }
        self.selected = pos;
        self.keyboard_selection = false;
        self.motion.hover(Some(id.clone()), p, self.now());
        self.motion.press(Some(id.clone()), self.now());
        let columns = self.columns(hwnd);
        let cell = (self.dimensions(hwnd).0 - 26) / columns as i32;
        let (col, sr) = grid_layout
            .cells
            .get(pos)
            .copied()
            .unwrap_or((pos % columns, pos / columns));
        let origin = [
            (16 + col as i32 * cell) as f32,
            (self.grid_top() + sr as i32 * self.row_height()) as f32
                - self.scroll.value(self.now()),
        ];
        let order = visible
            .iter()
            .map(|i| self.dock.items[*i].id.clone())
            .collect();
        self.tile_drag = Some(Drag::new(id, p, origin, order));
        SetFocus(hwnd);
        SetCapture(hwnd);
        self.arm_motion(hwnd);
    }
    pub(super) unsafe fn group_at(&self, hwnd: HWND, p: Point, dragged: &str) -> Option<String> {
        let (w, _) = self.dimensions(hwnd);
        if p[0] < 23.
            || p[0] > w as f32 - 23.
            || p[1] < (self.grid_top() - 14) as f32
            || p[1] > (self.dimensions(hwnd).1 - 14) as f32
        {
            return None;
        }
        let (visible, layout) = self.cached_visible_and_layout(hwnd);
        let columns = self.columns(hwnd);
        let cell = (w - 26) / columns as i32;
        let row = self.row_height();
        for (pos, i) in visible.iter().enumerate() {
            let item = &self.dock.items[*i];
            if item.id == dragged {
                continue;
            }
            let Some(group) = item.group.as_deref() else {
                continue;
            };
            let (col, sr) = layout
                .cells
                .get(pos)
                .copied()
                .unwrap_or((pos % columns, pos / columns));
            let x = (16 + col as i32 * cell) as f32;
            let y = (self.grid_top() + sr as i32 * row) as f32 - self.scroll.value(self.now());
            if p[0] >= x - 3.
                && p[0] <= x + cell as f32 - 3.
                && p[1] >= y - 3.
                && p[1] <= y + row as f32 - 1.
            {
                return Some(group.into());
            }
        }
        None
    }
    pub(super) unsafe fn pointer_move(&mut self, hwnd: HWND, p: Point) {
        let can_sort = self.query.trim().is_empty();
        if let Some(drag) = &mut self.tile_drag {
            if can_sort && drag.update(p) {
                let id = drag.id.clone();
                let drag_len = drag.preview.len();
                let own = self
                    .dock
                    .items
                    .iter()
                    .find(|i| i.id == id)
                    .and_then(|i| i.group.clone());
                let toolbar_count = self.toolbar_count();
                self.motion.toolbar_hover_count(None, toolbar_count, self.now());
                self.motion.hover(None, p, self.now());
                self.motion.press(None, self.now());
                let target = self.group_at(hwnd, p, &id);
                self.motion.group_target(
                    target.as_deref().filter(|g| Some(*g) != own.as_deref()),
                    self.now(),
                );
                let columns = self.columns(hwnd);
                let cell = (self.dimensions(hwnd).0 - 26) as f32 / columns as f32;
                let row = self.row_height() as f32;
                let top = self.grid_top() as f32;
                let scroll = self.scroll.value(self.now());
                let (_, layout) = self.cached_visible_and_layout(hwnd);
                let best = layout
                    .cells
                    .iter()
                    .take(drag_len)
                    .enumerate()
                    .min_by(|(_, &(ca, ra)), (_, &(cb, rb))| {
                        let d2 = |c: usize, r: usize| {
                            let cx = 16. + c as f32 * cell + (cell - 6.) * 0.5;
                            let cy = top + r as f32 * row - scroll + (row - 4.) * 0.5;
                            (p[0] - cx).powi(2) + (p[1] - cy).powi(2)
                        };
                        d2(ca, ra).total_cmp(&d2(cb, rb))
                    })
                    .map(|(idx, _)| idx);
                if let Some(drag) = &mut self.tile_drag {
                    drag.target_group = target.clone();
                    if target.is_none() || target == own {
                        if let Some(index) = best {
                            drag.reorder(index);
                        }
                    }
                }
                self.arm_motion(hwnd);
                return;
            }
        }
        self.hover_tile(hwnd, p);
    }
    pub(super) unsafe fn cancel_pointer(&mut self, hwnd: HWND) {
        self.clear_pressed = false;
        self.toolbar_pressed = None;
        self.add_pressed = false;
        self.bar_drag = None;
        if GetCapture() == hwnd {
            ReleaseCapture();
        }
        if self.tile_drag.take().is_some() {
            self.suppress_click_until = self.now() + 500.;
        }
        self.motion.press(None, self.now());
        self.motion.hover(None, [0.; 2], self.now());
        self.motion.search_clear_hover(false, self.now());
        self.motion.group_target(None, self.now());
        self.hover = None;
        self.arm_motion(hwnd);
    }
    pub(super) unsafe fn pointer_up(&mut self, hwnd: HWND) {
        let Some(drag) = self.tile_drag.take() else {
            return;
        };
        ReleaseCapture();
        let now = self.now();
        self.motion.press(None, now);
        if drag.active {
            let target = drag.target_group.clone();
            if self
                .dock
                .commit_drag(&drag.preview, &drag.id, target.as_deref())
            {
                self.save();
                if !self.settings.hwnd.is_null() {
                    self.settings.content_cache = None;
                    InvalidateRect(self.settings.hwnd, null(), 0);
                }
                let (visible, grid_layout) = self.cached_visible_and_layout(hwnd);
                let columns = self.columns(hwnd);
                let cell = (self.dimensions(hwnd).0 - 26) / columns as i32;
                if let Some(pos) = visible
                    .iter()
                    .position(|i| self.dock.items[*i].id == drag.id)
                {
                    let (col, sr) = grid_layout
                        .cells
                        .get(pos)
                        .copied()
                        .unwrap_or((pos % columns, pos / columns));
                    let to = [
                        (16 + col as i32 * cell) as f32,
                        (self.grid_top() + sr as i32 * self.row_height()) as f32
                            - self.scroll.value(self.now()),
                    ];
                    self.motion.landing = Some(Landing {
                        id: drag.id.clone(),
                        from: drag.point(),
                        to,
                        start: now,
                    });
                }
            }
            self.suppress_click_until = now + 500.;
            self.motion.group_target(None, now);
            self.motion.hover(None, drag.pointer, now);
        } else if now >= self.suppress_click_until && GetKeyState(VK_CONTROL as i32) >= 0 {
            if let Some(index) = self.dock.items.iter().position(|i| i.id == drag.id) {
                self.launch(hwnd, index);
            }
        }
        self.arm_motion(hwnd);
    }
    pub(super) unsafe fn launch(&mut self, hwnd: HWND, index: usize) {
        let now = self.now();
        let Some(item) = self.dock.items.get(index) else {
            return;
        };
        if now < self.suppress_click_until
            || now < self.open_busy_until
            || self.pending_launch.is_some()
            || self
                .last_open
                .as_ref()
                .is_some_and(|(id, at)| id == &item.id && now - *at < 700.)
        {
            return;
        }
        let id = item.id.clone();
        self.last_open = Some((id.clone(), now));
        self.open_busy_until = now + 280.;
        self.motion.launch(id.clone(), now);
        self.pending_launch = Some(id);
        SetTimer(hwnd, LAUNCH_TIMER, 32, None);
        self.arm_motion(hwnd);
        InvalidateRect(hwnd, null(), 0);
    }
    pub(super) fn item_icon_opacity(&self, id: &str, now: f64) -> f32 {
        if !self.cut_ids.contains(id) {
            return 1.0;
        }
        let Some(&start) = self.cut_times.get(id) else {
            return CUT_DIM_OPACITY;
        };
        let elapsed = now - start;
        if elapsed < CUT_HOLD_MS {
            CUT_DIM_OPACITY
        } else if elapsed >= CUT_HOLD_MS + CUT_FADE_MS {
            1.0
        } else {
            let t = ((elapsed - CUT_HOLD_MS) / CUT_FADE_MS).clamp(0.0, 1.0) as f32;
            let eased = crate::motion::bezier(t, [0.25, 0.1, 0.25, 1.0]);
            CUT_DIM_OPACITY + (1.0 - CUT_DIM_OPACITY) * eased
        }
    }
    pub(super) fn cut_animating(&self, now: f64) -> bool {
        self.cut_ids.iter().any(|id| {
            self.cut_times.get(id).is_some_and(|&start| {
                let elapsed = now - start;
                elapsed >= CUT_HOLD_MS && elapsed < CUT_HOLD_MS + CUT_FADE_MS
            })
        })
    }
    pub(super) fn prune_expired_cuts(&mut self, now: f64) {
        let expire_after = CUT_HOLD_MS + CUT_FADE_MS;
        let cut_ids = &mut self.cut_ids;
        self.cut_times.retain(|id, &mut start| {
            let keep = cut_ids.contains(id) && now - start < expire_after;
            if !keep {
                cut_ids.remove(id);
            }
            keep
        });
    }
    pub(super) unsafe fn motion_tick(&mut self, hwnd: HWND) {
        let now = self.now();
        self.prune_expired_cuts(now);
        let resized = self.apply_resize();
        if let Some(drag) = &self.tile_drag {
            if drag.active && now - drag.scrolled > 70. {
                let p = drag.pointer;
                let (_, height) = self.dimensions(hwnd);
                let delta = if p[1] > (height - 35) as f32 {
                    24.
                } else if p[1] < (self.grid_top() + 20) as f32 {
                    -24.
                } else {
                    0.
                };
                self.scroll.by(delta, now);
                if let Some(d) = &mut self.tile_drag {
                    d.scrolled = now;
                }
                self.pointer_move(hwnd, p);
            }
        }
        if self.tile_drag.is_none()
            && self.bar_drag.is_none()
            && self.popup.is_none()
            && self.pointer[0] >= 0.
            && (self.scroll.moving(now) || self.hover.is_none())
        {
            self.hover_tile(hwnd, self.pointer);
        }
        let active = self.motion.tick(now)
            || self.scroll.moving(now)
            || self.tile_drag.as_ref().is_some_and(|d| d.active)
            || self.popup.as_ref().is_some_and(|p| p.moving(now))
            || self.group_selection_moving(now)
            || self.cut_animating(now)
            || self.cache_pending;
        let timer_active = active;
        if !timer_active {
            KillTimer(hwnd, MOTION_TIMER);
            self.motion.timer_running = false;
            self.motion.clock = None;
        }
        if active || resized || !timer_active {
            InvalidateRect(hwnd, null(), 0);
        }
    }
    const HOVER_STEADY_SCALE: f32 = 1.055;
    const PRESS_STEADY_SCALE: f32 = 0.97;

    pub(super) fn same_parity_px(base_px: u32, ideal_px: f32) -> u32 {
        let base = base_px.max(1) as i32;
        let delta = ((ideal_px - base as f32) * 0.5).round() as i32 * 2;
        (base + delta).max(1) as u32
    }

    fn zoomed_eff_scale(icon_size: i32, dpi: f32, scale: f32) -> f32 {
        let rest_px = (icon_size as f32 * dpi).round().max(1.) as u32;
        let base = rest_px as f32;
        let steady_hover_px =
            Self::same_parity_px(rest_px, icon_size as f32 * Self::HOVER_STEADY_SCALE * dpi) as f32;
        let steady_press_px =
            Self::same_parity_px(rest_px, icon_size as f32 * Self::PRESS_STEADY_SCALE * dpi) as f32;
        let settled_hover_scale = steady_hover_px / base;
        let settled_press_scale = steady_press_px / base;
        if scale >= 1.0 {
            1.0 + (scale - 1.0) / (Self::HOVER_STEADY_SCALE - 1.0) * (settled_hover_scale - 1.0)
        } else {
            1.0 - (1.0 - scale) / (1.0 - Self::PRESS_STEADY_SCALE) * (1.0 - settled_press_scale)
        }
    }
    fn ensure_zoomed_icon(&mut self, id: &str, target_px: u32) -> bool {
        let Some(Icon::Image(source)) = self.icons.get(id) else {
            return false;
        };
        let source_id = source.identity();
        self.zoom_cache_seq = self.zoom_cache_seq.wrapping_add(1);
        let seq = self.zoom_cache_seq;
        let key = (id.to_owned(), target_px);
        if let Some((old_id, last_seq, _)) = self.zoomed_icons.get_mut(&key) {
            if *old_id == source_id {
                *last_seq = seq;
                return true;
            }
        }
        if let Some(image) = source.resized(target_px) {
            self.profile_counts[1] += 1;
            self.zoomed_icons.insert(key, (source_id, seq, image));
            return true;
        }
        false
    }
    fn ensure_zoomed_icon_2x(&mut self, id: &str, base_px: u32) -> bool {
        let Some(Icon::Image(source)) = self.icons.get(id) else {
            return false;
        };
        let target_2x = base_px.saturating_mul(2);
        if target_2x == 0 {
            return false;
        }
        let source_id = source.identity();
        self.zoom_cache_seq = self.zoom_cache_seq.wrapping_add(1);
        let seq = self.zoom_cache_seq;
        let key = (id.to_owned(), base_px);
        if let Some((old_id, last_seq, _)) = self.zoomed_icons_2x.get_mut(&key) {
            if *old_id == source_id {
                *last_seq = seq;
                return true;
            }
        }
        if let Some(image) = source.resized(target_2x) {
            self.profile_counts[1] += 1;
            self.zoomed_icons_2x.insert(key, (source_id, seq, image));
            return true;
        }
        false
    }
    fn ensure_zoomed_label(
        &mut self,
        id: &str,
        name: &str,
        cell_w: f32,
        scale: f32,
        dpi: f32,
        text_color: u32,
        text_has_shadow: bool,
    ) -> i32 {
        let font_size = 11.0 * scale;
        let font_size_q = (font_size * 32.).round() as i32;
        let rest_px = (self.dock.icon_size as f32 * dpi).round().max(1.) as u32;
        let rest_lw_px = Self::same_parity_px(rest_px, (cell_w - 6.).max(1.) * dpi);
        let rest_label_w = rest_lw_px as f32 / dpi;
        let ideal_lw_px = (((cell_w - 6.).max(1.) * scale + 6.0).min(cell_w * scale)).max(1.0) * dpi;
        let zoomed_lw_px =
            Self::same_parity_px(rest_px, ideal_lw_px).max(if scale >= 1.0 { rest_lw_px } else { 1 });
        let label_w = zoomed_lw_px as f32 / dpi;
        let label_h = (20.0 * scale * 64.).round() / 64.;
        let width_q = rest_lw_px as i32;
        let dpi_bits = dpi.to_bits();
        let wanted = ZoomedLabelKey {
            name: name.to_owned(),
            width_q,
            font_size_q,
            dpi_bits,
            text_color,
            has_shadow: text_has_shadow,
        };
        self.zoom_cache_seq = self.zoom_cache_seq.wrapping_add(1);
        let seq = self.zoom_cache_seq;
        let cache_key = (id.to_owned(), font_size_q);
        if let Some((old_key, last_seq, _, _, _)) = self.zoomed_labels.get_mut(&cache_key) {
            if *old_key == wanted {
                *last_seq = seq;
                return font_size_q;
            }
        }
        self.profile_counts[2] += 1;
        let fitted = Canvas::fit_label(name, rest_label_w, 20.0, 11.0, dpi);
        let hi_res = Canvas::label_scaled_supersampled(
            &fitted, label_w, label_h, font_size, dpi, text_color, 2,
        );
        if let Some(image) = hi_res
            .as_ref()
            .and_then(render::Image::downsample_2x)
            .or_else(|| {
                Canvas::label_scaled_exact(&fitted, label_w, label_h, font_size, dpi, text_color)
            })
        {
            let shadow = if text_has_shadow {
                let pad = (2. * scale * dpi).ceil() as u32;
                image.shadow(dpi * scale * 0.65, 80, pad).map(|s| (pad, s))
            } else {
                None
            };
            self.zoomed_labels
                .insert(cache_key, (wanted, seq, image, hi_res, shadow));
        }
        font_size_q
    }
    pub(super) unsafe fn paint_item(
        &mut self,
        dc: HDC,
        batch: Option<&render::Batch>,
        item_idx: usize,
        r: [f32; 4],
        scale: f32,
        lift: f32,
        ghost: bool,
        tilt: f32,
    ) {
        if !self.icons.contains_key(&self.dock.items[item_idx].id) {
            if self.icon_budget > 0 {
                self.icon_budget = self.icon_budget.saturating_sub(1);
                let item = self.dock.items[item_idx].clone();
                self.cache_icon(&item);
            } else {
                self.cache_pending = true;
            }
        }
        let mut p = palette(self.dock.light);
        p.text = self.search_ink;
        p.muted = self.search_muted;
        let labels_visible = self.labels_visible();
        let dpi = self.dpi;
        let icon_size = self.dock.icon_size;
        let resizing_drag = self.resize_drag.is_some();
        let scrolling = self.scroll.moving(self.paint_time);
        let item_id = self.dock.items[item_idx].id.clone();
        let item_name = self.dock.items[item_idx].name.clone();
        let icon_opacity = self.item_icon_opacity(&item_id, self.paint_time);
        let rest_px = (icon_size as f32 * dpi).round().max(1.) as u32;
        if let Some(Icon::Image(source)) = self.icons.get(&item_id) {
            let key = (source.identity(), rest_px);
            if self
                .scaled_icons
                .get(&item_id)
                .is_none_or(|(old, _)| *old != key)
            {
                if let Some(image) = source.resized(rest_px) {
                    self.profile_counts[1] += 1;
                    if let Some((pad, shadow)) = image.icon_shadow() {
                        self.icon_shadows.insert(item_id.clone(), (pad, shadow));
                    }
                    self.scaled_icons.insert(item_id.clone(), (key, image));
                }
            }
        }
        let x_moving = self
            .motion
            .nodes
            .get(&item_id)
            .is_some_and(|node| node.x.moving(self.paint_time));
        let translating = scrolling
            || x_moving
            || self
                .motion
                .nodes
                .get(&item_id)
                .is_some_and(|node| node.y.moving(self.paint_time));
        let text_has_shadow = crate::contrast::luminance(p.text) > 0.5;
        if !text_has_shadow {
            self.label_shadows.remove(&item_id);
        }
        let mut deferred_label = false;
        if labels_visible {
            let rest_lw_px = Self::same_parity_px(rest_px, (r[2] - r[0] - 6.).max(1.) * dpi);
            let width = rest_lw_px as f32 / dpi;
            let width_q = rest_lw_px as i32;
            let dpi_bits = dpi.to_bits();
            let same_style = self.labels.get(&item_id).is_some_and(|(old, _)| {
                old.name == item_name && old.dpi_bits == dpi_bits && old.text_color == p.text
            });
            let live_reuse = resizing_drag && same_style;
            let exact_label = same_style
                && self
                    .labels
                    .get(&item_id)
                    .is_some_and(|(old, _)| old.width_q == width_q);
            let needs_label = !live_reuse && !exact_label;
            deferred_label = needs_label && self.label_budget == 0 && same_style;
            self.cache_pending |= deferred_label;
            if needs_label && !deferred_label {
                self.label_budget = self.label_budget.saturating_sub(1);
                self.profile_counts[2] += 1;
                if let Some(image) = Canvas::label(&item_name, width, 20., dpi, p.text) {
                    let pad = (2. * dpi).ceil() as u32;
                    if text_has_shadow {
                        if let Some(shadow) = image.shadow(dpi * 0.65, 80, pad) {
                            self.label_shadows.insert(item_id.clone(), (pad, shadow));
                        }
                    }
                    let key = LabelKey {
                        name: item_name.clone(),
                        width_q,
                        dpi_bits,
                        text_color: p.text,
                    };
                    self.labels.insert(item_id.clone(), (key, image));
                }
            }
        }
        let resizing = resizing_drag || deferred_label;
        let zoomed = (scale - 1.).abs() >= 0.0001;
        let lifted = lift.abs() >= 0.0001;
        let scaled_or_lifted = zoomed || lifted;
        let center = (r[0] + r[2]) * 0.5;
        let rest_icon_left_px = (center * dpi - rest_px as f32 * 0.5).round();
        let anchor_cx = if !x_moving {
            (rest_icon_left_px + rest_px as f32 * 0.5) / dpi
        } else {
            center
        };
        if !ghost && !resizing_drag && tilt.abs() < 0.001 && zoomed {
            let eff_scale = Self::zoomed_eff_scale(icon_size, dpi, scale);
            let scale_moving = self
                .motion
                .nodes
                .get(&item_id)
                .is_some_and(|n| n.scale.moving(self.paint_time) || n.lift.moving(self.paint_time))
                || ((scale - Self::HOVER_STEADY_SCALE).abs() >= 0.001
                    && (scale - Self::PRESS_STEADY_SCALE).abs() >= 0.001);
            let center_y = r[1] + lift + 8. + icon_size as f32 * 0.5;
            let draw_icon_shadow = |this: &Self, b: &render::Batch, shadow_center: [f32; 2], opacity: f32| {
                if let Some((pad, shadow)) = this.icon_shadows.get(&item_id) {
                    let rest_icon_px = this.scaled_icons.get(&item_id).map_or(
                        (icon_size as f32 * dpi).round().max(1.),
                        |(_, img)| img.pixel_size()[0].max(1) as f32,
                    );
                    let slot_dip = (icon_size as f32 * dpi).round().max(1.) / dpi;
                    let spread = *pad as f32 / rest_icon_px * slot_dip;
                    let bx = shadow_center[0] - slot_dip * 0.5;
                    let by = shadow_center[1] - slot_dip * 0.5;
                    b.blit_scaled_alpha(
                        shadow,
                        [
                            bx - spread + 0.65,
                            by - spread + 1.2,
                            bx + slot_dip + spread + 0.65,
                            by + slot_dip + spread + 1.2,
                        ],
                        shadow_center,
                        eff_scale,
                        opacity,
                    );
                }
            };
            if scale >= 1.0 {
                let sprite_scale = if scale > Self::HOVER_STEADY_SCALE + 0.001 {
                    scale
                } else {
                    Self::HOVER_STEADY_SCALE
                };
                let sprite_eff_scale = Self::zoomed_eff_scale(icon_size, dpi, sprite_scale);
                let target_px = (icon_size as f32 * sprite_eff_scale * dpi).round().max(1.) as u32;
                let icon_ready = if !scale_moving {
                    self.ensure_zoomed_icon(&item_id, target_px)
                } else {
                    self.ensure_zoomed_icon_2x(&item_id, target_px)
                };
                if icon_ready {
                    let font_size_q = if labels_visible {
                        Some(self.ensure_zoomed_label(
                            &item_id,
                            &item_name,
                            r[2] - r[0],
                            sprite_scale,
                            dpi,
                            p.text,
                            text_has_shadow,
                        ))
                    } else {
                        None
                    };
                    if let Some(b) = batch {
                        let icon_ok = if !scale_moving {
                            if let Some((_, _, zoomed_icon)) =
                                self.zoomed_icons.get(&(item_id.clone(), target_px))
                            {
                                let side_dip = target_px as f32 / dpi;
                                let ix = if !x_moving {
                                    (anchor_cx * dpi - target_px as f32 * 0.5).round() / dpi
                                } else {
                                    anchor_cx - side_dip * 0.5
                                };
                                let iy = if !translating {
                                    (center_y * dpi - target_px as f32 * 0.5).round() / dpi
                                } else {
                                    center_y - side_dip * 0.5
                                };
                                draw_icon_shadow(
                                    self,
                                    b,
                                    [ix + side_dip * 0.5, iy + side_dip * 0.5],
                                    icon_opacity,
                                );
                                b.blit_alpha(
                                    zoomed_icon,
                                    [ix, iy, ix + side_dip, iy + side_dip],
                                    icon_opacity,
                                    !translating,
                                )
                            } else {
                                false
                            }
                        } else if let Some((_, _, zoomed_icon_2x)) =
                            self.zoomed_icons_2x.get(&(item_id.clone(), target_px))
                        {
                            let p =
                                ((scale - 1.0) / (sprite_scale - 1.0).max(1e-4)).clamp(0.0, 1.0);
                            let dy0 = if !translating {
                                let rest_cy = r[1] + 8. + icon_size as f32 * 0.5;
                                let rest_snapped_cy = ((r[1] * dpi).round()
                                    + (8.0 * dpi).round()
                                    + rest_px as f32 * 0.5)
                                    / dpi;
                                rest_snapped_cy - rest_cy
                            } else {
                                0.0
                            };
                            let dy1 = if !translating {
                                let settled_cy = r[1] - 1.5 + 8. + icon_size as f32 * 0.5;
                                let settled_snapped_cy = ((settled_cy * dpi
                                    - target_px as f32 * 0.5)
                                    .round()
                                    + target_px as f32 * 0.5)
                                    / dpi;
                                settled_snapped_cy - settled_cy
                            } else {
                                0.0
                            };
                            let icon_cx = anchor_cx;
                            let icon_cy = center_y + dy0 + (dy1 - dy0) * p;
                            let size_dip = (rest_px as f32 / dpi) * eff_scale;
                            let icon_rect = [
                                icon_cx - size_dip * 0.5,
                                icon_cy - size_dip * 0.5,
                                icon_cx + size_dip * 0.5,
                                icon_cy + size_dip * 0.5,
                            ];
                            draw_icon_shadow(self, b, [icon_cx, icon_cy], icon_opacity);
                            b.blit_scaled_smooth_alpha(
                                zoomed_icon_2x,
                                icon_rect,
                                [icon_cx, icon_cy],
                                1.0,
                                icon_opacity,
                            )
                        } else {
                            false
                        };
                        if icon_ok {
                            if let Some(fs_q) = font_size_q {
                                if let Some((_, _, zoomed_label, zoomed_label_2x, zoomed_shadow)) =
                                    self.zoomed_labels.get(&(item_id.clone(), fs_q))
                                {
                                    let unscaled_y = r[1] + lift + icon_size as f32 + 14.0;
                                    let lw_px = zoomed_label.pixel_size()[0] as f32;
                                    let lh_px = zoomed_label.pixel_size()[1] as f32;
                                    if !scale_moving {
                                        let label_top =
                                            center_y + (unscaled_y - center_y) * sprite_scale;
                                        let mut rect = render::label_rect(
                                            zoomed_label,
                                            anchor_cx,
                                            label_top,
                                            dpi,
                                            false,
                                        );
                                        if !x_moving {
                                            let lx = (anchor_cx * dpi - lw_px * 0.5).round() / dpi;
                                            rect[0] = lx;
                                            rect[2] = lx + lw_px / dpi;
                                        }
                                        if !translating {
                                            let ly = (label_top * dpi).round() / dpi;
                                            rect[1] = ly;
                                            rect[3] = ly + lh_px / dpi;
                                        }
                                        if text_has_shadow {
                                            if let Some((pad, shadow)) = zoomed_shadow {
                                                let spread = *pad as f32 / dpi;
                                                let mut shadow_rect = [
                                                    rect[0] - spread + 0.2 * sprite_scale,
                                                    rect[1] - spread + 0.65 * sprite_scale,
                                                    rect[2] + spread + 0.2 * sprite_scale,
                                                    rect[3] + spread + 0.65 * sprite_scale,
                                                ];
                                                if !x_moving {
                                                    let sx = (shadow_rect[0] * dpi).round() / dpi;
                                                    shadow_rect[2] = sx
                                                        + shadow.pixel_size()[0] as f32 / dpi;
                                                    shadow_rect[0] = sx;
                                                }
                                                b.blit(shadow, shadow_rect, !translating);
                                            }
                                        }
                                        b.blit(zoomed_label, rect, !translating);
                                    } else {
                                        let p = ((scale - 1.0) / (sprite_scale - 1.0).max(1e-4))
                                            .clamp(0.0, 1.0);
                                        let rel = scale / sprite_scale;
                                        let label_top_steady =
                                            center_y + (unscaled_y - center_y) * sprite_scale;
                                        let settled_cy = r[1] - 1.5 + 8. + icon_size as f32 * 0.5;
                                        let settled_unscaled_y =
                                            r[1] - 1.5 + icon_size as f32 + 14.0;
                                        let settled_top = settled_cy
                                            + (settled_unscaled_y - settled_cy) * sprite_scale;
                                        let ldy1 = if !translating {
                                            (settled_top * dpi).round() / dpi - settled_top
                                        } else {
                                            0.0
                                        };
                                        let lx = anchor_cx - (lw_px / dpi) * 0.5;
                                        let ly = label_top_steady + ldy1 * p;
                                        let r_steady = [lx, ly, lx + lw_px / dpi, ly + lh_px / dpi];
                                        if text_has_shadow {
                                            if let Some((pad, shadow)) = zoomed_shadow {
                                                let spread = *pad as f32 / dpi;
                                                let s_settled_x0 =
                                                    lx - spread + 0.2 * sprite_scale;
                                                let s_settled_y0 = (settled_top + ldy1)
                                                    - spread
                                                    + 0.65 * sprite_scale;
                                                let sdx1 = if !x_moving {
                                                    (s_settled_x0 * dpi).round() / dpi
                                                        - s_settled_x0
                                                } else {
                                                    0.0
                                                };
                                                let sdy1 = if !translating {
                                                    (s_settled_y0 * dpi).round() / dpi
                                                        - s_settled_y0
                                                } else {
                                                    0.0
                                                };
                                                let sw = shadow.pixel_size()[0] as f32 / dpi;
                                                let sh = shadow.pixel_size()[1] as f32 / dpi;
                                                let sx = r_steady[0] - spread
                                                    + 0.2 * sprite_scale
                                                    + sdx1 * p;
                                                let sy = r_steady[1] - spread
                                                    + 0.65 * sprite_scale
                                                    + sdy1 * p;
                                                b.blit_scaled(
                                                    shadow,
                                                    [sx, sy, sx + sw, sy + sh],
                                                    [anchor_cx, center_y],
                                                    rel,
                                                );
                                            }
                                        }
                                        if let Some(hi_res) = zoomed_label_2x {
                                            b.blit_scaled_smooth(
                                                hi_res,
                                                r_steady,
                                                [anchor_cx, center_y],
                                                rel,
                                            );
                                        } else {
                                            b.blit_scaled(
                                                zoomed_label,
                                                r_steady,
                                                [anchor_cx, center_y],
                                                rel,
                                            );
                                        }
                                    }
                                }
                            }
                            return;
                        }
                    }
                }
            } else if !scale_moving {
                let target_px = (icon_size as f32 * eff_scale * dpi).round().max(1.) as u32;
                if self.ensure_zoomed_icon(&item_id, target_px) {
                    let font_size_q = if labels_visible {
                        Some(self.ensure_zoomed_label(
                            &item_id,
                            &item_name,
                            r[2] - r[0],
                            scale,
                            dpi,
                            p.text,
                            text_has_shadow,
                        ))
                    } else {
                        None
                    };
                    if let (Some(b), Some((_, _, zoomed_icon))) =
                        (batch, self.zoomed_icons.get(&(item_id.clone(), target_px)))
                    {
                        let side_dip = target_px as f32 / dpi;
                        let ix = if !x_moving {
                            (anchor_cx * dpi - target_px as f32 * 0.5).round() / dpi
                        } else {
                            anchor_cx - side_dip * 0.5
                        };
                        let iy = if !translating {
                            (center_y * dpi - target_px as f32 * 0.5).round() / dpi
                        } else {
                            center_y - side_dip * 0.5
                        };
                        draw_icon_shadow(
                            self,
                            b,
                            [ix + side_dip * 0.5, iy + side_dip * 0.5],
                            icon_opacity,
                        );
                        if b.blit_alpha(
                            zoomed_icon,
                            [ix, iy, ix + side_dip, iy + side_dip],
                            icon_opacity,
                            !translating,
                        ) {
                            if let Some(fs_q) = font_size_q {
                                if let Some((_, _, zoomed_label, _, zoomed_shadow)) =
                                    self.zoomed_labels.get(&(item_id.clone(), fs_q))
                                {
                                    let unscaled_y = r[1] + lift + icon_size as f32 + 14.0;
                                    let label_top = center_y + (unscaled_y - center_y) * scale;
                                    let mut rect = render::label_rect(
                                        zoomed_label,
                                        anchor_cx,
                                        label_top,
                                        dpi,
                                        false,
                                    );
                                    let lw_px = zoomed_label.pixel_size()[0] as f32;
                                    let lh_px = zoomed_label.pixel_size()[1] as f32;
                                    if !x_moving {
                                        let lx = (anchor_cx * dpi - lw_px * 0.5).round() / dpi;
                                        rect[0] = lx;
                                        rect[2] = lx + lw_px / dpi;
                                    }
                                    if !translating {
                                        let ly = (label_top * dpi).round() / dpi;
                                        rect[1] = ly;
                                        rect[3] = ly + lh_px / dpi;
                                    }
                                    if text_has_shadow {
                                        if let Some((pad, shadow)) = zoomed_shadow {
                                            let spread = *pad as f32 / dpi;
                                            let mut shadow_rect = [
                                                rect[0] - spread + 0.2 * scale,
                                                rect[1] - spread + 0.65 * scale,
                                                rect[2] + spread + 0.2 * scale,
                                                rect[3] + spread + 0.65 * scale,
                                            ];
                                            if !x_moving {
                                                let sx = (shadow_rect[0] * dpi).round() / dpi;
                                                shadow_rect[2] =
                                                    sx + shadow.pixel_size()[0] as f32 / dpi;
                                                shadow_rect[0] = sx;
                                            }
                                            b.blit(shadow, shadow_rect, !translating);
                                        }
                                    }
                                    b.blit(zoomed_label, rect, !translating);
                                }
                            }
                            return;
                        }
                    }
                }
            } else if self.ensure_zoomed_icon_2x(&item_id, rest_px) {
                if let (Some(b), Some((_, _, zoomed_icon_2x))) =
                    (batch, self.zoomed_icons_2x.get(&(item_id.clone(), rest_px)))
                {
                    let dy0 = if !translating {
                        let rest_cy = r[1] + 8. + icon_size as f32 * 0.5;
                        let rest_snapped_cy = ((r[1] * dpi).round()
                            + (8.0 * dpi).round()
                            + rest_px as f32 * 0.5)
                            / dpi;
                        rest_snapped_cy - rest_cy
                    } else {
                        0.0
                    };
                    let icon_cy = center_y + dy0;
                    draw_icon_shadow(self, b, [anchor_cx, icon_cy], icon_opacity);
                    let size_dip = (rest_px as f32 / dpi) * eff_scale;
                    let icon_rect = [
                        anchor_cx - size_dip * 0.5,
                        icon_cy - size_dip * 0.5,
                        anchor_cx + size_dip * 0.5,
                        icon_cy + size_dip * 0.5,
                    ];
                    if b.blit_scaled_smooth_alpha(
                        zoomed_icon_2x,
                        icon_rect,
                        [anchor_cx, icon_cy],
                        1.0,
                        icon_opacity,
                    ) {
                        if labels_visible {
                            if let Some((_, rest_label)) = self.labels.get(&item_id) {
                                let y = r[1] + lift + icon_size as f32 + 14.0;
                                let rect = render::label_rect(
                                    rest_label,
                                    anchor_cx,
                                    y,
                                    dpi,
                                    !translating && !x_moving,
                                );
                                if text_has_shadow {
                                    if let Some((pad, shadow)) = self.label_shadows.get(&item_id) {
                                        let spread = *pad as f32 / dpi;
                                        b.blit_scaled(
                                            shadow,
                                            [
                                                rect[0] - spread + 0.2,
                                                rect[1] - spread + 0.65,
                                                rect[2] + spread + 0.2,
                                                rect[3] + spread + 0.65,
                                            ],
                                            [anchor_cx, center_y],
                                            scale,
                                        );
                                    }
                                }
                                b.blit_scaled(rest_label, rect, [anchor_cx, center_y], scale);
                            }
                        }
                        return;
                    }
                }
            }
        }
        if !ghost && icon_opacity < 0.999 && !resizing_drag && !zoomed && tilt.abs() < 0.001 {
            if let (Some(b), Some((_, rest_icon))) = (batch, self.scaled_icons.get(&item_id)) {
                let slot_dip = rest_px as f32 / dpi;
                let ix = if !x_moving {
                    rest_icon_left_px / dpi
                } else {
                    center - slot_dip * 0.5
                };
                let lift_snapped =
                    !translating && (!lifted || (lift * dpi - (lift * dpi).round()).abs() < 0.01);
                let iy = if lift_snapped {
                    ((r[1] + lift + 8.) * dpi).round() / dpi
                } else {
                    r[1] + lift + 8.
                };
                if let Some((pad, shadow)) = self.icon_shadows.get(&item_id) {
                    let rest_icon_px = rest_icon.pixel_size()[0].max(1) as f32;
                    let spread = *pad as f32 / rest_icon_px * slot_dip;
                    b.blit_alpha(
                        shadow,
                        [
                            ix - spread + 0.65,
                            iy - spread + 1.2,
                            ix + slot_dip + spread + 0.65,
                            iy + slot_dip + spread + 1.2,
                        ],
                        icon_opacity,
                        false,
                    );
                }
                if b.blit_alpha(
                    rest_icon,
                    [ix, iy, ix + slot_dip, iy + slot_dip],
                    icon_opacity,
                    lift_snapped,
                ) {
                    if labels_visible {
                        if let Some((_, rest_label)) = self.labels.get(&item_id) {
                            let y = r[1] + lift + icon_size as f32 + 14.;
                            let label_snap = lift_snapped && !x_moving;
                            let rect =
                                render::label_rect(rest_label, anchor_cx, y, dpi, label_snap);
                            if text_has_shadow {
                                if let Some((pad, shadow)) = self.label_shadows.get(&item_id) {
                                    let spread = *pad as f32 / dpi;
                                    b.blit(
                                        shadow,
                                        [
                                            rect[0] - spread + 0.2,
                                            y - spread + 0.65,
                                            rect[2] + spread + 0.2,
                                            rect[3] + spread + 0.65,
                                        ],
                                        false,
                                    );
                                }
                            }
                            b.blit(rest_label, rect, label_snap);
                        }
                    }
                    return;
                }
            }
        }
        if !ghost
            && icon_opacity >= 0.999
            && (resizing_drag || (!zoomed && tilt.abs() < 0.001))
        {
            if let Some((_, icon)) = self.scaled_icons.get(&item_id) {
                let icon_id = icon.identity();
                let dpi_bits = dpi.to_bits();
                let label_key = if labels_visible {
                    self.labels.get(&item_id).map(|(k, _)| k)
                } else {
                    None
                };
                let size = [
                    (64. * (r[2] - r[0])).round() / 64.,
                    (64. * (r[3] - r[1])).round() / 64.,
                ];
                let size_q = [
                    (64. * (r[2] - r[0])).round() as i32,
                    (64. * (r[3] - r[1])).round() as i32,
                ];
                let same_style = |old: &TileKey| {
                    old.name == item_name
                        && old.icon_id == icon_id
                        && old.dpi_bits == dpi_bits
                        && old.text_color == p.text
                        && old.labels_visible == labels_visible
                        && old.icon_size == icon_size
                        && old.label_key.as_ref() == label_key
                };
                let live_reuse = resizing
                    && self
                        .tile_cache
                        .get(&item_id)
                        .is_some_and(|(old, _, _)| same_style(old));
                let exact_hit = self
                    .tile_cache
                    .get(&item_id)
                    .is_some_and(|(old, _, _)| same_style(old) && old.size_q == size_q);
                if !live_reuse && !exact_hit {
                    let icon_shadow = self
                        .icon_shadows
                        .get(&item_id)
                        .map(|(p, image)| (*p, image));
                    let label = if labels_visible {
                        self.labels.get(&item_id).map(|(_, image)| {
                            (
                                image,
                                self.label_shadows
                                    .get(&item_id)
                                    .map(|(p, image)| (*p, image)),
                            )
                        })
                    } else {
                        None
                    };
                    self.profile_counts[3] += 1;
                    if let Some((pad, image)) = Canvas::tile(
                        icon,
                        icon_shadow,
                        label,
                        size,
                        icon_size as f32,
                        dpi,
                    ) {
                        let key = TileKey {
                            name: item_name.clone(),
                            icon_id,
                            dpi_bits,
                            text_color: p.text,
                            labels_visible,
                            icon_size,
                            label_key: label_key.cloned(),
                            size_q,
                        };
                        self.tile_cache.insert(item_id.clone(), (key, pad, image));
                    }
                }
                if let Some((cached_key, pad, image)) = self.tile_cache.get(&item_id) {
                    let size = image.pixel_size();
                    let width = size[0] as f32 / dpi;
                    let height = size[1] as f32 / dpi;
                    let left = if x_moving {
                        center - width * 0.5
                    } else {
                        let x_in_tile_px =
                            ((pad + (r[2] - r[0]) * 0.5) * dpi - rest_px as f32 * 0.5).round();
                        (rest_icon_left_px - x_in_tile_px) / dpi
                    };
                    let key_matches = same_style(cached_key) && cached_key.size_q == size_q;
                    if !resizing && tilt.abs() < 0.001 && key_matches && lifted {
                        let rect = [
                            left,
                            r[1] + lift - pad,
                            left + width,
                            r[1] + lift - pad + height,
                        ];
                        let lift_snapped =
                            !translating && (lift * dpi - (lift * dpi).round()).abs() < 0.01;
                        if let Some(b) = batch {
                            if b.blit(image, rect, lift_snapped) {
                                return;
                            }
                        }
                        let canvas = Canvas::new(dc, dpi);
                        if lift_snapped {
                            canvas.image_snapped(image, rect);
                        } else {
                            canvas.image(image, rect);
                        }
                        return;
                    } else if resizing || !scaled_or_lifted {
                        let rect = [
                            left,
                            r[1] - pad,
                            left + width,
                            r[1] - pad + height,
                        ];
                        if !resizing {
                            if let Some(b) = batch {
                                if b.blit(image, rect, !translating) {
                                    return;
                                }
                            }
                        }
                        let canvas = Canvas::new(dc, dpi);
                        if resizing {
                            canvas.clipped_image(
                                image,
                                rect,
                                [r[0] - pad, r[1] - pad, r[2] + pad, r[3] + pad],
                            );
                        } else if translating {
                            canvas.image(image, rect);
                        } else {
                            canvas.image_snapped(image, rect);
                        }
                        return;
                    }
                }
            }
        }
        let eff_scale = if zoomed && !ghost {
            Self::zoomed_eff_scale(icon_size, dpi, scale)
        } else {
            scale
        };
        let sprite_scale = if zoomed && ghost && scale > 1.0 {
            1.06f32.max(scale)
        } else if zoomed && !ghost && scale >= 1.0 {
            if scale > Self::HOVER_STEADY_SCALE + 0.001 {
                scale
            } else {
                Self::HOVER_STEADY_SCALE
            }
        } else {
            scale
        };
        let sprite_eff_scale = if zoomed && !ghost {
            Self::zoomed_eff_scale(icon_size, dpi, sprite_scale)
        } else {
            sprite_scale
        };
        let icon_target_px = if zoomed {
            (icon_size as f32 * sprite_eff_scale * dpi).round().max(1.) as u32
        } else {
            rest_px
        };
        if zoomed {
            self.ensure_zoomed_icon(&item_id, icon_target_px);
        }
        let zoomed_label_fs_q = if labels_visible && zoomed {
            Some(self.ensure_zoomed_label(
                &item_id,
                &item_name,
                r[2] - r[0],
                sprite_scale,
                dpi,
                p.text,
                text_has_shadow,
            ))
        } else {
            None
        };
        let canvas = Canvas::new(dc, dpi);
        if ghost {
            let cx = (r[0] + r[2]) / 2.;
            let cy = (r[1] + r[3]) / 2.;
            canvas.transform_about([cx, cy], scale, tilt);
            for i in (1..=7).rev() {
                let spread = i as f32 * 1.4;
                canvas.round(
                    [
                        r[0] - spread,
                        r[1] + 8. - spread,
                        r[2] + spread,
                        r[3] + 8. + spread,
                    ],
                    20. + spread,
                    0,
                    7,
                    false,
                    false,
                );
            }
            canvas.glass_surface(r, 20., 48, self.dock.light);
        }
        let size = icon_size as f32 * if ghost { 1. } else { eff_scale };
        let center = (r[0] + r[2]) / 2.;
        let y = r[1] + 8. + lift + (icon_size as f32 - size) / 2.;
        let icon_rect = [center - size / 2., y, center + size / 2., y + size];
        if let Some((pad, shadow)) = self.icon_shadows.get(&item_id) {
            let px = self
                .scaled_icons
                .get(&item_id)
                .map_or((icon_size as f32 * dpi).round().max(1.), |(_, img)| {
                    img.pixel_size()[0].max(1) as f32
                });
            let spread = *pad as f32 / px * size;
            let srect = [
                icon_rect[0] - spread + 0.65,
                icon_rect[1] - spread + 1.2,
                icon_rect[2] + spread + 0.65,
                icon_rect[3] + spread + 1.2,
            ];
            if ghost || zoomed {
                canvas.image_cpu_alpha(shadow, srect, icon_opacity);
            } else {
                canvas.image_alpha(shadow, srect, icon_opacity);
            }
        }
        match self.icons.get(&item_id) {
            Some(Icon::Image(image)) => {
                let image = if zoomed {
                    self.zoomed_icons
                        .get(&(item_id.clone(), icon_target_px))
                        .map(|(_, _, img)| img)
                        .or_else(|| self.scaled_icons.get(&item_id).map(|(_, img)| img))
                        .unwrap_or(image)
                } else {
                    self.scaled_icons
                        .get(&item_id)
                        .map_or(image, |(_, img)| img)
                };
                if ghost || zoomed {
                    canvas.image_cpu_alpha(image, icon_rect, icon_opacity);
                } else {
                    canvas.image_alpha(image, icon_rect, icon_opacity);
                }
            }
            Some(Icon::Shell(handle))
                if !handle.is_null() && (!render::has_alpha(dc) || icon_opacity < 0.999) =>
            {
                if icon_opacity < 0.999 {
                    if let Some(img) = render::Image::from_icon(*handle) {
                        if ghost || zoomed {
                            canvas.image_cpu_alpha(&img, icon_rect, icon_opacity);
                        } else {
                            canvas.image_alpha(&img, icon_rect, icon_opacity);
                        }
                    } else if !render::has_alpha(dc) {
                        DrawIconEx(
                            dc,
                            (icon_rect[0] * dpi) as i32,
                            (icon_rect[1] * dpi) as i32,
                            *handle,
                            (size * dpi) as i32,
                            (size * dpi) as i32,
                            0,
                            null_mut(),
                            DI_NORMAL,
                        );
                    }
                } else {
                    DrawIconEx(
                        dc,
                        (icon_rect[0] * dpi) as i32,
                        (icon_rect[1] * dpi) as i32,
                        *handle,
                        (size * dpi) as i32,
                        (size * dpi) as i32,
                        0,
                        null_mut(),
                        DI_NORMAL,
                    );
                }
            }
            _ => {
                canvas.round(
                    icon_rect,
                    12.,
                    p.text,
                    (25. * icon_opacity).round() as u8,
                    false,
                    false,
                );
                let mut buf = [0u8; 4];
                let ch = item_name.chars().next().unwrap_or('·').encode_utf8(&mut buf);
                canvas.text_alpha(
                    ch,
                    icon_rect,
                    size * 0.5,
                    true,
                    p.text,
                    1,
                    (255. * icon_opacity).round() as u8,
                );
            }
        }
        if labels_visible {
            if let Some(fs_q) = zoomed_label_fs_q {
                if let Some((_, _, zoomed_label, _, zoomed_shadow)) =
                    self.zoomed_labels.get(&(item_id.clone(), fs_q))
                {
                    if ghost {
                        let y = r[1] + icon_size as f32 + 14.;
                        let w = zoomed_label.pixel_size()[0] as f32 / (dpi * sprite_scale);
                        let h = zoomed_label.pixel_size()[1] as f32 / (dpi * sprite_scale);
                        let rect = [center - w * 0.5, y, center + w * 0.5, y + h];
                        let clip = render::label_clip(r[2] - r[0] - 6., center, y, dpi, false);
                        if let Some((pad, shadow)) = zoomed_shadow {
                            let spread = *pad as f32 / (dpi * sprite_scale);
                            canvas.clipped_image(
                                shadow,
                                [
                                    rect[0] - spread + 0.2,
                                    y - spread + 0.65,
                                    rect[2] + spread + 0.2,
                                    rect[3] + spread + 0.65,
                                ],
                                [
                                    clip[0] - spread,
                                    y - spread,
                                    clip[2] + spread,
                                    clip[3] + spread + 1.,
                                ],
                            );
                        }
                        canvas.clipped_image(zoomed_label, rect, clip);
                    } else {
                        let rel = scale / sprite_scale;
                        let center_y = r[1] + lift + 8. + icon_size as f32 * 0.5;
                        let unscaled_y = r[1] + lift + icon_size as f32 + 14.;
                        let label_top = center_y + (unscaled_y - center_y) * scale;
                        let w = zoomed_label.pixel_size()[0] as f32 / dpi * rel;
                        let h = zoomed_label.pixel_size()[1] as f32 / dpi * rel;
                        let settled = (scale - sprite_scale).abs() < 0.001;
                        let (lx, ly) = if !translating && settled {
                            (
                                (center * dpi - zoomed_label.pixel_size()[0] as f32 * 0.5).round()
                                    / dpi,
                                (label_top * dpi).round() / dpi,
                            )
                        } else {
                            (center - w * 0.5, label_top)
                        };
                        let rect = [lx, ly, lx + w, ly + h];
                        let clip = [rect[0], rect[1], rect[2], rect[3]];
                        if let Some((pad, shadow)) = zoomed_shadow {
                            let spread = *pad as f32 / dpi * rel;
                            canvas.clipped_image(
                                shadow,
                                [
                                    rect[0] - spread + 0.2 * scale,
                                    rect[1] - spread + 0.65 * scale,
                                    rect[2] + spread + 0.2 * scale,
                                    rect[3] + spread + 0.65 * scale,
                                ],
                                [
                                    clip[0] - spread,
                                    rect[1] - spread,
                                    clip[2] + spread,
                                    clip[3] + spread + 1.,
                                ],
                            );
                        }
                        canvas.clipped_image(zoomed_label, rect, clip);
                    }
                }
            } else if let Some((_, image)) = self.labels.get(&item_id) {
                let y = r[1] + if ghost { 0. } else { lift } + icon_size as f32 + 14.;
                let rect = render::label_rect(
                    image,
                    (r[0] + r[2]) * 0.5,
                    y,
                    dpi,
                    !translating && !ghost,
                );
                let clip = render::label_clip(
                    r[2] - r[0] - 6.,
                    (r[0] + r[2]) * 0.5,
                    y,
                    dpi,
                    !translating && !ghost,
                );
                if let Some((pad, shadow)) = self.label_shadows.get(&item_id) {
                    let spread = *pad as f32 / dpi;
                    canvas.clipped_image(
                        shadow,
                        [
                            rect[0] - spread + 0.2,
                            y - spread + 0.65,
                            rect[2] + spread + 0.2,
                            rect[3] + spread + 0.65,
                        ],
                        [
                            clip[0] - spread,
                            y - spread,
                            clip[2] + spread,
                            clip[3] + spread + 1.,
                        ],
                    );
                }
                canvas.clipped_image(image, rect, clip);
            }
        }
    }
    pub(super) unsafe fn paint_tiles(
        &mut self,
        dc: HDC,
        hwnd: HWND,
        w: i32,
        h: i32,
        px_w: i32,
        px_h: i32,
        skip_groups: bool,
        can_cache_groups: bool,
        groups_key: String,
    ) -> (usize, usize, usize, i32, i32) {
        let batch = render::Batch::new(dc, self.dpi);
        let drawing_started = std::time::Instant::now();
        let now = self.paint_time;
        self.prune_expired_cuts(now);
        let columns = self.columns(hwnd);
        let rows = self.page_rows(hwnd);
        let row = self.row_height();
        let top = self.grid_top();
        let (visible, grid_layout) = self.cached_visible_and_layout(hwnd);
        if self.tile_cache.len() > 128
            || self.zoomed_icons.len() > 64
            || self.zoomed_icons_2x.len() > 64
            || self.zoomed_labels.len() > 64
        {
            let keep: std::collections::HashSet<&str> = self
                .dock
                .items
                .iter()
                .filter(|i| !i.catalog)
                .map(|i| i.id.as_str())
                .chain(visible.iter().map(|i| self.dock.items[*i].id.as_str()))
                .collect();
            if self.tile_cache.len() > 128 {
                self.tile_cache.retain(|id, _| keep.contains(id.as_str()));
                self.labels.retain(|id, _| keep.contains(id.as_str()));
                self.label_shadows.retain(|id, _| keep.contains(id.as_str()));
                self.scaled_icons.retain(|id, _| keep.contains(id.as_str()));
                self.icon_shadows.retain(|id, _| keep.contains(id.as_str()));
            }
            if self.zoomed_icons.len() > 64
                || self.zoomed_icons_2x.len() > 64
                || self.zoomed_labels.len() > 64
            {
                self.zoomed_icons.retain(|(id, _), _| keep.contains(id.as_str()));
                self.zoomed_icons_2x.retain(|(id, _), _| keep.contains(id.as_str()));
                self.zoomed_labels.retain(|(id, _), _| keep.contains(id.as_str()));
                if self.zoomed_icons.len() > 64
                    || self.zoomed_icons_2x.len() > 64
                    || self.zoomed_labels.len() > 64
                {
                    let mut active: std::collections::HashSet<&str> =
                        std::collections::HashSet::new();
                    if let Some(id) = self.motion.hovered.as_deref() {
                        active.insert(id);
                    }
                    if let Some(id) = self.motion.pressed.as_deref() {
                        active.insert(id);
                    }
                    if let Some(pos) = self.hover {
                        if let Some(&idx) = visible.get(pos) {
                            active.insert(self.dock.items[idx].id.as_str());
                        }
                    }
                    if let Some(d) = self.tile_drag.as_ref().filter(|d| d.active) {
                        active.insert(d.id.as_str());
                    }
                    if let Some(l) = self.motion.landing.as_ref() {
                        active.insert(l.id.as_str());
                    }
                    for (id, node) in &self.motion.nodes {
                        if node.scale.moving(now)
                            || node.lift.moving(now)
                            || (node.scale.sample(now) - 1.0).abs() >= 0.0001
                            || node.lift.sample(now).abs() >= 0.0001
                        {
                            active.insert(id.as_str());
                        }
                    }
                    if self.zoomed_icons.len() > 64 {
                        let mut victims: Vec<((String, u32), u64)> = self
                            .zoomed_icons
                            .iter()
                            .filter(|((id, _), _)| !active.contains(id.as_str()))
                            .map(|(k, (_, seq, _))| (k.clone(), *seq))
                            .collect();
                        victims.sort_by_key(|(_, seq)| *seq);
                        let excess = self.zoomed_icons.len() - 64;
                        for (k, _) in victims.into_iter().take(excess) {
                            self.zoomed_icons.remove(&k);
                        }
                    }
                    if self.zoomed_icons_2x.len() > 64 {
                        let mut victims: Vec<((String, u32), u64)> = self
                            .zoomed_icons_2x
                            .iter()
                            .filter(|((id, _), _)| !active.contains(id.as_str()))
                            .map(|(k, (_, seq, _))| (k.clone(), *seq))
                            .collect();
                        victims.sort_by_key(|(_, seq)| *seq);
                        let excess = self.zoomed_icons_2x.len() - 64;
                        for (k, _) in victims.into_iter().take(excess) {
                            self.zoomed_icons_2x.remove(&k);
                        }
                    }
                    if self.zoomed_labels.len() > 64 {
                        let mut victims: Vec<((String, i32), u64)> = self
                            .zoomed_labels
                            .iter()
                            .filter(|((id, _), _)| !active.contains(id.as_str()))
                            .map(|(k, (_, seq, _, _, _))| (k.clone(), *seq))
                            .collect();
                        victims.sort_by_key(|(_, seq)| *seq);
                        let excess = self.zoomed_labels.len() - 64;
                        for (k, _) in victims.into_iter().take(excess) {
                            self.zoomed_labels.remove(&k);
                        }
                    }
                }
            }
        }
        let has_add = self.query.trim().is_empty() && self.group_selection.is_none();
        let total = visible.len() + usize::from(has_add);
        let content_end = top as f32 + grid_layout.rows as f32 * row as f32;
        let bottom = h as f32 - 14.;
        self.scroll.bounds(
            if content_end > bottom {
                content_end - bottom + 28.
            } else {
                0.
            },
            now,
        );
        let scroll = self.scroll.value(now);
        let scrolling = self.scroll.moving(now);
        let cell = (w - 26) / columns as i32;
        let dragging = self.tile_drag.as_ref().is_some_and(|d| d.active);
        let layout_sync_key = (
            self.dock_revision,
            self.layout_generation.get(),
            w,
            h,
            columns,
            self.labels_visible(),
            self.search_visible(),
        );
        if dragging || layout_sync_key != self.synced_layout_key {
            let layout: Vec<_> = (0..total)
                .map(|pos| {
                    let id = visible
                        .get(pos)
                        .map_or_else(|| "__add".into(), |i| self.dock.items[*i].id.clone());
                    let (col, sr) = grid_layout
                        .cells
                        .get(pos)
                        .copied()
                        .unwrap_or((pos % columns, pos / columns));
                    let point = [(16 + col as i32 * cell) as f32, (top + sr as i32 * row) as f32];
                    (id, point)
                })
                .collect();
            let item_ids: std::collections::HashSet<&str> =
                self.dock.items.iter().map(|item| item.id.as_str()).collect();
            self.motion
                .nodes
                .retain(|id, _| id == "__add" || item_ids.contains(id.as_str()));
            self.motion.sync(&layout, now, self.resize_drag.is_none());
            self.synced_layout_key = if dragging {
                (0, 0, 0, 0, 0, false, false)
            } else {
                layout_sync_key
            };
        }
        let accent = self.selection_color();
        let low_power = crate::motion::low_power();
        let moving_win = self.moving_window || crate::fusion::is_moving(hwnd);
        let allow_liquid = !(low_power && self.resize_drag.is_some());
        if !skip_groups {
            for (group, cells) in &grid_layout.group_runs {
                let mut row_spans: Vec<[f32; 4]> = Vec::new();
                let mut idx = 0usize;
                while idx < cells.len() {
                    let (col_start, sr) = cells[idx];
                    let mut count = 1usize;
                    while idx + count < cells.len()
                        && cells[idx + count].1 == sr
                        && cells[idx + count].0 == col_start + count
                    {
                        count += 1;
                    }
                    let x = ((16 + col_start as i32 * cell) as f32 * self.dpi).round() / self.dpi;
                    let y = (top + sr as i32 * row) as f32 - scroll;
                    row_spans.push([
                        x,
                        y,
                        x + cell as f32 * count as f32 - 6.,
                        y + row as f32 - 4.,
                    ]);
                    idx += count;
                }
                for comp in crate::render::split_connected_group_spans(&row_spans, 20.0 * 1.5) {
                    let mut by0 = f32::INFINITY;
                    let mut by1 = f32::NEG_INFINITY;
                    for s in &comp {
                        by0 = by0.min(s[1]);
                        by1 = by1.max(s[3]);
                    }
                    if by1 < (top - 14) as f32 || by0 > bottom {
                        continue;
                    }
                    if !moving_win || (!low_power && crate::glass::liquid_glass()) {
                        if (allow_liquid
                            && (self.dock.opacity < 100. || crate::glass::liquid_glass()))
                            || (!allow_liquid && self.dock.opacity < 100.)
                        {
                            if let Some(background) = &self.background {
                                background.restore_glass_group(dc, &comp, 20., allow_liquid);
                            }
                        }
                    }
                    let amount = if scrolling {
                        0.
                    } else {
                        self.motion.group_alpha(group, now)
                    };
                    if self.resize_drag.is_none()
                        && amount <= 0.001
                        && batch.group_poly_surface(&comp, 20., !scrolling)
                    {
                        // Blitted directly via batch
                    } else {
                        let canvas = Canvas::new(dc, self.dpi);
                        canvas.group_poly_surface_live(&comp, 20.);
                        if amount > 0.001 {
                            let verts = crate::render::ortho_group_polygon(&comp);
                            canvas.poly_round(&verts, 20., accent, (amount * 46.) as u8, false);
                            canvas.poly_round(&verts, 20., accent, (amount * 205.) as u8, true);
                        }
                    }
                }
            }
            if can_cache_groups && !grid_layout.group_runs.is_empty() {
                crate::render::flush(dc);
                let cache = self
                    .groups_base
                    .take()
                    .filter(|b| b.width == px_w && b.height == px_h && b.dpi == self.dpi)
                    .or_else(|| crate::compositor::Buffer::plain(px_w, px_h, self.dpi));
                if let Some(cache) = cache {
                    cache.copy_from(dc);
                    self.groups_base = Some(cache);
                    self.groups_base_key = groups_key;
                } else {
                    self.groups_base_key.clear();
                }
            } else {
                self.groups_base_key.clear();
            }
        }
        let group_ms = drawing_started.elapsed().as_secs_f64() * 1000.;
        if visible.is_empty() && !self.query.is_empty() {
            let ink = self.search_ink;
            self.text(
                dc,
                if self.catalog_rx.is_some() {
                    "Searching installed apps..."
                } else {
                    "No matching apps"
                },
                [20, 124, w - 20, 164],
                15,
                false,
                ink,
                DT_CENTER,
            );
        }
        for pos in 0..total {
            let id_str: &str = visible
                .get(pos)
                .map_or("__add", |&idx| self.dock.items[idx].id.as_str());
            let (col, sr) = grid_layout
                .cells
                .get(pos)
                .copied()
                .unwrap_or((pos % columns, pos / columns));
            let target = [(16 + col as i32 * cell) as f32, (top + sr as i32 * row) as f32];
            let visual = self.motion.visual(id_str, target, now);
            let [x, content_y] = visual.position;
            let y = content_y - scroll;
            let offscreen = y + (row as f32) < (top - 14) as f32 || y > bottom;
            if offscreen
                && (scrolling
                    || self.resize_drag.is_some()
                    || pos >= visible.len()
                    || self.dock.items[visible[pos]].catalog
                    || self.tile_cache.contains_key(id_str))
            {
                continue;
            }
            let r = [x, y, x + cell as f32 - 6., y + row as f32 - 4.];
            let mut p = palette(self.dock.light);
            p.text = self.search_ink;
            p.muted = self.search_muted;
            let is_multi_selected = self.multi_selected.contains(id_str);
            let is_popup_target = self
                .popup
                .as_ref()
                .is_some_and(|p| p.targets_item(id_str));
            let selected = (self.keyboard_selection && self.selected == pos)
                || is_popup_target
                || is_multi_selected;
            let hover = if self.resize_drag.is_some() {
                0.
            } else {
                visual.hover.max(if selected { 1. } else { 0. })
            };
            if hover > 0.001 {
                let bright = self.dock.light || crate::contrast::luminance(p.text) < 0.5;
                let glow_alpha = (visual.hover * if bright { 34. } else { 42. }) as u8;
                if !batch.hover_surface(r, 20., hover, bright) {
                    Canvas::new(dc, self.dpi).hover_surface(r, 20., hover, bright);
                }
                if !batch.hover_glow(r, 20., visual.pointer, glow_alpha) {
                    Canvas::new(dc, self.dpi).glow(r, 20., visual.pointer, 0xffffff, glow_alpha);
                }
            }
            if is_multi_selected || is_popup_target {
                let c = Canvas::new(dc, self.dpi);
                c.round(
                    r,
                    20.,
                    accent,
                    if is_multi_selected { 38 } else { 24 },
                    false,
                    false,
                );
                c.round(
                    r,
                    20.,
                    accent,
                    if is_multi_selected { 205 } else { 155 },
                    true,
                    false,
                );
            }
            if visual.launch > 0.001 {
                let c = Canvas::new(dc, self.dpi);
                c.round(r, 20., accent, (visual.launch * 30.) as u8, false, false);
                c.round(r, 20., accent, (visual.launch * 170.) as u8, true, false);
                c.glow(
                    r,
                    20.,
                    [(r[0] + r[2]) / 2., r[1] + 30.],
                    accent,
                    (visual.launch * 110.) as u8,
                );
            }
            if id_str == "__add" {
                let cell_w = r[2] - r[0];
                let cell_h = r[3] - r[1];
                let add_key = (
                    (cell_w * self.dpi).round() as i32,
                    (cell_h * self.dpi).round() as i32,
                    self.dock.icon_size,
                    self.dpi.to_bits(),
                    p.text,
                    p.muted,
                    self.labels_visible(),
                );
                if hover <= 0.001
                    && (visual.scale - 1.0).abs() < 0.001
                    && !(self.dock.opacity < 100. && scrolling)
                {
                    if self.add_tile.as_ref().is_none_or(|(k, _)| *k != add_key) {
                        let cw = add_key.0.max(1) as u32;
                        let ch = add_key.1.max(1) as u32;
                        let half = self.dock.icon_size as f32 / 2.;
                        let cx_local = cell_w / 2.;
                        let cy_local = 8. + half;
                        let add = [
                            cx_local - half,
                            cy_local - half,
                            cx_local + half,
                            cy_local + half,
                        ];
                        let arm = 6.5 * 20. / 24.;
                        let stroke = 1.7 * 20. / 24.;
                        let labels_visible = self.labels_visible();
                        let icon_size = self.dock.icon_size as f32;
                        if let Some(image) = Canvas::render_sprite(cw, ch, self.dpi, |c| {
                            c.round(add, 13., p.text, 12, false, false);
                            c.round(add, 13., p.text, 90, true, true);
                            c.line(
                                &[(cx_local, cy_local - arm), (cx_local, cy_local + arm)],
                                p.text,
                                255,
                                stroke,
                            );
                            c.line(
                                &[(cx_local - arm, cy_local), (cx_local + arm, cy_local)],
                                p.text,
                                255,
                                stroke,
                            );
                            if labels_visible {
                                c.text(
                                    "Add",
                                    [0., icon_size + 14., cell_w, icon_size + 34.],
                                    11.,
                                    true,
                                    p.muted,
                                    1,
                                );
                            }
                        }) {
                            self.add_tile = Some((add_key, image));
                        }
                    }
                    if let Some((_, image)) = &self.add_tile {
                        if batch.blit(image, r, !scrolling) {
                            continue;
                        }
                    }
                }
                let _add_alpha = if self.dock.opacity < 100. && scrolling {
                    render::AlphaBatch::new(dc, self.dpi)
                } else {
                    None
                };
                let c = Canvas::new(dc, self.dpi);
                let half = self.dock.icon_size as f32 * visual.scale * (1. + hover * 0.04) / 2.;
                let center = (r[0] + r[2]) / 2.;
                let cy = y + 8. + self.dock.icon_size as f32 / 2.;
                let add = [center - half, cy - half, center + half, cy + half];
                c.round(add, 13., p.text, 12, false, false);
                c.round(
                    add,
                    13.,
                    p.text,
                    (90. + hover * 60.) as u8,
                    true,
                    true,
                );
                drop(c);
                self.symbols
                    .draw(dc, self.dpi, 6, center - 10., cy - 10., 20., p.text);
                let c = Canvas::new(dc, self.dpi);
                if self.labels_visible() {
                    c.text(
                        "Add",
                        [
                            x,
                            y + self.dock.icon_size as f32 + 14.,
                            r[2],
                            y + self.dock.icon_size as f32 + 34.,
                        ],
                        11.,
                        true,
                        p.muted,
                        1,
                    );
                }
                continue;
            }
            let dragged = self
                .tile_drag
                .as_ref()
                .is_some_and(|d| d.active && d.id == id_str);
            let landing = self.motion.landing.as_ref().is_some_and(|l| l.id == id_str);
            if dragged || landing {
                if dragged {
                    let c = Canvas::new(dc, self.dpi);
                    c.round(r, 20., p.text, 13, false, false);
                    c.round(r, 20., p.text, 66, true, true);
                }
                continue;
            }
            let item_idx = visible[pos];
            let scale = if self.group_selection.is_some() {
                1.
            } else {
                visual.scale
            };
            let lift = if self.group_selection.is_some() {
                0.
            } else {
                visual.lift
            };
            self.paint_item(dc, Some(&batch), item_idx, r, scale, lift, false, 0.);
            if !offscreen && is_multi_selected && self.group_selection.is_none() {
                let c = Canvas::new(dc, self.dpi);
                group_selection::paint_circular_checkbox(&c, r, accent, 235, 0xffffff, 180, 255);
            }
            if !offscreen {
                self.paint_group_checkbox(dc, &self.dock.items[item_idx].id, r);
            }
        }
        drop(batch);
        if self.motion.tick(now)
            || scrolling
            || self.tile_drag.as_ref().is_some_and(|d| d.active)
            || self.popup.as_ref().is_some_and(|p| p.moving(now))
            || self.group_selection_moving(now)
            || self.cut_animating(now)
            || self.cache_pending
        {
            self.ensure_motion_timer(hwnd);
        }
        if std::env::var_os("LUMEN_TRACE_FRAMES").is_some() {
            eprintln!(
                "native-grid group={:.2} all={:.2}",
                group_ms,
                drawing_started.elapsed().as_secs_f64() * 1000.
            );
        }
        (columns, rows, total, row, top)
    }
    pub(super) unsafe fn paint_floating(&mut self, dc: HDC, hwnd: HWND, w: i32) {
        let now = self.paint_time;
        let cell = (w - 26) / self.columns(hwnd) as i32;
        let row = self.row_height();
        let floating = if let Some(d) = self.tile_drag.as_ref().filter(|d| d.active) {
            Some((d.id.clone(), d.point(), 1.06, 1.5))
        } else {
            self.motion.landing.as_ref().map(|l| {
                let t =
                    crate::motion::bezier(((now - l.start) / 260.) as f32, [0.22, 0.9, 0.24, 1.]);
                (
                    l.id.clone(),
                    l.point(now),
                    1. + 0.06 * (1. - t),
                    1.5 * (1. - t),
                )
            })
        };
        if let Some((id, [x, y], scale, rotation)) = floating {
            if let Some(item_idx) = self.dock.items.iter().position(|i| i.id == id) {
                self.paint_item(
                    dc,
                    None,
                    item_idx,
                    [x, y, x + cell as f32 - 6., y + row as f32 - 4.],
                    scale,
                    0.,
                    true,
                    rotation,
                );
            }
        }
        if let Some((id, frame)) = self
            .motion
            .launch_frame(now)
            .map(|(id, frame)| (id.to_owned(), frame))
        {
            if frame.alpha > 0.001 {
                let origin = self
                    .motion
                    .nodes
                    .get(&id)
                    .map(|n| [n.x.sample(now), n.y.sample(now)])
                    .or_else(|| {
                        let columns = self.columns(hwnd);
                        let (visible, gl) = self.cached_visible_and_layout(hwnd);
                        visible
                            .iter()
                            .position(|idx| self.dock.items[*idx].id == id)
                            .map(|pos| {
                                let (col, sr) = gl
                                    .cells
                                    .get(pos)
                                    .copied()
                                    .unwrap_or((pos % columns, pos / columns));
                                [
                                    (16 + col as i32 * cell) as f32,
                                    (self.grid_top() + sr as i32 * row) as f32,
                                ]
                            })
                    });
                if let (Some([x, content_y]), Some(item)) = (
                    origin,
                    self.dock.items.iter().find(|i| i.id == id).cloned(),
                ) {
                    let scroll = self.scroll.value(now);
                    let cx = x + (cell as f32 - 6.) * 0.5;
                    let cy = (content_y - scroll) + 8. + self.dock.icon_size as f32 * 0.5;
                    let size = self.dock.icon_size as f32 * frame.scale;
                    let icon_rect = [
                        cx - size * 0.5,
                        cy - size * 0.5,
                        cx + size * 0.5,
                        cy + size * 0.5,
                    ];
                    let canvas = Canvas::new(dc, self.dpi);
                    if let Some(image) = self
                        .icons
                        .get(&item.id)
                        .and_then(|icon| match icon {
                            Icon::Image(img) => Some(img),
                            _ => None,
                        })
                        .or_else(|| self.scaled_icons.get(&item.id).map(|(_, img)| img))
                    {
                        canvas.image_cpu_alpha(image, icon_rect, frame.alpha);
                    } else {
                        let ink = palette(self.dock.light).text;
                        canvas.round(
                            icon_rect,
                            12. * frame.scale,
                            ink,
                            (25. * frame.alpha).round() as u8,
                            false,
                            false,
                        );
                        canvas.text_alpha(
                            &item.name.chars().next().unwrap_or('·').to_string(),
                            icon_rect,
                            size * 0.5,
                            true,
                            ink,
                            1,
                            (255. * frame.alpha).round() as u8,
                        );
                    }
                }
            }
        }
    }
}
