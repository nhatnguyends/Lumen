//! Pointer interactions are local to the dock HWND; no global input polling.
use super::*;
use crate::motion::{Drag, Landing, Point};
pub(super) const MOTION_TIMER: usize = 3;
pub(super) const LAUNCH_TIMER: usize = 4;
pub(super) const CARET_TIMER: usize = 5;
pub(super) const HOVER_REVEAL_TIMER: usize = 11;
pub(super) const CUT_DIM_OPACITY: f32 = 0.45;
pub(super) const CUT_HOLD_MS: f64 = 5000.0;
pub(super) const CUT_FADE_MS: f64 = 350.0;
#[derive(Clone, Copy)]
pub(super) struct ItemZoom {
    pub icon_scale: f32,
    pub icon_steady: f32,
    pub label_scale: f32,
    pub label_steady: f32,
}
pub(super) struct PendingRevealedTile {
    pub item_idx: usize,
    pub pos: usize,
    pub r: [f32; 4],
    pub visual: crate::motion::Visual,
    pub hl_sample: crate::motion::HighlightSample,
    pub reveal_sample: crate::motion::HoverRevealSample,
    pub tile_expand: f32,
    pub press_factor: f32,
    pub allow_liquid: bool,
}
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
        self.sync_or_exit_highlight_after_filter(hwnd, self.now());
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
        let under = WindowFromPoint(point);
        let ours = !under.is_null() && (under == hwnd || IsChild(hwnd, under) != 0);
        ScreenToClient(hwnd, &mut point);
        let (w, h) = self.dimensions(hwnd);
        let p = [point.x as f32 / self.dpi, point.y as f32 / self.dpi];
        let inside = ours
            && crate::compositor::distance(p[0], p[1], w as f32, h as f32, 34., 4.) <= 0.;
        self.widget_hover(hwnd, inside);
        if inside {
            if self.tile_drag.is_none()
                && self.bar_drag.is_none()
                && self.resize_drag.is_none()
                && self.popup.is_none()
            {
                self.hover_tile(hwnd, p);
            }
        } else if self.tile_drag.is_none() {
            self.hover_tile(hwnd, [-1000., -1000.]);
        }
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
    pub(super) unsafe fn tile_content_center(
        &self,
        hwnd: HWND,
        pos: usize,
        id: &str,
        now: f64,
    ) -> Point {
        let (w, _) = self.dimensions(hwnd);
        let columns = self.columns(hwnd);
        let cell = (w - 26) / columns as i32;
        let row = self.row_height();
        let top = self.grid_top();
        let (_, grid_layout) = self.cached_visible_and_layout(hwnd);
        let (col, sr) = grid_layout
            .cells
            .get(pos)
            .copied()
            .unwrap_or((pos % columns, pos / columns));
        let target = [(16 + col as i32 * cell) as f32, (top + sr as i32 * row) as f32];
        let [x, content_y] = self.motion.visual(id, target, now).position;
        let tile_w = cell as f32 - 6.0;
        let tile_h = row as f32 - 4.0;
        [x + tile_w * 0.5, content_y + tile_h * 0.5]
    }
    pub(super) unsafe fn sync_or_exit_highlight_after_filter(&mut self, hwnd: HWND, now: f64) {
        let Some(active_id) = self
            .motion
            .dock_highlight_active_target_id()
            .map(str::to_owned)
        else {
            self.hover = None;
            return;
        };
        let has_add = self.query.trim().is_empty() && self.group_selection.is_none();
        let (visible, _) = self.cached_visible_and_layout(hwnd);
        let new_pos = if active_id == "__add" {
            has_add.then_some(visible.len())
        } else {
            visible
                .iter()
                .position(|&idx| self.dock.items[idx].id == active_id)
        };
        if let Some(pos) = new_pos {
            let center = self.tile_content_center(hwnd, pos, &active_id, now);
            self.motion
                .dock_highlight_sync(&active_id, center, self.scroll.moving(now), now);
            let p = self.pointer;
            self.hover = if p[0] >= 0.0 {
                self.hit(hwnd, p[0] as i32, p[1] as i32)
            } else {
                None
            };
        } else {
            self.motion.dock_highlight_exit(now);
            self.hover = None;
        }
        self.sync_hover_reveal(hwnd, now);
    }
    pub(super) unsafe fn hover_tile(&mut self, hwnd: HWND, p: Point) {
        let now = self.now();
        let (width, height) = self.dimensions(hwnd);
        let prev_toolbar = if self.group_selection.is_none() {
            self.toolbar_hit(width, self.pointer)
        } else {
            None
        };
        let next_toolbar = if self.group_selection.is_none() {
            self.toolbar_hit(width, p)
        } else {
            None
        };
        let hover = if next_toolbar.is_some() {
            None
        } else {
            self.hit(hwnd, p[0] as i32, p[1] as i32)
        };
        let prev_clear = !self.query.is_empty() && self.clear_hit(hwnd, self.pointer);
        let next_clear = !self.query.is_empty() && self.clear_hit(hwnd, p);
        let inside =
            crate::compositor::distance(p[0], p[1], width as f32, height as f32, 34., 4.) <= 0.;
        let toolbar_hl_consistent = if !self.search_visible() || self.group_selection.is_some() {
            self.motion.toolbar_highlight_active_target_id().is_none()
                && !self.motion.toolbar_highlight_sample(now).visible
        } else if let Some(btn) = next_toolbar {
            self.motion.toolbar_highlight_active_target_id()
                == self.toolbar_target_id(btn).as_deref()
        } else if !next_clear
            && hover.is_none()
            && inside
            && self.toolbar_corridor_contains(width, p)
        {
            true
        } else {
            self.motion.toolbar_highlight_active_target_id().is_none()
        };
        if self.pointer == p
            && self.hover == hover
            && prev_toolbar == next_toolbar
            && prev_clear == next_clear
            && toolbar_hl_consistent
        {
            self.sync_hover_reveal(hwnd, now);
            return;
        }
        let toolbar_changed = prev_toolbar != next_toolbar;
        let clear_changed = prev_clear != next_clear;
        self.pointer = p;
        self.hover = hover;
        if toolbar_changed {
            let toolbar_count = self.toolbar_count();
            self.motion
                .toolbar_hover_count(next_toolbar, toolbar_count, now);
        }
        let mut toolbar_hl_changed = false;
        if !self.search_visible() || self.group_selection.is_some() {
            if self.motion.toolbar_highlight_active_target_id().is_some()
                || self.motion.toolbar_highlight_sample(now).visible
            {
                self.motion.toolbar_highlight_hide();
                toolbar_hl_changed = true;
            }
        } else if let Some(btn) = next_toolbar {
            if let Some(id) = self.toolbar_target_id(btn) {
                let center = self.toolbar_button_center(width, btn);
                if self.motion.toolbar_highlight_active_target_id() != Some(id.as_str()) {
                    self.motion.toolbar_highlight_to(&id, center, now);
                    toolbar_hl_changed = true;
                } else {
                    self.motion.toolbar_highlight_sync(&id, center, now);
                }
            }
        } else {
            let corridor_coalesce = !next_clear
                && self.hover.is_none()
                && inside
                && self.toolbar_corridor_contains(width, p);
            if !corridor_coalesce && self.motion.toolbar_highlight_active_target_id().is_some() {
                self.motion.toolbar_highlight_exit(now);
                toolbar_hl_changed = true;
            }
        }
        if clear_changed {
            self.motion.search_clear_hover(next_clear, now);
        }
        let prev_gs_hover = self
            .group_selection
            .as_ref()
            .and_then(|s| s.hover.clone());
        self.group_selection_move(hwnd, p);
        let gs_changed = self
            .group_selection
            .as_ref()
            .and_then(|s| s.hover.clone())
            != prev_gs_hover;
        let suppress_expand = self.scroll.moving(now);
        let mut highlight_retargeted = false;
        if let Some(pos) = self.hover {
            let has_add = self.query.trim().is_empty() && self.group_selection.is_none();
            let id = {
                let (visible, _) = self.cached_visible_and_layout(hwnd);
                visible
                    .get(pos)
                    .map(|i| self.dock.items[*i].id.clone())
                    .or_else(|| (has_add && pos == visible.len()).then(|| "__add".into()))
            };
            if let Some(id) = id {
                if self.motion.dock_highlight_active_target_id() != Some(id.as_str()) {
                    let center = self.tile_content_center(hwnd, pos, &id, now);
                    self.motion
                        .dock_highlight_to(&id, center, suppress_expand, now);
                    highlight_retargeted = true;
                }
            }
        } else if !inside {
            if self.tile_drag.is_none() && self.motion.dock_highlight_active_target_id().is_some() {
                self.motion.dock_highlight_exit(now);
                highlight_retargeted = true;
            }
        }
        if highlight_retargeted
            || toolbar_hl_changed
            || toolbar_changed
            || clear_changed
            || gs_changed
        {
            self.arm_motion(hwnd);
            if !self.frame_queued {
                InvalidateRect(hwnd, null(), 0);
            }
        }
        self.sync_hover_reveal(hwnd, now);
    }
    pub(super) unsafe fn pointer_down(&mut self, hwnd: HWND, pos: usize, p: Point, ctrl: bool) {
        let (visible, grid_layout) = self.cached_visible_and_layout(hwnd);
        let Some(&index) = visible.get(pos) else {
            return;
        };
        let id = self.dock.items[index].id.clone();
        let now = self.now();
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
            if self.motion.dock_highlight_active_target_id() != Some(id.as_str()) {
                let center = self.tile_content_center(hwnd, pos, &id, now);
                self.motion
                    .dock_highlight_to(&id, center, self.scroll.moving(now), now);
            }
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
        if self.motion.dock_highlight_active_target_id() != Some(id.as_str()) {
            let center = self.tile_content_center(hwnd, pos, &id, now);
            self.motion
                .dock_highlight_to(&id, center, self.scroll.moving(now), now);
        }
        self.motion.press(Some(id.clone()), now);
        let columns = self.columns(hwnd);
        let cell = (self.dimensions(hwnd).0 - 26) / columns as i32;
        let (col, sr) = grid_layout
            .cells
            .get(pos)
            .copied()
            .unwrap_or((pos % columns, pos / columns));
        let origin = [
            (16 + col as i32 * cell) as f32,
            (self.grid_top() + sr as i32 * self.row_height()) as f32 - self.scroll.value(now),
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
                let now = self.now();
                let toolbar_count = self.toolbar_count();
                self.motion.toolbar_hover_count(None, toolbar_count, now);
                self.motion.dock_highlight_exit(now);
                self.motion.toolbar_highlight_exit(now);
                self.motion.hover_reveal_exit(now);
                KillTimer(hwnd, HOVER_REVEAL_TIMER);
                self.hover_reveal_timer_target = None;
                self.motion.press(None, now);
                self.hover = None;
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
        let now = self.now();
        self.pointer = [-1000.; 2];
        self.clear_pressed = false;
        self.toolbar_pressed = None;
        self.add_pressed = false;
        self.bar_drag = None;
        if GetCapture() == hwnd {
            ReleaseCapture();
        }
        if self.tile_drag.take().is_some() {
            self.suppress_click_until = now + 500.;
        }
        let toolbar_count = self.toolbar_count();
        self.motion.toolbar_hover_count(None, toolbar_count, now);
        self.motion.toolbar_press(None, toolbar_count, now);
        self.motion.press(None, now);
        self.motion.hover(None, [0.; 2], now);
        self.motion.dock_highlight_exit(now);
        self.motion.toolbar_highlight_exit(now);
        self.motion.hover_reveal_exit(now);
        KillTimer(hwnd, HOVER_REVEAL_TIMER);
        self.hover_reveal_timer_target = None;
        self.motion.search_clear_hover(false, now);
        self.motion.group_target(None, now);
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
            self.hover_tile(hwnd, drag.pointer);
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
        let scroll_moving = self.scroll.moving(now);
        let was_suppressed = self.hover_reveal_suppressed;
        self.motion
            .dock_highlight_set_suppress_expand(scroll_moving, now);
        if scroll_moving {
            self.motion.hover_reveal_set_suppress(true, now);
            if self.hover_reveal_timer_target.take().is_some() {
                KillTimer(hwnd, HOVER_REVEAL_TIMER);
            }
            self.hover_reveal_suppressed = true;
        }
        let scroll_settled = !scroll_moving && was_suppressed;
        if self.tile_drag.is_none()
            && self.bar_drag.is_none()
            && self.popup.is_none()
            && self.pointer[0] >= 0.
            && (scroll_moving || scroll_settled || self.hover.is_none())
        {
            self.hover_tile(hwnd, self.pointer);
        } else if scroll_settled {
            self.sync_hover_reveal(hwnd, now);
        }
        let active = self.motion.tick(now)
            || self.scroll.moving(now)
            || self.tile_drag.as_ref().is_some_and(|d| d.active)
            || self.popup.as_ref().is_some_and(|p| p.moving(now))
            || self.group_selection_moving(now)
            || self.cut_animating(now)
            || self.cache_pending;
        if self.hover_reveal_timer_target.is_some()
            && self.motion.hover_reveal_pending_remaining_ms(now).is_none()
        {
            KillTimer(hwnd, HOVER_REVEAL_TIMER);
            self.hover_reveal_timer_target = None;
        }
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

    fn zoomed_eff_scale_for(icon_size: i32, dpi: f32, scale: f32, steady_hover_scale: f32) -> f32 {
        let rest_px = (icon_size as f32 * dpi).round().max(1.) as u32;
        let base = rest_px as f32;
        let steady_hover_px =
            Self::same_parity_px(rest_px, icon_size as f32 * steady_hover_scale * dpi) as f32;
        let steady_press_px =
            Self::same_parity_px(rest_px, icon_size as f32 * Self::PRESS_STEADY_SCALE * dpi) as f32;
        let settled_hover_scale = steady_hover_px / base;
        let settled_press_scale = steady_press_px / base;
        if scale >= 1.0 {
            let denom = (steady_hover_scale - 1.0).max(1e-4);
            1.0 + (scale - 1.0) / denom * (settled_hover_scale - 1.0)
        } else {
            1.0 - (1.0 - scale) / (1.0 - Self::PRESS_STEADY_SCALE) * (1.0 - settled_press_scale)
        }
    }

    fn zoomed_eff_scale(icon_size: i32, dpi: f32, scale: f32) -> f32 {
        Self::zoomed_eff_scale_for(icon_size, dpi, scale, Self::HOVER_STEADY_SCALE)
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
    fn hover_layout_for(
        &mut self,
        id: &str,
        name: &str,
        tile_w: f32,
        tile_h: f32,
        max_window_w: f32,
        label_steady: f32,
    ) -> render::HoverLabelLayout {
        let dpi = self.dpi;
        let icon_size = self.dock.icon_size;
        let rest_px = (icon_size as f32 * dpi).round().max(1.) as u32;
        let rest_lw_px = Self::same_parity_px(rest_px, (tile_w - 6.).max(1.) * dpi);
        let rest_label_w = rest_lw_px as f32 / dpi;
        let settled_w = (tile_w + 12.0).max(icon_size as f32 * 1.25 + 16.0);
        let settled_h = tile_h + (icon_size as f32 * 0.25).max(12.0) + 2.0;
        let settled_w_bits = settled_w.to_bits();
        let settled_h_bits = settled_h.to_bits();
        let max_window_w_bits = max_window_w.to_bits();
        let tile_h_bits = tile_h.to_bits();
        let label_scale_bits = label_steady.to_bits();
        let dpi_bits = dpi.to_bits();
        self.zoom_cache_seq = self.zoom_cache_seq.wrapping_add(1);
        let seq = self.zoom_cache_seq;
        let key = (
            id.to_owned(),
            rest_lw_px as i32,
            (max_window_w * dpi).round() as i32,
        );
        if let Some(entry) = self.hover_layout_cache.get_mut(&key) {
            if entry.name == name
                && entry.rest_lw_px == rest_lw_px
                && entry.settled_w_bits == settled_w_bits
                && entry.settled_h_bits == settled_h_bits
                && entry.max_window_w_bits == max_window_w_bits
                && entry.icon_size == icon_size
                && entry.tile_h_bits == tile_h_bits
                && entry.label_scale_bits == label_scale_bits
                && entry.dpi_bits == dpi_bits
            {
                entry.seq = seq;
                return entry.layout;
            }
        }
        let layout = Canvas::compute_hover_label_layout(
            name,
            rest_label_w,
            settled_w,
            settled_h,
            max_window_w,
            icon_size,
            tile_h,
            label_steady,
            dpi,
        );
        self.hover_layout_cache.insert(
            key,
            HoverLayoutCacheEntry {
                name: name.to_owned(),
                rest_lw_px,
                settled_w_bits,
                settled_h_bits,
                max_window_w_bits,
                icon_size,
                tile_h_bits,
                label_scale_bits,
                dpi_bits,
                seq,
                layout,
            },
        );
        layout
    }
    fn ensure_revealed_label(
        &mut self,
        id: &str,
        name: &str,
        layout: &render::HoverLabelLayout,
        label_steady: f32,
        dpi: f32,
        text_color: u32,
        text_has_shadow: bool,
    ) -> i32 {
        let font_size = 11.0 * label_steady;
        let font_size_q = (font_size * 32.0).round() as i32;
        let label_w_q = (layout.label_width_dip * dpi).round().max(1.0) as i32;
        let label_h_q = (layout.label_height_dip * dpi).round().max(1.0) as i32;
        let dpi_bits = dpi.to_bits();
        let wanted = RevealedLabelKey {
            name: name.to_owned(),
            label_w_q,
            label_h_q,
            font_size_q,
            wrapped: layout.wrapped,
            dpi_bits,
            text_color,
            has_shadow: text_has_shadow,
        };
        self.zoom_cache_seq = self.zoom_cache_seq.wrapping_add(1);
        let seq = self.zoom_cache_seq;
        let cache_key = (id.to_owned(), font_size_q);
        if let Some((old_key, last_seq, _, _, _)) = self.revealed_labels.get_mut(&cache_key) {
            if *old_key == wanted {
                *last_seq = seq;
                return font_size_q;
            }
        }
        self.profile_counts[2] += 1;
        let hi_res = if layout.wrapped {
            Canvas::label_wrapped_supersampled(
                name,
                layout.label_width_dip,
                layout.label_height_dip,
                font_size,
                dpi,
                text_color,
                2,
            )
        } else {
            Canvas::label_scaled_supersampled(
                name,
                layout.label_width_dip,
                layout.label_height_dip,
                font_size,
                dpi,
                text_color,
                2,
            )
        };
        if let Some(image) = hi_res
            .as_ref()
            .and_then(render::Image::downsample_2x)
            .or_else(|| {
                if layout.wrapped {
                    Canvas::label_wrapped_supersampled(
                        name,
                        layout.label_width_dip,
                        layout.label_height_dip,
                        font_size,
                        dpi,
                        text_color,
                        1,
                    )
                } else {
                    Canvas::label_scaled_exact(
                        name,
                        layout.label_width_dip,
                        layout.label_height_dip,
                        font_size,
                        dpi,
                        text_color,
                    )
                }
            })
        {
            let shadow = if text_has_shadow {
                let pad = (2. * label_steady * dpi).ceil() as u32;
                image
                    .shadow(dpi * label_steady * 0.65, 80, pad)
                    .map(|s| (pad, s))
            } else {
                None
            };
            self.revealed_labels
                .insert(cache_key, (wanted, seq, image, hi_res, shadow));
        }
        font_size_q
    }
    pub(super) unsafe fn sync_hover_reveal(&mut self, hwnd: HWND, now: f64) {
        let suppress = !self.labels_visible()
            || self.scroll.moving(now)
            || self.group_selection.is_some()
            || self.tile_drag.as_ref().is_some_and(|d| d.active)
            || self.popup.is_some()
            || self.resize_drag.is_some();
        self.hover_reveal_suppressed = suppress;

        let hovered_id: Option<(String, bool)> = if suppress {
            None
        } else if let Some(pos) = self.hover {
            let (visible, _) = self.cached_visible_and_layout(hwnd);
            visible.get(pos).map(|&idx| {
                let item = &self.dock.items[idx];
                let id = item.id.clone();
                let name = item.name.clone();
                let (w, _) = self.dimensions(hwnd);
                let columns = self.columns(hwnd);
                let cell = (w - 26) / columns as i32;
                let tile_w = cell as f32 - 6.0;
                let tile_h = self.row_height() as f32 - 4.0;
                let settled_w = (tile_w + 12.0).max(self.dock.icon_size as f32 * 1.25 + 16.0);
                let min_left = 8.0_f32;
                let max_right = (w as f32 - if self.scroll.max > 0.0 { 16.0 } else { 8.0 })
                    .max(min_left + settled_w);
                let max_window_w = (max_right - min_left).max(settled_w);
                let layout = self.hover_layout_for(
                    &id,
                    &name,
                    tile_w,
                    tile_h,
                    max_window_w,
                    Self::HOVER_STEADY_SCALE,
                );
                (id, layout.truncated)
            })
        } else {
            None
        };

        let prev_sample = self.motion.hover_reveal_sample(now);
        let was_visible = matches!(
            prev_sample.phase,
            crate::motion::HoverRevealPhase::Revealing
                | crate::motion::HoverRevealPhase::Revealed
        );

        match hovered_id {
            Some((id, truncated)) => {
                self.motion.hover_reveal_to(&id, truncated, suppress, now);
            }
            None => {
                if suppress {
                    self.motion.hover_reveal_set_suppress(true, now);
                } else {
                    self.motion.hover_reveal_set_suppress(false, now);
                    self.motion.hover_reveal_exit(now);
                }
            }
        }

        let next_sample = self.motion.hover_reveal_sample(now);
        if next_sample.phase == crate::motion::HoverRevealPhase::Pending {
            if self.hover_reveal_timer_target.as_deref() != next_sample.target_id.as_deref() {
                let rem = self
                    .motion
                    .hover_reveal_pending_remaining_ms(now)
                    .unwrap_or(crate::motion::HOVER_REVEAL_DELAY_MS);
                SetTimer(
                    hwnd,
                    HOVER_REVEAL_TIMER,
                    (rem.ceil().max(1.0)) as u32,
                    None,
                );
                self.hover_reveal_timer_target = next_sample.target_id.clone();
            }
        } else if self.hover_reveal_timer_target.take().is_some() {
            KillTimer(hwnd, HOVER_REVEAL_TIMER);
        }

        let changed_from_visible = was_visible
            && (next_sample.phase == crate::motion::HoverRevealPhase::Hidden
                || next_sample.phase == crate::motion::HoverRevealPhase::Pending
                || next_sample.target_id != prev_sample.target_id);
        if next_sample.phase == crate::motion::HoverRevealPhase::Revealing {
            self.arm_motion(hwnd);
            if !self.frame_queued {
                InvalidateRect(hwnd, null(), 0);
            }
        } else if changed_from_visible && !self.frame_queued {
            InvalidateRect(hwnd, null(), 0);
        }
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
                    self.icon_glows.remove(&item_id);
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
    pub(super) unsafe fn paint_item_zoomed(
        &mut self,
        dc: HDC,
        batch: Option<&render::Batch>,
        item_idx: usize,
        r: [f32; 4],
        zoom: ItemZoom,
        lift: f32,
        expand: f32,
    ) {
        if (zoom.icon_scale - 1.0).abs() < 0.0001
            && (zoom.label_scale - 1.0).abs() < 0.0001
            && lift.abs() < 0.0001
        {
            self.paint_item(dc, batch, item_idx, r, 1.0, 0.0, false, 0.0);
            return;
        }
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
                    self.icon_glows.remove(&item_id);
                    self.scaled_icons.insert(item_id.clone(), (key, image));
                }
            }
        }
        if expand > 0.0001 && !self.icon_glows.contains_key(&item_id) {
            if let Some((_, image)) = self.scaled_icons.get(&item_id) {
                if let Some((pad, glow)) = image.icon_glow() {
                    self.icon_glows.insert(item_id.clone(), (pad, glow));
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
            let deferred_label = needs_label && self.label_budget == 0 && same_style;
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
        let center = (r[0] + r[2]) * 0.5;
        let rest_icon_left_px = (center * dpi - rest_px as f32 * 0.5).round();
        let anchor_cx = if !x_moving {
            (rest_icon_left_px + rest_px as f32 * 0.5) / dpi
        } else {
            center
        };
        let eff_scale = Self::zoomed_eff_scale_for(
            icon_size,
            dpi,
            zoom.icon_scale,
            zoom.icon_steady,
        );
        let center_y = r[1] + lift + 8. + icon_size as f32 * 0.5;
        let label_top = r[1] + icon_size as f32 + 14.0 + (0.125 * icon_size as f32).min(7.0) * expand;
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
        let draw_icon_glow = |this: &Self, b: &render::Batch, glow_center: [f32; 2], glow_alpha: f32| {
            if glow_alpha > 0.001 {
                if let Some((pad, glow)) = this.icon_glows.get(&item_id) {
                    let rest_icon_px = this.scaled_icons.get(&item_id).map_or(
                        (icon_size as f32 * dpi).round().max(1.),
                        |(_, img)| img.pixel_size()[0].max(1) as f32,
                    );
                    let slot_dip = (icon_size as f32 * dpi).round().max(1.) / dpi;
                    let spread = *pad as f32 / rest_icon_px * slot_dip;
                    let bx = glow_center[0] - slot_dip * 0.5;
                    let by = glow_center[1] - slot_dip * 0.5;
                    b.blit_scaled_alpha(
                        glow,
                        [
                            bx - spread,
                            by - spread,
                            bx + slot_dip + spread,
                            by + slot_dip + spread,
                        ],
                        glow_center,
                        eff_scale,
                        glow_alpha,
                    );
                }
            }
        };
        let glow_opacity = (expand * icon_opacity * 0.5).clamp(0.0, 1.0);
        let press_moving = self
            .motion
            .nodes
            .get(&item_id)
            .is_some_and(|n| n.scale.moving(self.paint_time));
        let scale_moving = press_moving
            || ((zoom.icon_scale - zoom.icon_steady).abs() >= 0.001
                && (zoom.icon_scale - Self::PRESS_STEADY_SCALE).abs() >= 0.001);
        if !resizing_drag {
            if zoom.icon_scale >= 1.0 {
                let sprite_scale = if zoom.icon_scale > zoom.icon_steady + 0.001 {
                    zoom.icon_scale
                } else {
                    zoom.icon_steady
                };
                let sprite_eff_scale =
                    Self::zoomed_eff_scale_for(icon_size, dpi, sprite_scale, zoom.icon_steady);
                let target_px = (icon_size as f32 * sprite_eff_scale * dpi).round().max(1.) as u32;
                let icon_ready = if !scale_moving {
                    self.ensure_zoomed_icon(&item_id, target_px)
                } else {
                    self.ensure_zoomed_icon_2x(&item_id, target_px)
                };
                if icon_ready {
                    let font_size_q = if labels_visible && zoom.label_scale >= 1.0 {
                        let lbl_sprite_scale = if zoom.label_scale > zoom.label_steady + 0.001 {
                            zoom.label_scale
                        } else {
                            zoom.label_steady
                        };
                        Some(self.ensure_zoomed_label(
                            &item_id,
                            &item_name,
                            r[2] - r[0],
                            lbl_sprite_scale,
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
                                draw_icon_glow(
                                    self,
                                    b,
                                    [ix + side_dip * 0.5, iy + side_dip * 0.5],
                                    glow_opacity,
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
                            let p_interp = ((zoom.icon_scale - 1.0)
                                / (sprite_scale - 1.0).max(1e-4))
                            .clamp(0.0, 1.0);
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
                            let icon_cy = center_y + dy0 + (dy1 - dy0) * p_interp;
                            let size_dip = (rest_px as f32 / dpi) * eff_scale;
                            let icon_rect = [
                                anchor_cx - size_dip * 0.5,
                                icon_cy - size_dip * 0.5,
                                anchor_cx + size_dip * 0.5,
                                icon_cy + size_dip * 0.5,
                            ];
                            draw_icon_shadow(self, b, [anchor_cx, icon_cy], icon_opacity);
                            draw_icon_glow(self, b, [anchor_cx, icon_cy], glow_opacity);
                            b.blit_scaled_smooth_alpha(
                                zoomed_icon_2x,
                                icon_rect,
                                [anchor_cx, icon_cy],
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
                                    let lbl_sprite_scale =
                                        if zoom.label_scale > zoom.label_steady + 0.001 {
                                            zoom.label_scale
                                        } else {
                                            zoom.label_steady
                                        };
                                    let lw_px = zoomed_label.pixel_size()[0] as f32;
                                    let lh_px = zoomed_label.pixel_size()[1] as f32;
                                    let lw_dip = lw_px / dpi;
                                    let lh_dip = lh_px / dpi;
                                    if (zoom.label_scale - lbl_sprite_scale).abs() < 0.001 {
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
                                            rect[2] = lx + lw_dip;
                                        }
                                        if !translating {
                                            let ly = (label_top * dpi).round() / dpi;
                                            rect[1] = ly;
                                            rect[3] = ly + lh_dip;
                                        }
                                        if text_has_shadow {
                                            if let Some((pad, shadow)) = zoomed_shadow {
                                                let spread = *pad as f32 / dpi;
                                                let mut shadow_rect = [
                                                    rect[0] - spread + 0.2 * lbl_sprite_scale,
                                                    rect[1] - spread + 0.65 * lbl_sprite_scale,
                                                    rect[2] + spread + 0.2 * lbl_sprite_scale,
                                                    rect[3] + spread + 0.65 * lbl_sprite_scale,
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
                                        let p_lbl = ((zoom.label_scale - 1.0)
                                            / (lbl_sprite_scale - 1.0).max(1e-4))
                                        .clamp(0.0, 1.0);
                                        let rel = zoom.label_scale / lbl_sprite_scale;
                                        let settled_top = r[1]
                                            + icon_size as f32
                                            + 14.0
                                            + (0.125 * icon_size as f32).min(7.0);
                                        let ldy1 = if !translating {
                                            (settled_top * dpi).round() / dpi - settled_top
                                        } else {
                                            0.0
                                        };
                                        let lx = anchor_cx - lw_dip * 0.5;
                                        let ly = label_top + ldy1 * p_lbl;
                                        let r_steady = [lx, ly, lx + lw_dip, ly + lh_dip];
                                        if text_has_shadow {
                                            if let Some((pad, shadow)) = zoomed_shadow {
                                                let spread = *pad as f32 / dpi;
                                                let s_settled_x0 =
                                                    lx - spread + 0.2 * lbl_sprite_scale;
                                                let s_settled_y0 = (settled_top + ldy1)
                                                    - spread
                                                    + 0.65 * lbl_sprite_scale;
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
                                                    + 0.2 * lbl_sprite_scale
                                                    + sdx1 * p_lbl;
                                                let sy = r_steady[1] - spread
                                                    + 0.65 * lbl_sprite_scale
                                                    + sdy1 * p_lbl;
                                                b.blit_scaled(
                                                    shadow,
                                                    [sx, sy, sx + sw, sy + sh],
                                                    [anchor_cx, ly],
                                                    rel,
                                                );
                                            }
                                        }
                                        if let Some(hi_res) = zoomed_label_2x {
                                            b.blit_scaled_smooth(
                                                hi_res,
                                                r_steady,
                                                [anchor_cx, ly],
                                                rel,
                                            );
                                        } else {
                                            b.blit_scaled(
                                                zoomed_label,
                                                r_steady,
                                                [anchor_cx, ly],
                                                rel,
                                            );
                                        }
                                    }
                                }
                            } else if labels_visible {
                                if let Some((_, rest_label)) = self.labels.get(&item_id) {
                                    let rect = render::label_rect(
                                        rest_label,
                                        anchor_cx,
                                        label_top,
                                        dpi,
                                        false,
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
                                                [anchor_cx, label_top],
                                                zoom.label_scale,
                                            );
                                        }
                                    }
                                    b.blit_scaled(
                                        rest_label,
                                        rect,
                                        [anchor_cx, label_top],
                                        zoom.label_scale,
                                    );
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
                    draw_icon_glow(self, b, [anchor_cx, icon_cy], glow_opacity);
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
                                let rect = render::label_rect(
                                    rest_label,
                                    anchor_cx,
                                    label_top,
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
                                            [anchor_cx, label_top],
                                            zoom.label_scale,
                                        );
                                    }
                                }
                                b.blit_scaled(
                                    rest_label,
                                    rect,
                                    [anchor_cx, label_top],
                                    zoom.label_scale,
                                );
                            }
                        }
                        return;
                    }
                }
            }
        }
        // Fallback for Shell / monogram / missing Batch
        let size = icon_size as f32 * eff_scale;
        let y = r[1] + 8. + lift + (icon_size as f32 - size) / 2.;
        let icon_rect = [center - size / 2., y, center + size / 2., y + size];
        let canvas = Canvas::new(dc, dpi);
        if let Some((pad, shadow)) = self.icon_shadows.get(&item_id) {
            let px = self
                .scaled_icons
                .get(&item_id)
                .map_or((icon_size as f32 * dpi).round().max(1.), |(_, img)| {
                    img.pixel_size()[0].max(1) as f32
                });
            let spread = *pad as f32 / px * size;
            canvas.image_cpu_alpha(
                shadow,
                [
                    icon_rect[0] - spread + 0.65,
                    icon_rect[1] - spread + 1.2,
                    icon_rect[2] + spread + 0.65,
                    icon_rect[3] + spread + 1.2,
                ],
                icon_opacity,
            );
        }
        if glow_opacity > 0.001 {
            if let Some((pad, glow)) = self.icon_glows.get(&item_id) {
                let px = self
                    .scaled_icons
                    .get(&item_id)
                    .map_or((icon_size as f32 * dpi).round().max(1.), |(_, img)| {
                        img.pixel_size()[0].max(1) as f32
                    });
                let spread = *pad as f32 / px * size;
                canvas.image_cpu_alpha(
                    glow,
                    [
                        icon_rect[0] - spread,
                        icon_rect[1] - spread,
                        icon_rect[2] + spread,
                        icon_rect[3] + spread,
                    ],
                    glow_opacity,
                );
            }
        }
        match self.icons.get(&item_id) {
            Some(Icon::Image(image)) => {
                let target_px = (icon_size as f32 * eff_scale * dpi).round().max(1.) as u32;
                let image = self
                    .zoomed_icons
                    .get(&(item_id.clone(), target_px))
                    .map(|(_, _, img)| img)
                    .or_else(|| self.scaled_icons.get(&item_id).map(|(_, img)| img))
                    .unwrap_or(image);
                canvas.image_cpu_alpha(image, icon_rect, icon_opacity);
            }
            Some(Icon::Shell(handle))
                if !handle.is_null() && (!render::has_alpha(dc) || icon_opacity < 0.999) =>
            {
                if let Some(img) = render::Image::from_icon(*handle) {
                    canvas.image_cpu_alpha(&img, icon_rect, icon_opacity);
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
            }
            _ => {
                canvas.round(
                    icon_rect,
                    12. * eff_scale,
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
            if let Some((_, image)) = self.labels.get(&item_id) {
                let lw = image.pixel_size()[0] as f32 / dpi * zoom.label_scale;
                let lh = image.pixel_size()[1] as f32 / dpi * zoom.label_scale;
                let rect = [center - lw * 0.5, label_top, center + lw * 0.5, label_top + lh];
                canvas.clipped_image(image, rect, rect);
            }
        }
    }
    pub(super) unsafe fn paint_revealed_foreground(
        &mut self,
        dc: HDC,
        w: i32,
        h: i32,
        pending: PendingRevealedTile,
    ) {
        let PendingRevealedTile {
            item_idx,
            pos,
            r,
            visual,
            hl_sample,
            reveal_sample,
            tile_expand,
            press_factor,
            allow_liquid,
        } = pending;
        if !self.icons.contains_key(&self.dock.items[item_idx].id) {
            if self.icon_budget > 0 {
                self.icon_budget = self.icon_budget.saturating_sub(1);
                let item = self.dock.items[item_idx].clone();
                self.cache_icon(&item);
            } else {
                self.cache_pending = true;
            }
        }
        let now = self.paint_time;
        let dpi = self.dpi;
        let icon_size = self.dock.icon_size;
        let scrolling = self.scroll.moving(now);
        let mut p = palette(self.dock.light);
        p.text = self.search_ink;
        p.muted = self.search_muted;
        let accent = self.selection_color();
        let item_id = self.dock.items[item_idx].id.clone();
        let item_name = self.dock.items[item_idx].name.clone();
        let icon_opacity = self.item_icon_opacity(&item_id, now);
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
                    self.icon_glows.remove(&item_id);
                    self.scaled_icons.insert(item_id.clone(), (key, image));
                }
            }
        }
        if tile_expand > 0.0001 && !self.icon_glows.contains_key(&item_id) {
            if let Some((_, image)) = self.scaled_icons.get(&item_id) {
                if let Some((pad, glow)) = image.icon_glow() {
                    self.icon_glows.insert(item_id.clone(), (pad, glow));
                }
            }
        }
        let x_moving = self
            .motion
            .nodes
            .get(&item_id)
            .is_some_and(|node| node.x.moving(now));
        let translating = scrolling
            || x_moving
            || self
                .motion
                .nodes
                .get(&item_id)
                .is_some_and(|node| node.y.moving(now));
        let text_has_shadow = crate::contrast::luminance(p.text) > 0.5;
        if !text_has_shadow {
            self.label_shadows.remove(&item_id);
        }

        let tile_w = r[2] - r[0];
        let tile_h = r[3] - r[1];
        let tile_cx = (r[0] + r[2]) * 0.5;
        let tile_cy = (r[1] + r[3]) * 0.5;
        let settled_w = (tile_w + 12.0).max(icon_size as f32 * 1.25 + 16.0);
        let settled_h = tile_h + (icon_size as f32 * 0.25).max(12.0) + 2.0;
        let settled_radius = 20.0_f32.min(settled_w.min(settled_h) * 0.5);
        let min_left = 8.0_f32;
        let max_right =
            (w as f32 - if self.scroll.max > 0.0 { 16.0 } else { 8.0 }).max(min_left + settled_w);
        let min_top = 8.0_f32;
        let max_bottom = (h as f32 - 8.0).max(min_top + settled_h);
        let max_window_w = (max_right - min_left).max(settled_w);

        let zoom = ItemZoom {
            icon_scale: (1.0 + 0.25 * tile_expand) * press_factor,
            icon_steady: 1.25,
            label_scale: (1.0 + 0.055 * tile_expand) * press_factor,
            label_steady: 1.055,
        };
        let layout = self.hover_layout_for(
            &item_id,
            &item_name,
            tile_w,
            tile_h,
            max_window_w,
            zoom.label_steady,
        );
        let reveal = reveal_sample.reveal.clamp(0.0, 1.0);
        let expanded_left = (tile_cx - layout.card_width_dip * 0.5)
            .clamp(min_left, (max_right - layout.card_width_dip).max(min_left));
        let expanded_cx = expanded_left + layout.card_width_dip * 0.5;
        let cur_cx = tile_cx + (expanded_cx - tile_cx) * reveal;
        let cur_w = settled_w + (layout.card_width_dip - settled_w) * reveal;
        let cur_h = settled_h + (layout.card_height_dip - settled_h) * reveal;
        let cur_radius =
            (settled_radius + (layout.card_radius_dip - settled_radius) * reveal) * hl_sample.squeeze;
        let unclamped_hl_top = tile_cy - settled_h * hl_sample.squeeze * 0.5;
        let hl_left_raw = cur_cx - cur_w * hl_sample.squeeze * 0.5;
        let hl_top_raw =
            unclamped_hl_top.min((max_bottom - cur_h * hl_sample.squeeze).max(min_top));
        let hl_settled = reveal >= 0.999
            && hl_sample.squeeze >= 0.999
            && hl_sample.velocity[0].abs() < 1e-4
            && !translating
            && !x_moving;
        let hl_left = if hl_settled {
            (hl_left_raw * dpi).round() / dpi
        } else {
            hl_left_raw
        };
        let hl_top = if hl_settled {
            (hl_top_raw * dpi).round() / dpi
        } else {
            hl_top_raw
        };
        let dy = if hl_top_raw < unclamped_hl_top - 1e-4 {
            hl_top - unclamped_hl_top
        } else {
            0.0
        };
        let hl_rect = [
            hl_left,
            hl_top,
            hl_left + cur_w * hl_sample.squeeze,
            hl_top + cur_h * hl_sample.squeeze,
        ];

        if let Some(background) = &self.background {
            background.restore_glass_card_with_alpha(
                dc,
                hl_rect,
                cur_radius,
                allow_liquid,
                hl_sample.opacity,
            );
        }

        let batch = render::Batch::new(dc, dpi);
        let bright = self.dock.light || crate::contrast::luminance(self.search_ink) < 0.5;
        let card_drawn = if let Some((pad_dip, sprite)) = self.revealed_overlay_sprite(
            layout.card_width_dip,
            layout.card_height_dip,
            layout.card_radius_dip,
            bright,
        ) {
            let [spr_w_px, spr_h_px] = sprite.pixel_size();
            let inner_w = spr_w_px as f32 / dpi - pad_dip * 2.0;
            let inner_h = spr_h_px as f32 / dpi - pad_dip * 2.0;
            if reveal >= 0.999
                && hl_sample.squeeze >= 0.999
                && (cur_w - inner_w).abs() < 0.5
                && (cur_h - inner_h).abs() < 0.5
            {
                let sx = hl_left - pad_dip;
                let sy = hl_top - pad_dip;
                batch.blit_alpha(
                    sprite,
                    [
                        sx,
                        sy,
                        sx + spr_w_px as f32 / dpi,
                        sy + spr_h_px as f32 / dpi,
                    ],
                    hl_sample.opacity,
                    hl_settled,
                )
            } else {
                let sw = cur_w * hl_sample.squeeze;
                let sh = cur_h * hl_sample.squeeze;
                let sp_x = pad_dip * (sw / inner_w.max(1.0));
                let sp_y = pad_dip * (sh / inner_h.max(1.0));
                let sx = hl_left - sp_x;
                let sy = hl_top - sp_y;
                let srect = [sx, sy, sx + sw + sp_x * 2.0, sy + sh + sp_y * 2.0];
                batch.blit_scaled_alpha(
                    sprite,
                    srect,
                    [hl_left + sw * 0.5, hl_top + sh * 0.5],
                    1.0,
                    hl_sample.opacity,
                )
            }
        } else {
            false
        };
        if !card_drawn {
            Canvas::new(dc, dpi).hover_surface(hl_rect, cur_radius, hl_sample.opacity, bright);
        }

        let r_shifted = [r[0], r[1] + dy, r[2], r[3] + dy];
        let is_multi_selected = self.multi_selected.contains(&item_id);
        let is_popup_target = self
            .popup
            .as_ref()
            .is_some_and(|p| p.targets_item(&item_id));
        let is_keyboard_focus = self.keyboard_selection && self.selected == pos;
        let press_t = ((1.0 - press_factor) / (1.0 - Self::PRESS_STEADY_SCALE)).clamp(0.0, 1.0);
        let click_tint = (visual.launch * 42.0)
            .max(press_t * 28.0)
            .max(if is_popup_target && !is_multi_selected {
                28.0
            } else {
                0.0
            });
        let click_glow = (visual.launch * 115.0)
            .max(press_t * 72.0)
            .max(if is_popup_target && !is_multi_selected {
                78.0
            } else {
                0.0
            });
        if (is_keyboard_focus && !is_multi_selected && !is_popup_target)
            || is_multi_selected
            || click_tint > 0.5
            || click_glow > 0.5
        {
            let c = Canvas::new(dc, dpi);
            if is_keyboard_focus && !is_multi_selected && !is_popup_target {
                c.round(r_shifted, 20., accent, 18, false, false);
                c.round(r_shifted, 20., accent, 210, true, false);
            }
            if is_multi_selected {
                c.round(r_shifted, 20., accent, 38, false, false);
                c.round(r_shifted, 20., accent, 205, true, false);
            }
            if click_tint > 0.5 {
                c.round(
                    hl_rect,
                    cur_radius,
                    accent,
                    click_tint.round().clamp(0.0, 255.0) as u8,
                    false,
                    false,
                );
            }
            if click_glow > 0.5 {
                c.glow(
                    hl_rect,
                    cur_radius,
                    [
                        (hl_rect[0] + hl_rect[2]) * 0.5,
                        (hl_rect[1] + hl_rect[3]) * 0.5,
                    ],
                    accent,
                    click_glow.round().clamp(0.0, 255.0) as u8,
                );
            }
        }

        let lift = -1.5 * tile_expand;
        let rest_icon_left_px = (tile_cx * dpi - rest_px as f32 * 0.5).round();
        let anchor_cx = if !x_moving {
            (rest_icon_left_px + rest_px as f32 * 0.5) / dpi
        } else {
            tile_cx
        };
        let eff_scale =
            Self::zoomed_eff_scale_for(icon_size, dpi, zoom.icon_scale, zoom.icon_steady);
        let center_y = r_shifted[1] + lift + 8. + icon_size as f32 * 0.5;
        let label_top =
            r_shifted[1] + icon_size as f32 + 14.0 + (0.125 * icon_size as f32).min(7.0) * tile_expand;
        let draw_icon_shadow =
            |this: &Self, b: &render::Batch, shadow_center: [f32; 2], opacity: f32| {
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
        let draw_icon_glow =
            |this: &Self, b: &render::Batch, glow_center: [f32; 2], glow_alpha: f32| {
                if glow_alpha > 0.001 {
                    if let Some((pad, glow)) = this.icon_glows.get(&item_id) {
                        let rest_icon_px = this.scaled_icons.get(&item_id).map_or(
                            (icon_size as f32 * dpi).round().max(1.),
                            |(_, img)| img.pixel_size()[0].max(1) as f32,
                        );
                        let slot_dip = (icon_size as f32 * dpi).round().max(1.) / dpi;
                        let spread = *pad as f32 / rest_icon_px * slot_dip;
                        let bx = glow_center[0] - slot_dip * 0.5;
                        let by = glow_center[1] - slot_dip * 0.5;
                        b.blit_scaled_alpha(
                            glow,
                            [
                                bx - spread,
                                by - spread,
                                bx + slot_dip + spread,
                                by + slot_dip + spread,
                            ],
                            glow_center,
                            eff_scale,
                            glow_alpha,
                        );
                    }
                }
            };
        let glow_opacity = (tile_expand * icon_opacity * 0.5).clamp(0.0, 1.0);
        let press_moving = self
            .motion
            .nodes
            .get(&item_id)
            .is_some_and(|n| n.scale.moving(now));
        let scale_moving = press_moving
            || ((zoom.icon_scale - zoom.icon_steady).abs() >= 0.001
                && (zoom.icon_scale - Self::PRESS_STEADY_SCALE).abs() >= 0.001);

        let mut icon_ok = false;
        if zoom.icon_scale >= 1.0 {
            let sprite_scale = if zoom.icon_scale > zoom.icon_steady + 0.001 {
                zoom.icon_scale
            } else {
                zoom.icon_steady
            };
            let sprite_eff_scale =
                Self::zoomed_eff_scale_for(icon_size, dpi, sprite_scale, zoom.icon_steady);
            let target_px = (icon_size as f32 * sprite_eff_scale * dpi).round().max(1.) as u32;
            let icon_ready = if !scale_moving {
                self.ensure_zoomed_icon(&item_id, target_px)
            } else {
                self.ensure_zoomed_icon_2x(&item_id, target_px)
            };
            if icon_ready {
                icon_ok = if !scale_moving {
                    if let Some((_, _, zoomed_icon)) =
                        self.zoomed_icons.get(&(item_id.clone(), target_px))
                    {
                        let side_dip = target_px as f32 / dpi;
                        let ix = if !x_moving {
                            (anchor_cx * dpi - target_px as f32 * 0.5).round() / dpi
                        } else {
                            anchor_cx - side_dip * 0.5
                        };
                        let iy = if !translating && dy.abs() < 1e-4 {
                            (center_y * dpi - target_px as f32 * 0.5).round() / dpi
                        } else if hl_settled {
                            (center_y * dpi - target_px as f32 * 0.5).round() / dpi
                        } else {
                            center_y - side_dip * 0.5
                        };
                        draw_icon_shadow(
                            self,
                            &batch,
                            [ix + side_dip * 0.5, iy + side_dip * 0.5],
                            icon_opacity,
                        );
                        draw_icon_glow(
                            self,
                            &batch,
                            [ix + side_dip * 0.5, iy + side_dip * 0.5],
                            glow_opacity,
                        );
                        batch.blit_alpha(
                            zoomed_icon,
                            [ix, iy, ix + side_dip, iy + side_dip],
                            icon_opacity,
                            !translating || hl_settled,
                        )
                    } else {
                        false
                    }
                } else if let Some((_, _, zoomed_icon_2x)) =
                    self.zoomed_icons_2x.get(&(item_id.clone(), target_px))
                {
                    let p_interp = ((zoom.icon_scale - 1.0) / (sprite_scale - 1.0).max(1e-4))
                        .clamp(0.0, 1.0);
                    let dy0 = if !translating {
                        let rest_cy = r_shifted[1] + 8. + icon_size as f32 * 0.5;
                        let rest_snapped_cy = ((r_shifted[1] * dpi).round()
                            + (8.0 * dpi).round()
                            + rest_px as f32 * 0.5)
                            / dpi;
                        rest_snapped_cy - rest_cy
                    } else {
                        0.0
                    };
                    let dy1 = if !translating {
                        let settled_cy = r_shifted[1] - 1.5 + 8. + icon_size as f32 * 0.5;
                        let settled_snapped_cy = ((settled_cy * dpi - target_px as f32 * 0.5)
                            .round()
                            + target_px as f32 * 0.5)
                            / dpi;
                        settled_snapped_cy - settled_cy
                    } else {
                        0.0
                    };
                    let icon_cy = center_y + dy0 + (dy1 - dy0) * p_interp;
                    let size_dip = (rest_px as f32 / dpi) * eff_scale;
                    let icon_rect = [
                        anchor_cx - size_dip * 0.5,
                        icon_cy - size_dip * 0.5,
                        anchor_cx + size_dip * 0.5,
                        icon_cy + size_dip * 0.5,
                    ];
                    draw_icon_shadow(self, &batch, [anchor_cx, icon_cy], icon_opacity);
                    draw_icon_glow(self, &batch, [anchor_cx, icon_cy], glow_opacity);
                    batch.blit_scaled_smooth_alpha(
                        zoomed_icon_2x,
                        icon_rect,
                        [anchor_cx, icon_cy],
                        1.0,
                        icon_opacity,
                    )
                } else {
                    false
                };
            }
        } else if !scale_moving {
            let target_px = (icon_size as f32 * eff_scale * dpi).round().max(1.) as u32;
            if self.ensure_zoomed_icon(&item_id, target_px) {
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
                        &batch,
                        [ix + side_dip * 0.5, iy + side_dip * 0.5],
                        icon_opacity,
                    );
                    draw_icon_glow(
                        self,
                        &batch,
                        [ix + side_dip * 0.5, iy + side_dip * 0.5],
                        glow_opacity,
                    );
                    icon_ok = batch.blit_alpha(
                        zoomed_icon,
                        [ix, iy, ix + side_dip, iy + side_dip],
                        icon_opacity,
                        !translating,
                    );
                }
            }
        } else if self.ensure_zoomed_icon_2x(&item_id, rest_px) {
            if let Some((_, _, zoomed_icon_2x)) =
                self.zoomed_icons_2x.get(&(item_id.clone(), rest_px))
            {
                let dy0 = if !translating {
                    let rest_cy = r_shifted[1] + 8. + icon_size as f32 * 0.5;
                    let rest_snapped_cy = ((r_shifted[1] * dpi).round()
                        + (8.0 * dpi).round()
                        + rest_px as f32 * 0.5)
                        / dpi;
                    rest_snapped_cy - rest_cy
                } else {
                    0.0
                };
                let icon_cy = center_y + dy0;
                draw_icon_shadow(self, &batch, [anchor_cx, icon_cy], icon_opacity);
                draw_icon_glow(self, &batch, [anchor_cx, icon_cy], glow_opacity);
                let size_dip = (rest_px as f32 / dpi) * eff_scale;
                let icon_rect = [
                    anchor_cx - size_dip * 0.5,
                    icon_cy - size_dip * 0.5,
                    anchor_cx + size_dip * 0.5,
                    icon_cy + size_dip * 0.5,
                ];
                icon_ok = batch.blit_scaled_smooth_alpha(
                    zoomed_icon_2x,
                    icon_rect,
                    [anchor_cx, icon_cy],
                    1.0,
                    icon_opacity,
                );
            }
        }
        if !icon_ok {
            let size = icon_size as f32 * eff_scale;
            let y = r_shifted[1] + 8. + lift + (icon_size as f32 - size) / 2.;
            let icon_rect = [tile_cx - size / 2., y, tile_cx + size / 2., y + size];
            let canvas = Canvas::new(dc, dpi);
            if let Some((pad, shadow)) = self.icon_shadows.get(&item_id) {
                let px = self
                    .scaled_icons
                    .get(&item_id)
                    .map_or((icon_size as f32 * dpi).round().max(1.), |(_, img)| {
                        img.pixel_size()[0].max(1) as f32
                    });
                let spread = *pad as f32 / px * size;
                canvas.image_cpu_alpha(
                    shadow,
                    [
                        icon_rect[0] - spread + 0.65,
                        icon_rect[1] - spread + 1.2,
                        icon_rect[2] + spread + 0.65,
                        icon_rect[3] + spread + 1.2,
                    ],
                    icon_opacity,
                );
            }
            if glow_opacity > 0.001 {
                if let Some((pad, glow)) = self.icon_glows.get(&item_id) {
                    let px = self
                        .scaled_icons
                        .get(&item_id)
                        .map_or((icon_size as f32 * dpi).round().max(1.), |(_, img)| {
                            img.pixel_size()[0].max(1) as f32
                        });
                    let spread = *pad as f32 / px * size;
                    canvas.image_cpu_alpha(
                        glow,
                        [
                            icon_rect[0] - spread,
                            icon_rect[1] - spread,
                            icon_rect[2] + spread,
                            icon_rect[3] + spread,
                        ],
                        glow_opacity,
                    );
                }
            }
            match self.icons.get(&item_id) {
                Some(Icon::Image(image)) => {
                    let target_px = (icon_size as f32 * eff_scale * dpi).round().max(1.) as u32;
                    let image = self
                        .zoomed_icons
                        .get(&(item_id.clone(), target_px))
                        .map(|(_, _, img)| img)
                        .or_else(|| self.scaled_icons.get(&item_id).map(|(_, img)| img))
                        .unwrap_or(image);
                    canvas.image_cpu_alpha(image, icon_rect, icon_opacity);
                }
                Some(Icon::Shell(handle))
                    if !handle.is_null() && (!render::has_alpha(dc) || icon_opacity < 0.999) =>
                {
                    if let Some(img) = render::Image::from_icon(*handle) {
                        canvas.image_cpu_alpha(&img, icon_rect, icon_opacity);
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
                }
                _ => {
                    canvas.round(
                        icon_rect,
                        12. * eff_scale,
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
        }

        if layout.truncated {
            let fs_q = self.ensure_revealed_label(
                &item_id,
                &item_name,
                &layout,
                zoom.label_steady,
                dpi,
                p.text,
                text_has_shadow,
            );
            if let Some((_, _, revealed_label, revealed_label_2x, revealed_shadow)) =
                self.revealed_labels.get(&(item_id.clone(), fs_q))
            {
                let rel = (zoom.label_scale / zoom.label_steady).max(0.01);
                let lw_px = revealed_label.pixel_size()[0] as f32;
                let lh_px = revealed_label.pixel_size()[1] as f32;
                let lw_dip = lw_px / dpi;
                let lh_dip = lh_px / dpi;
                let y_pos = label_top + layout.first_line_offset_dip;
                let label_settled = reveal >= 0.999
                    && hl_sample.squeeze >= 0.999
                    && (rel - 1.0).abs() < 0.001
                    && !translating
                    && !x_moving;
                if label_settled {
                    let lx = (cur_cx * dpi - lw_px * 0.5).round() / dpi;
                    let ly = (y_pos * dpi).round() / dpi;
                    let rect = [lx, ly, lx + lw_dip, ly + lh_dip];
                    if text_has_shadow {
                        if let Some((pad, shadow)) = revealed_shadow {
                            let spread = *pad as f32 / dpi;
                            let sx = ((rect[0] - spread + 0.2 * zoom.label_steady) * dpi).round()
                                / dpi;
                            let sy = rect[1] - spread + 0.65 * zoom.label_steady;
                            batch.blit(
                                shadow,
                                [
                                    sx,
                                    sy,
                                    sx + shadow.pixel_size()[0] as f32 / dpi,
                                    sy + shadow.pixel_size()[1] as f32 / dpi,
                                ],
                                true,
                            );
                        }
                    }
                    batch.blit(revealed_label, rect, true);
                } else {
                    let lx = cur_cx - lw_dip * 0.5;
                    let ly = y_pos;
                    let r_steady = [lx, ly, lx + lw_dip, ly + lh_dip];
                    let clipped = reveal < 0.999;
                    let clip = [
                        hl_left + 4.0,
                        hl_top,
                        (hl_rect[2] - 4.0).max(hl_left + 4.0),
                        hl_rect[3],
                    ];
                    if text_has_shadow {
                        if let Some((pad, shadow)) = revealed_shadow {
                            let spread = *pad as f32 / dpi;
                            let s_rect = [
                                lx - spread + 0.2 * zoom.label_steady,
                                ly - spread + 0.65 * zoom.label_steady,
                                lx + lw_dip + spread + 0.2 * zoom.label_steady,
                                ly + lh_dip + spread + 0.65 * zoom.label_steady,
                            ];
                            if clipped {
                                let s_clip = [
                                    clip[0] - spread,
                                    clip[1] - spread,
                                    clip[2] + spread,
                                    clip[3] + spread,
                                ];
                                batch.blit_clipped_transformed(
                                    shadow,
                                    s_rect,
                                    s_clip,
                                    [cur_cx, ly],
                                    rel,
                                    0.0,
                                    1.0,
                                );
                            } else {
                                batch.blit_scaled(shadow, s_rect, [cur_cx, ly], rel);
                            }
                        }
                    }
                    if clipped {
                        let src = if (rel - 1.0).abs() >= 0.001 {
                            revealed_label_2x.as_ref().unwrap_or(revealed_label)
                        } else {
                            revealed_label
                        };
                        batch.blit_clipped_transformed(
                            src,
                            r_steady,
                            clip,
                            [cur_cx, ly],
                            rel,
                            0.0,
                            1.0,
                        );
                    } else if let Some(hi_res) = revealed_label_2x {
                        batch.blit_scaled_smooth(hi_res, r_steady, [cur_cx, ly], rel);
                    } else {
                        batch.blit_scaled(revealed_label, r_steady, [cur_cx, ly], rel);
                    }
                }
            }
        } else {
            let fs_q = self.ensure_zoomed_label(
                &item_id,
                &item_name,
                tile_w,
                zoom.label_steady,
                dpi,
                p.text,
                text_has_shadow,
            );
            if let Some((_, _, zoomed_label, zoomed_label_2x, zoomed_shadow)) =
                self.zoomed_labels.get(&(item_id.clone(), fs_q))
            {
                let rel = (zoom.label_scale / zoom.label_steady).max(0.01);
                let lw_px = zoomed_label.pixel_size()[0] as f32;
                let lh_px = zoomed_label.pixel_size()[1] as f32;
                let lx = anchor_cx - (lw_px / dpi) * 0.5;
                let r_steady = [lx, label_top, lx + lw_px / dpi, label_top + lh_px / dpi];
                if text_has_shadow {
                    if let Some((pad, shadow)) = zoomed_shadow {
                        let spread = *pad as f32 / dpi;
                        batch.blit_scaled(
                            shadow,
                            [
                                r_steady[0] - spread + 0.2 * zoom.label_steady,
                                r_steady[1] - spread + 0.65 * zoom.label_steady,
                                r_steady[2] + spread + 0.2 * zoom.label_steady,
                                r_steady[3] + spread + 0.65 * zoom.label_steady,
                            ],
                            [anchor_cx, label_top],
                            rel,
                        );
                    }
                }
                if (rel - 1.0).abs() < 0.001 {
                    batch.blit(zoomed_label, r_steady, !translating && !x_moving);
                } else if let Some(hi_res) = zoomed_label_2x {
                    batch.blit_scaled_smooth(hi_res, r_steady, [anchor_cx, label_top], rel);
                } else {
                    batch.blit_scaled(zoomed_label, r_steady, [anchor_cx, label_top], rel);
                }
            }
        }

        drop(batch);
        if is_multi_selected && self.group_selection.is_none() {
            let c = Canvas::new(dc, dpi);
            group_selection::paint_circular_checkbox(&c, r_shifted, accent, 235, 0xffffff, 180, 255);
        }
        if self.group_selection.is_some() {
            self.paint_group_checkbox(dc, &item_id, r_shifted);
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
            || self.revealed_labels.len() > 64
            || self.hover_layout_cache.len() > 64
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
                self.icon_glows.retain(|id, _| keep.contains(id.as_str()));
            }
            if self.zoomed_icons.len() > 64
                || self.zoomed_icons_2x.len() > 64
                || self.zoomed_labels.len() > 64
                || self.revealed_labels.len() > 64
                || self.hover_layout_cache.len() > 64
            {
                self.zoomed_icons.retain(|(id, _), _| keep.contains(id.as_str()));
                self.zoomed_icons_2x.retain(|(id, _), _| keep.contains(id.as_str()));
                self.zoomed_labels.retain(|(id, _), _| keep.contains(id.as_str()));
                self.revealed_labels
                    .retain(|(id, _), _| keep.contains(id.as_str()));
                self.hover_layout_cache
                    .retain(|(id, _, _), _| keep.contains(id.as_str()));
                if self.zoomed_icons.len() > 64
                    || self.zoomed_icons_2x.len() > 64
                    || self.zoomed_labels.len() > 64
                    || self.revealed_labels.len() > 64
                    || self.hover_layout_cache.len() > 64
                {
                    let mut active: std::collections::HashSet<&str> =
                        std::collections::HashSet::new();
                    if let Some(id) = self.motion.hovered.as_deref() {
                        active.insert(id);
                    }
                    if let Some(id) = self.motion.dock_highlight_active_target_id() {
                        active.insert(id);
                    }
                    if let Some(id) = self.motion.hover_reveal_active_id() {
                        active.insert(id);
                    }
                    for id in self.motion.dock_highlight_shrinking_ids() {
                        active.insert(id);
                    }
                    for id in self.motion.dock_highlight_tile_zoom_ids() {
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
                    if self.revealed_labels.len() > 64 {
                        let mut victims: Vec<((String, i32), u64)> = self
                            .revealed_labels
                            .iter()
                            .filter(|((id, _), _)| !active.contains(id.as_str()))
                            .map(|(k, (_, seq, _, _, _))| (k.clone(), *seq))
                            .collect();
                        victims.sort_by_key(|(_, seq)| *seq);
                        let excess = self.revealed_labels.len() - 64;
                        for (k, _) in victims.into_iter().take(excess) {
                            self.revealed_labels.remove(&k);
                        }
                    }
                    if self.hover_layout_cache.len() > 64 {
                        let mut victims: Vec<((String, i32, i32), u64)> = self
                            .hover_layout_cache
                            .iter()
                            .filter(|((id, _, _), _)| !active.contains(id.as_str()))
                            .map(|(k, entry)| (k.clone(), entry.seq))
                            .collect();
                        victims.sort_by_key(|(_, seq)| *seq);
                        let excess = self.hover_layout_cache.len() - 64;
                        for (k, _) in victims.into_iter().take(excess) {
                            self.hover_layout_cache.remove(&k);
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
        let tile_w = cell as f32 - 6.0;
        let tile_h = row as f32 - 4.0;
        if let Some(active_id) = self
            .motion
            .dock_highlight_active_target_id()
            .map(str::to_owned)
        {
            let active_pos = if active_id == "__add" {
                has_add.then_some(visible.len())
            } else {
                visible
                    .iter()
                    .position(|&idx| self.dock.items[idx].id == active_id)
            };
            if let Some(pos) = active_pos {
                let (col, sr) = grid_layout
                    .cells
                    .get(pos)
                    .copied()
                    .unwrap_or((pos % columns, pos / columns));
                let target = [(16 + col as i32 * cell) as f32, (top + sr as i32 * row) as f32];
                let [x, content_y] = self.motion.visual(&active_id, target, now).position;
                self.motion.dock_highlight_sync(
                    &active_id,
                    [x + tile_w * 0.5, content_y + tile_h * 0.5],
                    scrolling,
                    now,
                );
            } else {
                self.motion.dock_highlight_exit(now);
            }
        }
        let settled_w = (tile_w + 12.0).max(self.dock.icon_size as f32 * 1.25 + 16.0);
        let settled_h = tile_h + (self.dock.icon_size as f32 * 0.25).max(12.0) + 2.0;
        let settled_radius = 20.0_f32.min(settled_w.min(settled_h) * 0.5);
        let mut active_hl_geom: Option<([f32; 4], f32)> = None;
        let hl_sample = self.motion.dock_highlight_sample(now);
        let reveal_sample = self.motion.hover_reveal_sample(now);
        let reveal_target = if self.labels_visible()
            && self.group_selection.is_none()
            && self.resize_drag.is_none()
            && !dragging
            && reveal_sample.reveal > 0.001
        {
            match (
                reveal_sample.target_id.as_deref(),
                hl_sample.target_id.as_deref(),
            ) {
                (Some(rid), Some(hid))
                    if rid == hid
                        && hl_sample.visible
                        && hl_sample.opacity > 0.001
                        && !self.motion.landing.as_ref().is_some_and(|l| l.id == rid) =>
                {
                    visible
                        .iter()
                        .position(|&idx| self.dock.items[idx].id == rid)
                }
                _ => None,
            }
        } else {
            None
        };
        if reveal_target.is_none()
            && hl_sample.visible
            && hl_sample.opacity > 0.001
            && self.resize_drag.is_none()
        {
            let hl_w = settled_w * hl_sample.squeeze;
            let hl_h = settled_h * hl_sample.squeeze;
            let hl_radius = settled_radius * hl_sample.squeeze;
            let align_x = hl_sample.squeeze >= 0.999 && hl_sample.velocity[0].abs() < 1e-4;
            let hl_left = if align_x {
                ((hl_sample.center[0] - hl_w * 0.5) * self.dpi).round() / self.dpi
            } else {
                hl_sample.center[0] - hl_w * 0.5
            };
            let hl_top = hl_sample.center[1] - scroll - hl_h * 0.5;
            let hl_rect = [hl_left, hl_top, hl_left + hl_w, hl_top + hl_h];
            active_hl_geom = Some((hl_rect, hl_radius));
            if hl_rect[3] >= (top - 14) as f32 && hl_rect[1] <= bottom {
                if let Some(background) = &self.background {
                    background.restore_glass_card_with_alpha(
                        dc,
                        hl_rect,
                        hl_radius,
                        allow_liquid,
                        hl_sample.opacity,
                    );
                }
                let bright = self.dock.light || crate::contrast::luminance(self.search_ink) < 0.5;
                let dpi = self.dpi;
                let drawn = if let Some((pad_dip, sprite)) =
                    self.highlight_sprite(settled_w, settled_h, settled_radius, bright)
                {
                    let [spr_w_px, spr_h_px] = sprite.pixel_size();
                    let inner_w = spr_w_px as f32 / dpi - pad_dip * 2.0;
                    let inner_h = spr_h_px as f32 / dpi - pad_dip * 2.0;
                    if hl_sample.squeeze >= 0.999 {
                        let sx = if align_x {
                            ((hl_sample.center[0] - inner_w * 0.5 - pad_dip) * dpi).round() / dpi
                        } else {
                            hl_sample.center[0] - inner_w * 0.5 - pad_dip
                        };
                        let sy = hl_sample.center[1] - scroll - inner_h * 0.5 - pad_dip;
                        batch.blit_alpha(
                            sprite,
                            [
                                sx,
                                sy,
                                sx + spr_w_px as f32 / dpi,
                                sy + spr_h_px as f32 / dpi,
                            ],
                            hl_sample.opacity,
                            false,
                        )
                    } else {
                        let sp = pad_dip * hl_sample.squeeze;
                        let sw = inner_w * hl_sample.squeeze;
                        let sh = inner_h * hl_sample.squeeze;
                        let sx = if align_x {
                            ((hl_sample.center[0] - sw * 0.5 - sp) * dpi).round() / dpi
                        } else {
                            hl_sample.center[0] - sw * 0.5 - sp
                        };
                        let sy = hl_sample.center[1] - scroll - sh * 0.5 - sp;
                        let srect = [sx, sy, sx + sw + sp * 2.0, sy + sh + sp * 2.0];
                        batch.blit_scaled_alpha(
                            sprite,
                            srect,
                            [sx + sp + sw * 0.5, sy + sp + sh * 0.5],
                            1.0,
                            hl_sample.opacity,
                        )
                    }
                } else {
                    false
                };
                if !drawn {
                    Canvas::new(dc, self.dpi).hover_surface(
                        hl_rect,
                        hl_radius,
                        hl_sample.opacity,
                        bright,
                    );
                }
            }
        }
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
        let mut pending_revealed: Option<PendingRevealedTile> = None;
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
            let is_keyboard_focus = self.keyboard_selection && self.selected == pos;
            let press_factor =
                if self.group_selection.is_none() && self.resize_drag.is_none() && visual.scale < 0.999
                {
                    visual.scale
                } else {
                    1.0
                };
            let (btn_rect, btn_radius) =
                if hl_sample.target_id.as_deref() == Some(id_str) {
                    if let Some(geom) = active_hl_geom {
                        geom
                    } else {
                        let cx = (r[0] + r[2]) * 0.5;
                        let cy = (r[1] + r[3]) * 0.5;
                        (
                            [
                                cx - settled_w * 0.5,
                                cy - settled_h * 0.5,
                                cx + settled_w * 0.5,
                                cy + settled_h * 0.5,
                            ],
                            settled_radius,
                        )
                    }
                } else {
                    let cx = (r[0] + r[2]) * 0.5;
                    let cy = (r[1] + r[3]) * 0.5;
                    (
                        [
                            cx - settled_w * 0.5,
                            cy - settled_h * 0.5,
                            cx + settled_w * 0.5,
                            cy + settled_h * 0.5,
                        ],
                        settled_radius,
                    )
                };
            if is_keyboard_focus && !is_multi_selected && !is_popup_target {
                let c = Canvas::new(dc, self.dpi);
                c.round(r, 20., accent, 18, false, false);
                c.round(r, 20., accent, 210, true, false);
            }
            if is_multi_selected {
                let c = Canvas::new(dc, self.dpi);
                c.round(r, 20., accent, 38, false, false);
                c.round(r, 20., accent, 205, true, false);
            }
            let press_t =
                ((1.0 - press_factor) / (1.0 - Self::PRESS_STEADY_SCALE)).clamp(0.0, 1.0);
            let click_tint = (visual.launch * 42.0)
                .max(press_t * 28.0)
                .max(if is_popup_target && !is_multi_selected {
                    28.0
                } else {
                    0.0
                });
            let click_glow = (visual.launch * 115.0)
                .max(press_t * 72.0)
                .max(if is_popup_target && !is_multi_selected {
                    78.0
                } else {
                    0.0
                });
            if click_tint > 0.5 || click_glow > 0.5 {
                let c = Canvas::new(dc, self.dpi);
                if click_tint > 0.5 {
                    c.round(
                        btn_rect,
                        btn_radius,
                        accent,
                        click_tint.round().clamp(0.0, 255.0) as u8,
                        false,
                        false,
                    );
                }
                if click_glow > 0.5 {
                    c.glow(
                        btn_rect,
                        btn_radius,
                        [
                            (btn_rect[0] + btn_rect[2]) * 0.5,
                            (btn_rect[1] + btn_rect[3]) * 0.5,
                        ],
                        accent,
                        click_glow.round().clamp(0.0, 255.0) as u8,
                    );
                }
            }
            let suppress_tile_zoom =
                self.group_selection.is_some() || dragging || self.resize_drag.is_some();
            let tile_expand = if suppress_tile_zoom {
                0.0
            } else {
                self.motion.dock_highlight_tile_zoom(id_str, now)
            };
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
                if tile_expand <= 0.0001
                    && (press_factor - 1.0).abs() < 0.001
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
                let icon_scale = (1.0 + 0.25 * tile_expand) * press_factor;
                let label_scale = (1.0 + 0.055 * tile_expand) * press_factor;
                let lift = -1.5 * tile_expand;
                let c = Canvas::new(dc, self.dpi);
                let half = self.dock.icon_size as f32 * icon_scale / 2.;
                let center = (r[0] + r[2]) / 2.;
                let cy = y + lift + 8. + self.dock.icon_size as f32 / 2.;
                let add = [center - half, cy - half, center + half, cy + half];
                if tile_expand > 0.0001 {
                    let glow_alpha = (tile_expand * 40.).round().clamp(0.0, 255.0) as u8;
                    if glow_alpha > 0 {
                        c.glow(add, 13. * icon_scale, [center, cy], accent, glow_alpha);
                    }
                }
                c.round(add, 13. * icon_scale, p.text, 12, false, false);
                c.round(add, 13. * icon_scale, p.text, 90, true, true);
                drop(c);
                self.symbols
                    .draw(dc, self.dpi, 6, center - 10., cy - 10., 20., p.text);
                let c = Canvas::new(dc, self.dpi);
                if self.labels_visible() {
                    let label_y = y
                        + self.dock.icon_size as f32
                        + 14.0
                        + (0.125 * self.dock.icon_size as f32).min(7.0) * tile_expand;
                    c.text(
                        "Add",
                        [x, label_y, r[2], label_y + 20. * label_scale],
                        11. * label_scale,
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
            if reveal_target == Some(pos) {
                if !offscreen {
                    pending_revealed = Some(PendingRevealedTile {
                        item_idx,
                        pos,
                        r,
                        visual,
                        hl_sample: hl_sample.clone(),
                        reveal_sample: reveal_sample.clone(),
                        tile_expand,
                        press_factor,
                        allow_liquid,
                    });
                }
                continue;
            }
            if tile_expand > 0.0001 || press_factor < 0.999 {
                let zoom = ItemZoom {
                    icon_scale: (1.0 + 0.25 * tile_expand) * press_factor,
                    icon_steady: 1.25,
                    label_scale: (1.0 + 0.055 * tile_expand) * press_factor,
                    label_steady: 1.055,
                };
                self.paint_item_zoomed(
                    dc,
                    Some(&batch),
                    item_idx,
                    r,
                    zoom,
                    -1.5 * tile_expand,
                    tile_expand,
                );
            } else {
                self.paint_item(dc, Some(&batch), item_idx, r, 1.0, 0.0, false, 0.0);
            }
            if !offscreen && is_multi_selected && self.group_selection.is_none() {
                let c = Canvas::new(dc, self.dpi);
                group_selection::paint_circular_checkbox(&c, r, accent, 235, 0xffffff, 180, 255);
            }
            if !offscreen {
                self.paint_group_checkbox(dc, &self.dock.items[item_idx].id, r);
            }
        }
        drop(batch);
        if let Some(pending) = pending_revealed {
            let inside_viewport = !scrolling && pending.r[1] >= top as f32 && pending.r[3] <= bottom;
            if self.defer_revealed_tile && inside_viewport {
                self.pending_revealed_tile = Some(pending);
            } else {
                self.paint_revealed_foreground(dc, w, h, pending);
            }
        }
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
        if self.hover_reveal_timer_target.is_some()
            && self.motion.hover_reveal_pending_remaining_ms(now).is_none()
        {
            KillTimer(hwnd, HOVER_REVEAL_TIMER);
            self.hover_reveal_timer_target = None;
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
